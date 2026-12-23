//! WAL (registro de escrita antecipada): o commit grava aqui antes de tocar no arquivo de dados.
//!
//! Cabeçalho de 24 bytes: mágica (8), versão (4), sal (8), CRC-32 dos anteriores (4). Depois vêm os
//! quadros, um por página alterada, com 24 bytes de cabeçalho e a página inteira:
//!
//! | Bytes | Campo |
//! |---|---|
//! | 0..4 | número da página |
//! | 4..8 | marca de commit: total de páginas do banco no último quadro; zero nos outros |
//! | 8..12 | número da transação, contado de 1 desde o último reinício do WAL |
//! | 12..20 | sal do cabeçalho do WAL |
//! | 20..24 | CRC-32 de 0..20 e da página |
//!
//! Invariantes: cada transação é uma escrita só, terminada pela marca de commit, e é sincronizada
//! antes de a próxima ser escrita. O sal muda a cada reinício, então quadro de uma vida anterior do
//! arquivo não passa por atual. Inteiros em little-endian.
//!
//! Disso sai a regra da recuperação. Uma queda só estraga a última transação escrita, a de número
//! seguinte ao do último commit íntegro. Um quadro íntegro de qualquer outra transação prova que o
//! dano está em commit já confirmado: isso é corrupção, e o banco recusa abrir.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher, RandomState};

use super::page::{PAGE_SIZE, Page, crc32, read_u32};
use crate::disk::DiskFile;
use crate::error::{DATA_CORRUPTED, Error, Result};

const MAGIC: &[u8; 8] = b"PAGEBWAL";
const VERSION: u32 = 1;
pub const HEADER_SIZE: usize = 24;
const FRAME_HEADER_SIZE: usize = 24;
const FRAME_SIZE: usize = FRAME_HEADER_SIZE + PAGE_SIZE;

/// O que está escrito em um WAL, sem decidir o que vale: é o que `inspecionar` mostra.
pub struct WalImage {
    /// `None` quando o arquivo nem chega a ter um cabeçalho.
    pub header: Option<WalHeader>,
    pub frames: Vec<FrameImage>,
    /// Bytes do fim que não completam um quadro.
    pub leftover_length: usize,
}

pub struct WalHeader {
    pub magic: [u8; 8],
    pub version: u32,
    pub salt: [u8; 8],
    pub is_checksum_ok: bool,
}

pub struct FrameImage {
    pub page_number: u32,
    pub commit_mark: u32,
    pub transaction: u32,
    pub is_salt_current: bool,
    pub is_checksum_ok: bool,
}

impl FrameImage {
    pub fn is_intact(&self) -> bool {
        self.is_salt_current && self.is_checksum_ok
    }
}

pub fn dump(bytes: &[u8]) -> WalImage {
    let Some((header, frames)) = bytes.split_first_chunk::<HEADER_SIZE>() else {
        return WalImage {
            header: None,
            frames: Vec::new(),
            leftover_length: bytes.len(),
        };
    };
    let mut magic = [0; 8];
    magic.copy_from_slice(&header[..8]);
    let mut salt = [0; 8];
    salt.copy_from_slice(&header[12..20]);
    let (frames, leftover) = frames.as_chunks::<FRAME_SIZE>();
    WalImage {
        header: Some(WalHeader {
            magic,
            version: read_u32(header, 8),
            salt,
            is_checksum_ok: read_u32(header, 20) == crc32(0, &header[..20]),
        }),
        frames: frames
            .iter()
            .map(|frame| {
                let (header, page) = frame.split_at(FRAME_HEADER_SIZE);
                FrameImage {
                    page_number: read_u32(header, 0),
                    commit_mark: read_u32(header, 4),
                    transaction: read_u32(header, 8),
                    is_salt_current: header[12..20] == salt,
                    is_checksum_ok: read_u32(header, 20) == frame_checksum(header, page),
                }
            })
            .collect(),
        leftover_length: leftover.len(),
    }
}

/// Cobre o cabeçalho do quadro, menos o próprio campo da soma, e a página.
fn frame_checksum(header: &[u8], page: &[u8]) -> u32 {
    crc32(crc32(0, &header[..20]), page)
}

pub struct Wal {
    file: Box<dyn DiskFile>,
    salt: [u8; 8],
    last_transaction: u32,
    frame_count: u64,
}

/// O que a abertura achou no WAL: a versão mais nova de cada página confirmada e quantos quadros do
/// fim ficaram de fora por não formarem um commit íntegro.
#[derive(Default)]
pub struct Recovery {
    pub pages: BTreeMap<u32, Page>,
    pub discarded_frames: u64,
}

struct Frame {
    page_number: u32,
    commit_mark: u32,
    transaction: u32,
    page: Page,
}

impl Wal {
    /// Diz se há algo depois do cabeçalho, íntegro ou não.
    pub fn has_frames(file: &dyn DiskFile) -> Result<bool> {
        Ok(file.length()? > HEADER_SIZE as u64)
    }

