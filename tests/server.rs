//! O protocolo como o cliente o vê: apresentação, estados da transação, várias instruções,
//! protocolo estendido e limites de conexão.

mod common;

use std::io::{Read, Write};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::{RawClient, Server, error_code, fresh_directory, query, shape};
use postgres::Client;

/// O que o `psql` 18.3 manda sozinho no Tab depois de `select * from cli` (docs/decisoes.md).
const PSQL_TAB_QUERY: &str = r"SELECT c.relname, NULL::pg_catalog.text FROM pg_catalog.pg_class c WHERE c.relkind IN ('r', 'S', 'v', 'm', 'f', 'p') AND (c.relname) LIKE 'cli%' AND pg_catalog.pg_table_is_visible(c.oid) AND c.relnamespace <> (SELECT oid FROM pg_catalog.pg_namespace WHERE nspname = 'pg_catalog')
UNION ALL
SELECT NULL::pg_catalog.text, n.nspname FROM pg_catalog.pg_namespace n WHERE n.nspname LIKE 'cli%' AND n.nspname NOT LIKE E'pg\\_%'
LIMIT 1000";

fn start_with_table(name: &str) -> (Server, Client) {
    let server = Server::start(&fresh_directory(name));
    let mut client = server.connect();
    client
        .batch_execute("CREATE TABLE clientes (id INTEGER)")
        .unwrap();
    (server, client)
}

fn ids(client: &mut Client) -> Vec<String> {
    query(client, "SELECT id FROM clientes ORDER BY id")
        .into_iter()
        .map(|row| row[0].clone().unwrap())
        .collect()
}

fn sqlstate(error: &postgres::Error) -> &str {
    error.code().map_or("", |state| state.code())
}

#[test]
fn tab_of_psql_inside_a_transaction_keeps_the_work() {
    let (server, mut other) = start_with_table("tab_of_psql");
    let mut client = RawClient::connect(&server);
    assert_eq!(shape(&client.ask("BEGIN")), "CZT");
    assert_eq!(shape(&client.ask("INSERT INTO clientes VALUES (1)")), "CZT");
    let answer = client.ask(PSQL_TAB_QUERY);
    assert_eq!(shape(&answer), "EZT");
    assert_eq!(error_code(&answer).as_deref(), Some("0A000"));
    assert_eq!(shape(&client.ask("COMMIT")), "CZI");
    assert_eq!(ids(&mut other), ["1"]);
}

#[test]
fn startup_refuses_encryption_and_announces_the_server() {
    let server = Server::start(&fresh_directory("startup"));
    let mut client = RawClient::open(&server);
    // SSLRequest e GSSENCRequest: o `N` manda o cliente seguir sem cifra.
    for code in [80_877_103_u32, 80_877_104] {
        client.0.write_all(&8_u32.to_be_bytes()).unwrap();
        client.0.write_all(&code.to_be_bytes()).unwrap();
        let mut answer = [0];
        client.0.read_exact(&mut answer).unwrap();
        assert_eq!(answer, *b"N");
    }
    let answer = client.start();
    assert_eq!(shape(&answer), "RSSSSSSKZI");
    let parameters: Vec<String> = answer
        .iter()
        .filter(|(kind, _)| *kind == b'S')
        .map(|(_, body)| String::from_utf8_lossy(body).replace('\0', " "))
        .collect();
    let version = format!(
        "server_version 18.0 (pagebase {}) ",
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        parameters,
        [
            version.as_str(),
            "server_encoding UTF8 ",
            "client_encoding UTF8 ",
            "DateStyle ISO, MDY ",
            "integer_datetimes on ",
            "standard_conforming_strings on ",
        ]
    );
}

#[test]
fn ready_message_tells_the_transaction_state() {
    let server = Server::start(&fresh_directory("transaction_state"));
    let mut client = RawClient::connect(&server);
    for (sql, expected) in [
        ("CREATE TABLE t (id INTEGER)", "CZI"),
        ("", "IZI"),
        ("BEGIN; INSERT INTO t VALUES (1)", "CCZT"),
        ("SELECT * FROM pg_catalog.pg_class", "EZT"),
        ("INSERT INTO t VALUES (2)", "CZT"),
        ("COMMIT", "CZI"),
        ("BEGIN", "CZT"),
        ("SELECT 1/0", "EZE"),
        ("SELECT 1", "EZE"),
        ("SELECT * FROM pg_catalog.pg_class", "EZE"),
        ("COMMIT", "CZI"),
        ("EXPLAIN SELECT * FROM t", "TDCZI"),
        ("SELECT * FROM t", "TDDCZI"),
    ] {
        assert_eq!(shape(&client.ask(sql)), expected, "{sql}");
    }
}

