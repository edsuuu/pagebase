//! Paginador: entrega páginas por número e faz um conjunto de escritas valer inteiro ou não valer.
//!
//! Escrita fica em memória (`dirty`) até o commit. O commit grava e sincroniza o WAL; só depois as
//! páginas passam para `committed`, de onde a leitura as serve até o checkpoint copiá-las para o
//! arquivo de dados. Esse arquivo só recebe página que já está sincronizada no WAL, então repetir a
//! cópia depois de uma queda é inofensivo.
//!
//! A página 0 é o cabeçalho: mágica (0..8), versão (8..12), tamanho da página (12..16), total de
//! páginas (16..20), primeira página livre (20..24) e raiz do catálogo (24..28). Página livre guarda
//! em 0..4 o número da próxima livre; zero termina a lista. O total e a lista moram só em páginas,
//! por isso `rollback` é apenas esquecer as páginas sujas.
//!
//! Falha de escrita ou de `sync` pára o paginador de vez: depois dela não dá para saber o que está
//! no disco, e só a próxima abertura descobre.

use std::collections::BTreeMap;

use super::page::{PAGE_SIZE, Page};
use super::wal::Wal;
use crate::disk::{Disk, DiskFile};
use crate::error::{
    COMMIT_UNKNOWN, DATA_CORRUPTED, ENGINE_STOPPED, Error, INTERNAL_ERROR, LIMIT_EXCEEDED, Result,
};

pub const DATABASE_FILE: &str = "pagebase.db";
const NEW_DATABASE_FILE: &str = "pagebase.db.novo";
pub const WAL_FILE: &str = "pagebase.wal";

pub const MAGIC: &[u8; 8] = b"PAGEBASE";
const VERSION: u32 = 1;
const VERSION_OFFSET: usize = 8;
const PAGE_SIZE_OFFSET: usize = 12;
const PAGE_COUNT_OFFSET: usize = 16;
const FIRST_FREE_OFFSET: usize = 20;
const CATALOG_ROOT_OFFSET: usize = 24;
const NEXT_FREE_OFFSET: usize = 0;

