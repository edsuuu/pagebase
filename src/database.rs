//! Fachada do banco: cada cliente abre uma sessão, manda texto SQL e recebe resultados duráveis.
//!
//! Uma transação por vez. Quem começa uma reserva o banco até o fim dela, e as outras sessões esperam
//! na condição `released`. A trava do `Mutex` só dura uma instrução; o que atravessa instruções é a
//! reserva.
//!
//! Mensagem sem `BEGIN` é uma transação implícita: ou todas as instruções dela valem, ou nenhuma.
//! Depois de um erro dentro de `BEGIN`, a transação já está desfeita e o banco livre; a sessão só
//! recusa tudo até o cliente mandar `ROLLBACK` ou `COMMIT`.

use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard};

use crate::disk::{Disk, RealDisk};
use crate::error::{Error, INTERNAL_ERROR, NOT_SUPPORTED, Result, TRANSACTION_FAILED};
use crate::sql::ast::Statement;
use crate::sql::executor;
use crate::sql::parser::parse;
use crate::storage::pager::Pager;

pub use crate::sql::executor::Outcome;
pub use crate::sql::planner::OutputColumn;

/// Quadros no WAL a partir dos quais um commit também faz checkpoint: 4 MiB, relidos em cada
/// religada depois de uma queda.
const CHECKPOINT_FRAMES: usize = 1000;

pub struct Database {
    engine: Mutex<Engine>,
    released: Condvar,
    discarded_frames: u64,
}

struct Engine {
    pager: Pager,
    is_reserved: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionStatus {
    /// Fora de transação.
    Idle,
    /// Entre instruções de uma mensagem sem `BEGIN`. Nunca sobra depois de `execute`.
    Implicit,
    /// Depois de `BEGIN`.
    Open,
    /// Depois de um erro dentro de `BEGIN`.
    Failed,
}

/// O que aconteceu com uma mensagem. Com erro, `outcomes` tem as instruções anteriores que valem: as
/// confirmadas e as de uma transação aberta com `BEGIN`. As desfeitas com a mensagem não aparecem.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub outcomes: Vec<Outcome>,
    pub error: Option<Error>,
}

impl Database {
    pub fn open(directory: &Path) -> Result<Database> {
        Database::with_disk(Box::new(RealDisk::new(directory)?), CHECKPOINT_FRAMES)
    }

    pub fn with_disk(disk: Box<dyn Disk>, checkpoint_frames: usize) -> Result<Database> {
        let mut pager = Pager::open(disk, checkpoint_frames)?;
        executor::initialize(&mut pager)?;
        Ok(Database {
            discarded_frames: pager.discarded_frames(),
            engine: Mutex::new(Engine {
                pager,
                is_reserved: false,
            }),
            released: Condvar::new(),
        })
    }

    pub fn session(&self) -> Session<'_> {
        Session {
            database: self,
            status: TransactionStatus::Idle,
        }
    }

    /// Quadros que a abertura tirou do fim do WAL. Diferente de zero pede aviso a quem ligou.
    pub fn discarded_frames(&self) -> u64 {
        self.discarded_frames
    }

    /// A falha de disco que parou o banco, se houve uma. Depois dela só resta encerrar o processo.
    pub fn failure(&self) -> Option<String> {
        self.lock().ok()?.pager.failure().map(str::to_owned)
    }

    /// Confere o banco inteiro. Espera a transação aberta, se houver, terminar.
    pub fn verify(&self) -> Result<()> {
        executor::verify(&self.lock_released()?.pager)
    }

    fn lock(&self) -> Result<MutexGuard<'_, Engine>> {
        self.engine.lock().map_err(|_| poisoned())
    }

    fn lock_released(&self) -> Result<MutexGuard<'_, Engine>> {
        self.released
            .wait_while(self.lock()?, |engine| engine.is_reserved)
            .map_err(|_| poisoned())
    }
}

fn poisoned() -> Error {
    Error::new(INTERNAL_ERROR, "uma instrução anterior terminou em pânico")
}

/// A conversa com um cliente. Sair de cena com uma transação aberta a desfaz.
pub struct Session<'a> {
    database: &'a Database,
    status: TransactionStatus,
}

impl<'a> Session<'a> {
    pub fn status(&self) -> TransactionStatus {
        self.status
    }

