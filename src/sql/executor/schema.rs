//! `CREATE` e `DROP`. São escritas comuns em páginas, por isso `ROLLBACK` também as desfaz.

use super::write::{add_index_entry, writable_table};
use super::{Outcome, query};
use crate::error::{
    DUPLICATE_COLUMN, DUPLICATE_TABLE, Error, HAS_DEPENDENTS, INVALID_TABLE_DEFINITION, Result,
    UNDEFINED_INDEX, WRONG_OBJECT_TYPE,
};
use crate::sql::ast::ColumnDefinition;
use crate::sql::catalog::{self, CATALOG_TABLE, Entry, EntryKind, Index};
use crate::storage::btree;
use crate::storage::pager::Pager;

pub fn create_table(
    pager: &mut Pager,
    name: &str,
    columns: &[ColumnDefinition],
    if_not_exists: bool,
    sql: String,
) -> Result<Outcome> {
    if !is_name_free(pager, name, if_not_exists)? {
        return Ok(Outcome::TableCreated);
    }
    let mut keys = 0;
    for (index, column) in columns.iter().enumerate() {
        keys += usize::from(column.is_primary_key);
        if columns[..index]
            .iter()
            .any(|other| other.name == column.name)
        {
            return Err(Error::new(
                DUPLICATE_COLUMN,
                format!("a coluna \"{}\" aparece mais de uma vez", column.name),
            ));
        }
    }
    if keys > 1 {
        return Err(Error::new(
            INVALID_TABLE_DEFINITION,
            format!("a tabela \"{name}\" tem mais de uma PRIMARY KEY"),
        ));
    }

    let root = btree::create(pager)?;
    let entry = Entry {
        kind: EntryKind::Table,
        name: name.to_owned(),
        table: name.to_owned(),
        root,
        sql,
    };
    catalog::add(pager, &entry)?;
    for column in columns {
        let index = match column {
            column if column.is_primary_key => free_name(pager, &format!("{name}_pkey"))?,
            column if column.is_unique => free_name(pager, &format!("{name}_{}_key", column.name))?,
            _ => continue,
        };
        let entry = Entry {
            kind: EntryKind::Constraint,
            sql: format!("CREATE UNIQUE INDEX {index} ON {name} ({})", column.name),
            name: index,
            table: name.to_owned(),
            root: btree::create(pager)?,
        };
        catalog::add(pager, &entry)?;
    }
    Ok(Outcome::TableCreated)
}

pub fn create_index(
    pager: &mut Pager,
    name: String,
    table: &str,
    columns: &[String],
    is_unique: bool,
    sql: String,
) -> Result<Outcome> {
    let table = writable_table(pager, table)?;
    let columns = catalog::column_positions(&table.name, &table.columns, columns)?;
    let index = Index {
        name,
        root: btree::create(pager)?,
        columns,
        is_unique,
    };
    let rows = query::table_rows(pager, &table)?.collect::<Result<Vec<_>>>()?;
    for (row_id, row) in &rows {
        add_index_entry(pager, &index, *row_id, row)?;
    }
    let entry = Entry {
        kind: EntryKind::Index,
        name: index.name,
        table: table.name,
        root: index.root,
        sql,
    };
    catalog::add(pager, &entry)?;
    Ok(Outcome::IndexCreated)
}

pub fn drop_table(pager: &mut Pager, name: &str, if_exists: bool) -> Result<Outcome> {
    if if_exists && name != CATALOG_TABLE && catalog::find(pager, name)?.is_none() {
        return Ok(Outcome::TableDropped);
    }
    let table = writable_table(pager, name)?;
    for index in &table.indexes {
        btree::destroy(pager, index.root)?;
        catalog::remove(pager, &index.name)?;
    }
    btree::destroy(pager, table.root)?;
    catalog::remove(pager, name)?;
    Ok(Outcome::TableDropped)
}

pub fn drop_index(pager: &mut Pager, name: &str, if_exists: bool) -> Result<Outcome> {
    let Some(entry) = catalog::find(pager, name)? else {
        if if_exists {
            return Ok(Outcome::IndexDropped);
        }
        return Err(Error::new(
            UNDEFINED_INDEX,
            format!("o índice \"{name}\" não existe"),
        ));
    };
    match entry.kind {
        EntryKind::Index => {}
        EntryKind::Table => {
            return Err(Error::new(
                WRONG_OBJECT_TYPE,
                format!("\"{name}\" é uma tabela, não um índice"),
            ));
        }
        EntryKind::Constraint => {
            return Err(Error::new(
                HAS_DEPENDENTS,
                format!(
                    "\"{name}\" garante uma restrição de \"{}\" e só sai junto com a tabela",
                    entry.table
                ),
            ));
        }
    }
    btree::destroy(pager, entry.root)?;
    catalog::remove(pager, name)?;
    Ok(Outcome::IndexDropped)
}

/// Tabela e índice dividem os mesmos nomes. Nome ocupado é erro, menos com `IF NOT EXISTS`.
pub fn is_name_free(pager: &Pager, name: &str, if_not_exists: bool) -> Result<bool> {
    let is_free = name != CATALOG_TABLE && catalog::find(pager, name)?.is_none();
    if !is_free && !if_not_exists {
        return Err(Error::new(
            DUPLICATE_TABLE,
            format!("já existe uma tabela ou um índice \"{name}\""),
        ));
    }
    Ok(is_free)
}

/// `wanted` ou, se já existe, o primeiro livre entre `wanted1`, `wanted2` e assim por diante.
fn free_name(pager: &Pager, wanted: &str) -> Result<String> {
    let mut name = wanted.to_owned();
    let mut suffix = 0;
    while catalog::find(pager, &name)?.is_some() {
        suffix += 1;
        name = format!("{wanted}{suffix}");
    }
    Ok(name)
}
