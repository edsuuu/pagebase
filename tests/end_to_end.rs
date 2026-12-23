//! Do cliente PostgreSQL ao disco, com o processo morto no meio do caminho.

mod common;

use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{RawClient, Server, fresh_directory, query, refused_start, server_stderr, shape};

fn text(value: &str) -> Option<String> {
    Some(value.to_owned())
}

#[test]
fn rows_survive_sigkill() {
    let directory = fresh_directory("rows_survive_sigkill");
    let server = Server::start(&directory);
    let mut client = server.connect();
    client
        .batch_execute("CREATE TABLE t (id INTEGER, nome TEXT)")
        .unwrap();
    client
        .batch_execute("insert into t values (1, 'macapá'), (-9223372036854775808, 'd''água')")
        .unwrap();
    client
        .batch_execute("INSERT INTO t VALUES (NULL, '');")
        .unwrap();
    let expected = vec![
        vec![text("1"), text("macapá")],
        vec![text("-9223372036854775808"), text("d'água")],
        vec![None, text("")],
    ];
    assert_eq!(query(&mut client, "SELECT * FROM t"), expected);

    server.kill();

    let server = Server::start(&directory);
    assert_eq!(query(&mut server.connect(), "SELECT * FROM t"), expected);
    server.kill();

    // A segunda religada lê do arquivo de dados: a primeira já esvaziou o WAL.
    let server = Server::start(&directory);
    assert_eq!(query(&mut server.connect(), "SELECT * FROM t"), expected);
}

#[test]
fn table_larger_than_one_page_survives_sigkill() {
    let directory = fresh_directory("table_larger_than_one_page");
    let server = Server::start(&directory);
    let mut client = server.connect();
    client
        .batch_execute("CREATE TABLE t (id INTEGER, nome TEXT)")
        .unwrap();
    let filler = "x".repeat(300);
    for batch in 0..5 {
        let rows: Vec<String> = (0..20)
            .map(|index| format!("({}, '{filler}')", batch * 20 + index))
            .collect();
        client
            .batch_execute(&format!("INSERT INTO t VALUES {}", rows.join(", ")))
            .unwrap();
    }
    server.kill();

    let server = Server::start(&directory);
    let rows = query(&mut server.connect(), "SELECT * FROM t");
    let expected: Vec<_> = (0..100)
        .map(|id: i32| vec![Some(id.to_string()), text(&filler)])
        .collect();
    assert_eq!(rows, expected);
}

#[test]
fn torn_write_at_the_end_of_the_wal_is_ignored() {
    let directory = fresh_directory("torn_write");
    let server = Server::start(&directory);
    server
        .connect()
        .batch_execute("CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (7)")
        .unwrap();
    server.kill();
    OpenOptions::new()
        .append(true)
        .open(directory.join("pagebase.wal"))
        .unwrap()
        .write_all(&[0xAB; 5000])
        .unwrap();

    let server = Server::start(&directory);
    let mut client = server.connect();
    assert_eq!(query(&mut client, "SELECT * FROM t"), [[text("7")]]);
    let warning = server_stderr(&directory);
    assert!(warning.contains("descartou 2 quadro(s)"), "{warning}");
}

#[test]
fn damaged_wal_with_later_commits_is_refused_untouched() {
    let directory = fresh_directory("damaged_wal");
    let server = Server::start(&directory);
    let mut client = server.connect();
    client.batch_execute("CREATE TABLE t (id INTEGER)").unwrap();
    client.batch_execute("INSERT INTO t VALUES (1)").unwrap();
    server.kill();
    let wal = directory.join("pagebase.wal");
    let mut bytes = std::fs::read(&wal).unwrap();
    bytes[100] ^= 1;
    std::fs::write(&wal, &bytes).unwrap();
    let database = std::fs::read(directory.join("pagebase.db")).unwrap();

    let message = refused_start(&directory);
    assert!(message.contains("XX001"), "{message}");
    assert!(std::fs::read(&wal).unwrap() == bytes);
    assert!(std::fs::read(directory.join("pagebase.db")).unwrap() == database);

    bytes[100] ^= 1;
    std::fs::write(&wal, &bytes).unwrap();
    let server = Server::start(&directory);
    let rows = query(&mut server.connect(), "SELECT * FROM t");
    assert_eq!(rows, [[text("1")]]);
}

#[test]
fn second_server_in_the_same_directory_is_refused() {
    let directory = fresh_directory("second_server");
    let server = Server::start(&directory);
    let mut client = server.connect();
    client.batch_execute("CREATE TABLE t (id INTEGER)").unwrap();

    let message = refused_start(&directory);
    assert!(message.contains("outro processo"), "{message}");
    client.batch_execute("INSERT INTO t VALUES (1)").unwrap();
    assert_eq!(query(&mut client, "SELECT * FROM t"), [[text("1")]]);
}

