//! Disco em memória que cai na operação que o teste escolher.
//!
//! Cada arquivo guarda o conteúdo sincronizado (`durable`), a fila de mudanças que ainda não
//! passaram por `sync` (`pending`) e o que o programa enxerga (`visible`). Os nomes dos arquivos
//! seguem a mesma regra até `sync_directory`. `crash_image` decide o que da fila sobrevive à queda e
//! devolve o disco que a próxima abertura encontra.
//!
//! É mais cruel que um disco real de propósito: um banco que resiste a ele não depende de sorte.

use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{Disk, DiskFile};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CrashMode {
    /// Nada do que não foi sincronizado sobrevive.
    LoseAll,
    /// Tudo sobrevive, inclusive a operação em que a queda aconteceu.
    KeepAll,
    /// Cada mudança pendente sobrevive ou não, por sorteio; a escrita que sobrevive pode ficar inteira
    /// ou em pedaços.
    Random,
    /// Tudo sobrevive, mas da última escrita pendente de cada arquivo só ficam pedaços.
    Torn,
    /// Só o processo morre: tudo continua visível e continua sem estar sincronizado.
    KillProcess,
}

impl CrashMode {
    pub const ALL: [CrashMode; 5] = [
        CrashMode::LoseAll,
        CrashMode::KeepAll,
        CrashMode::Random,
        CrashMode::Torn,
        CrashMode::KillProcess,
    ];
}

/// Operação que altera o disco. Os textos são nomes de arquivo; em `Rename`, o nome novo.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Operation {
    Create(String),
    Write { file: String, offset: u64 },
    Truncate(String),
    Sync(String),
    Rename(String),
    SyncDirectory,
}

/// Clonar devolve outro acesso ao mesmo disco.
#[derive(Clone, Default)]
pub struct SimulatedDisk(Arc<Mutex<State>>);

#[derive(Clone, Default)]
struct State {
    contents: Vec<Content>,
    names: BTreeMap<String, usize>,
    durable_names: BTreeMap<String, usize>,
    pending_names: Vec<NameChange>,
    operations: Vec<Operation>,
    crash_at: Option<usize>,
    is_lying: bool,
}

#[derive(Clone, Default)]
struct Content {
    durable: Vec<u8>,
    pending: Vec<Change>,
    visible: Vec<u8>,
}

#[derive(Clone)]
enum Change {
    Write { offset: usize, data: Vec<u8> },
    Truncate(usize),
}

#[derive(Clone)]
enum NameChange {
    Create { name: String, content: usize },
    Rename { from: String, to: String },
}

impl SimulatedDisk {
    pub fn new() -> SimulatedDisk {
        SimulatedDisk::default()
    }

    /// Disco com estes arquivos já sincronizados.
    pub fn from_files(files: BTreeMap<String, Vec<u8>>) -> SimulatedDisk {
        let mut state = State::default();
        for (name, bytes) in files {
            state.names.insert(name, state.contents.len());
            state.contents.push(Content {
                durable: bytes.clone(),
                pending: Vec::new(),
                visible: bytes,
            });
        }
        state.durable_names = state.names.clone();
        SimulatedDisk(Arc::new(Mutex::new(state)))
    }

