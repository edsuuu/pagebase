//! Roteiros de SQL em `tests/sql/*.test`, cada um em um banco novo, e a espera entre sessões.
//!
//! Um roteiro é uma sequência de blocos separados por linha em branco: o SQL de uma mensagem, uma
//! linha `----` e o que se espera dela. Linha que começa com `#` é comentário. O que se espera é, para
//! cada consulta, os nomes das colunas e as linhas com `|` entre os valores; para cada instrução, a
//! resposta que o `psql` mostraria; o SQLSTATE, se houve erro; e o estado da transação, se não é
//! `Idle`.

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use pagebase::database::{Database, Outcome, Response, Session, TransactionStatus};
use pagebase::disk::SimulatedDisk;
use pagebase::value::Value;

const CHECKPOINT_FRAMES: usize = 8;

fn open(disk: &SimulatedDisk) -> Database {
    Database::with_disk(Box::new(disk.clone()), CHECKPOINT_FRAMES).unwrap()
}

fn join(values: impl Iterator<Item = String>) -> String {
    values.collect::<Vec<_>>().join("|")
}

fn describe(response: &Response, status: TransactionStatus) -> String {
    let mut lines = Vec::new();
    for outcome in &response.outcomes {
        match outcome {
            Outcome::Selected { columns, rows } => {
                lines.push(join(columns.iter().map(|column| column.name.clone())));
                lines.extend(
                    rows.iter()
                        .map(|row| join(row.iter().map(Value::to_string))),
                );
            }
            Outcome::Explained(plan) => lines.extend(plan.iter().cloned()),
            _ => {}
        }
        lines.push(outcome.tag());
    }
    if let Some(error) = &response.error {
        lines.push(format!("ERRO {}", error.code));
    }
    if status != TransactionStatus::Idle {
        lines.push(format!("[{status:?}]"));
    }
    lines.join("\n")
}

/// Devolve o que saiu diferente do esperado.
fn run_script(path: &Path) -> Vec<String> {
    let script = fs::read_to_string(path).unwrap();
    let script: String = script
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect();
    let disk = SimulatedDisk::new();
    let database = open(&disk);
    let mut session = database.session();
    let mut problems = Vec::new();
    for block in script
        .split("\n\n")
        .map(str::trim)
        .filter(|block| !block.is_empty())
    {
        let (sql, expected) = block
            .split_once("\n----")
            .unwrap_or_else(|| panic!("{}: bloco sem ----:\n{block}", path.display()));
        let response = session.execute(sql);
        let found = describe(&response, session.status());
        if found != expected.trim() {
            problems.push(format!(
                "{}\n{sql}\n-- esperado\n{}\n-- veio\n{found}\n{:?}",
                path.display(),
                expected.trim(),
                response.error
            ));
        }
    }
    drop(session);
    database.verify().unwrap();
    drop(database);
    open(&disk).verify().unwrap();
    problems
}

#[test]
fn scripts_answer_as_written() {
    let mut paths: Vec<_> = fs::read_dir("tests/sql")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    let problems: Vec<String> = paths.iter().flat_map(|path| run_script(path)).collect();
    assert!(problems.is_empty(), "{}", problems.join("\n\n"));
}

fn execute(session: &mut Session, sql: &str) -> String {
    describe(&session.execute(sql), session.status())
}

#[test]
fn second_session_waits_for_the_open_transaction() {
    let database = open(&SimulatedDisk::new());
    let mut first = database.session();
    execute(
        &mut first,
        "CREATE TABLE t (id INTEGER); BEGIN; INSERT INTO t VALUES (1)",
    );
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(|| {
            let found = execute(&mut database.session(), "SELECT id FROM t");
            sender.send(found).unwrap();
        });
        assert!(receiver.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(execute(&mut first, "COMMIT"), "COMMIT");
        let found = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(found, "id\n1\nSELECT 1");
    });
}

#[test]
fn failed_or_dropped_transaction_frees_the_database() {
    let database = open(&SimulatedDisk::new());
    let mut first = database.session();
    let mut second = database.session();
    execute(&mut first, "CREATE TABLE t (id INTEGER)");
    execute(&mut first, "BEGIN; INSERT INTO t VALUES (1)");
    assert_eq!(
        execute(&mut first, "SELECT nada FROM t"),
        "ERRO 42703\n[Failed]"
    );
    // A transação perdida já foi desfeita: as outras não esperam o ROLLBACK de quem errou.
    assert_eq!(execute(&mut second, "SELECT * FROM t"), "id\nSELECT 0");
    execute(&mut second, "BEGIN; INSERT INTO t VALUES (2)");
    assert_eq!(execute(&mut first, "ROLLBACK"), "ROLLBACK");
    drop(second);
    assert_eq!(execute(&mut first, "SELECT * FROM t"), "id\nSELECT 0");
}

