//! Junção por laço aninhado: cada linha de fora contra as linhas da tabela de dentro.
//!
//! Sem índice que sirva ao `ON`, a tabela de dentro é lida uma vez e fica na memória. Com índice, cada
//! linha de fora busca só as linhas que têm o valor dela. O `ON` inteiro é conferido nos dois casos, e
//! no `LEFT JOIN` a linha de fora sem par sai com `NULL` nas colunas de dentro.
//!
//! ponytail: cada busca relê do arquivo as páginas do índice e da tabela, cerca de 0,1 ms por linha de
//! fora, e sem índice o custo é o produto das tabelas. Saída: cache de páginas no paginador ou tabela de
//! hash sobre a de dentro.

use std::borrow::Cow;
use std::iter;

use super::query::{Row, Rows, index_rows, source_rows};
use crate::error::{Error, INTERNAL_ERROR, Result};
use crate::sql::planner::{Access, Join, Source};
use crate::storage::pager::Pager;
use crate::value::{Type, Value, encode_key, key_after};

pub fn join<'a>(pager: &'a Pager, outer: Rows<'a>, join: &'a Join) -> Result<Rows<'a>> {
    let loaded = match &join.source {
        Source::Table(_, Access::Lookup { .. }) => None,
        source => Some(source_rows(pager, source)?.collect::<Result<Vec<_>>>()?),
    };
    Ok(Box::new(outer.flat_map(move |row| {
        match matches(pager, join, loaded.as_deref(), row) {
            Ok(rows) => rows.into_iter().map(Ok).collect(),
            Err(error) => vec![Err(error)],
        }
    })))
}

/// As linhas que uma linha de fora gera.
fn matches(
    pager: &Pager,
    join: &Join,
    loaded: Option<&[Row]>,
    outer: Result<Row>,
) -> Result<Vec<Row>> {
    let (_, outer) = outer?;
    let candidates = match loaded {
        Some(rows) => Cow::Borrowed(rows),
        None => Cow::Owned(looked_up(pager, &join.source, &outer)?),
    };
    let mut rows = Vec::new();
    for (_, inner) in candidates.iter() {
        let mut row = outer.clone();
        row.extend_from_slice(inner);
        if join.condition.truth(&row)? == Some(true) {
            rows.push((0, row));
        }
    }
    if rows.is_empty() && join.is_left {
        let mut row = outer;
        row.extend(iter::repeat_n(Value::Null, join.width));
        rows.push((0, row));
    }
    Ok(rows)
}

/// As linhas de dentro cuja primeira coluna do índice tem o valor que a linha de fora procura.
fn looked_up(pager: &Pager, source: &Source, outer: &[Value]) -> Result<Vec<Row>> {
    let Source::Table(
        table,
        Access::Lookup {
            index,
            outer: column,
        },
    ) = source
    else {
        return Err(Error::new(INTERNAL_ERROR, "junção sem a tabela de dentro"));
    };
    let inner_type = table.columns[table.indexes[*index].columns[0]].column_type;
    let value = match &outer[*column] {
        // `NULL` não é igual a nada.
        Value::Null => return Ok(Vec::new()),
        Value::Integer(number) if inner_type == Type::Real => Value::Real(*number as f64),
        value => value.clone(),
    };
    let start = encode_key(&[value]);
    index_rows(pager, table, *index, &start, &key_after(&start))?.collect()
}
