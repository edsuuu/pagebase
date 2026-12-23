//! `Disk` sobre `std::fs`: um diretório por banco, só do dono (`0700`), com arquivos `0600`.
//!
//! Enquanto o `RealDisk` existir, o processo segura uma trava exclusiva em `pagebase.lock`: dois
//! processos no mesmo diretório estragariam o banco. O sistema solta a trava quando o processo
//! morre, de qualquer jeito, e o arquivo fica: apagá-lo abriria espaço para dois donos.

use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{Error, ErrorKind, Result};
use std::os::unix::fs::{DirBuilderExt, FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::{Disk, DiskFile};

const LOCK_FILE: &str = "pagebase.lock";

pub struct RealDisk {
    directory: PathBuf,
    _lock: File,
}

impl RealDisk {
    /// Cria só o último nível do caminho, trava o diretório e sincroniza o pai, para o diretório novo
    /// sobreviver à queda. O pai é sincronizado também quando o diretório já existe: uma queda
    /// anterior pode ter acontecido entre criar e sincronizar.
    pub fn new(directory: &Path) -> Result<RealDisk> {
        if let Err(error) = DirBuilder::new().mode(0o700).create(directory)
            && (error.kind() != ErrorKind::AlreadyExists || !directory.is_dir())
        {
            return Err(error);
        }
        let directory = directory.canonicalize()?;
        let lock = open_file(&directory.join(LOCK_FILE), true)?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => Error::new(
                ErrorKind::ResourceBusy,
                "outro processo do pagebase está usando este diretório: pare-o antes",
            ),
            TryLockError::Error(error) => error,
        })?;
        if let Some(parent) = directory.parent() {
            File::open(parent)?.sync_all()?;
        }
        Ok(RealDisk {
            directory,
            _lock: lock,
        })
    }
}

fn open_file(path: &Path, create: bool) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .open(path)
}

impl Disk for RealDisk {
    fn open(&self, name: &str, create: bool) -> Result<Box<dyn DiskFile>> {
        let file = open_file(&self.directory.join(name), create)?;
        Ok(Box::new(RealFile(file)))
    }

    fn exists(&self, name: &str) -> Result<bool> {
        self.directory.join(name).try_exists()
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        std::fs::rename(self.directory.join(from), self.directory.join(to))
    }

    fn sync_directory(&self) -> Result<()> {
        File::open(&self.directory)?.sync_all()
    }
}

struct RealFile(File);

impl DiskFile for RealFile {
    fn read_at(&self, buffer: &mut [u8], offset: u64) -> Result<usize> {
        let mut filled = 0;
        while filled < buffer.len() {
            match self
                .0
                .read_at(&mut buffer[filled..], offset + filled as u64)
            {
                Ok(0) => break,
                Ok(count) => filled += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(filled)
    }

    fn write_at(&mut self, data: &[u8], offset: u64) -> Result<()> {
        self.0.write_all_at(data, offset)
    }

    /// No macOS, `sync_all` usa `F_FULLFSYNC`: espera o disco gravar, não só o cache dele receber.
    fn sync(&mut self) -> Result<()> {
        self.0.sync_all()
    }

    fn truncate(&mut self, length: u64) -> Result<()> {
        self.0.set_len(length)
    }

    fn length(&self) -> Result<u64> {
        Ok(self.0.metadata()?.len())
    }
}
