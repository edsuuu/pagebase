//! `INSERT`, `UPDATE` e `DELETE`: a linha na tabela e uma entrada em cada índice, sempre juntas.
//!
//! Chave da tabela: o número da linha, que ninguém vê e cresce a cada inserção. Chave do índice: as
//! colunas dele seguidas do número da linha, sem valor. O número faz duas linhas iguais ocuparem
//! entradas diferentes, então quem garante a unicidade é a busca antes de gravar.
//!
//! `UPDATE` e `DELETE` juntam os alvos antes de escrever: mudar a árvore enquanto ela é percorrida
//! faria a mesma linha aparecer duas vezes.

use super::{Outcome, query};
use crate::error::{
    DATA_CORRUPTED, DUPLICATE_COLUMN, Error, LIMIT_EXCEEDED, NOT_NULL_VIOLATION, PERMISSION_DENIED,
    Result, SYNTAX_ERROR, UNIQUE_VIOLATION,
};
use crate::sql::ast;
use crate::sql::binder::Scope;
use crate::sql::catalog::{self, CATALOG_TABLE, Index, Table};
use crate::sql::expression::Expression;
use crate::sql::planner::plan_targets;
use crate::storage::btree;
use crate::storage::pager::Pager;
use crate::value::{Value, decode_row_id, encode_key, encode_row, encode_row_id, key_after};

pub fn insert(
    pager: &mut Pager,
    table: &str,
    columns: Option<&[String]>,
    rows: &[Vec<ast::Expression>],
) -> Result<Outcome> {
    let table = writable_table(pager, table)?;
    let positions = insert_positions(&table, columns, rows)?;
    let scope = Scope::default();
    let mut next_row_id = next_row_id(pager, &table)?;
    for expressions in rows {
        let mut row = vec![Value::Null; table.columns.len()];
        for (position, expression) in positions.iter().zip(expressions) {
            row[*position] =
                bind_for_column(&scope, &table, *position, expression)?.evaluate(&[])?;
        }
        check_not_null(&table, &row)?;
        put_row(pager, &table, next_row_id, &row)?;
        for index in &table.indexes {
            add_index_entry(pager, index, next_row_id, &row)?;
        }
        next_row_id = next_row_id
            .checked_add(1)
            .ok_or_else(|| too_many_rows(&table))?;
    }
    Ok(Outcome::Inserted(rows.len()))
}

pub fn update(
    pager: &mut Pager,
    table: &str,
    assignments: &[(String, ast::Expression)],
    filter: Option<&ast::Expression>,
) -> Result<Outcome> {
    let table = writable_table(pager, table)?;
    let scope = Scope::of_table(&table, None);
    let mut changes: Vec<(usize, Expression)> = Vec::new();
    for (column, expression) in assignments {
        let position = table.column_position(column)?;
        if changes.iter().any(|(changed, _)| *changed == position) {
            return Err(Error::new(
                SYNTAX_ERROR,
                format!("a coluna \"{column}\" recebe mais de um valor"),
            ));
        }
        changes.push((
            position,
            bind_for_column(&scope, &table, position, expression)?,
        ));
    }

    let targets = find_targets(pager, &table, filter)?;
    for (row_id, old_row) in &targets {
        let mut new_row = old_row.clone();
        for (position, expression) in &changes {
            new_row[*position] = expression.evaluate(old_row)?;
        }
        check_not_null(&table, &new_row)?;
        put_row(pager, &table, *row_id, &new_row)?;
        for index in &table.indexes {
            if index_prefix(index, old_row) != index_prefix(index, &new_row) {
                remove_index_entry(pager, index, *row_id, old_row)?;
                add_index_entry(pager, index, *row_id, &new_row)?;
            }
        }
    }
    Ok(Outcome::Updated(targets.len()))
}

pub fn delete(pager: &mut Pager, table: &str, filter: Option<&ast::Expression>) -> Result<Outcome> {
    let table = writable_table(pager, table)?;
    let targets = find_targets(pager, &table, filter)?;
    for (row_id, row) in &targets {
        for index in &table.indexes {
            remove_index_entry(pager, index, *row_id, row)?;
        }
        btree::remove(pager, table.root, &encode_row_id(*row_id))?;
    }
    Ok(Outcome::Deleted(targets.len()))
}

pub fn writable_table(pager: &Pager, name: &str) -> Result<Table> {
    if name == CATALOG_TABLE {
        return Err(Error::new(
            PERMISSION_DENIED,
            format!("{CATALOG_TABLE} é só de leitura"),
        ));
    }
    catalog::table(pager, name)
}

