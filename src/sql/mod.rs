//! Do texto SQL ao resultado.
//!
//! `lexer` corta o texto em pedaços, `parser` monta as instruções de `ast`, `catalog` sabe quais
//! tabelas e índices existem, `binder` troca nomes por posições e confere tipos, `planner` monta o
//! plano, `access` escolhe entre varrer e usar índice, `expression` calcula sobre uma linha e
//! `executor` lê e escreve.

mod access;
pub mod ast;
mod binder;
mod catalog;
pub mod executor;
mod expression;
mod lexer;
pub mod parser;
pub mod planner;

pub use lexer::{is_blank, statement_ends};
