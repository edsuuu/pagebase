//! Armazenamento: páginas de tamanho fixo com commit durável e recuperação depois de queda.
//!
//! `page` define a página e a soma de verificação, `wal` o registro de commits, `pager` a transação
//! de páginas, `btree` a árvore ordenada que guarda tabelas e índices e `check` a verificação de
//! integridade.

pub mod btree;
pub mod check;
pub mod page;
pub mod pager;
pub mod wal;