#[test]
fn deep_expressions_stop_at_the_limit() {
    let database = open(&SimulatedDisk::new());
    let mut session = database.session();
    let parentheses = |count: usize| format!("SELECT {}1{}", "(".repeat(count), ")".repeat(count));
    let chain = |count: usize, operator: &str, term: &str| {
        format!("SELECT {}", vec![term; count].join(operator))
    };
    let too_deep = "ERRO 54001";
    let joins = |count: usize| -> String {
        (1..=count)
            .map(|table| format!(" JOIN u a{table} ON a{table}.id = a0.id"))
            .collect()
    };
    execute(
        &mut session,
        "CREATE TABLE u (id INTEGER); INSERT INTO u VALUES (1)",
    );
    for (sql, expected) in [
        (chain(200, "+", "1"), "?column?\n200\nSELECT 1"),
        (chain(201, "+", "1"), too_deep),
        (chain(200, " OR ", "FALSE"), "?column?\nf\nSELECT 1"),
        (chain(201, " OR ", "FALSE"), too_deep),
        (parentheses(200), "?column?\n1\nSELECT 1"),
        (parentheses(201), too_deep),
        (chain(1_000_000, "+", "1"), too_deep),
        (parentheses(1_000_000), too_deep),
        (
            format!("SELECT count(*) FROM u a0{}", joins(199)),
            "count\n1\nSELECT 1",
        ),
        (format!("SELECT count(*) FROM u a0{}", joins(200)), too_deep),
        (format!("SELECT {}TRUE", "NOT ".repeat(100_000)), too_deep),
        (format!("SELECT {}1", "- ".repeat(100_000)), too_deep),
        (format!("SELECT {}1", "1+(".repeat(100_000)), too_deep),
        (format!("SELECT {}", "abs(".repeat(100_000)), too_deep),
        (
            format!("SELECT * FROM t{}", " JOIN t ON TRUE".repeat(100_000)),
            too_deep,
        ),
    ] {
        assert_eq!(execute(&mut session, &sql), expected, "{}", &sql[..40]);
    }
}

#[test]
fn updates_and_deletes_match_a_plain_list() {
    let database = open(&SimulatedDisk::new());
    let mut session = database.session();
    execute(
        &mut session,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, grupo INTEGER, nome TEXT);
         CREATE INDEX t_grupo ON t (grupo, nome)",
    );
    let filler = "x".repeat(100);
    let rows: Vec<String> = (0..1000)
        .map(|id| format!("({id}, {}, '{filler}{id}')", id % 10))
        .collect();
    let insert = format!("INSERT INTO t VALUES {}", rows.join(","));
    assert_eq!(execute(&mut session, &insert), "INSERT 0 1000");
    assert_eq!(
        execute(
            &mut session,
            "UPDATE t SET grupo = grupo + 10 WHERE grupo >= 5"
        ),
        "UPDATE 500"
    );
    assert_eq!(
        execute(&mut session, "DELETE FROM t WHERE grupo BETWEEN 3 AND 16"),
        "DELETE 400"
    );
    database.verify().unwrap();
    for filter in [
        "grupo = 17",
        "grupo + 0 = 17",
        "nome LIKE '%7' AND grupo > 4",
    ] {
        let found = execute(
            &mut session,
            &format!("SELECT id FROM t WHERE {filter} ORDER BY id"),
        );
        let expected: String = (0..1000)
            .filter(|id| id % 10 == 7)
            .map(|id| format!("{id}\n"))
            .collect();
        assert_eq!(found, format!("id\n{expected}SELECT 100"), "{filter}");
    }

    // As últimas folhas da tabela ficam vazias, e as linhas novas continuam indo para o fim.
    execute(&mut session, "DELETE FROM t WHERE id >= 500");
    assert_eq!(
        execute(&mut session, &insert.replace("(", "(1000 + ")),
        "INSERT 0 1000"
    );
    database.verify().unwrap();
    let found = execute(&mut session, "SELECT id FROM t LIMIT 1 OFFSET 1299");
    assert_eq!(found, "id\n1999\nSELECT 1");
    execute(
        &mut session,
        "DELETE FROM t; INSERT INTO t VALUES (7, 7, NULL)",
    );
    database.verify().unwrap();
    assert_eq!(
        execute(&mut session, "SELECT * FROM t"),
        "id|grupo|nome\n7|7|NULL\nSELECT 1"
    );
}