    /// Executa as instruções de uma mensagem, até o fim ou até o primeiro erro.
    pub fn execute(&mut self, sql: &str) -> Response {
        let mut outcomes = Vec::new();
        let error = self.run_message(sql, &mut outcomes).err();
        Response { outcomes, error }
    }

    fn run_message(&mut self, sql: &str, outcomes: &mut Vec<Outcome>) -> Result<()> {
        let statements = match parse(sql) {
            Ok(statements) => statements,
            Err(error) => {
                self.abort()?;
                return Err(error);
            }
        };
        let mut confirmed = 0;
        for statement in statements {
            if self.status == TransactionStatus::Idle {
                confirmed = outcomes.len();
            }
            let is_system_catalog = statement == Statement::SystemCatalog;
            match self.run(statement) {
                Ok(outcome) => outcomes.push(outcome),
                Err(error) => {
                    if self.status == TransactionStatus::Implicit {
                        outcomes.truncate(confirmed);
                    }
                    // O Tab do psql consulta o pg_catalog sozinho e esconde o erro. Abortar aqui
                    // perderia o trabalho de quem só apertou Tab.
                    if !is_system_catalog || self.status == TransactionStatus::Implicit {
                        self.abort()?;
                    }
                    return Err(error);
                }
            }
        }
        if self.status == TransactionStatus::Implicit
            && let Err(error) = self.finish(Pager::commit)
        {
            outcomes.truncate(confirmed);
            return Err(error);
        }
        Ok(())
    }

    fn run(&mut self, statement: Statement) -> Result<Outcome> {
        let is_open = self.is_open();
        match statement {
            Statement::Commit | Statement::Rollback if self.status == TransactionStatus::Failed => {
                self.status = TransactionStatus::Idle;
                Ok(Outcome::RolledBack)
            }
            _ if self.status == TransactionStatus::Failed => Err(Error::new(
                TRANSACTION_FAILED,
                "a transação foi abortada por um erro anterior; mande ROLLBACK para sair dela",
            )),
            Statement::SystemCatalog => Err(Error::new(
                NOT_SUPPORTED,
                "o pagebase não tem pg_catalog; para ver tabelas e índices use SELECT * FROM pagebase_catalogo",
            )),
            Statement::Begin => {
                drop(self.reserve()?);
                self.status = TransactionStatus::Open;
                Ok(Outcome::Began)
            }
            Statement::Commit => {
                if is_open {
                    self.finish(Pager::commit)?;
                }
                Ok(Outcome::Committed)
            }
            Statement::Rollback => {
                if is_open {
                    self.finish(|_| Ok(()))?;
                }
                Ok(Outcome::RolledBack)
            }
            statement => executor::run(&mut self.reserve()?.pager, statement),
        }
    }

    fn is_open(&self) -> bool {
        matches!(
            self.status,
            TransactionStatus::Implicit | TransactionStatus::Open
        )
    }

    /// Trava o banco para uma instrução. A primeira da transação espera a vez e o deixa reservado.
    fn reserve(&mut self) -> Result<MutexGuard<'a, Engine>> {
        if self.is_open() {
            return self.database.lock();
        }
        let mut engine = self.database.lock_released()?;
        engine.is_reserved = true;
        self.status = TransactionStatus::Implicit;
        Ok(engine)
    }

    /// Desfaz a transação por causa de um erro, de SQL ou de protocolo. A de `BEGIN` ainda espera o
    /// cliente encerrá-la.
    pub fn abort(&mut self) -> Result<()> {
        let status = self.status;
        if self.is_open() {
            self.finish(|_| Ok(()))?;
        }
        if status == TransactionStatus::Open {
            self.status = TransactionStatus::Failed;
        }
        Ok(())
    }

    /// Encerra a transação e passa a vez. O que `end` não confirmou é desfeito.
    fn finish(&mut self, end: impl FnOnce(&mut Pager) -> Result<()>) -> Result<()> {
        self.status = TransactionStatus::Idle;
        let mut engine = self.database.lock()?;
        let result = end(&mut engine.pager);
        engine.pager.rollback();
        engine.is_reserved = false;
        drop(engine);
        self.database.released.notify_one();
        result
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // Só falha se outra thread entrou em pânico, e aí o processo já está terminando.
        let _ = self.abort();
    }
}
