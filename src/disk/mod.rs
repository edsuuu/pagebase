//! Fronteira com o sistema de arquivos: tudo o que o banco pede ao disco passa por `Disk`.
//!
//! Escrever não basta para durar. Só o que passou por `sync` (conteúdo) ou por `sync_directory`
//! (nome do arquivo) sobrevive a uma queda. `RealDisk` é o disco do produto; `SimulatedDisk` é o dos
//! testes, com queda na operação que se escolher.

mod real;
mod simulated;

use std::io::Result;

pub use real::RealDisk;
pub use simulated::{CrashMode, Operation, Random, SimulatedDisk};

pub trait Disk: Send + Sync {
    fn open(&self, name: &str, create: bool) -> Result<Box<dyn DiskFile>>;
    fn exists(&self, name: &str) -> Result<bool>;
    fn rename(&self, from: &str, to: &str) -> Result<()>;
    fn sync_directory(&self) -> Result<()>;
}

pub trait DiskFile: Send {
    /// Lê até encher `buffer` ou chegar ao fim do arquivo e devolve quantos bytes leu.
    fn read_at(&self, buffer: &mut [u8], offset: u64) -> Result<usize>;
    fn write_at(&mut self, data: &[u8], offset: u64) -> Result<()>;
    fn sync(&mut self) -> Result<()>;
    fn truncate(&mut self, length: u64) -> Result<()>;
    fn length(&self) -> Result<u64>;
}
