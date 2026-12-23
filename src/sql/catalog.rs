//! Quais tabelas e índices existem, e onde a árvore de cada um começa.
//!
//! O catálogo é uma B+tree na raiz que o cabeçalho do banco indica. Chave: o nome, então tabela e
//! índice dividem os mesmos nomes. Valor: a linha (tipo, nome, tabela, página raiz, SQL de criação).
//! Colunas e restrições não têm formato próprio: saem do SQL, analisado de novo a cada uso.
//!
//! `PRIMARY KEY` e `UNIQUE` são índices únicos do tipo `restricao`, que só saem junto com a tabela.
//!
//! ponytail: achar os índices de uma tabela lê o catálogo inteiro em cada instrução. Com milhares de
//! tabelas, guardar em memória e descartar a cada mudança de esquema.

use super::ast::{ColumnDefinition, Statement};
use super::parser::parse;
use crate::error::{
    DATA_CORRUPTED, Error, LIMIT_EXCEEDED, Result, UNDEFINED_COLUMN, UNDEFINED_TABLE,
    WRONG_OBJECT_TYPE,
};
use crate::storage::btree;
use crate::storage::pager::Pager;
use crate::value::{Value, decode_row, encode_key, encode_row};

/// Tabela só de leitura que mostra o catálogo.
pub const CATALOG_TABLE: &str = "pagebase_catalogo";
pub const CATALOG_COLUMNS: [&str; 4] = ["tipo", "nome", "tabela", "sql"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Table,
    Index,
    /// Índice que garante `PRIMARY KEY` ou `UNIQUE` de uma coluna.
    Constraint,
}

impl EntryKind {
    const ALL: [EntryKind; 3] = [EntryKind::Table, EntryKind::Index, EntryKind::Constraint];

    fn name(self) -> &'static str {
        match self {
            EntryKind::Table => "tabela",
            EntryKind::Index => "indice",
            EntryKind::Constraint => "restricao",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: EntryKind,
    pub name: String,
    pub table: String,
    pub root: u32,
    pub sql: String,
}

impl Entry {
    /// Na ordem de `CATALOG_COLUMNS`.
    pub fn visible_row(self) -> Vec<Value> {
        vec![
            Value::Text(self.kind.name().to_owned()),
            Value::Text(self.name),
            Value::Text(self.table),
            Value::Text(self.sql),
        ]
    }
}

#[derive(Debug, Clone)]
pub struct Table {
    pub name: String,
    pub root: u32,
    pub columns: Vec<ColumnDefinition>,
    pub indexes: Vec<Index>,
}

impl Table {
    pub fn column_position(&self, name: &str) -> Result<usize> {
        column_position(&self.name, &self.columns, name)
    }
}

#[derive(Debug, Clone)]
pub struct Index {
    pub name: String,
    pub root: u32,
    /// Posições na tabela, na ordem da chave.
    pub columns: Vec<usize>,
    pub is_unique: bool,
}

/// Cria o catálogo de um banco que acabou de nascer.
pub fn initialize(pager: &mut Pager) -> Result<()> {
    if pager.catalog_root()? != 0 {
        return Ok(());
    }
    let root = btree::create(pager)?;
    pager.set_catalog_root(root)?;
    pager.commit()
}

/// Todas as entradas, na ordem dos nomes.
pub fn entries(pager: &Pager) -> Result<Vec<Entry>> {
    btree::range(pager, pager.catalog_root()?, b"", None)?
        .map(|entry| decode_entry(&entry?.1))
        .collect()
}

pub fn find(pager: &Pager, name: &str) -> Result<Option<Entry>> {
    btree::get(pager, pager.catalog_root()?, &entry_key(name))?
        .map(|bytes| decode_entry(&bytes))
        .transpose()
}

pub fn add(pager: &mut Pager, entry: &Entry) -> Result<()> {
    let bytes = encode_row(&[
        Value::Text(entry.kind.name().to_owned()),
        Value::Text(entry.name.clone()),
        Value::Text(entry.table.clone()),
        Value::Integer(i64::from(entry.root)),
        Value::Text(entry.sql.clone()),
    ]);
    let key = entry_key(&entry.name);
    if key.len() + bytes.len() > btree::MAX_ENTRY_SIZE {
        return Err(Error::new(
            LIMIT_EXCEEDED,
            format!(
                "a definição de \"{}\" ocupa {} bytes no catálogo e o máximo é {}: encurte nomes ou divida a tabela",
                entry.name,
                key.len() + bytes.len(),
                btree::MAX_ENTRY_SIZE
            ),
        ));
    }
    let root = pager.catalog_root()?;
    btree::insert(pager, root, &key, &bytes)
}

pub fn remove(pager: &mut Pager, name: &str) -> Result<()> {
    let root = pager.catalog_root()?;
    btree::remove(pager, root, &entry_key(name))?;
    Ok(())
}

pub fn table(pager: &Pager, name: &str) -> Result<Table> {
    let entry = find(pager, name)?
        .ok_or_else(|| Error::new(UNDEFINED_TABLE, format!("a tabela \"{name}\" não existe")))?;
    if entry.kind != EntryKind::Table {
        return Err(Error::new(
            WRONG_OBJECT_TYPE,
            format!("\"{name}\" é um índice, não uma tabela"),
        ));
    }
    let Some(Statement::CreateTable { columns, .. }) = parse(&entry.sql)?.pop() else {
        return Err(damaged());
    };

    let mut indexes = Vec::new();
    for entry in entries(pager)? {
        if entry.kind == EntryKind::Table || entry.table != name {
            continue;
        }
        let Some(Statement::CreateIndex {
            columns: names,
            is_unique,
            ..
        }) = parse(&entry.sql)?.pop()
        else {
            return Err(damaged());
        };
        indexes.push(Index {
            name: entry.name,
            root: entry.root,
            columns: column_positions(name, &columns, &names)?,
            is_unique,
        });
    }
    Ok(Table {
        name: entry.name,
        root: entry.root,
        columns,
        indexes,
    })
}

pub fn column_positions(
    table: &str,
    columns: &[ColumnDefinition],
    names: &[String],
) -> Result<Vec<usize>> {
    names
        .iter()
        .map(|name| column_position(table, columns, name))
        .collect()
}

fn column_position(table: &str, columns: &[ColumnDefinition], name: &str) -> Result<usize> {
    columns
        .iter()
        .position(|column| column.name == name)
        .ok_or_else(|| {
            Error::new(
                UNDEFINED_COLUMN,
                format!("a tabela \"{table}\" não tem a coluna \"{name}\""),
            )
        })
}

fn entry_key(name: &str) -> Vec<u8> {
    encode_key(&[Value::Text(name.to_owned())])
}

fn decode_entry(bytes: &[u8]) -> Result<Entry> {
    let values: [Value; 5] = decode_row(bytes)?.try_into().map_err(|_| damaged())?;
    let [
        Value::Text(kind),
        Value::Text(name),
        Value::Text(table),
        Value::Integer(root),
        Value::Text(sql),
    ] = values
    else {
        return Err(damaged());
    };
    let kind = EntryKind::ALL
        .into_iter()
        .find(|known| known.name() == kind)
        .ok_or_else(damaged)?;
    Ok(Entry {
        kind,
        name,
        table,
        root: u32::try_from(root).map_err(|_| damaged())?,
        sql,
    })
}

fn damaged() -> Error {
    Error::new(
        DATA_CORRUPTED,
        "o catálogo tem uma linha que não é de tabela nem de índice",
    )
}
