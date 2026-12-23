//! Entrada hostil pela rede: instruções enormes, bytes aleatórios e mensagens tortas. Nada disso
//! pode derrubar o processo, e o teste termina conferindo que o servidor é o mesmo do começo.
//!
//! `PAGEBASE_SEED=n` repete uma semente.

mod common;

use std::io::{Read, Write};
use std::net::Shutdown;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{RawClient, Server, error_code, fresh_directory, query, server_stderr, shape};
use pagebase::disk::Random;
use postgres::Client;

const MESSAGES: usize = 100_000;
/// Uma a cada tantas mensagens vai em uma conexão própria, com bytes sem moldura.
const BROKEN_CONNECTION_EVERY: usize = 50;

const CORPUS: [&str; 20] = [
    "CREATE TABLE IF NOT EXISTS f (id INTEGER PRIMARY KEY, nome TEXT, peso REAL, ok BOOLEAN)",
    "INSERT INTO f VALUES (1, 'a', 1.5, TRUE), (2, NULL, -2e300, FALSE)",
    "INSERT INTO f (id, nome) VALUES (3, 'd''água')",
    "SELECT * FROM f WHERE id BETWEEN 1 AND 5 ORDER BY nome DESC, 1 LIMIT 2 OFFSET 1",
    "SELECT id, nome || 'x', coalesce(peso, 0), length(nome), abs(id - 9223372036854775807) FROM f",
    "SELECT * FROM f WHERE nome LIKE '%a\\_' OR id IN (1, 2, NULL) AND NOT ok IS NOT NULL",
    "SELECT -9223372036854775808 % -1, 1e308 * 10, 1 / 0, -(-9223372036854775808)",
    "UPDATE f SET nome = nome || nome, id = id + 1 WHERE peso > 0.0",
    "DELETE FROM f WHERE id = 2",
    "CREATE UNIQUE INDEX IF NOT EXISTS f_nome ON f (nome, peso)",
    "DROP INDEX IF EXISTS f_nome",
    "DROP TABLE IF EXISTS f",
    "EXPLAIN SELECT * FROM f WHERE id >= 2 AND peso = 1",
    "SELECT * FROM pagebase_catalogo",
    "BEGIN; INSERT INTO f (id) VALUES (10); COMMIT",
    "ROLLBACK",
    "SELECT count(*), sum(id) FROM f GROUP BY ok HAVING count(*) > 1",
    "SELECT DISTINCT f.* FROM f AS x LEFT OUTER JOIN f y ON x.id = y.id",
    "/* um /* dentro */ outro */ SELECT 1 AS um -- fim",
    "SELECT c.relname FROM pg_catalog.pg_class c",
];

const FRAGMENTS: [&str; 40] = [
    "(",
    ")",
    ",",
    ";",
    ".",
    "*",
    "+",
    "-",
    "/",
    "%",
    "=",
    "<",
    ">",
    "||",
    "'",
    "\"",
    "/*",
    "--",
    " NOT ",
    " AND ",
    " NULL ",
    " SELECT ",
    " FROM ",
    " WHERE ",
    " JOIN ",
    " ON ",
    " IS ",
    " LIKE ",
    " IN ",
    " BETWEEN ",
    "9223372036854775808",
    "-9223372036854775808",
    "1e309",
    "0.0",
    "\\",
    "\0",
    "ã",
    "İ",
    "_",
    " f ",
];

