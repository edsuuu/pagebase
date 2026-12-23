//! Queda simulada em cada operação que altera o disco, no nível das páginas.
//!
//! A carga é sempre a mesma: cria, reescreve e libera páginas, confirma e desfaz transações e passa
//! por vários checkpoints. Para cada operação dela o teste derruba o disco, reabre o banco em cada
//! modo de queda e exige o estado do último commit confirmado ou o do commit em andamento, inteiro.

#[path = "common/sweep.rs"]
mod sweep;

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use pagebase::disk::{CrashMode, Random, RealDisk, SimulatedDisk};
use pagebase::error::{COMMIT_UNKNOWN, DATA_CORRUPTED, DATABASE_IN_USE, Result};
use pagebase::storage::page::{PAGE_CONTENT, Page};
use pagebase::storage::pager::Pager;
use sweep::{Checked, operation_type, sweep};

const CHECKPOINT_FRAMES: usize = 8;
const TRANSACTIONS: usize = 60;
const WORKLOAD_SEED: u64 = 2026;
const FREE_LIST_OFFSET: usize = 20;

/// Páginas em uso e o carimbo que ocupa cada uma inteira.
type Stamps = BTreeMap<u32, u32>;

struct Run {
    /// `states[0]` é o banco recém-criado; `states[n]`, o banco depois do commit `n`.
    states: Vec<Stamps>,
    confirmed: usize,
}

impl Run {
    /// O último estado confirmado e, se a queda foi durante um commit, o desse commit.
    fn allowed_states(&self) -> &[Stamps] {
        &self.states[self.confirmed..]
    }
}

fn open(disk: &SimulatedDisk) -> Result<Pager> {
    Pager::open(Box::new(disk.clone()), CHECKPOINT_FRAMES)
}

fn stamped(stamp: u32) -> Page {
    let mut page = Page::zeroed();
    for offset in (0..PAGE_CONTENT).step_by(4) {
        page.write_u32(offset, stamp);
    }
    page
}

fn change_pages(pager: &mut Pager, random: &mut Random, stamps: &mut Stamps) -> Result<()> {
    for _ in 0..=random.below(4) {
        let pages_in_use: Vec<u32> = stamps.keys().copied().collect();
        let action = random.below(4);
        if pages_in_use.is_empty() || action == 0 {
            let number = pager.allocate()?;
            assert_eq!(pager.read(number)?, Page::zeroed());
            let stamp = random.next_u64() as u32;
            pager.write(number, stamped(stamp));
            assert_eq!(
                stamps.insert(number, stamp),
                None,
                "a página {number} já estava em uso"
            );
            continue;
        }
        let number = pages_in_use[random.below(pages_in_use.len())];
        if action == 1 {
            pager.free(number)?;
            stamps.remove(&number);
            continue;
        }
        let stamp = random.next_u64() as u32;
        pager.write(number, stamped(stamp));
        stamps.insert(number, stamp);
    }
    Ok(())
}

fn run_workload(disk: &SimulatedDisk) -> Run {
    let mut run = Run {
        states: vec![Stamps::new()],
        confirmed: 0,
    };
    let Ok(mut pager) = open(disk) else {
        return run;
    };
    let mut random = Random::new(WORKLOAD_SEED);
    for _ in 0..TRANSACTIONS {
        let mut stamps = run.states[run.confirmed].clone();
        if let Err(error) = change_pages(&mut pager, &mut random, &mut stamps) {
            assert!(
                pager.failure().is_some(),
                "erro sem falha de disco: {error}"
            );
            return run;
        }
        if random.below(6) == 0 {
            pager.rollback();
            continue;
        }
        run.states.push(stamps);
        if pager.commit().is_err() {
            return run;
        }
        run.confirmed += 1;
    }
    run
}

/// Lê o banco inteiro e confere que cada página está em uso ou na lista livre, nunca nos dois.
fn read_database(pager: &Pager) -> Checked<Stamps> {
    let read = |number| pager.read(number).map_err(|error| error.to_string());
    let mut free = BTreeSet::new();
    let mut next = read(0)?.read_u32(FREE_LIST_OFFSET);
    while next != 0 {
        if !free.insert(next) {
            return Err(format!("a lista livre passa duas vezes pela página {next}"));
        }
        next = read(next)?.read_u32(0);
    }
    let mut stamps = Stamps::new();
    for number in 1..pager.page_count().map_err(|error| error.to_string())? {
        let page = read(number)?;
        if free.contains(&number) {
            continue;
        }
        let stamp = page.read_u32(0);
        if page != stamped(stamp) {
            return Err(format!("a página {number} mistura conteúdos"));
        }
        stamps.insert(number, stamp);
    }
    Ok(stamps)
}