/// Os campos numéricos da página 0, com os nomes de `docs/formato.md`.
pub fn header_fields(header: &Page) -> [(&'static str, u32); 5] {
    [
        ("versão do formato", VERSION_OFFSET),
        ("tamanho da página", PAGE_SIZE_OFFSET),
        ("total de páginas", PAGE_COUNT_OFFSET),
        ("primeira página livre", FIRST_FREE_OFFSET),
        ("raiz do catálogo", CATALOG_ROOT_OFFSET),
    ]
    .map(|(name, offset)| (name, header.read_u32(offset)))
}

pub struct Pager {
    // Fica aqui porque a trava do diretório vale enquanto o disco existir.
    _disk: Box<dyn Disk>,
    database: Box<dyn DiskFile>,
    wal: Wal,
    checkpoint_frames: usize,
    dirty: BTreeMap<u32, Page>,
    // ponytail: página que já saiu daqui é relida do arquivo a cada uso, com o CRC conferido. Um
    // cache de páginas lidas entra se a medição de volume pedir.
    committed: BTreeMap<u32, Page>,
    discarded_frames: u64,
    failure: Option<String>,
}

impl Pager {
    /// Abre ou cria o banco e recupera o que uma queda deixou no WAL. Com `checkpoint_frames`
    /// quadros ou mais no WAL depois de um commit, as páginas vão para o arquivo de dados.
    pub fn open(disk: Box<dyn Disk>, checkpoint_frames: usize) -> Result<Pager> {
        if !disk.exists(DATABASE_FILE)? {
            if disk.exists(WAL_FILE)? && Wal::has_frames(disk.open(WAL_FILE, false)?.as_ref())? {
                return Err(Error::new(
                    DATA_CORRUPTED,
                    "falta pagebase.db e pagebase.wal tem commits gravados: devolva o pagebase.db deste banco ao diretório",
                ));
            }
            create_database(disk.as_ref())?;
        }
        let database = disk.open(DATABASE_FILE, false)?;
        let (wal, recovery) = Wal::open(disk.open(WAL_FILE, true)?)?;
        check_header(database.as_ref(), recovery.pages.get(&0))?;
        disk.sync_directory()?;

        let mut pager = Pager {
            _disk: disk,
            database,
            wal,
            checkpoint_frames,
            dirty: BTreeMap::new(),
            committed: recovery.pages,
            discarded_frames: recovery.discarded_frames,
            failure: None,
        };
        pager.checkpoint()?;
        Ok(pager)
    }

    /// Quadros que a abertura tirou do fim do WAL por serem de um commit que não ficou inteiro.
    pub fn discarded_frames(&self) -> u64 {
        self.discarded_frames
    }

    /// A falha de disco que parou o paginador, se houve uma.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn read(&self, number: u32) -> Result<Page> {
        self.refuse_if_stopped()?;
        if let Some(page) = self.dirty.get(&number).or(self.committed.get(&number)) {
            return Ok(page.clone());
        }
        read_from_file(self.database.as_ref(), number)
    }

    pub fn write(&mut self, number: u32, page: Page) {
        self.dirty.insert(number, page);
    }

    /// Devolve o número de uma página zerada: a primeira da lista livre ou uma nova no fim do banco.
    pub fn allocate(&mut self) -> Result<u32> {
        let mut header = self.read(0)?;
        let mut number = header.read_u32(FIRST_FREE_OFFSET);
        if number != 0 {
            let next_free = self.read(number)?.read_u32(NEXT_FREE_OFFSET);
            header.write_u32(FIRST_FREE_OFFSET, next_free);
        } else {
            number = header.read_u32(PAGE_COUNT_OFFSET);
            let page_count = number
                .checked_add(1)
                .ok_or_else(|| Error::new(LIMIT_EXCEEDED, "o banco chegou ao máximo de páginas"))?;
            header.write_u32(PAGE_COUNT_OFFSET, page_count);
        }
        self.write(0, header);
        self.write(number, Page::zeroed());
        Ok(number)
    }

    /// Põe a página na lista livre. Quem chama garante que nada mais aponta para ela.
    pub fn free(&mut self, number: u32) -> Result<()> {
        let mut header = self.read(0)?;
        if number == 0 || number >= header.read_u32(PAGE_COUNT_OFFSET) {
            return Err(Error::new(
                INTERNAL_ERROR,
                format!("a página {number} não pode ser liberada"),
            ));
        }
        let mut page = Page::zeroed();
        page.write_u32(NEXT_FREE_OFFSET, header.read_u32(FIRST_FREE_OFFSET));
        header.write_u32(FIRST_FREE_OFFSET, number);
        self.write(number, page);
        self.write(0, header);
        Ok(())
    }

    /// As páginas da lista livre, na ordem em que `allocate` as usaria.
    pub fn free_pages(&self) -> Result<Vec<u32>> {
        let page_count = self.page_count()?;
        let mut numbers = Vec::new();
        let mut next_free = self.read(0)?.read_u32(FIRST_FREE_OFFSET);
        while next_free != 0 {
            if numbers.len() >= page_count as usize {
                return Err(Error::new(
                    DATA_CORRUPTED,
                    "a lista de páginas livres não termina",
                ));
            }
            numbers.push(next_free);
            next_free = self.read(next_free)?.read_u32(NEXT_FREE_OFFSET);
        }
        Ok(numbers)
    }

    /// Total de páginas do banco, com o cabeçalho e as livres.
    pub fn page_count(&self) -> Result<u32> {
        Ok(self.read(0)?.read_u32(PAGE_COUNT_OFFSET))
    }

    /// Zero quando o banco acabou de nascer e ainda não tem catálogo.
    pub fn catalog_root(&self) -> Result<u32> {
        Ok(self.read(0)?.read_u32(CATALOG_ROOT_OFFSET))
    }

    pub fn set_catalog_root(&mut self, root: u32) -> Result<()> {
        let mut header = self.read(0)?;
        header.write_u32(CATALOG_ROOT_OFFSET, root);
        self.write(0, header);
        Ok(())
    }

    /// Quando devolve `Ok`, a transação está no disco. `COMMIT_UNKNOWN` é resultado desconhecido: os
    /// quadros podem ter chegado ao disco, e a próxima abertura decide.
    ///
    /// Se o commit deu certo e o checkpoint seguinte falhou, a resposta é `Ok`, porque a transação
    /// está sincronizada no WAL, mas o paginador pára: quem chama confere `failure`.
    pub fn commit(&mut self) -> Result<()> {
        self.refuse_if_stopped()?;
        if self.dirty.is_empty() {
            return Ok(());
        }
        let page_count = self.page_count()?;
        if let Err(error) = self.wal.append(&self.dirty, page_count) {
            self.failure = Some(error.message.clone());
            return Err(Error::new(
                COMMIT_UNKNOWN,
                format!(
                    "resultado do commit desconhecido, confira depois de religar: {}",
                    error.message
                ),
            ));
        }
        self.committed.append(&mut self.dirty);
        if self.wal.frame_count() >= self.checkpoint_frames as u64
            && let Err(error) = self.checkpoint()
        {
            self.failure = Some(error.message);
        }
        Ok(())
    }

    pub fn rollback(&mut self) {
        self.dirty.clear();
    }

    /// Copia as páginas confirmadas para o arquivo de dados e esvazia o WAL, nesta ordem: o WAL só
    /// pode sumir depois de o arquivo de dados estar sincronizado.
    fn checkpoint(&mut self) -> Result<()> {
        for (number, page) in &self.committed {
            self.database
                .write_at(page.seal().bytes(), page_offset(*number))?;
        }
        if !self.committed.is_empty() {
            self.database.sync()?;
        }
        self.wal.restart()?;
        self.committed.clear();
        Ok(())
    }

    fn refuse_if_stopped(&self) -> Result<()> {
        if let Some(failure) = &self.failure {
            return Err(Error::new(
                ENGINE_STOPPED,
                format!("o banco parou, religue o servidor para recuperar: {failure}"),
            ));
        }
        Ok(())
    }
}

