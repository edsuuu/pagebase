//! Erro único do banco: um código SQLSTATE, que o cliente entende, e uma mensagem em português.

use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

pub const COMMIT_UNKNOWN: &str = "08007";
pub const PROTOCOL_VIOLATION: &str = "08P01";
pub const NOT_SUPPORTED: &str = "0A000";
pub const INVALID_LIMIT: &str = "2201W";
pub const INVALID_OFFSET: &str = "2201X";
pub const NUMBER_OUT_OF_RANGE: &str = "22003";
pub const DIVISION_BY_ZERO: &str = "22012";
pub const INVALID_ESCAPE: &str = "22025";
pub const NOT_NULL_VIOLATION: &str = "23502";
pub const UNIQUE_VIOLATION: &str = "23505";
pub const TRANSACTION_FAILED: &str = "25P02";
pub const HAS_DEPENDENTS: &str = "2BP01";
pub const PERMISSION_DENIED: &str = "42501";
pub const SYNTAX_ERROR: &str = "42601";
pub const DUPLICATE_COLUMN: &str = "42701";
pub const AMBIGUOUS_COLUMN: &str = "42702";
pub const UNDEFINED_COLUMN: &str = "42703";
pub const UNDEFINED_INDEX: &str = "42704";
pub const DUPLICATE_ALIAS: &str = "42712";
pub const GROUPING_ERROR: &str = "42803";
pub const TYPE_MISMATCH: &str = "42804";
pub const WRONG_OBJECT_TYPE: &str = "42809";
pub const UNDEFINED_FUNCTION: &str = "42883";
pub const UNDEFINED_TABLE: &str = "42P01";
pub const DUPLICATE_TABLE: &str = "42P07";
pub const INVALID_COLUMN_REFERENCE: &str = "42P10";
pub const INVALID_TABLE_DEFINITION: &str = "42P16";
pub const TOO_MANY_CONNECTIONS: &str = "53300";
pub const LIMIT_EXCEEDED: &str = "54000";
pub const TOO_COMPLEX: &str = "54001";
pub const DATABASE_IN_USE: &str = "55006";
pub const ENGINE_STOPPED: &str = "57P02";
pub const IO_ERROR: &str = "58030";
pub const INTERNAL_ERROR: &str = "XX000";
pub const DATA_CORRUPTED: &str = "XX001";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Error {
        Error {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Error {
        // Só a trava do diretório devolve este tipo; a mensagem dela já diz o que fazer.
        if error.kind() == std::io::ErrorKind::ResourceBusy {
            return Error::new(DATABASE_IN_USE, error.to_string());
        }
        Error::new(IO_ERROR, format!("falha de entrada e saída: {error}"))
    }
}
