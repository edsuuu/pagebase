//! Varredura de queda: derruba o disco simulado em cada operação que o altera, reabre em cada modo e
//! exige um dos estados permitidos. Serve às cargas de páginas e de SQL.

use std::collections::BTreeMap;
use std::time::Instant;

use pagebase::disk::{CrashMode, Operation, SimulatedDisk};
use pagebase::error::Result;

/// Quantas imagens sorteadas por ponto nos modos `Random` e `Torn`.
pub const DRAWS: u64 = 4;

/// O erro é a descrição do estrago encontrado.
pub type Checked<T> = std::result::Result<T, String>;

/// Cópia independente: nada do que acontecer nela aparece em `disk`.
fn copy(disk: &SimulatedDisk) -> SimulatedDisk {
    disk.crash_image(CrashMode::KillProcess, 0)
}

fn draws(mode: CrashMode) -> u64 {
    match mode {
        CrashMode::Random | CrashMode::Torn => DRAWS,
        CrashMode::LoseAll | CrashMode::KeepAll | CrashMode::KillProcess => 1,
    }
}

/// A escrita no início do WAL é o cabeçalho; as outras são quadros. Do arquivo de dados importa só
/// que é uma escrita.
pub fn operation_type(operation: &Operation) -> String {
    match operation {
        Operation::Write { file, offset: 0 } if file == "pagebase.wal" => {
            "cabeçalho do WAL".to_owned()
        }
        Operation::Write { file, .. } => format!("escrita em {file}"),
        other => format!("{other:?}"),
    }
}

/// `run_workload` roda a carga até o fim ou até a queda e devolve os estados que a reabertura pode
/// mostrar. `check_recovery` reabre, confere e devolve quantas operações a recuperação fez.
///
/// Queda dentro da recuperação: para cada tipo de operação e modo, a imagem de recuperação mais longa
/// é derrubada em todas as operações dela.
pub fn sweep<State: Clone, Opened>(
    run_workload: impl Fn(&SimulatedDisk) -> Vec<State>,
    open: impl Fn(&SimulatedDisk) -> Result<Opened>,
    check_recovery: impl Fn(&SimulatedDisk, &[State]) -> Checked<usize>,
) {
    let started = Instant::now();
    let clean = SimulatedDisk::new();
    assert_eq!(run_workload(&clean).len(), 1, "a carga sem queda parou");
    let operations = clean.operations();
    let restarts = operations
        .iter()
        .filter(|operation| **operation == Operation::Truncate("pagebase.wal".to_owned()))
        .count();
    assert!(restarts > 5, "a carga só reiniciou o WAL {restarts} vezes");

    let mut covered = 0;
    let mut images = 0;
    let mut longest_recoveries = BTreeMap::new();
    for (index, operation) in operations.iter().enumerate() {
        let disk = SimulatedDisk::new();
        disk.crash_at(index);
        let allowed_states = run_workload(&disk);
        assert_eq!(disk.operations(), operations[..=index]);
        for mode in CrashMode::ALL {
            for draw in 0..draws(mode) {
                let seed = index as u64 * DRAWS + draw;
                let image = disk.crash_image(mode, seed);
                let recovery_operations = check_recovery(&copy(&image), &allowed_states)
                    .unwrap_or_else(|problem| {
                        panic!("queda em {operation:?} (ponto {index}), {mode:?}, semente {seed}: {problem}")
                    });
                images += 1;

                let case = longest_recoveries
                    .entry((operation_type(operation), mode))
                    .or_insert((0, copy(&image), Vec::new()));
                if recovery_operations > case.0 {
                    *case = (recovery_operations, image, allowed_states.clone());
                }
            }
        }
        covered += 1;
    }

    let mut recovery_points = 0;
    for ((operation, mode), (recovery_operations, image, allowed_states)) in &longest_recoveries {
        for index in 0..*recovery_operations {
            for second_mode in CrashMode::ALL {
                for seed in 0..draws(second_mode) {
                    let disk = copy(image);
                    disk.crash_at(index);
                    assert!(open(&disk).is_err());
                    check_recovery(&disk.crash_image(second_mode, seed), allowed_states)
                        .unwrap_or_else(|problem| {
                            panic!(
                                "queda em {operation}, {mode:?}, e outra na operação {index} da recuperação, {second_mode:?}, semente {seed}: {problem}"
                            )
                        });
                    images += 1;
                }
            }
            recovery_points += 1;
        }
    }

    println!(
        "pontos de escrita cobertos: {covered} de {}",
        operations.len()
    );
    println!(
        "pontos da recuperação cobertos: {recovery_points}, em {} pares de operação e modo",
        longest_recoveries.len()
    );
    println!(
        "imagens de queda reabertas: {images}, nenhuma recusada, em {:.1} s",
        started.elapsed().as_secs_f64()
    );
    assert_eq!(covered, operations.len());
}