/// Reabre depois da queda, compara o conteúdo e confere que o banco recuperado continua gravando.
/// Devolve quantas operações a recuperação fez.
fn check_recovery(disk: &SimulatedDisk, allowed_states: &[Stamps]) -> Checked<usize> {
    let mut pager = open(disk).map_err(|error| format!("a abertura foi recusada: {error}"))?;
    let recovery_operations = disk.operations().len();
    let mut stamps = read_database(&pager)?;
    if !allowed_states.contains(&stamps) {
        return Err("o conteúdo não é o do último commit nem o do commit em andamento".to_owned());
    }
    let had_commit_in_progress = allowed_states.len() > 1;
    if pager.discarded_frames() > 0 && !had_commit_in_progress {
        return Err("avisou de quadros descartados sem haver commit em andamento".to_owned());
    }

    change_pages(&mut pager, &mut Random::new(1), &mut stamps)
        .and_then(|()| pager.commit())
        .map_err(|error| format!("o banco recuperado não grava: {error}"))?;
    drop(pager);
    let pager = open(&disk.crash_image(CrashMode::LoseAll, 0))
        .map_err(|error| format!("a segunda abertura foi recusada: {error}"))?;
    if read_database(&pager)? != stamps {
        return Err("o commit feito depois da recuperação se perdeu".to_owned());
    }
    Ok(recovery_operations)
}

#[test]
fn every_write_point_survives_a_crash() {
    sweep(
        |disk| run_workload(disk).allowed_states().to_vec(),
        open,
        check_recovery,
    );
}

#[test]
fn lying_disk_is_detected() {
    let clean = SimulatedDisk::new();
    run_workload(&clean);
    let points = clean.operations().len();
    for mode in [CrashMode::LoseAll, CrashMode::Random] {
        let mut detected = 0;
        for index in 0..points {
            let disk = SimulatedDisk::new();
            disk.lie_on_sync();
            disk.crash_at(index);
            let run = run_workload(&disk);
            let image = disk.crash_image(mode, index as u64);
            if check_recovery(&image, run.allowed_states()).is_err() {
                detected += 1;
            }
        }
        println!("disco que mente no sync, {mode:?}: {detected} de {points} quedas acusadas");
        assert!(detected > 0);
    }
}

#[test]
fn failed_commit_is_unknown_and_stops_the_pager() {
    for (failed_operation, expected_operation) in [
        (0, "escrita em pagebase.wal"),
        (1, "Sync(\"pagebase.wal\")"),
    ] {
        for (mode, surviving_stamp) in [(CrashMode::LoseAll, 1), (CrashMode::KeepAll, 2)] {
            let disk = SimulatedDisk::new();
            let mut pager = open(&disk).unwrap();
            let number = pager.allocate().unwrap();
            pager.write(number, stamped(1));
            pager.commit().unwrap();

            disk.crash_at(disk.operations().len() + failed_operation);
            pager.write(number, stamped(2));
            assert_eq!(pager.commit().unwrap_err().code, COMMIT_UNKNOWN);
            let last_operation = disk.operations().pop().unwrap();
            assert_eq!(operation_type(&last_operation), expected_operation);

            pager.rollback();
            assert!(pager.failure().is_some());
            assert!(pager.read(number).is_err());
            assert!(pager.allocate().is_err());
            assert!(pager.free(number).is_err());
            assert!(pager.commit().is_err());

            let pager = open(&disk.crash_image(mode, 0)).unwrap();
            assert_eq!(pager.read(number), Ok(stamped(surviving_stamp)));
        }
    }
}

#[test]
fn failed_checkpoint_keeps_the_commit_and_stops_the_pager() {
    let disk = SimulatedDisk::new();
    let mut pager = Pager::open(Box::new(disk.clone()), 1).unwrap();
    let number = pager.allocate().unwrap();
    pager.write(number, stamped(1));
    // Escrever e sincronizar o WAL dá certo; a primeira escrita do checkpoint falha.
    disk.crash_at(disk.operations().len() + 2);
    assert_eq!(pager.commit(), Ok(()));
    assert!(pager.failure().is_some());
    assert!(pager.read(number).is_err());

    let pager = open(&disk.crash_image(CrashMode::LoseAll, 0)).unwrap();
    assert_eq!(pager.read(number), Ok(stamped(1)));
}

#[test]
fn wal_with_frames_and_no_database_is_refused() {
    let disk = SimulatedDisk::new();
    let mut pager = open(&disk).unwrap();
    pager.allocate().unwrap();
    pager.commit().unwrap();
    let mut files = disk.files();
    files.remove("pagebase.db").unwrap();

    let disk = SimulatedDisk::from_files(files.clone());
    let error = open(&disk).err().unwrap();
    assert_eq!(error.code, DATA_CORRUPTED);
    assert!(error.message.contains("pagebase.db"), "{error}");
    assert_eq!(disk.files(), files);
    assert_eq!(disk.operations(), []);
}

#[test]
fn second_process_in_the_same_directory_is_refused() {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("directory_lock");
    if directory.exists() {
        std::fs::remove_dir_all(&directory).unwrap();
    }
    let open_directory = || {
        let disk = RealDisk::new(&directory)?;
        Pager::open(Box::new(disk), CHECKPOINT_FRAMES)
    };
    let pager = open_directory().unwrap();
    let error = open_directory().err().unwrap();
    assert_eq!(error.code, DATABASE_IN_USE);
    assert!(error.message.contains("outro processo"), "{error}");

    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&directory), 0o700);
    for file in ["pagebase.db", "pagebase.wal", "pagebase.lock"] {
        assert_eq!(mode(&directory.join(file)), 0o600, "{file}");
    }

    drop(pager);
    open_directory().unwrap();
}
