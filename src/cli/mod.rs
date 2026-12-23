//! Linha de comando: lê os argumentos e chama o servidor, o banco ou a leitura crua dos arquivos.
//!
//! `servir` e `sql` criam o banco que não existe; `verificar` e `inspecionar` só leem o que já há.
//! Nada aqui usa `println!`: com a saída fechada (`| head`) ele entraria em pânico.

mod inspect;
mod table_output;

use std::ffi::OsString;
use std::io::{self, BufRead, IsTerminal, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pagebase::database::{Database, Session, TransactionStatus};
use pagebase::error::DATABASE_IN_USE;
use pagebase::server;
use pagebase::sql::{is_blank, statement_ends};
use pagebase::storage::{pager, wal};

const USAGE: &str = "uso:
  pagebase servir      --dados DIR [--porta 4220] [--escuta 127.0.0.1]
  pagebase sql         --dados DIR [-c \"SQL\"]
  pagebase verificar   --dados DIR
  pagebase inspecionar --dados DIR [--pagina N] [--wal]";

const HELP_NAMES: [&str; 3] = ["--help", "-h", "help"];

const DEFAULT_PORT: u16 = 4220;

const PROMPT: &str = "pagebase> ";
const CONTINUATION_PROMPT: &str = "     ...> ";
const LEAVE: &str = "sair";

#[derive(Default)]
struct Options {
    directory: Option<PathBuf>,
    port: Option<u16>,
    address: Option<IpAddr>,
    command: Option<String>,
    page: Option<u32>,
    shows_wal: bool,
}

pub fn run() -> Result<(), String> {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    // Só nos dois primeiros lugares: dali em diante pode ser o valor de uma opção.
    let asks_help = arguments
        .iter()
        .take(2)
        .filter_map(|argument| argument.to_str())
        .any(|argument| HELP_NAMES.contains(&argument));
    if asks_help {
        return say(USAGE);
    }
    let mut arguments = arguments.into_iter();
    let command = arguments.next().ok_or(USAGE)?;
    let command = command.to_str().ok_or(USAGE)?;
    let accepted: &[&str] = match command {
        "servir" => &["--dados", "--porta", "--escuta"],
        "sql" => &["--dados", "-c"],
        "verificar" => &["--dados"],
        "inspecionar" => &["--dados", "--pagina", "--wal"],
        _ => return Err(USAGE.to_owned()),
    };
    let options = read_options(arguments, accepted)?;
    let directory = options.directory.ok_or(USAGE)?;
    match command {
        "servir" => serve(
            &directory,
            options.address.unwrap_or(Ipv4Addr::LOCALHOST.into()),
            options.port.unwrap_or(DEFAULT_PORT),
        ),
        "sql" => sql(&directory, options.command),
        "verificar" => verify(&directory),
        _ => {
            require_database(&directory)?;
            inspect::run(&directory, options.page, options.shows_wal)
        }
    }
}

fn read_options(
    mut arguments: impl Iterator<Item = OsString>,
    accepted: &[&str],
) -> Result<Options, String> {
    let mut options = Options::default();
    while let Some(name) = arguments.next() {
        let name = name
            .to_str()
            .filter(|name| accepted.contains(name))
            .ok_or(USAGE)?;
        if name == "--wal" {
            options.shows_wal = true;
            continue;
        }
        let value = arguments.next().ok_or(USAGE)?;
        if name == "--dados" {
            options.directory = Some(PathBuf::from(value));
            continue;
        }
        let value = value.to_str().ok_or(USAGE)?;
        match name {
            "--porta" => {
                let port = value.parse();
                options.port =
                    Some(port.map_err(|_| "a porta precisa ser um número de 0 a 65535")?);
            }
            "--escuta" => options.address = Some(loopback(value)?),
            "--pagina" => {
                options.page = Some(value.parse().map_err(|_| USAGE)?);
            }
            _ => options.command = Some(value.to_owned()),
        }
    }
    Ok(options)
}

/// Sem senha nem TLS, quem alcança a porta lê e escreve tudo.
fn loopback(value: &str) -> Result<IpAddr, String> {
    value
        .parse()
        .ok()
        .filter(IpAddr::is_loopback)
        .ok_or_else(|| {
            format!(
                "--escuta {value} recusado: o pagebase não tem senha nem TLS e só escuta em um endereço de loopback, como 127.0.0.1 ou ::1"
            )
        })
}

fn open(directory: &Path) -> Result<Database, String> {
    let database = Database::open(directory)
        .map_err(|error| format!("não foi possível abrir {}: {error}", directory.display()))?;
    warn_discarded(&database);
    Ok(database)
}

fn warn_discarded(database: &Database) {
    if database.discarded_frames() > 0 {
        warn(&format!(
            "aviso: a recuperação descartou {} quadro(s) do fim de pagebase.wal. Eram do último commit, que não terminou de ser gravado ou foi danificado depois. Confira se a última escrita está no banco.",
            database.discarded_frames()
        ));
    }
}

fn warn(message: &str) {
    let _ = writeln!(io::stderr(), "pagebase: {message}");
}

fn say(message: &str) -> Result<(), String> {
    ignore_closed_output(writeln!(io::stdout(), "{message}"))
        .map_err(|error| format!("falha ao escrever: {error}"))
}

/// Quem fecha a saída (`| head`) já leu o que queria. O resto do trabalho segue: parar um roteiro de
/// `pagebase sql` no meio deixaria instruções sem rodar.
fn ignore_closed_output(written: io::Result<()>) -> io::Result<()> {
    match written {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn serve(directory: &Path, address: IpAddr, port: u16) -> Result<(), String> {
    // A porta vem antes do banco: se ela já está em uso, nada no diretório é tocado.
    let wanted = SocketAddr::new(address, port);
    let listener = TcpListener::bind(wanted)
        .map_err(|error| format!("não foi possível escutar em {wanted}: {error}"))?;
    let bound = listener.local_addr().map_err(|error| error.to_string())?;
    let database = open(directory)?;
    // Sem ninguém lendo a saída o servidor atende do mesmo jeito.
    let _ = say(&format!("pagebase escutando em {bound}"));
    server::serve(&listener, Arc::new(database))
}

/// Um diretório errado não pode virar um banco vazio que passa na conferência.
fn require_database(directory: &Path) -> Result<(), String> {
    let has_data = directory.join(pager::DATABASE_FILE).is_file();
    let has_frames = std::fs::metadata(directory.join(pager::WAL_FILE))
        .is_ok_and(|metadata| metadata.len() > wal::HEADER_SIZE as u64);
    if has_data || has_frames {
        return Ok(());
    }
    Err(format!(
        "não há banco do pagebase em {}",
        directory.display()
    ))
}

fn verify(directory: &Path) -> Result<(), String> {
    require_database(directory)?;
    let database = Database::open(directory).map_err(|error| {
        if error.code == DATABASE_IN_USE {
            return "outro processo do pagebase está usando este diretório: feche-o antes de verificar".to_owned();
        }
        format!("não foi possível abrir {}: {error}", directory.display())
    })?;
    warn_discarded(&database);
    database
        .verify()
        .map_err(|error| format!("o banco está corrompido: {error}"))?;
    say(&format!("banco íntegro: {}", directory.display()))
}

/// Com `-c`, o texto é uma mensagem só, como no `psql`. Sem ele, cada instrução da entrada padrão
/// roda quando o `;` dela chega.
fn sql(directory: &Path, command: Option<String>) -> Result<(), String> {
    let database = open(directory)?;
    let mut session = database.session();
    let mut outcome = match command {
        Some(command) => execute(&mut session, &command),
        None => execute_input(&database, &mut session, directory),
    };
    if session.status() != TransactionStatus::Idle {
        warn("a entrada terminou com uma transação aberta, que foi desfeita");
        outcome = outcome.and(Err("nada da transação aberta foi gravado".to_owned()));
    }
    outcome
}

fn execute(session: &mut Session, sql: &str) -> Result<(), String> {
    let response = session.execute(sql);
    let mut output = io::stdout().lock();
    let written = response
        .outcomes
        .iter()
        .try_for_each(|outcome| table_output::write_outcome(&mut output, outcome))
        .and_then(|()| output.flush());
    ignore_closed_output(written).map_err(|error| format!("falha ao escrever: {error}"))?;
    match response.error {
        Some(error) => Err(error.to_string()),
        None => Ok(()),
    }
}

/// Em um terminal, há prompt, um erro não encerra a conversa e o que ficou sem `;` não roda. Vindo de
/// arquivo ou de outro programa, o primeiro erro pára tudo: a instrução seguinte pode contar com a que
/// falhou.
fn execute_input(
    database: &Database,
    session: &mut Session,
    directory: &Path,
) -> Result<(), String> {
    let mut input = io::stdin().lock();
    let is_interactive = input.is_terminal();
    // Com a saída em um arquivo, o prompt iria parar no meio do resultado.
    let shows_prompt = is_interactive && io::stdout().is_terminal();
    let mut pending = String::new();
    let mut run = |sql: &str| match execute(session, sql) {
        Err(message) if is_interactive && database.failure().is_none() => {
            warn(&message);
            Ok(())
        }
        result => result,
    };
    if shows_prompt {
        say(&format!(
            "pagebase {} em {}. Cada instrução termina com ;. Para fechar: {LEAVE} ou Ctrl+D.",
            env!("CARGO_PKG_VERSION"),
            directory.display()
        ))?;
    }
    loop {
        let is_continuation = !pending.trim().is_empty();
        if shows_prompt {
            prompt(is_continuation)?;
        }
        let start = pending.len();
        let read = input
            .read_line(&mut pending)
            .map_err(|error| format!("falha ao ler a entrada: {error}"))?;
        if read == 0 {
            break;
        }
        if is_interactive && !is_continuation && is_leave(&pending[start..]) {
            return Ok(());
        }
        if pending[start..].contains(';') {
            // ponytail: um literal de muitas linhas com `;` é relido a cada linha dele.
            let mut done = 0;
            for end in statement_ends(&pending) {
                run(&pending[done..end])?;
                done = end;
            }
            pending.drain(..done);
        }
        // Um comentário depois do `;` não é começo de instrução: guardado, engoliria o `sair` seguinte.
        if is_interactive && is_blank(&pending) {
            pending.clear();
        }
    }
    if !is_interactive {
        // A última instrução pode vir sem `;`.
        return run(&pending);
    }
    if shows_prompt {
        say("")?;
    }
    if !pending.trim().is_empty() {
        warn("a última instrução não terminou com ; e não rodou");
    }
    Ok(())
}

/// A abertura diz que tudo termina com `;`, então `sair;` também vale.
fn is_leave(line: &str) -> bool {
    line.trim()
        .trim_end_matches(';')
        .trim_end()
        .eq_ignore_ascii_case(LEAVE)
}

fn prompt(is_continuation: bool) -> Result<(), String> {
    let text = if is_continuation {
        CONTINUATION_PROMPT
    } else {
        PROMPT
    };
    let mut output = io::stdout();
    write!(output, "{text}")
        .and_then(|()| output.flush())
        .map_err(|error| format!("falha ao escrever: {error}"))
}