#[test]
fn hostile_input_never_takes_the_server_down() {
    let directory = fresh_directory("hostile_input");
    let mut server = Server::start(&directory);
    let mut client = server.connect();
    client.batch_execute("CREATE TABLE t (id INTEGER)").unwrap();

    refuses_deep_statements(&mut client);
    evaluates_deep_statements(&mut client);
    survives_random_messages(&server);

    assert!(server.is_running(), "o servidor morreu");
    assert_eq!(query(&mut server.connect(), "SELECT 1").len(), 1);
    let messages = server_stderr(&directory);
    assert!(!messages.contains("panicked"), "{messages}");

    // O que sobrou do sorteio ainda é um banco íntegro.
    server.kill();
    let status = Command::new(env!("CARGO_BIN_EXE_pagebase"))
        .args(["verificar", "--dados"])
        .arg(&directory)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

fn refuses_deep_statements(client: &mut Client) {
    let million = 1_000_000;
    for (name, sql) in [
        ("1 milhão em +", format!("SELECT 1{}", "+1".repeat(million))),
        (
            "1 milhão em OR",
            format!("SELECT 1 WHERE TRUE{}", " OR TRUE".repeat(million)),
        ),
        (
            "100 mil JOIN",
            format!("SELECT * FROM t{}", " JOIN t ON TRUE".repeat(100_000)),
        ),
        (
            "10 mil parênteses",
            format!("SELECT {}1{}", "(".repeat(10_000), ")".repeat(10_000)),
        ),
    ] {
        let started = Instant::now();
        let error = client.batch_execute(&sql).unwrap_err();
        assert_eq!(
            error.code().map(|state| state.code()),
            Some("54001"),
            "{name}"
        );
        println!("{name}: 54001 em {:?}", started.elapsed());
    }

    // Listas largas não são árvores fundas, mas têm teto: o protocolo conta colunas em 2 bytes e
    // cada chave de ordenação copia um valor por linha.
    for sql in [
        format!("SELECT {}", ["1"; 40_000].join(",")),
        format!("SELECT 1 ORDER BY {}", ["1"; 40_000].join(",")),
    ] {
        let error = client.batch_execute(&sql).unwrap_err();
        assert_eq!(error.code().map(|state| state.code()), Some("54000"));
    }
}

fn evaluates_deep_statements(client: &mut Client) {
    let terms = format!("SELECT {}", ["1"; 200].join("+"));
    assert_eq!(query(client, &terms), [[Some("200".to_owned())]]);
    let parentheses = format!("SELECT {}41 + 1{}", "(".repeat(199), ")".repeat(199));
    assert_eq!(query(client, &parentheses), [[Some("42".to_owned())]]);
    let parentheses = format!("SELECT {}7{}", "(".repeat(200), ")".repeat(200));
    assert_eq!(query(client, &parentheses), [[Some("7".to_owned())]]);
    // A junção mais funda que passa roda na pilha da thread de conexão.
    client
        .batch_execute("CREATE TABLE u (id INTEGER); INSERT INTO u VALUES (1)")
        .unwrap();
    let joins: String = (1..200)
        .map(|table| format!(" JOIN u a{table} ON a{table}.id = a0.id"))
        .collect();
    let sql = format!("SELECT count(*) FROM u a0{joins}");
    assert_eq!(query(client, &sql), [[Some("1".to_owned())]]);
}

fn survives_random_messages(server: &Server) {
    let seed = std::env::var("PAGEBASE_SEED").map_or(1, |seed| seed.parse().unwrap());
    let mut random = Random::new(seed);
    let started = Instant::now();
    let mut client = RawClient::connect(server);
    client.ask(CORPUS[0]);
    client.ask(CORPUS[1]);
    let mut executed = 0;
    for iteration in 0..MESSAGES {
        if iteration % BROKEN_CONNECTION_EVERY == 0 {
            send_broken_bytes(server, &mut random);
            continue;
        }
        let answer = if random.below(10) == 0 {
            send_random_message(&mut client, &mut random)
        } else {
            let mut body = mutated_sql(&mut random);
            if random.below(20) != 0 {
                body.push(0);
            }
            client.send(b'Q', &body);
            client.read_answer()
        };
        executed += usize::from(answer.iter().any(|(kind, _)| *kind == b'C'));
        // Com a transação abortada tudo vira 25P02: sair dela de vez em quando.
        if answer.last() == Some(&(b'Z', b"E".to_vec())) && random.below(4) == 0 {
            client.ask("ROLLBACK");
        }
        // Sem `ReadyForQuery`, o servidor fechou a conexão: só vale para mensagem de tipo estranho.
        if answer.last().is_none_or(|(kind, _)| *kind != b'Z') {
            assert!(
                error_code(&answer).is_some(),
                "semente {seed}, mensagem {iteration}: a conexão fechou sem dizer por quê"
            );
            client = RawClient::connect(server);
        }
    }
    println!(
        "semente {seed}: {MESSAGES} mensagens, {executed} com instrução executada, em {:?}",
        started.elapsed()
    );
    // Um sorteio que só produz erro de sintaxe não testaria a execução.
    assert!(executed > MESSAGES / 20, "só {executed} executaram");
    assert_eq!(shape(&client.ask("ROLLBACK")).chars().last(), Some('I'));
}

/// Uma mensagem bem emoldurada de um tipo sorteado. O `Sync` e a consulta vazia que vêm atrás tiram
/// o servidor do descarte e marcam onde a resposta termina.
fn send_random_message(client: &mut RawClient, random: &mut Random) -> Vec<(u8, Vec<u8>)> {
    const KINDS: &[u8] = b"PBDECSHFPBDECSdcfp?\0\xff";
    let kind = KINDS[random.below(KINDS.len())];
    let body: Vec<u8> = (0..random.below(64))
        .map(|_| random.next_u64() as u8)
        .collect();
    let mut bytes = vec![kind];
    bytes.extend_from_slice(&((body.len() + 4) as u32).to_be_bytes());
    bytes.extend_from_slice(&body);
    bytes.extend_from_slice(b"S\0\0\0\x04Q\0\0\0\x05\0");
    client.0.write_all(&bytes).unwrap();

    let mut answer: Vec<(u8, Vec<u8>)> = Vec::new();
    while let Some(message) = client.read_message() {
        let is_end = message.0 == b'Z' && answer.last().is_some_and(|(kind, _)| *kind == b'I');
        answer.push(message);
        if is_end {
            break;
        }
    }
    answer
}

/// Bytes sem moldura, antes ou depois da apresentação. Nunca começam uma consulta.
fn send_broken_bytes(server: &Server, random: &mut Random) {
    let mut client = if random.below(2) == 0 {
        RawClient::open(server)
    } else {
        RawClient::connect(server)
    };
    let mut bytes: Vec<u8> = (0..random.below(200))
        .map(|_| random.next_u64() as u8)
        .collect();
    if random.below(2) == 0 {
        // Um tamanho plausível na frente leva o sorteio mais fundo.
        let length = (random.below(40) as u32).to_be_bytes();
        bytes.splice(0..0, length);
    }
    if bytes.first() == Some(&b'Q') {
        bytes[0] = b'q';
    }
    // O servidor pode fechar antes de ler tudo: erro de escrita e conexão reiniciada são resposta.
    let _ = client.0.write_all(&bytes);
    let _ = client.0.shutdown(Shutdown::Write);
    if let Err(error) = client.0.read_to_end(&mut Vec::new()) {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::ConnectionReset,
            "o servidor não fechou a conexão"
        );
    }
}

