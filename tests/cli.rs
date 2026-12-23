//! A linha de comando: `sql`, `verificar` e `inspecionar`, sobre o binário de verdade.

mod common;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{Server, fresh_directory, query, server_stderr};

fn pagebase(arguments: &[&str], directory: &Path, input: &str) -> Output {
    pagebase_writing_to(Stdio::piped(), arguments, directory, input)
}

/// Como `comando | head` depois que o `head` já saiu: ninguém lê a saída padrão.
fn pagebase_with_closed_output(arguments: &[&str], directory: &Path, input: &str) -> Output {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    pagebase_writing_to(writer.into(), arguments, directory, input)
}

fn pagebase_writing_to(stdout: Stdio, arguments: &[&str], directory: &Path, input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pagebase"))
        .args(arguments)
        .arg("--dados")
        .arg(directory)
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Um comando que recusa os argumentos sai sem ler a entrada.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A saída padrão de um comando que tem de dar certo.
fn succeeds(arguments: &[&str], directory: &Path, input: &str) -> String {
    let output = pagebase(arguments, directory, input);
    assert!(output.status.success(), "{}", text(&output.stderr));
    text(&output.stdout)
}

/// A mensagem de um comando que tem de sair com 1.
fn fails(arguments: &[&str], directory: &Path, input: &str) -> String {
    let output = pagebase(arguments, directory, input);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stdout));
    text(&output.stderr)
}

/// O número que `inspecionar --wal` dá em `quadros: N`.
fn wal_frames(directory: &Path) -> u64 {
    let output = succeeds(&["inspecionar", "--wal"], directory, "");
    let line = output
        .lines()
        .find_map(|line| line.strip_prefix("quadros: "))
        .unwrap_or_else(|| panic!("sem a contagem: {output}"));
    line.parse().unwrap()
}

#[test]
fn sql_runs_one_command_and_shows_an_aligned_table() {
    let directory = fresh_directory("cli_command");
    let output = succeeds(
        &[
            "sql",
            "-c",
            "CREATE TABLE t (id INTEGER, nome TEXT); INSERT INTO t VALUES (1, 'Macapá'), (200, NULL); SELECT * FROM t",
        ],
        &directory,
        "",
    );
    assert_eq!(
        output,
        "CREATE TABLE\nINSERT 0 2\n id  |  nome\n-----+--------\n   1 | Macapá\n 200 | NULL\n(2 linhas)\n"
    );

    let message = fails(&["sql", "-c", "SELECT * FROM nada"], &directory, "");
    assert!(message.contains("42P01"), "{message}");
}

#[test]
fn sql_reads_statements_from_standard_input() {
    let directory = fresh_directory("cli_input");
    let output = succeeds(
        &["sql"],
        &directory,
        "-- comentário; com ponto e vírgula\nCREATE TABLE t (x TEXT);\nINSERT INTO t VALUES ('a;\nb'); INSERT INTO t\n  VALUES ('c');\nSELECT x FROM t",
    );
    assert_eq!(
        output,
        "CREATE TABLE\nINSERT 0 1\nINSERT 0 1\n   x\n-------\n a;\\nb\n c\n(2 linhas)\n"
    );

    // Fora de um terminal, o primeiro erro pára o roteiro: seguir poderia apagar o que ia ser copiado.
    let message = fails(
        &["sql"],
        &directory,
        "INSERT INTO t VALUES (1abc);\nDROP TABLE t;\n",
    );
    assert!(message.contains("42601"), "{message}");
    let message = fails(&["sql"], &directory, "SELECT 'sem fim;\n");
    assert!(message.contains("42601"), "{message}");

    let message = fails(&["sql"], &directory, "BEGIN;\nDELETE FROM t;\n");
    assert!(message.contains("desfeita"), "{message}");
    let output = succeeds(
        &["sql", "-c", "SELECT x FROM t WHERE x = 'c'"],
        &directory,
        "",
    );
    assert!(output.contains("(1 linha)"), "{output}");
}