#[test]
fn full_disk_answers_unknown_commit_and_stops_the_server() {
    let directory = fresh_directory("full_disk");
    let server = Server::start_with_file_limit(&directory, 128);
    let mut client = server.connect();
    client.batch_execute("CREATE TABLE t (id INTEGER)").unwrap();
    let mut confirmed = 0;
    let error = loop {
        match client.batch_execute(&format!("INSERT INTO t VALUES ({confirmed})")) {
            Ok(()) => confirmed += 1,
            Err(error) => break error,
        }
        assert!(confirmed < 1000, "o limite de tamanho não valeu");
    };
    assert_eq!(error.code().map(|state| state.code()), Some("08007"));
    assert_eq!(server.wait_for_exit().code(), Some(1));
    let message = server_stderr(&directory);
    assert!(message.contains("o disco falhou"), "{message}");

    let server = Server::start(&directory);
    let rows = query(&mut server.connect(), "SELECT * FROM t");
    assert!(confirmed > 0);
    assert!(rows.len() == confirmed || rows.len() == confirmed + 1);
    let expected: Vec<_> = (0..rows.len())
        .map(|id| vec![Some(id.to_string())])
        .collect();
    assert_eq!(rows, expected);
}

#[test]
fn error_undoes_the_whole_message_and_keeps_the_connection() {
    let directory = fresh_directory("error_undoes");
    let server = Server::start(&directory);
    let mut client = server.connect();
    client.batch_execute("CREATE TABLE t (id INTEGER)").unwrap();

    for (sql, code) in [
        (
            "INSERT INTO t VALUES (1); INSERT INTO t VALUES ('a')",
            "42804",
        ),
        (
            "INSERT INTO t VALUES (1); INSERT INTO t VALUES (1, 2)",
            "42601",
        ),
        ("INSERT INTO t VALUES (9223372036854775808)", "22003"),
        ("SELECT * FROM nada", "42P01"),
        ("CREATE TABLE t (id INTEGER)", "42P07"),
        ("CREATE TABLE outra (id INTEGER, id TEXT)", "42701"),
        ("SELECT * FROM t WHERE id = 'a'", "42883"),
        ("SELECT * FROM t WHERE nada = 1", "42703"),
        ("SELECT * FROM t; 'sem fim", "42601"),
    ] {
        let error = client.batch_execute(sql).unwrap_err();
        assert_eq!(error.code().map(|state| state.code()), Some(code), "{sql}");
    }

    let too_long = format!(
        "CREATE TABLE u (a TEXT); INSERT INTO u VALUES ('{}')",
        "x".repeat(1000)
    );
    let error = client.batch_execute(&too_long).unwrap_err();
    assert_eq!(error.code().map(|state| state.code()), Some("54000"));

    assert!(query(&mut client, "SELECT * FROM t").is_empty());
}

#[test]
fn four_types_arrive_with_their_codes_and_texts() {
    let directory = fresh_directory("four_types");
    let server = Server::start(&directory);
    let mut client = server.connect();
    client
        .batch_execute(
            "CREATE TABLE t (r REAL, b BOOLEAN, i INTEGER, x TEXT);
             INSERT INTO t VALUES (1.5, TRUE, 1, 'a'), (3, FALSE, NULL, ''), (-1e300, NULL, 2, 'b')",
        )
        .unwrap();
    assert_eq!(
        query(&mut client, "SELECT * FROM t"),
        [
            [text("1.5"), text("t"), text("1"), text("a")],
            [text("3"), text("f"), None, text("")],
            [text("-1e+300"), None, text("2"), text("b")],
        ]
    );

    let answer = RawClient::connect(&server).ask("SELECT * FROM t WHERE b");
    assert_eq!(shape(&answer), "TDCZI");
    // Depois do nome e do zero vêm 6 bytes de origem e o código do tipo.
    let codes: Vec<u32> = [b"\x04r\0", b"\0b\0", b"\0i\0", b"\0x\0"]
        .iter()
        .map(|name| {
            let body = &answer[0].1;
            let start = body.windows(3).position(|window| window == *name).unwrap() + 9;
            u32::from_be_bytes(body[start..start + 4].try_into().unwrap())
        })
        .collect();
    assert_eq!(codes, [701, 16, 20, 25]);
}

/// O pior caso para a pilha da thread de conexão: todo nível abre parêntese e lado direito.
#[test]
fn deepest_accepted_expressions_fit_the_connection_stack() {
    let directory = fresh_directory("deep_expressions");
    let server = Server::start(&directory);
    let mut client = server.connect();
    let nested = |open: &str, close: &str, count: usize| {
        format!("SELECT {}1{}", open.repeat(count), close.repeat(count))
    };
    for sql in [
        nested("(", ")", 200),
        nested("1+(", ")", 100),
        nested("abs(", ")", 199),
        nested("coalesce(1 - ", ")", 99),
        format!("SELECT {}", ["1"; 200].join("+")),
        format!("SELECT 1 WHERE {}TRUE", "NOT ".repeat(198)),
        format!("SELECT 1 WHERE {}", ["1 = 1"; 199].join(" AND ")),
    ] {
        assert_eq!(query(&mut client, &sql).len(), 1, "{sql}");
    }
    for sql in [nested("1+(", ")", 101), nested("(", ")", 100_000)] {
        let error = client.batch_execute(&sql).unwrap_err();
        assert_eq!(error.code().map(|state| state.code()), Some("54001"));
    }
}

#[test]
fn panic_in_any_thread_aborts_the_process() {
    let directory = fresh_directory("panic_aborts");
    let mut child = Command::new(env!("CARGO_BIN_EXE_pagebase"))
        .args(["servir", "--porta", "4229", "--dados"])
        .arg(&directory)
        .env("PAGEBASE_TESTE_PANICO", "1")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.signal(), Some(6), "esperado SIGABRT, veio {status}");
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    panic!("o processo sobreviveu ao pânico de uma thread");
}