fn mutated_sql(random: &mut Random) -> Vec<u8> {
    let mut sql = CORPUS[random.below(CORPUS.len())].as_bytes().to_vec();
    for _ in 0..random.below(5) {
        let at = random.below(sql.len() + 1);
        let end = (at + 1 + random.below(12)).min(sql.len());
        match random.below(6) {
            0 => {
                sql.drain(at..end);
            }
            1 => {
                let slice = sql[at..end].to_vec();
                for _ in 0..1 + random.below(4) {
                    sql.splice(at..at, slice.iter().copied());
                }
            }
            2 if !sql.is_empty() => {
                let index = random.below(sql.len());
                sql[index] = random.next_u64() as u8;
            }
            3 => {
                let other = CORPUS[random.below(CORPUS.len())].as_bytes();
                sql.truncate(at);
                sql.extend_from_slice(&other[random.below(other.len())..]);
            }
            _ => {
                let fragment = FRAGMENTS[random.below(FRAGMENTS.len())].as_bytes();
                sql.splice(at..at, fragment.iter().copied());
            }
        }
        sql.truncate(4000);
    }
    sql
}

#[test]
fn listening_outside_loopback_is_refused() {
    let directory = fresh_directory("outside_loopback");
    for address in ["0.0.0.0", "::", "192.168.0.10", "localhost"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pagebase"))
            .args(["servir", "--porta", "4228", "--escuta", address, "--dados"])
            .arg(&directory)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Se o endereço fosse aceito, o servidor ficaria de pé ouvindo fora da máquina.
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{address}");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(message.contains("loopback"), "{address}: {message}");
        assert!(!directory.exists());
    }
}