/// Roda o comando em um pseudoterminal e digita uma linha da entrada padrão a cada prompt.
const TYPIST: &str = r#"
import os, pty, select, sys
lines = sys.stdin.read().split("\n")
pid, terminal = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], sys.argv[1:])
output = b""
while True:
    if not select.select([terminal], [], [], 20)[0]:
        os.kill(pid, 9)
        sys.exit("parou de responder: " + output.decode())
    try:
        data = os.read(terminal, 4096)
    except OSError:
        break
    if not data:
        break
    output += data
    if output.endswith(b"> ") and lines:
        line = lines.pop(0).encode()
        os.write(terminal, line if line == b"\x04" else line + b"\n")
sys.stdout.buffer.write(output.replace(b"\r\n", b"\n"))
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#;

fn typed_in_a_terminal(directory: &Path, input: &str) -> Output {
    let mut child = Command::new("python3")
        .args(["-c", TYPIST, env!("CARGO_BIN_EXE_pagebase")])
        .args(["sql", "--dados"])
        .arg(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("o teste do prompt precisa do python3");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

#[test]
fn sql_in_a_terminal_shows_prompts_and_leaves_with_sair() {
    let directory = fresh_directory("cli_prompt");
    let output = typed_in_a_terminal(
        &directory,
        "CREATE TABLE t (id INTEGER);\n\nINSERT INTO t\nVALUES (1); SELECT x;\nSELECT id FROM t;\n sair",
    );
    let shown = text(&output.stdout);
    assert!(output.status.success(), "{shown}{}", text(&output.stderr));
    let (opening, session) = shown.split_once('\n').unwrap();
    assert!(opening.starts_with("pagebase "), "{opening}");
    assert!(opening.contains("cli_prompt") && opening.contains("sair"));
    assert_eq!(
        session,
        "pagebase> CREATE TABLE t (id INTEGER);\nCREATE TABLE\n\
         pagebase> \n\
         pagebase> INSERT INTO t\n     ...> VALUES (1); SELECT x;\nINSERT 0 1\n\
         pagebase: a coluna \"x\" não existe (42703)\n\
         pagebase> SELECT id FROM t;\n id\n----\n  1\n(1 linha)\n\
         pagebase>  sair\n"
    );
}

#[test]
fn a_comment_after_the_statement_does_not_hold_the_prompt() {
    let directory = fresh_directory("cli_comment");
    let output = typed_in_a_terminal(
        &directory,
        "CREATE TABLE t (id INTEGER); -- fim\n-- oi\n/* a\nb */\nSAIR;",
    );
    let shown = text(&output.stdout);
    assert!(output.status.success(), "{shown}{}", text(&output.stderr));
    assert_eq!(
        shown.split_once('\n').unwrap().1,
        "pagebase> CREATE TABLE t (id INTEGER); -- fim\nCREATE TABLE\n\
         pagebase> -- oi\n\
         pagebase> /* a\n     ...> b */\n\
         pagebase> SAIR;\n"
    );
}

#[test]
fn control_d_leaves_the_terminal_without_running_what_was_not_finished() {
    let directory = fresh_directory("cli_control_d");
    let output = typed_in_a_terminal(
        &directory,
        "CREATE TABLE t (id INTEGER);\nDROP TABLE t\n\u{4}",
    );
    let shown = text(&output.stdout);
    assert!(output.status.success(), "{shown}");
    assert!(shown.contains("não terminou com ;"), "{shown}");
    assert!(shown.ends_with('\n'), "{shown}");
    assert!(!shown.contains("DROP TABLE\n"), "{shown}");

    // Vindo de um arquivo ou de outro programa: nem abertura, nem prompt, e `sair` é só mais um SQL.
    assert_eq!(
        succeeds(&["sql"], &directory, "DROP TABLE t"),
        "DROP TABLE\n"
    );
    let message = fails(&["sql"], &directory, "sair\n");
    assert!(message.contains("0A000"), "{message}");
}

#[test]
fn sql_and_check_refuse_while_the_server_is_up() {
    let directory = fresh_directory("cli_locked");
    let server = Server::start(&directory);
    server
        .connect()
        .batch_execute("CREATE TABLE t (id INTEGER)")
        .unwrap();

    let message = fails(&["verificar"], &directory, "");
    assert!(message.contains("feche-o antes de verificar"), "{message}");
    assert_eq!(message.matches("outro processo").count(), 1, "{message}");
    let message = fails(&["sql", "-c", "SELECT 1"], &directory, "");
    assert!(message.contains("outro processo"), "{message}");

    server.kill();
    let output = succeeds(&["verificar"], &directory, "");
    assert!(output.contains("banco íntegro"), "{output}");
}

#[test]
fn inspect_shows_wal_frames_until_the_server_comes_back() {
    let directory = fresh_directory("cli_inspect");
    let server = Server::start(&directory);
    server
        .connect()
        .batch_execute("CREATE TABLE t (id INTEGER, nome TEXT); INSERT INTO t VALUES (7, 'sete')")
        .unwrap();

    let with_server = wal_frames(&directory);
    assert!(with_server > 0);
    server.kill();
    assert_eq!(wal_frames(&directory), with_server);
    let output = succeeds(&["inspecionar", "--wal"], &directory, "");
    assert!(
        output.contains("PAGEBWAL") && output.contains("íntegro"),
        "{output}"
    );

    // A página da tabela ainda só tem a imagem nova no WAL.
    let output = succeeds(&["inspecionar", "--pagina", "2"], &directory, "");
    assert!(output.contains("imagem mais nova"), "{output}");

    let server = Server::start(&directory);
    assert_eq!(wal_frames(&directory), 0);
    let output = succeeds(&["inspecionar"], &directory, "");
    for field in [
        "PAGEBASE",
        "versão do formato: 1",
        "total de páginas: 3",
        "raiz do catálogo: 1",
        "crc: confere",
    ] {
        assert!(output.contains(field), "falta {field}: {output}");
    }
    let output = succeeds(&["inspecionar", "--pagina", "2"], &directory, "");
    for field in ["nó folha", "células: 1", "(7, 'sete')"] {
        assert!(output.contains(field), "falta {field}: {output}");
    }
    let message = fails(&["inspecionar", "--pagina", "99"], &directory, "");
    assert!(message.contains("99"), "{message}");
    drop(server);
}

#[test]
fn check_exits_with_1_on_damage_in_the_middle_of_the_wal() {
    let directory = fresh_directory("cli_damaged_wal");
    let server = Server::start(&directory);
    let mut client = server.connect();
    client.batch_execute("CREATE TABLE t (id INTEGER)").unwrap();
    client.batch_execute("INSERT INTO t VALUES (1)").unwrap();
    server.kill();
    let wal = directory.join("pagebase.wal");
    let mut bytes = std::fs::read(&wal).unwrap();
    bytes[100] ^= 1;
    std::fs::write(&wal, &bytes).unwrap();

    let message = fails(&["verificar"], &directory, "");
    assert!(message.contains("XX001"), "{message}");
    assert!(std::fs::read(&wal).unwrap() == bytes, "o WAL foi alterado");
    // `inspecionar` serve justamente para olhar um WAL que não abre.
    let output = succeeds(&["inspecionar", "--wal"], &directory, "");
    assert!(output.contains("crc não confere"), "{output}");
}

#[test]
fn check_exits_with_1_on_a_damaged_data_file() {
    let directory = fresh_directory("cli_damaged_data");
    succeeds(
        &[
            "sql",
            "-c",
            "CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (1)",
        ],
        &directory,
        "",
    );
    // A primeira conferência também leva as páginas do WAL para o arquivo de dados.
    succeeds(&["verificar"], &directory, "");
    let data = directory.join("pagebase.db");
    let mut bytes = std::fs::read(&data).unwrap();
    bytes[4096 + 4000] ^= 1;
    std::fs::write(&data, &bytes).unwrap();

    let message = fails(&["verificar"], &directory, "");
    assert!(message.contains("XX001"), "{message}");
    let output = succeeds(&["inspecionar", "--pagina", "1"], &directory, "");
    assert!(output.contains("crc: não confere"), "{output}");
}

#[test]
fn torn_tail_is_warned_on_stderr() {
    let directory = fresh_directory("cli_torn_tail");
    let tear = || {
        OpenOptions::new()
            .append(true)
            .open(directory.join("pagebase.wal"))
            .unwrap()
            .write_all(&[0xAB; 5000])
            .unwrap();
    };
    let server = Server::start(&directory);
    server
        .connect()
        .batch_execute("CREATE TABLE t (id INTEGER); INSERT INTO t VALUES (7)")
        .unwrap();
    server.kill();
    tear();

    let server = Server::start(&directory);
    assert!(server_stderr(&directory).contains("descartou 2 quadro(s)"));
    assert_eq!(
        query(&mut server.connect(), "SELECT * FROM t"),
        [[Some("7".to_owned())]]
    );
    server.kill();
    tear();
    let output = pagebase(&["verificar"], &directory, "");
    assert!(output.status.success());
    assert!(text(&output.stderr).contains("descartou 2 quadro(s)"));
}

#[test]
fn commands_that_only_read_do_not_create_a_database() {
    let directory = fresh_directory("cli_missing");
    for command in ["verificar", "inspecionar"] {
        let message = fails(&[command], &directory, "");
        assert!(message.contains("não há banco"), "{message}");
        assert!(!directory.exists());
    }
}

#[test]
fn unknown_options_are_refused_with_the_usage() {
    let directory = fresh_directory("cli_usage");
    for arguments in [
        &["apagar"][..],
        &["verificar", "--porta", "4221"],
        &["servir", "--porta", "70000"],
        &["sql", "-c"],
        &["inspecionar", "--pagina", "-1"],
    ] {
        let message = fails(arguments, &directory, "");
        assert!(message.contains("pagebase"), "{arguments:?}: {message}");
        assert!(!directory.exists(), "{arguments:?}");
    }
}

#[test]
fn help_is_not_an_error() {
    let directory = fresh_directory("cli_help");
    for arguments in [&["--help"][..], &["-h"], &["help"], &["servir", "--help"]] {
        let output = succeeds(arguments, &directory, "");
        assert!(output.contains("pagebase verificar"), "{arguments:?}");
        assert!(!directory.exists(), "{arguments:?}");
    }
    // Aqui `--help` é o texto de `-c`: um comentário de SQL.
    assert_eq!(succeeds(&["sql", "-c", "--help"], &directory, ""), "");
}

#[test]
fn closed_output_is_not_an_error_and_loses_no_statement() {
    let directory = fresh_directory("cli_closed_output");
    let script =
        "CREATE TABLE t (id INTEGER);\nINSERT INTO t VALUES (1);\nINSERT INTO t VALUES (2);\n";
    for (arguments, input) in [
        (&["sql"][..], script),
        (&["inspecionar"], ""),
        (&["inspecionar", "--wal"], ""),
        (&["verificar"], ""),
        (&["--help"], ""),
    ] {
        let output = pagebase_with_closed_output(arguments, &directory, input);
        let message = text(&output.stderr);
        assert!(output.status.success(), "{arguments:?}: {message}");
        assert_eq!(message, "", "{arguments:?}");
    }
    let output = succeeds(&["sql", "-c", "SELECT id FROM t"], &directory, "");
    assert!(output.contains("(2 linhas)"), "{output}");

    // O erro do banco continua aparecendo.
    let output = pagebase_with_closed_output(&["sql", "-c", "SELECT 1; SELECT x"], &directory, "");
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("42703"));
}
