//! Executa uma instrução dentro da transação aberta no paginador.
//!
//! Erro no meio deixa a instrução pela metade em memória: quem chama desfaz a transação. `BEGIN`,
//! `COMMIT` e `ROLLBACK` não passam por aqui, são da sessão.

mod aggregate;
mod join;
mod query;
mod schema;
mod verify;
mod write;

pub use super::catalog::initialize;
pub use verify::verify;

use super::ast::Statement;
use super::planner::{self, OutputColumn};
use crate::error::{Error, INTERNAL_ERROR, Result};
use crate::storage::pager::Pager;
use crate::value::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    TableCreated,
    IndexCreated,
    TableDropped,
    IndexDropped,
    Inserted(usize),
    Updated(usize),
    Deleted(usize),
    Selected {
        columns: Vec<OutputColumn>,
        rows: Vec<Vec<Value>>,
    },
    Explained(Vec<String>),
    Began,
    Committed,
    RolledBack,
}

impl Outcome {
    /// O resumo que o `psql` mostra depois de cada instrução.
    pub fn tag(&self) -> String {
        match self {
            Outcome::TableCreated => "CREATE TABLE".to_owned(),
            Outcome::IndexCreated => "CREATE INDEX".to_owned(),
            Outcome::TableDropped => "DROP TABLE".to_owned(),
            Outcome::IndexDropped => "DROP INDEX".to_owned(),
            Outcome::Inserted(count) => format!("INSERT 0 {count}"),
            Outcome::Updated(count) => format!("UPDATE {count}"),
            Outcome::Deleted(count) => format!("DELETE {count}"),
            Outcome::Selected { rows, .. } => format!("SELECT {}", rows.len()),
            Outcome::Explained(_) => "EXPLAIN".to_owned(),
            Outcome::Began => "BEGIN".to_owned(),
            Outcome::Committed => "COMMIT".to_owned(),
            Outcome::RolledBack => "ROLLBACK".to_owned(),
        }
    }
}

pub fn run(pager: &mut Pager, statement: Statement) -> Result<Outcome> {
    match statement {
        Statement::CreateTable {
            name,
            columns,
            if_not_exists,
            sql,
        } => schema::create_table(pager, &name, &columns, if_not_exists, sql),
        Statement::CreateIndex {
            name,
            table,
            columns,
            is_unique,
            if_not_exists,
            sql,
        } => {
            if !schema::is_name_free(pager, &name, if_not_exists)? {
                return Ok(Outcome::IndexCreated);
            }
            schema::create_index(pager, name, &table, &columns, is_unique, sql)
        }
        Statement::DropTable { name, if_exists } => schema::drop_table(pager, &name, if_exists),
        Statement::DropIndex { name, if_exists } => schema::drop_index(pager, &name, if_exists),
        Statement::Insert {
            table,
            columns,
            rows,
        } => write::insert(pager, &table, columns.as_deref(), &rows),
        Statement::Update {
            table,
            assignments,
            filter,
        } => write::update(pager, &table, &assignments, filter.as_ref()),
        Statement::Delete { table, filter } => write::delete(pager, &table, filter.as_ref()),
        Statement::Select(select) => query::select(pager, planner::plan_select(pager, &select)?),
        Statement::Explain(select) => {
            let plan = planner::plan_select(pager, &select)?;
            Ok(Outcome::Explained(planner::describe(&plan)))
        }
        Statement::Begin | Statement::Commit | Statement::Rollback | Statement::SystemCatalog => {
            Err(Error::new(
                INTERNAL_ERROR,
                "instrução de transação fora da sessão",
            ))
        }
    }
}
