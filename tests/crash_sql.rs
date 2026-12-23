//! Queda simulada em cada operação que altera o disco, com uma carga de SQL.
//!
//! A carga cria e remove tabelas e índices, divide páginas, muda e apaga linhas, desfaz transações e
//! erra de propósito. Depois de cada queda o banco reabre, passa na verificação de integridade e mostra
//! o estado depois da última mensagem respondida ou, se a resposta foi `08007`, também o seguinte.

#[path = "common/sweep.rs"]
mod sweep;

use pagebase::database::{Database, Outcome, Session};
use pagebase::disk::{CrashMode, SimulatedDisk};
use pagebase::error::{COMMIT_UNKNOWN, Result, UNIQUE_VIOLATION};
use pagebase::value::Value;
use sweep::{Checked, sweep};

const CHECKPOINT_FRAMES: usize = 8;

/// O catálogo e, em seguida, as linhas de cada tabela.
type Contents = Vec<Vec<Vec<Value>>>;

fn open(disk: &SimulatedDisk) -> Result<Database> {
    Database::with_disk(Box::new(disk.clone()), CHECKPOINT_FRAMES)
}

/// `INSERT` de linhas largas o bastante para poucas dezenas encherem uma folha.
fn insert(table: &str, ids: std::ops::Range<i64>) -> String {
    let rows: Vec<String> = ids
        .map(|id| {
            let name = format!("{:0>90}", id * 7919 % 1000);
            format!("({id}, {}, {}.5, '{name}')", id % 5, id % 13)
        })
        .collect();
    format!("INSERT INTO {table} VALUES {}", rows.join(", "))
}

/// Cada mensagem confirma no máximo uma transação.
fn workload() -> Vec<String> {
    let columns = "(id INTEGER PRIMARY KEY, grupo INTEGER, saldo REAL, nome TEXT NOT NULL)";
    let mut messages = vec![
        format!("CREATE TABLE conta {columns}"),
        insert("conta", 0..12),
        "CREATE INDEX conta_grupo ON conta (grupo, nome)".to_owned(),
    ];
    for batch in 1..5 {
        messages.push(insert("conta", batch * 12..(batch + 1) * 12));
    }
    messages.extend([
        "UPDATE conta SET grupo = grupo + 5, saldo = saldo * 2 WHERE grupo = 1".to_owned(),
        format!("BEGIN; {}; DROP INDEX conta_grupo; ROLLBACK", insert("conta", 100..120)),
        format!(
            "BEGIN; CREATE TABLE extrato {columns}; CREATE UNIQUE INDEX extrato_nome ON extrato (nome, id); {}; DELETE FROM conta WHERE id < 10; COMMIT",
            insert("extrato", 0..40)
        ),
        // A última linha repete uma chave: nada da mensagem fica.
        format!("{}; {}", insert("extrato", 60..70), insert("extrato", 39..41)),
        "DELETE FROM conta WHERE grupo BETWEEN 2 AND 3".to_owned(),
        "UPDATE conta SET id = id + 1000 WHERE id >= 30".to_owned(),
        "DROP TABLE extrato".to_owned(),
        // Reaproveita as páginas que o DROP soltou.
        format!("CREATE TABLE arquivo {columns}; {}", insert("arquivo", 0..30)),
        "DROP INDEX conta_grupo".to_owned(),
        "CREATE UNIQUE INDEX arquivo_saldo ON arquivo (saldo, id)".to_owned(),
        "UPDATE arquivo SET nome = nome || 'x', saldo = NULL WHERE id % 2 = 0".to_owned(),
        "DELETE FROM conta".to_owned(),
        insert("conta", 0..15),
    ]);
    messages
}

fn execute(session: &mut Session, sql: &str) -> Checked<Vec<Outcome>> {
    let response = session.execute(sql);
    match response.error {
        Some(error) => Err(error.to_string()),
        None => Ok(response.outcomes),
    }
}