    /// Lê os commits que ainda não foram para o arquivo de dados. Não altera nada: quem chama copia
    /// as páginas e só então chama `restart`, que é obrigatório antes do primeiro `append`.
    pub fn open(file: Box<dyn DiskFile>) -> Result<(Wal, Recovery)> {
        let mut header = [0; HEADER_SIZE];
        file.read_at(&mut header, 0)?;
        let mut salt = [0; 8];
        salt.copy_from_slice(&header[12..20]);
        let mut wal = Wal {
            file,
            salt,
            last_transaction: 0,
            frame_count: 0,
        };
        if !Wal::has_frames(wal.file.as_ref())? {
            return Ok((wal, Recovery::default()));
        }

        if header[..8] != *MAGIC || read_u32(&header, 20) != crc32(0, &header[..20]) {
            return Err(Error::new(
                DATA_CORRUPTED,
                "o cabeçalho de pagebase.wal é inválido e há quadros depois dele",
            ));
        }
        if read_u32(&header, 8) != VERSION {
            return Err(Error::new(
                DATA_CORRUPTED,
                "pagebase.wal foi gravado em um formato que esta versão não lê",
            ));
        }
        let recovery = wal.recover()?;
        Ok((wal, recovery))
    }

    fn recover(&mut self) -> Result<Recovery> {
        let frames_length = self.file.length()? - HEADER_SIZE as u64;
        let mut pages = BTreeMap::new();
        let mut transaction_pages = BTreeMap::new();
        let mut is_intact = true;
        for index in 0..frames_length / FRAME_SIZE as u64 {
            let Some(frame) = self.read_frame(index)? else {
                is_intact = false;
                continue;
            };
            if frame.transaction != self.last_transaction + 1 {
                return Err(Error::new(
                    DATA_CORRUPTED,
                    format!(
                        "pagebase.wal está corrompido depois do commit {}: o quadro {index} é de um commit posterior, então o dano está em dado já confirmado",
                        self.last_transaction
                    ),
                ));
            }
            if !is_intact {
                continue;
            }
            transaction_pages.insert(frame.page_number, frame.page);
            if frame.commit_mark != 0 {
                pages.append(&mut transaction_pages);
                self.last_transaction = frame.transaction;
                self.frame_count = index + 1;
            }
        }

        if self.frame_count > 0 {
            // O processo anterior pode ter morrido entre escrever e sincronizar. Sem este `sync`, uma
            // queda durante a cópia deixaria meia transação no arquivo de dados e nenhuma no WAL.
            self.file.sync()?;
        }
        let discarded_length = frames_length - self.frame_count * FRAME_SIZE as u64;
        Ok(Recovery {
            pages,
            discarded_frames: discarded_length.div_ceil(FRAME_SIZE as u64),
        })
    }

    /// `None` quando o quadro não confere.
    fn read_frame(&self, index: u64) -> Result<Option<Frame>> {
        let offset = frame_offset(index);
        let mut header = [0; FRAME_HEADER_SIZE];
        let mut page = Page::zeroed();
        self.file.read_at(&mut header, offset)?;
        self.file
            .read_at(page.bytes_mut(), offset + FRAME_HEADER_SIZE as u64)?;
        if header[12..20] != self.salt
            || read_u32(&header, 20) != frame_checksum(&header, page.bytes())
        {
            return Ok(None);
        }
        Ok(Some(Frame {
            page_number: read_u32(&header, 0),
            commit_mark: read_u32(&header, 4),
            transaction: read_u32(&header, 8),
            page,
        }))
    }

    /// Grava a transação inteira e espera o disco confirmar. Se falhar, não dá para saber se os
    /// quadros ficaram: quem chama tem de parar de usar o banco.
    pub fn append(&mut self, pages: &BTreeMap<u32, Page>, page_count: u32) -> Result<()> {
        let transaction = self.last_transaction + 1;
        let last_number = pages.keys().next_back();
        let mut frames = Vec::with_capacity(pages.len() * FRAME_SIZE);
        for (number, page) in pages {
            let commit_mark = if Some(number) == last_number {
                page_count
            } else {
                0
            };
            let mut header = [0; FRAME_HEADER_SIZE];
            header[..4].copy_from_slice(&number.to_le_bytes());
            header[4..8].copy_from_slice(&commit_mark.to_le_bytes());
            header[8..12].copy_from_slice(&transaction.to_le_bytes());
            header[12..20].copy_from_slice(&self.salt);
            let checksum = frame_checksum(&header, page.bytes());
            header[20..].copy_from_slice(&checksum.to_le_bytes());
            frames.extend_from_slice(&header);
            frames.extend_from_slice(page.bytes());
        }
        self.file
            .write_at(&frames, frame_offset(self.frame_count))?;
        self.file.sync()?;
        self.last_transaction = transaction;
        self.frame_count += pages.len() as u64;
        Ok(())
    }

    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// Esvazia o WAL. Só é seguro depois de as páginas dele estarem sincronizadas no arquivo de dados.
    pub fn restart(&mut self) -> Result<()> {
        self.file.truncate(0)?;
        self.file.sync()?;

        // `RandomState` traz o sorteio do sistema operacional sem dependência nova.
        self.salt = RandomState::new().build_hasher().finish().to_le_bytes();
        let mut header = [0; HEADER_SIZE];
        header[..8].copy_from_slice(MAGIC);
        header[8..12].copy_from_slice(&VERSION.to_le_bytes());
        header[12..20].copy_from_slice(&self.salt);
        let checksum = crc32(0, &header[..20]);
        header[20..].copy_from_slice(&checksum.to_le_bytes());
        self.file.write_at(&header, 0)?;
        self.file.sync()?;
        self.last_transaction = 0;
        self.frame_count = 0;
        Ok(())
    }
}

fn frame_offset(index: u64) -> u64 {
    HEADER_SIZE as u64 + index * FRAME_SIZE as u64
}
