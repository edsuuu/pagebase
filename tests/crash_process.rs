//! O servidor de verdade leva `SIGKILL` com clientes gravando, vinte vezes no mesmo banco.
//!
//! Cada cliente numera as suas transações. Uma transação grava várias linhas e atualiza o contador do
//! cliente, então dá para saber, depois de cada queda, se alguma sumiu ou ficou pela metade. Cobre a
//! morte do processo, não a queda de energia, que é do disco simulado.

mod common;

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use common::{Server, fresh_directory, query};
use pagebase::database::Database;
use pagebase::disk::Random;
use postgres::Client;

const CRASHES: usize = 20;
const CLIENTS: usize = 3;
const SEED: u64 = 2026;
const LONGEST_RUN_MILLISECONDS: usize = 700;

/// Quantas linhas a transação `number` do cliente grava.
fn line_count(client: usize, number: i64) -> i64 {
    1 + (number + client as i64) % 5
}

/// Metade das transações vai em uma mensagem só; a outra, com `BEGIN` e `COMMIT` em mensagens
/// separadas.
fn write_transaction(connection: &mut Client, client: usize, number: i64) -> bool {
    let filler = "x".repeat(200);
    let lines: Vec<String> = (0..line_count(client, number))
        .map(|line| format!("({client}, {number}, {line}, '{filler}')"))
        .collect();
    let insert = format!("INSERT INTO linhas VALUES {}", lines.join(", "));
    let update = format!("UPDATE contador SET ultima = {number} WHERE cliente = {client}");
    let messages = if number % 2 == 0 {
        vec![format!("{insert}; {update}")]
    } else {
        vec!["BEGIN".to_owned(), insert, update, "COMMIT".to_owned()]
    };
    messages
        .iter()
        .all(|message| connection.batch_execute(message).is_ok())
}

/// Grava até a conexão cair e devolve o número da última transação confirmada.
fn write_until_the_crash(mut connection: Client, client: usize, last: i64) -> i64 {
    let mut confirmed = last;
    while write_transaction(&mut connection, client, confirmed + 1) {
        confirmed += 1;
    }
    // Sem isto, um erro de SQL encerraria a carga e o teste passaria sem queda nenhuma.
    assert!(connection.is_closed(), "o cliente parou antes da queda");
    confirmed
}

/// Recupera e verifica uma cópia do que a queda deixou, sem tirar o trabalho do servidor.
fn verify_copy(directory: &Path, crash: usize) {
    let copy = fresh_directory("crash_process_copy");
    fs::create_dir(&copy).unwrap();
    for file in ["pagebase.db", "pagebase.wal"] {
        fs::copy(directory.join(file), copy.join(file)).unwrap();
    }
    Database::open(&copy)
        .and_then(|database| database.verify())
        .unwrap_or_else(|error| panic!("queda {crash}: {error}"));
}

fn numbers(connection: &mut Client, sql: &str) -> Vec<Vec<i64>> {
    query(connection, sql)
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| value.as_ref().unwrap().parse().unwrap())
                .collect()
        })
        .collect()
}

#[test]
fn confirmed_transactions_survive_twenty_sigkills() {
    let started = Instant::now();
    let directory = fresh_directory("crash_process");
    let mut random = Random::new(SEED);
    let mut server = Server::start(&directory);
    let counters: Vec<String> = (0..CLIENTS)
        .map(|client| format!("({client}, 0)"))
        .collect();
    server
        .connect()
        .batch_execute(&format!(
            "CREATE TABLE contador (cliente INTEGER PRIMARY KEY, ultima INTEGER NOT NULL);
             CREATE TABLE linhas (cliente INTEGER, transacao INTEGER, linha INTEGER, texto TEXT);
             CREATE UNIQUE INDEX linhas_chave ON linhas (cliente, transacao, linha);
             INSERT INTO contador VALUES {}",
            counters.join(", ")
        ))
        .unwrap();

    let mut last = [0; CLIENTS];
    let mut unconfirmed = 0;
    for crash in 1..=CRASHES {
        let run_time = Duration::from_millis(random.below(LONGEST_RUN_MILLISECONDS) as u64);
        let confirmed: Vec<i64> = thread::scope(|scope| {
            let clients: Vec<_> = last
                .iter()
                .enumerate()
                .map(|(client, last)| {
                    let connection = server.connect();
                    scope.spawn(move || write_until_the_crash(connection, client, *last))
                })
                .collect();
            thread::sleep(run_time);
            server.kill();
            clients
                .into_iter()
                .map(|client| client.join().unwrap())
                .collect()
        });
        verify_copy(&directory, crash);

        server = Server::start(&directory);
        let mut connection = server.connect();
        for (client, confirmed) in confirmed.into_iter().enumerate() {
            let counter = numbers(
                &mut connection,
                &format!("SELECT ultima FROM contador WHERE cliente = {client}"),
            )[0][0];
            // A que estava em andamento pode ter ficado, porque só faltou a resposta.
            assert!(
                counter == confirmed || counter == confirmed + 1,
                "queda {crash}: o cliente {client} recebeu a confirmação da transação {confirmed} e o banco parou na {counter}"
            );
            unconfirmed += counter - confirmed;
            let expected: Vec<Vec<i64>> = (1..=counter)
                .flat_map(|number| {
                    (0..line_count(client, number)).map(move |line| vec![number, line])
                })
                .collect();
            let found = numbers(
                &mut connection,
                &format!(
                    "SELECT transacao, linha FROM linhas WHERE cliente = {client} ORDER BY transacao, linha"
                ),
            );
            assert!(
                found == expected,
                "queda {crash}: o cliente {client} tem transação faltando ou pela metade até a {counter}"
            );
            last[client] = counter;
        }
    }

    let total: i64 = last.iter().sum();
    assert!(
        last.iter().all(|last| *last > CRASHES as i64),
        "a carga gravou pouco: {last:?}"
    );
    println!(
        "{CRASHES} quedas com SIGKILL, {total} transações de {CLIENTS} clientes no banco, {unconfirmed} delas sem confirmação, nenhuma perdida nem pela metade, em {:.1} s",
        started.elapsed().as_secs_f64()
    );
}
