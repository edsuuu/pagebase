//! Valores SQL, seus tipos e as duas formas de bytes deles.
//!
//! `encode_row` guarda uma linha para ser lida de volta. `encode_key` só serve para comparar: a ordem
//! dos bytes é a ordem dos valores. `REAL` é sempre finito, e `-0.0` é o mesmo valor que `0.0`.

mod encoding;

use std::fmt;

pub use encoding::{decode_row, decode_row_id, encode_key, encode_row, encode_row_id, key_after};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Boolean,
    Integer,
    Real,
    Text,
}

impl fmt::Display for Type {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Type::Boolean => "BOOLEAN",
            Type::Integer => "INTEGER",
            Type::Real => "REAL",
            Type::Text => "TEXT",
        })
    }
}

/// A igualdade daqui é a do Rust: serve a comparar código e teste, não à lógica de três valores do SQL.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Boolean(bool),
    Integer(i64),
    Real(f64),
    Text(String),
}

impl Value {
    /// `None` para `NULL`, que cabe em coluna de qualquer tipo.
    pub fn value_type(&self) -> Option<Type> {
        match self {
            Value::Null => None,
            Value::Boolean(_) => Some(Type::Boolean),
            Value::Integer(_) => Some(Type::Integer),
            Value::Real(_) => Some(Type::Real),
            Value::Text(_) => Some(Type::Text),
        }
    }
}

/// O texto que o cliente vê. É o do PostgreSQL, menos `NULL`, que lá não tem texto.
impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => formatter.write_str("NULL"),
            Value::Boolean(true) => formatter.write_str("t"),
            Value::Boolean(false) => formatter.write_str("f"),
            Value::Integer(number) => write!(formatter, "{number}"),
            Value::Real(number) => write_real(formatter, *number),
            Value::Text(text) => formatter.write_str(text),
        }
    }
}

/// O texto mais curto que volta ao mesmo número, com expoente só para muito grande ou muito pequeno.
fn write_real(formatter: &mut fmt::Formatter<'_>, number: f64) -> fmt::Result {
    let scientific = format!("{number:e}");
    let (digits, exponent) = scientific.split_once('e').ok_or(fmt::Error)?;
    let exponent: i32 = exponent.parse().map_err(|_| fmt::Error)?;
    if (-4..15).contains(&exponent) {
        return write!(formatter, "{number}");
    }
    write!(formatter, "{digits}e{exponent:+03}")
}
