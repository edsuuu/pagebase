//! Uma conexão, do início ao fim: apresentação e depois uma consulta simples por vez.
//!
//! O cliente só recebe `CommandComplete` depois que `Session::execute` voltou. Fora de `BEGIN`, isso é
//! depois que o commit está no disco. A sessão vive nesta função: quando a conexão cai, a transação
//! aberta é desfeita com ela.
//!
//! O protocolo estendido é recusado com `0A000`, e o que vem depois é ignorado até o `Sync`, como o
//! PostgreSQL faz depois de um erro. Toda mensagem recusada dentro de transação a aborta: confirmar
//! sem a instrução que não rodou perderia a escrita sem o cliente saber.

use std::io::{self, BufReader, BufWriter, ErrorKind, Read, Result, Write};
use std::net::TcpStream;
use std::process;
use std::time::{Duration, Instant};

use super::messages;
use crate::database::{Database, Outcome, OutputColumn, Session};
use crate::error::{NOT_SUPPORTED, PROTOCOL_VIOLATION, TOO_MANY_CONNECTIONS};
use crate::value::{Type, Value};

const PROTOCOL_3_0: u32 = 196_608;
const CANCEL_REQUEST: u32 = 80_877_102;
const SSL_REQUEST: u32 = 80_877_103;
const GSS_REQUEST: u32 = 80_877_104;

/// Prazo para a apresentação inteira.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
/// Quanto de uma mensagem recusada ainda é lido antes de fechar.
const DRAIN_LIMIT: u64 = 64 * 1024 * 1024;

/// Leitura com hora para acabar. O prazo do soquete sozinho recomeça a cada byte recebido.
struct Deadline<'a> {
    stream: &'a TcpStream,
    end: Instant,
}

impl<'a> Deadline<'a> {
    fn after(stream: &'a TcpStream, duration: Duration) -> Deadline<'a> {
        Deadline {
            stream,
            end: Instant::now() + duration,
        }
    }
}

impl Read for Deadline<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buffer)
    }
}

/// `is_full` diz que não há vaga: a conexão só ouve o motivo.
pub fn handle(stream: TcpStream, database: &Database, is_full: bool) -> Result<()> {
    stream.set_nodelay(true)?;
    let mut output = BufWriter::new(stream.try_clone()?);

    let mut startup = Deadline::after(&stream, STARTUP_TIMEOUT);
    if !start(&mut startup, &mut output)? {
        return output.flush();
    }
    if is_full {
        messages::write_error(
            &mut output,
            "FATAL",
            TOO_MANY_CONNECTIONS,
            "o servidor já atende o máximo de conexões",
        )?;
        return output.flush();
    }
    greet(&mut output)?;
    stream.set_read_timeout(None)?;
    converse(BufReader::new(stream), output, database)
}

fn converse(
    mut input: BufReader<TcpStream>,
    mut output: BufWriter<TcpStream>,
    database: &Database,
) -> Result<()> {
    let mut session = database.session();
    send_ready(&mut output, &session)?;
    // Depois de um erro no protocolo estendido, tudo até o `Sync` é ignorado.
    let mut is_skipping = false;
    loop {
        if database.failure().is_some() {
            return wait_for_client(&mut input);
        }
        let kind = messages::read_u8(&mut input)?;
        let body = match messages::read_body(&mut input) {
            Ok(body) => body,
            Err(error) if error.kind() == ErrorKind::InvalidData => {
                return refuse_size(&input, &mut output, &error.to_string());
            }
            Err(error) => return Err(error),
        };
        match kind {
            b'X' => return Ok(()),
            b'S' => is_skipping = false,
            _ if is_skipping => continue,
            b'Q' => answer(&mut output, &mut session, &body)?,
            // `Flush`: não há nada guardado para mandar.
            b'H' => continue,
            b'P' | b'B' | b'D' | b'E' | b'C' => {
                refuse(&mut output, &mut session, NOT_SUPPORTED, SIMPLE_QUERY_ONLY)?;
                output.flush()?;
                is_skipping = true;
                continue;
            }
            b'F' => refuse(&mut output, &mut session, NOT_SUPPORTED, SIMPLE_QUERY_ONLY)?,
            _ => {
                messages::write_error(&mut output, "FATAL", NOT_SUPPORTED, SIMPLE_QUERY_ONLY)?;
                return output.flush();
            }
        }
        send_ready(&mut output, &session)?;
    }
}

const SIMPLE_QUERY_ONLY: &str = "só o protocolo de consulta simples é aceito";