/// O arquivo nasce com outro nome e só vira `pagebase.db` depois de sincronizado: uma queda no meio
/// da criação nunca deixa um banco pela metade. `open` sincroniza o diretório antes do primeiro
/// quadro, e é isso que permite tratar WAL com quadros e sem `pagebase.db` como dano.
fn create_database(disk: &dyn Disk) -> Result<()> {
    let mut header = Page::zeroed();
    header.bytes_mut()[..MAGIC.len()].copy_from_slice(MAGIC);
    header.write_u32(VERSION_OFFSET, VERSION);
    header.write_u32(PAGE_SIZE_OFFSET, PAGE_SIZE as u32);
    header.write_u32(PAGE_COUNT_OFFSET, 1);

    let mut file = disk.open(NEW_DATABASE_FILE, true)?;
    file.truncate(0)?;
    file.write_at(header.seal().bytes(), 0)?;
    file.sync()?;
    disk.rename(NEW_DATABASE_FILE, DATABASE_FILE)?;
    Ok(())
}

/// Confere que o arquivo é um banco que esta versão lê, antes de qualquer escrita. O cabeçalho do
/// arquivo pode estar pela metade depois de uma queda no checkpoint; nesse caso vale `recovered`, o
/// do WAL. A mágica nunca muda, então é lida sempre do arquivo e dá mensagem própria.
fn check_header(database: &dyn DiskFile, recovered: Option<&Page>) -> Result<()> {
    let mut magic = [0; MAGIC.len()];
    database.read_at(&mut magic, 0)?;
    if magic != *MAGIC {
        return Err(Error::new(
            DATA_CORRUPTED,
            "pagebase.db não é um banco do pagebase ou perdeu o cabeçalho",
        ));
    }
    let header = match recovered {
        Some(page) => page.clone(),
        None => read_from_file(database, 0)?,
    };
    if header.read_u32(VERSION_OFFSET) != VERSION
        || header.read_u32(PAGE_SIZE_OFFSET) != PAGE_SIZE as u32
    {
        return Err(Error::new(
            DATA_CORRUPTED,
            "pagebase.db foi gravado em um formato que esta versão não lê",
        ));
    }
    Ok(())
}

fn read_from_file(database: &dyn DiskFile, number: u32) -> Result<Page> {
    let mut page = Page::zeroed();
    if database.read_at(page.bytes_mut(), page_offset(number))? < PAGE_SIZE {
        return Err(Error::new(
            DATA_CORRUPTED,
            format!("a página {number} está fora de pagebase.db"),
        ));
    }
    page.unseal(number)
}

fn page_offset(number: u32) -> u64 {
    u64::from(number) * PAGE_SIZE as u64
}