    /// O que o programa enxerga em cada arquivo agora.
    pub fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let state = self.state();
        state
            .names
            .iter()
            .map(|(name, content)| (name.clone(), state.contents[*content].visible.clone()))
            .collect()
    }

    /// Operações que alteraram o disco, na ordem. A posição de cada uma é o que `crash_at` recebe.
    pub fn operations(&self) -> Vec<Operation> {
        self.state().operations.clone()
    }

    /// A operação `index` falha no meio e todas as seguintes falham sem efeito. Ler continua
    /// funcionando: recusar leitura depois da falha é trabalho do paginador.
    pub fn crash_at(&self, index: usize) {
        self.state().crash_at = Some(index);
    }

    /// Daqui em diante o `sync` de arquivo responde que deu certo sem sincronizar nada.
    pub fn lie_on_sync(&self) {
        self.state().is_lying = true;
    }

    /// O disco como a próxima abertura o encontra se a queda for agora.
    pub fn crash_image(&self, mode: CrashMode, seed: u64) -> SimulatedDisk {
        let state = self.state();
        if mode == CrashMode::KillProcess {
            let survivor = State {
                operations: Vec::new(),
                crash_at: None,
                ..state.clone()
            };
            return SimulatedDisk(Arc::new(Mutex::new(survivor)));
        }

        let mut random = Random::new(seed);
        let mut names = state.durable_names.clone();
        for change in &state.pending_names {
            if survives(mode, &mut random) {
                change.apply(&mut names);
            }
        }
        let contents: Vec<Vec<u8>> = state
            .contents
            .iter()
            .map(|content| content.after_crash(mode, &mut random))
            .collect();
        SimulatedDisk::from_files(
            names
                .into_iter()
                .map(|(name, content)| (name, contents[content].clone()))
                .collect(),
        )
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    /// Mudança que espera um `sync`. Entra na fila mesmo quando a queda acontece nela, porque parte
    /// dela pode ter chegado ao disco.
    fn queue(&mut self, operation: Operation, change: impl FnOnce(&mut State)) -> Result<()> {
        self.refuse_if_down()?;
        change(self);
        self.operations.push(operation);
        self.refuse_if_down()
    }

    fn sync(&mut self, operation: Operation, change: impl FnOnce(&mut State)) -> Result<()> {
        self.refuse_if_down()?;
        self.operations.push(operation);
        self.refuse_if_down()?;
        change(self);
        Ok(())
    }

    fn refuse_if_down(&self) -> Result<()> {
        if self
            .crash_at
            .is_some_and(|crash_at| self.operations.len() > crash_at)
        {
            return Err(Error::other("o disco simulado caiu"));
        }
        Ok(())
    }

    fn rename(&mut self, change: NameChange) {
        change.apply(&mut self.names);
        self.pending_names.push(change);
    }
}

impl Content {
    fn change(&mut self, change: Change) {
        change.apply(&mut self.visible);
        self.pending.push(change);
    }

    fn after_crash(&self, mode: CrashMode, random: &mut Random) -> Vec<u8> {
        let mut bytes = self.durable.clone();
        for (index, change) in self.pending.iter().enumerate() {
            if !survives(mode, random) {
                continue;
            }
            let is_torn = match mode {
                CrashMode::Torn => index + 1 == self.pending.len(),
                CrashMode::Random => random.below(2) == 0,
                CrashMode::LoseAll | CrashMode::KeepAll | CrashMode::KillProcess => false,
            };
            match change {
                Change::Write { offset, data } if is_torn => {
                    tear(*offset, data, random, &mut bytes);
                }
                _ => change.apply(&mut bytes),
            }
        }
        bytes
    }
}

impl Change {
    fn apply(&self, bytes: &mut Vec<u8>) {
        match self {
            Change::Write { offset, data } => {
                let end = offset + data.len();
                if bytes.len() < end {
                    bytes.resize(end, 0);
                }
                bytes[*offset..end].copy_from_slice(data);
            }
            Change::Truncate(length) => bytes.resize(*length, 0),
        }
    }
}

impl NameChange {
    fn apply(&self, names: &mut BTreeMap<String, usize>) {
        match self {
            NameChange::Create { name, content } => {
                names.insert(name.clone(), *content);
            }
            NameChange::Rename { from, to } => {
                if let Some(content) = names.remove(from) {
                    names.insert(to.clone(), content);
                }
            }
        }
    }
}

fn survives(mode: CrashMode, random: &mut Random) -> bool {
    match mode {
        CrashMode::LoseAll => false,
        CrashMode::Random => random.below(2) == 0,
        CrashMode::KeepAll | CrashMode::Torn | CrashMode::KillProcess => true,
    }
}

