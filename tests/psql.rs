//! O `psql` de verdade, como a pessoa o usa: `-c` com várias instruções e `-f` com um arquivo.
//!
//! Procura o binário em `PAGEBASE_PSQL`, no `PATH` e no diretório do Homebrew. Sem `psql`, avisa e
//! passa; com `PAGEBASE_REQUIRE_PSQL=1`, falha. O Tab do modo interativo pede um terminal e é
//! conferido à parte.

mod common;

use std::env;
use std::path::PathBuf;
use std::process::{Command, Output};

use common::{Server, fresh_directory};

fn find_psql() -> Option<PathBuf> {
    if let Some(path) = env::var_os("PAGEBASE_PSQL") {
        return Some(PathBuf::from(path));
    }
    let path = env::var_os("PATH").unwrap_or_default();
    let found = env::split_paths(&path)
        .chain([PathBuf::from("/opt/homebrew/opt/libpq/bin")])
        .map(|directory| directory.join("psql"))
        .find(|candidate| candidate.is_file());
    if found.is_none() {
        assert!(
            env::var_os("PAGEBASE_REQUIRE_PSQL").is_none_or(|value| value != "1"),
            "PAGEBASE_REQUIRE_PSQL=1 e não há psql"
        );
        eprintln!("aviso: não há psql nesta máquina; o teste não conferiu nada");
    }
    found
}

fn run(psql: &PathBuf, server: &Server, arguments: &[&str]) -> Output {
    Command::new(psql)
        .args(["-X", "-h", "127.0.0.1", "-U", "teste", "-d", "teste", "-p"])
        .arg(server.port().to_string())
        .args(["--pset", "null=NULL"])
        .args(arguments)
        .env("LC_ALL", "C")
        .env("PGCLIENTENCODING", "UTF8")
        .env("PGCONNECT_TIMEOUT", "10")
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn command_with_several_statements_prints_aligned_tables_and_counts() {
    let Some(psql) = find_psql() else { return };
    let server = Server::start(&fresh_directory("psql_command"));
    let output = run(
        &psql,
        &server,
        &[
            "-c",
            "CREATE TABLE clientes (id INTEGER PRIMARY KEY, nome TEXT);
             INSERT INTO clientes VALUES (1, 'Macapá'), (200, NULL);
             UPDATE clientes SET nome = 'b' WHERE id = 200;
             SELECT * FROM clientes",
        ],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "CREATE TABLE\nINSERT 0 2\nUPDATE 1\n id  |  nome  \n-----+--------\n   1 | Macapá\n 200 | b\n(2 rows)\n\n"
    );

    let output = run(
        &psql,
        &server,
        &["-v", "VERBOSITY=verbose", "-c", "SELECT * FROM nada"],
    );
    assert_eq!(output.status.code(), Some(1));
    let message = text(&output.stderr);
    assert!(
        message.contains("ERROR:  42P01: a tabela \"nada\" não existe"),
        "{message}"
    );
}

#[test]
fn script_file_shows_errors_with_sqlstate_and_survives_backslash_dt() {
    let Some(psql) = find_psql() else { return };
    let directory = fresh_directory("psql_script");
    let server = Server::start(&directory);
    let script = directory.with_extension("sql");
    std::fs::write(
        &script,
        "CREATE TABLE t (id INTEGER PRIMARY KEY);\n\
         BEGIN;\n\
         INSERT INTO t VALUES (1);\n\
         \\dt\n\
         INSERT INTO t VALUES (2);\n\
         COMMIT;\n\
         SELECT id, NULL FROM t ORDER BY id;\n\
         INSERT INTO t VALUES (1);\n\
         SELECT 'não roda';\n",
    )
    .unwrap();
    let script = script.to_str().unwrap();

    let output = run(
        &psql,
        &server,
        &[
            "-v",
            "ON_ERROR_STOP=0",
            "-v",
            "VERBOSITY=verbose",
            "-f",
            script,
        ],
    );
    let (stdout, stderr) = (text(&output.stdout), text(&output.stderr));
    assert!(
        stdout.contains(" id | ?column? \n----+----------\n  1 | NULL\n  2 | NULL\n(2 rows)\n"),
        "{stdout}{stderr}"
    );
    assert!(stderr.contains("ERROR:  0A000: "), "{stderr}");
    assert!(stderr.contains("ERROR:  23505: "), "{stderr}");

    // Com ON_ERROR_STOP, o `psql` sai diferente de zero no primeiro erro.
    let output = run(&psql, &server, &["-v", "ON_ERROR_STOP=1", "-f", script]);
    assert_eq!(output.status.code(), Some(3), "{}", text(&output.stderr));
    assert!(!text(&output.stdout).contains("não roda"));
}