#[test]
fn several_statements_in_one_message_are_one_transaction() {
    let (server, mut client) = start_with_table("several_statements");
    let mut raw = RawClient::connect(&server);

    let answer =
        raw.ask("INSERT INTO clientes VALUES (1); SELECT 1/0; INSERT INTO clientes VALUES (2)");
    assert_eq!(shape(&answer), "EZI");
    assert!(ids(&mut client).is_empty());

    // O que um COMMIT da mensagem confirmou fica, e a resposta dele vem antes do erro.
    let answer = raw.ask(
        "INSERT INTO clientes VALUES (3); COMMIT; INSERT INTO clientes VALUES (4); SELECT 1/0",
    );
    assert_eq!(shape(&answer), "CCEZI");
    assert_eq!(ids(&mut client), ["3"]);

    // BEGIN no meio leva junto o que veio antes.
    let answer = raw.ask("INSERT INTO clientes VALUES (5); BEGIN; INSERT INTO clientes VALUES (6)");
    assert_eq!(shape(&answer), "CCCZT");
    assert_eq!(shape(&raw.ask("ROLLBACK")), "CZI");
    assert_eq!(ids(&mut client), ["3"]);
}

#[test]
fn rollback_undoes_rows_and_schema() {
    let (_server, mut client) = start_with_table("rollback_undoes");
    client
        .batch_execute(
            "BEGIN; INSERT INTO clientes VALUES (1); CREATE TABLE outra (id INTEGER);
             CREATE INDEX clientes_id ON clientes (id); DROP TABLE clientes; ROLLBACK",
        )
        .unwrap();
    assert!(ids(&mut client).is_empty());
    assert_eq!(
        query(&mut client, "SELECT nome FROM pagebase_catalogo"),
        [[Some("clientes".to_owned())]]
    );
}

#[test]
fn second_connection_waits_for_the_commit() {
    let (server, mut client) = start_with_table("second_connection_waits");
    client
        .batch_execute("BEGIN; INSERT INTO clientes VALUES (1)")
        .unwrap();
    let mut other = server.connect();
    let (sender, receiver) = mpsc::channel();
    let reader = thread::spawn(move || sender.send(ids(&mut other)).unwrap());
    assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
    client.batch_execute("COMMIT").unwrap();
    assert_eq!(
        receiver.recv_timeout(Duration::from_secs(30)).unwrap(),
        ["1"]
    );
    reader.join().unwrap();
}

#[test]
fn connection_lost_in_a_transaction_leaves_nothing() {
    let (server, mut client) = start_with_table("connection_lost");
    let mut lost = RawClient::connect(&server);
    assert_eq!(
        shape(&lost.ask("BEGIN; INSERT INTO clientes VALUES (1)")),
        "CCZT"
    );
    drop(lost);

    // Espera a vez até o servidor notar a queda; se a reserva vazasse, ficaria presa aqui.
    client
        .batch_execute("INSERT INTO clientes VALUES (2)")
        .unwrap();
    assert_eq!(ids(&mut client), ["2"]);
}

#[test]
fn postgres_crate_gets_0a000_from_the_extended_protocol_and_goes_on() {
    let (_server, mut client) = start_with_table("extended_crate");
    let error = client.query("SELECT 1", &[]).unwrap_err();
    assert_eq!(sqlstate(&error), "0A000");
    let error = client.prepare("SELECT * FROM clientes").unwrap_err();
    assert_eq!(sqlstate(&error), "0A000");
    client
        .batch_execute("INSERT INTO clientes VALUES (1)")
        .unwrap();
    assert_eq!(
        client.simple_query("SELECT * FROM clientes").unwrap().len(),
        3
    );

    // Dentro de transação o erro a aborta: confirmar sem a instrução recusada perderia a escrita.
    client
        .batch_execute("BEGIN; INSERT INTO clientes VALUES (2)")
        .unwrap();
    client
        .execute("INSERT INTO clientes VALUES (3)", &[])
        .unwrap_err();
    let error = client.batch_execute("SELECT 1").unwrap_err();
    assert_eq!(sqlstate(&error), "25P02");
    client.batch_execute("ROLLBACK").unwrap();
    assert_eq!(ids(&mut client), ["1"]);
}