/// Corta a escrita em pedaços de tamanho sorteado e sorteia quais ficam. Pode sobrar o fim sem o
/// começo, porque o disco não promete gravar na ordem.
fn tear(offset: usize, data: &[u8], random: &mut Random, bytes: &mut Vec<u8>) {
    let mut start = 0;
    while start < data.len() {
        let end = (start + 1 + random.below(data.len())).min(data.len());
        if random.below(2) == 0 {
            let piece = Change::Write {
                offset: offset + start,
                data: data[start..end].to_vec(),
            };
            piece.apply(bytes);
        }
        start = end;
    }
}

impl Disk for SimulatedDisk {
    fn open(&self, name: &str, create: bool) -> Result<Box<dyn DiskFile>> {
        let mut state = self.state();
        let known = state.names.get(name).copied();
        let content = match known {
            Some(content) => content,
            None if create => {
                let content = state.contents.len();
                state.queue(Operation::Create(name.to_owned()), |state| {
                    state.contents.push(Content::default());
                    state.rename(NameChange::Create {
                        name: name.to_owned(),
                        content,
                    });
                })?;
                content
            }
            None => return Err(std::io::ErrorKind::NotFound.into()),
        };
        Ok(Box::new(SimulatedFile {
            disk: self.clone(),
            name: name.to_owned(),
            content,
        }))
    }

    fn exists(&self, name: &str) -> Result<bool> {
        Ok(self.state().names.contains_key(name))
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.state()
            .queue(Operation::Rename(to.to_owned()), |state| {
                state.rename(NameChange::Rename {
                    from: from.to_owned(),
                    to: to.to_owned(),
                });
            })
    }

    fn sync_directory(&self) -> Result<()> {
        self.state().sync(Operation::SyncDirectory, |state| {
            state.durable_names = state.names.clone();
            state.pending_names.clear();
        })
    }
}

struct SimulatedFile {
    disk: SimulatedDisk,
    name: String,
    content: usize,
}

impl DiskFile for SimulatedFile {
    fn read_at(&self, buffer: &mut [u8], offset: u64) -> Result<usize> {
        let state = self.disk.state();
        let visible = &state.contents[self.content].visible;
        let available = visible.get(offset as usize..).unwrap_or_default();
        let count = available.len().min(buffer.len());
        buffer[..count].copy_from_slice(&available[..count]);
        Ok(count)
    }

    fn write_at(&mut self, data: &[u8], offset: u64) -> Result<()> {
        let operation = Operation::Write {
            file: self.name.clone(),
            offset,
        };
        self.disk.state().queue(operation, |state| {
            state.contents[self.content].change(Change::Write {
                offset: offset as usize,
                data: data.to_vec(),
            });
        })
    }

    fn sync(&mut self) -> Result<()> {
        let operation = Operation::Sync(self.name.clone());
        self.disk.state().sync(operation, |state| {
            if state.is_lying {
                return;
            }
            let content = &mut state.contents[self.content];
            content.durable.clone_from(&content.visible);
            content.pending.clear();
        })
    }

    fn truncate(&mut self, length: u64) -> Result<()> {
        let operation = Operation::Truncate(self.name.clone());
        self.disk.state().queue(operation, |state| {
            state.contents[self.content].change(Change::Truncate(length as usize));
        })
    }

    fn length(&self) -> Result<u64> {
        Ok(self.disk.state().contents[self.content].visible.len() as u64)
    }
}

/// Gerador `SplitMix64`: a mesma semente dá a mesma sequência, e é assim que se repete uma falha.
#[derive(Debug, Clone)]
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Random {
        Random(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// Número de zero até `limit - 1`. `limit` não pode ser zero.
    pub fn below(&mut self, limit: usize) -> usize {
        (self.next_u64() % limit as u64) as usize
    }
}