/// Grava a entrada da linha no índice. Em índice único, recusa um valor que já está lá; `NULL` não é
/// igual a nada, nem a outro `NULL`.
pub fn add_index_entry(pager: &mut Pager, index: &Index, row_id: i64, row: &[Value]) -> Result<()> {
    let prefix = index_prefix(index, row);
    let has_null = index
        .columns
        .iter()
        .any(|column| row[*column] == Value::Null);
    if index.is_unique && !has_null {
        let end = key_after(&prefix);
        if let Some(entry) = btree::range(pager, index.root, &prefix, Some(&end))?.next() {
            entry?;
            return Err(Error::new(
                UNIQUE_VIOLATION,
                format!("valor repetido no índice único \"{}\"", index.name),
            ));
        }
    }
    btree::insert(pager, index.root, &index_key(index, row_id, row), b"")
}

pub fn index_key(index: &Index, row_id: i64, row: &[Value]) -> Vec<u8> {
    let mut key = index_prefix(index, row);
    key.extend_from_slice(&encode_row_id(row_id));
    key
}

/// A parte da chave que vem das colunas.
fn index_prefix(index: &Index, row: &[Value]) -> Vec<u8> {
    let values: Vec<Value> = index
        .columns
        .iter()
        .map(|column| row[*column].clone())
        .collect();
    encode_key(&values)
}

fn remove_index_entry(pager: &mut Pager, index: &Index, row_id: i64, row: &[Value]) -> Result<()> {
    if btree::remove(pager, index.root, &index_key(index, row_id, row))? {
        return Ok(());
    }
    Err(Error::new(
        DATA_CORRUPTED,
        format!("uma linha não está no índice \"{}\"", index.name),
    ))
}

fn put_row(pager: &mut Pager, table: &Table, row_id: i64, row: &[Value]) -> Result<()> {
    btree::insert(pager, table.root, &encode_row_id(row_id), &encode_row(row))
}

/// Em que coluna da tabela entra cada valor. Sem lista de colunas, valem as primeiras.
fn insert_positions(
    table: &Table,
    columns: Option<&[String]>,
    rows: &[Vec<ast::Expression>],
) -> Result<Vec<usize>> {
    let width = rows[0].len();
    if rows.iter().any(|row| row.len() != width) {
        return Err(Error::new(
            SYNTAX_ERROR,
            "todas as linhas do VALUES precisam ter o mesmo número de valores",
        ));
    }
    let Some(names) = columns else {
        if width > table.columns.len() {
            return Err(wrong_width(table.columns.len(), width));
        }
        return Ok((0..width).collect());
    };

    let positions = catalog::column_positions(&table.name, &table.columns, names)?;
    if let Some(repeated) = (1..names.len()).find(|index| names[..*index].contains(&names[*index]))
    {
        return Err(Error::new(
            DUPLICATE_COLUMN,
            format!("a coluna \"{}\" aparece mais de uma vez", names[repeated]),
        ));
    }
    if names.len() != width {
        return Err(wrong_width(names.len(), width));
    }
    Ok(positions)
}

fn wrong_width(columns: usize, values: usize) -> Error {
    Error::new(
        SYNTAX_ERROR,
        format!("o INSERT tem {columns} coluna(s) e {values} valor(es)"),
    )
}

fn bind_for_column(
    scope: &Scope,
    table: &Table,
    position: usize,
    expression: &ast::Expression,
) -> Result<Expression> {
    let column = &table.columns[position];
    scope
        .bind(expression)?
        .convert(column.column_type, &format!("a coluna \"{}\"", column.name))
}

fn check_not_null(table: &Table, row: &[Value]) -> Result<()> {
    for (column, value) in table.columns.iter().zip(row) {
        if column.is_not_null && *value == Value::Null {
            return Err(Error::new(
                NOT_NULL_VIOLATION,
                format!("a coluna \"{}\" não aceita NULL", column.name),
            ));
        }
    }
    Ok(())
}

fn next_row_id(pager: &Pager, table: &Table) -> Result<i64> {
    let highest = btree::highest_key(pager, table.root)?;
    if highest.is_empty() {
        return Ok(1);
    }
    let bytes = <[u8; 8]>::try_from(highest).map_err(|_| {
        Error::new(
            DATA_CORRUPTED,
            format!("a tabela \"{}\" tem uma chave inválida", table.name),
        )
    })?;
    decode_row_id(bytes)
        .checked_add(1)
        .ok_or_else(|| too_many_rows(table))
}

fn too_many_rows(table: &Table) -> Error {
    Error::new(
        LIMIT_EXCEEDED,
        format!("a tabela \"{}\" chegou ao máximo de linhas", table.name),
    )
}

/// Os alvos na ordem da tabela, qualquer que seja o caminho da leitura: em um `UPDATE` de coluna única,
/// a ordem decide se um valor ainda está ocupado.
fn find_targets(
    pager: &Pager,
    table: &Table,
    filter: Option<&ast::Expression>,
) -> Result<Vec<query::Row>> {
    let scan = plan_targets(table.clone(), filter)?;
    let mut targets = query::scan(pager, &scan)?.collect::<Result<Vec<_>>>()?;
    targets.sort_by_key(|(row_id, _)| *row_id);
    Ok(targets)
}