#[test]
fn extended_messages_are_skipped_until_sync() {
    let (server, mut client) = start_with_table("extended_raw");
    let mut raw = RawClient::connect(&server);
    raw.send(b'P', b"\0SELECT 1\0\0\0");
    raw.send(b'B', b"\0\0\0\0\0\0\0\0");
    raw.send(b'D', b"P\0");
    raw.send(b'E', b"\0\0\0\0\0");
    raw.send(b'H', b"");
    // Fica para trás junto com o resto, como no PostgreSQL.
    raw.send(b'Q', b"INSERT INTO clientes VALUES (9)\0");
    raw.send(b'S', b"");
    let answer = raw.read_answer();
    assert_eq!(shape(&answer), "EZI");
    assert_eq!(error_code(&answer).as_deref(), Some("0A000"));
    assert!(ids(&mut client).is_empty());

    for kind in *b"BCDE" {
        raw.send(kind, b"");
        raw.send(b'S', b"");
        assert_eq!(shape(&raw.read_answer()), "EZI");
    }
    raw.send(b'F', b"");
    assert_eq!(shape(&raw.read_answer()), "EZI");
    raw.send(b'H', b"");
    raw.send(b'S', b"");
    assert_eq!(shape(&raw.read_answer()), "ZI");
    assert_eq!(shape(&raw.ask("SELECT 1")), "TDCZI");

    // Texto que não é UTF-8 também aborta a transação aberta.
    raw.ask("BEGIN; INSERT INTO clientes VALUES (1)");
    raw.send(b'Q', b"SELECT '\xff'\0");
    let answer = raw.read_answer();
    assert_eq!(shape(&answer), "EZE");
    assert_eq!(error_code(&answer).as_deref(), Some("08P01"));
}

#[test]
fn thirty_third_connection_gets_53300() {
    let server = Server::start(&fresh_directory("connection_limit"));
    let mut clients: Vec<RawClient> = (0..32).map(|_| RawClient::connect(&server)).collect();
    let mut refused = RawClient::open(&server);
    let answer = refused.start();
    assert_eq!(error_code(&answer).as_deref(), Some("53300"));
    assert!(refused.read_message().is_none());
    assert_eq!(shape(&clients[0].ask("SELECT 1")), "TDCZI");

    // Com o dobro aberto, a conexão é fechada sem resposta, para as threads não crescerem sem teto.
    let pending: Vec<RawClient> = (0..32).map(|_| RawClient::open(&server)).collect();
    let started = Instant::now();
    assert!(RawClient::open(&server).read_message().is_none());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "ficou esperando a apresentação"
    );
    drop(pending);

    // A vaga volta quando a thread da conexão fechada termina.
    clients.pop();
    let deadline = Instant::now() + Duration::from_secs(10);
    while error_code(&RawClient::open(&server).start()).is_some() {
        assert!(Instant::now() < deadline, "a vaga não voltou");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn message_over_8_mib_is_refused() {
    let server = Server::start(&fresh_directory("message_limit"));
    let mut client = RawClient::connect(&server);
    let body_limit = 8 * 1024 * 1024;
    let fits = format!("SELECT 1{}", " ".repeat(body_limit - 9));
    assert_eq!(shape(&client.ask(&fits)), "TDCZI");

    client.send(b'Q', format!("{fits} \0").as_bytes());
    let answer = client.read_answer();
    assert_eq!(error_code(&answer).as_deref(), Some("08P01"));
    assert_eq!(answer.len(), 1);
    assert_eq!(shape(&RawClient::connect(&server).ask("SELECT 1")), "TDCZI");
}

/// Um byte de cada vez não renova o prazo: os 10 segundos são da apresentação inteira.
#[test]
fn unfinished_startup_is_closed_after_ten_seconds() {
    let server = Server::start(&fresh_directory("startup_timeout"));
    let mut client = RawClient::open(&server);
    let started = Instant::now();
    client
        .0
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client.0.write_all(&[0, 0, 0]).unwrap();
    let mut byte = [0];
    loop {
        match client.0.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => panic!("o servidor respondeu a uma apresentação incompleta"),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => break,
            Err(_) => {
                assert!(started.elapsed() < Duration::from_secs(20), "não fechou");
                // O tamanho fica válido e o corpo nunca termina.
                let _ = client.0.write_all(&[64]);
            }
        }
    }
    assert!(
        started.elapsed() >= Duration::from_secs(9),
        "fechou cedo demais"
    );
}
