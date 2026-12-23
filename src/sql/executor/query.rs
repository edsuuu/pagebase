//! Lê linhas: varredura ou busca por índice, junção, filtro, agrupamento, projeção, `DISTINCT`,
//! ordenação e limite.
//!
//! As linhas passam uma por vez do cursor até o filtro. Ficam na memória as tabelas de dentro das
//! junções sem índice, os grupos, as linhas já vistas pelo `DISTINCT` e tudo o que vai ser ordenado.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::iter;

use super::{Outcome, aggregate, join};
use crate::error::{DATA_CORRUPTED, Error, Result};
use crate::sql::catalog::{self, Table};
use crate::sql::planner::{Access, Scan, SelectPlan, SortKey, Source};
use crate::storage::btree;
use crate::storage::pager::Pager;
use crate::value::{Value, decode_row, decode_row_id, encode_key, encode_row_id};

/// O número da linha na tabela e os valores dela.
pub type Row = (i64, Vec<Value>);
pub type Rows<'a> = Box<dyn Iterator<Item = Result<Row>> + 'a>;

pub fn select(pager: &Pager, plan: SelectPlan) -> Result<Outcome> {
    let last = plan
        .limit
        .map_or(usize::MAX, |limit| limit.saturating_add(plan.offset));
    // Sem ordenação, a leitura pára assim que há linhas suficientes.
    let wanted = if plan.order.is_empty() {
        last
    } else {
        usize::MAX
    };
    let mut rows = scan(pager, &plan.scan)?;
    if let Some(aggregation) = &plan.aggregation {
        rows = Box::new(aggregate::aggregate(rows, aggregation)?.into_iter().map(Ok));
    }
    let projected = rows.map(|row| {
        let (_, row) = row?;
        let keys = plan
            .order
            .iter()
            .map(|key| Ok(encode_key(&[key.expression.evaluate(&row)?])))
            .collect::<Result<Vec<_>>>()?;
        let values = plan
            .outputs
            .iter()
            .map(|output| output.evaluate(&row))
            .collect::<Result<Vec<_>>>()?;
        Ok((keys, values))
    });
    // A chave de índice serve de identidade: iguais em SQL, `-0.0` e `0.0` inclusive, dão os mesmos
    // bytes.
    let mut seen = BTreeSet::new();
    let mut sorted = projected
        .filter(|row: &Result<(Vec<Vec<u8>>, Vec<Value>)>| match row {
            Ok((_, values)) => !plan.is_distinct || seen.insert(encode_key(values)),
            Err(_) => true,
        })
        .take(wanted)
        .collect::<Result<Vec<_>>>()?;
    sorted.sort_by(|(left, _), (right, _)| compare_keys(&plan.order, left, right));

    let rows = sorted
        .into_iter()
        .take(last)
        .skip(plan.offset)
        .map(|(_, values)| values)
        .collect();
    Ok(Outcome::Selected {
        columns: plan.columns,
        rows,
    })
}

fn compare_keys(order: &[SortKey], left: &[Vec<u8>], right: &[Vec<u8>]) -> Ordering {
    for (key, (left, right)) in order.iter().zip(left.iter().zip(right)) {
        let ordering = if key.is_descending {
            right.cmp(left)
        } else {
            left.cmp(right)
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

/// As linhas da origem, juntadas, que cumprem o filtro.
pub fn scan<'a>(pager: &'a Pager, scan: &'a Scan) -> Result<Rows<'a>> {
    let mut rows = source_rows(pager, &scan.source)?;
    for join in &scan.joins {
        rows = join::join(pager, rows, join)?;
    }
    let Some(filter) = &scan.filter else {
        return Ok(rows);
    };
    Ok(Box::new(rows.filter_map(move |row| {
        let row = match row {
            Ok(row) => row,
            Err(error) => return Some(Err(error)),
        };
        match filter.truth(&row.1) {
            Ok(truth) => (truth == Some(true)).then_some(Ok(row)),
            Err(error) => Some(Err(error)),
        }
    })))
}

pub fn source_rows<'a>(pager: &'a Pager, source: &'a Source) -> Result<Rows<'a>> {
    Ok(match source {
        Source::SingleRow => Box::new(iter::once(Ok((0, Vec::new())))),
        Source::Catalog => Box::new(
            catalog::entries(pager)?
                .into_iter()
                .map(|entry| Ok((0, entry.visible_row()))),
        ),
        // A busca por valor da linha de fora é da junção. Ler tudo daria o mesmo resultado.
        Source::Table(table, Access::Full | Access::Lookup { .. }) => table_rows(pager, table)?,
        Source::Table(table, Access::Index(range)) => {
            index_rows(pager, table, range.index, &range.start, &range.end)?
        }
    })
}

/// As linhas que o índice aponta nas chaves de `start` até antes de `end`.
pub fn index_rows<'a>(
    pager: &'a Pager,
    table: &'a Table,
    index: usize,
    start: &[u8],
    end: &[u8],
) -> Result<Rows<'a>> {
    let keys = btree::range(pager, table.indexes[index].root, start, Some(end))?;
    Ok(Box::new(keys.map(move |entry| {
        let row_id = indexed_row_id(&entry?.0)?;
        let bytes = btree::get(pager, table.root, &encode_row_id(row_id))?
            .ok_or_else(|| missing_row(table))?;
        Ok((row_id, decode_table_row(table, &bytes)?))
    })))
}

/// Todas as linhas da tabela, na ordem em que entraram.
pub fn table_rows<'a>(pager: &'a Pager, table: &'a Table) -> Result<Rows<'a>> {
    let entries = btree::range(pager, table.root, b"", None)?;
    Ok(Box::new(entries.map(move |entry| {
        let (key, bytes) = entry?;
        Ok((indexed_row_id(&key)?, decode_table_row(table, &bytes)?))
    })))
}

/// O número da linha é a chave inteira na tabela e o fim da chave nos índices.
fn indexed_row_id(key: &[u8]) -> Result<i64> {
    key.last_chunk()
        .map(|bytes| decode_row_id(*bytes))
        .ok_or_else(|| Error::new(DATA_CORRUPTED, "chave gravada sem o número da linha"))
}

fn decode_table_row(table: &Table, bytes: &[u8]) -> Result<Vec<Value>> {
    let row = decode_row(bytes)?;
    let fits = row.len() == table.columns.len()
        && row.iter().zip(&table.columns).all(|(value, column)| {
            value
                .value_type()
                .is_none_or(|found| found == column.column_type)
        });
    if !fits {
        return Err(Error::new(
            DATA_CORRUPTED,
            format!(
                "uma linha gravada não combina com as colunas de \"{}\"",
                table.name
            ),
        ));
    }
    Ok(row)
}

fn missing_row(table: &Table) -> Error {
    Error::new(
        DATA_CORRUPTED,
        format!(
            "um índice de \"{}\" aponta para uma linha que não existe",
            table.name
        ),
    )
}