fn send_ready(output: &mut impl Write, session: &Session) -> Result<()> {
    messages::write_ready(output, session.status())?;
    output.flush()
}

/// Erro em uma mensagem que nem chegou a ser SQL.
fn refuse(output: &mut impl Write, session: &mut Session, code: &str, message: &str) -> Result<()> {
    session.abort().map_err(io::Error::other)?;
    messages::write_error(output, "ERROR", code, message)
}

/// Diz o motivo e lê o que o cliente ainda está mandando: fechar com bytes por ler reinicia a
/// conexão, e o erro se perderia.
fn refuse_size(input: &BufReader<TcpStream>, output: &mut impl Write, message: &str) -> Result<()> {
    messages::write_error(output, "FATAL", PROTOCOL_VIOLATION, message)?;
    output.flush()?;
    let rest = Deadline::after(input.get_ref(), Duration::from_secs(1));
    let _ = io::copy(&mut rest.take(DRAIN_LIMIT), &mut io::sink());
    Ok(())
}

/// O processo vai terminar. Há cliente que descarta a resposta já entregue quando vê a conexão
/// fechar, e o erro do commit não pode se perder: espera ele falar ou sair, por no máximo um segundo.
fn wait_for_client(input: &mut BufReader<TcpStream>) -> Result<()> {
    input
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(1)))?;
    let _ = messages::read_u8(input);
    Ok(())
}

/// Recusa a cifra e espera o `StartupMessage`. Devolve `false` quando não há sessão para atender.
fn start(input: &mut impl Read, output: &mut impl Write) -> Result<bool> {
    loop {
        let body = messages::read_body(input)?;
        let code = body
            .first_chunk()
            .map_or(0, |code| u32::from_be_bytes(*code));
        match code {
            SSL_REQUEST | GSS_REQUEST => {
                output.write_all(b"N")?;
                output.flush()?;
            }
            CANCEL_REQUEST => return Ok(false),
            PROTOCOL_3_0 => return Ok(true),
            _ => {
                messages::write_error(
                    output,
                    "FATAL",
                    NOT_SUPPORTED,
                    "só a versão 3.0 do protocolo PostgreSQL é aceita",
                )?;
                return Ok(false);
            }
        }
    }
}

/// Usuário e banco são aceitos sem conferência: o servidor só escuta em loopback.
fn greet(output: &mut impl Write) -> Result<()> {
    messages::write_authentication_ok(output)?;
    let server_version = concat!("18.0 (jatoba-db ", env!("CARGO_PKG_VERSION"), ")");
    for (name, value) in [
        ("server_version", server_version),
        ("server_encoding", "UTF8"),
        ("client_encoding", "UTF8"),
        ("DateStyle", "ISO, MDY"),
        ("integer_datetimes", "on"),
        ("standard_conforming_strings", "on"),
    ] {
        messages::write_parameter(output, name, value)?;
    }
    messages::write_backend_key(output, process::id())
}

fn answer(output: &mut impl Write, session: &mut Session, body: &[u8]) -> Result<()> {
    let sql = body
        .strip_suffix(&[0])
        .filter(|text| !text.contains(&0))
        .and_then(|text| str::from_utf8(text).ok());
    let Some(sql) = sql else {
        return refuse(
            output,
            session,
            PROTOCOL_VIOLATION,
            "a consulta precisa ser texto UTF-8 terminado em zero",
        );
    };
    let response = session.execute(sql);
    if response.outcomes.is_empty() && response.error.is_none() {
        return messages::write_empty_query(output);
    }
    for outcome in response.outcomes {
        let tag = outcome.tag();
        match outcome {
            Outcome::Selected { columns, rows } => write_rows(output, &columns, &rows)?,
            Outcome::Explained(steps) => {
                let column = OutputColumn {
                    name: "plano".to_owned(),
                    column_type: Type::Text,
                };
                let rows: Vec<_> = steps
                    .into_iter()
                    .map(|step| vec![Value::Text(step)])
                    .collect();
                write_rows(output, &[column], &rows)?;
            }
            _ => {}
        }
        messages::write_command_complete(output, &tag)?;
    }
    match response.error {
        Some(error) => messages::write_error(output, "ERROR", error.code, &error.message),
        None => Ok(()),
    }
}

fn write_rows(
    output: &mut impl Write,
    columns: &[OutputColumn],
    rows: &[Vec<Value>],
) -> Result<()> {
    messages::write_row_description(output, columns)?;
    for row in rows {
        messages::write_data_row(output, row)?;
    }
    Ok(())
}
