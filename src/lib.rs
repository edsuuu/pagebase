//! Banco relacional em Rust que não perde dados e que dá para entender lendo.
//!
//! De baixo para cima: `disk` fala com o sistema de arquivos, `storage` transforma arquivos em
//! páginas com commit durável, `value` guarda linhas em bytes, `sql` entende o texto, `database`
//! junta tudo e `server` atende o `psql`. Um módulo só usa os que vêm antes dele.
#![forbid(unsafe_code)]

pub mod database;
pub mod disk;
pub mod error;
pub mod server;
pub mod sql;
pub mod storage;
pub mod value;