fn read_table(session: &mut Session, table: &str) -> Checked<Vec<Vec<Value>>> {
    let outcomes = execute(session, &format!("SELECT * FROM {table}"))?;
    let [Outcome::Selected { rows, .. }] = outcomes.as_slice() else {
        return Err(format!("resposta inesperada: {outcomes:?}"));
    };
    Ok(rows.clone())
}

fn read_contents(database: &Database) -> Checked<Contents> {
    database.verify().map_err(|error| error.to_string())?;
    let mut session = database.session();
    let catalog = read_table(&mut session, "pagebase_catalogo")?;
    let mut contents = vec![catalog.clone()];
    for entry in &catalog {
        if entry[0] == Value::Text("tabela".to_owned()) {
            contents.push(read_table(&mut session, &entry[1].to_string())?);
        }
    }
    Ok(contents)
}

/// O conteúdo antes da primeira mensagem e depois de cada uma, sem queda nenhuma.
fn expected_states(messages: &[String]) -> Vec<Contents> {
    let database = open(&SimulatedDisk::new()).unwrap();
    let mut states = vec![read_contents(&database).unwrap()];
    let mut refused = 0;
    for message in messages {
        let response = database.session().execute(message);
        if let Some(error) = response.error {
            assert_eq!(error.code, UNIQUE_VIOLATION, "{message}: {error}");
            refused += 1;
        }
        states.push(read_contents(&database).unwrap());
    }
    assert_eq!(refused, 1);
    // Uma folha tem 4096 bytes e cada linha, mais de 90: a tabela passou de uma página.
    let largest = states.iter().flatten().map(Vec::len).max();
    assert!(largest >= Some(60), "nenhuma tabela passou de uma folha");
    states
}

fn run_workload(disk: &SimulatedDisk, messages: &[String], states: &[Contents]) -> Vec<Contents> {
    let Ok(database) = open(disk) else {
        // Criar o catálogo também é um commit, e o banco parece vazio antes e depois dele.
        return vec![states[0].clone(); 2];
    };
    for (index, message) in messages.iter().enumerate() {
        let error = database.session().execute(message).error;
        if database.failure().is_none() {
            continue;
        }
        // Resposta sem erro é commit confirmado, mesmo que o checkpoint seguinte tenha falhado.
        let Some(error) = error else {
            return vec![states[index + 1].clone()];
        };
        assert_eq!(error.code, COMMIT_UNKNOWN, "{message}: {error}");
        return states[index..=index + 1].to_vec();
    }
    vec![states[messages.len()].clone()]
}

/// Reabre depois da queda, compara o conteúdo e confere que o banco recuperado continua gravando.
fn check_recovery(disk: &SimulatedDisk, allowed_states: &[Contents]) -> Checked<usize> {
    let database = open(disk).map_err(|error| format!("a abertura foi recusada: {error}"))?;
    let recovery_operations = disk.operations().len();
    if !allowed_states.contains(&read_contents(&database)?) {
        return Err("o conteúdo não é o do último commit nem o do commit em andamento".to_owned());
    }
    if database.discarded_frames() > 0 && allowed_states.len() == 1 {
        return Err("avisou de quadros descartados sem haver commit em andamento".to_owned());
    }

    execute(
        &mut database.session(),
        &format!(
            "CREATE TABLE depois (id INTEGER PRIMARY KEY, a INTEGER, b REAL, c TEXT); {}",
            insert("depois", 0..3)
        ),
    )
    .map_err(|error| format!("o banco recuperado não grava: {error}"))?;
    let contents = read_contents(&database)?;
    let database = open(&disk.crash_image(CrashMode::LoseAll, 0))
        .map_err(|error| format!("a segunda abertura foi recusada: {error}"))?;
    if read_contents(&database)? != contents {
        return Err("o commit feito depois da recuperação se perdeu".to_owned());
    }
    Ok(recovery_operations)
}

#[test]
fn every_write_point_survives_a_crash() {
    let messages = workload();
    let states = expected_states(&messages);
    sweep(
        |disk| run_workload(disk, &messages, &states),
        open,
        check_recovery,
    );
}
