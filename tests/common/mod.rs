//! Sobe e derruba o binário de verdade para os testes que falam pela rede.
// Cada arquivo de teste usa uma parte.
#![allow(dead_code)]

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use postgres::{Client, NoTls, SimpleQueryMessage};

const PORTS: std::ops::RangeInclusive<u16> = 4221..=4229;

pub struct Server {
    child: Child,
    port: u16,
}

impl Server {
    pub fn start(directory: &Path) -> Server {
        Server::launch(directory, || Command::new(env!("CARGO_BIN_EXE_pagebase")))
    }

    /// Sobe o servidor sem poder passar de `blocks` blocos de 512 bytes ou 1 KiB por arquivo. Escrever
    /// além disso falha como em um disco cheio.
    pub fn start_with_file_limit(directory: &Path, blocks: u32) -> Server {
        Server::launch(directory, || {
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", "trap '' XFSZ; ulimit -f \"$0\"; exec \"$@\""])
                .arg(blocks.to_string())
                .arg(env!("CARGO_BIN_EXE_pagebase"));
            command
        })
    }

    fn launch(directory: &Path, command: impl Fn() -> Command) -> Server {
        for port in PORTS {
            let mut child = command()
                .args(["servir", "--porta", &port.to_string(), "--dados"])
                .arg(directory)
                .stdout(Stdio::piped())
                .stderr(File::create(stderr_path(directory)).unwrap())
                .spawn()
                .unwrap();
            let mut first_line = String::new();
            BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut first_line)
                .unwrap();
            if first_line.contains("escutando") {
                return Server { child, port };
            }
            child.wait().unwrap();
        }
        panic!("o servidor não subiu: {}", server_stderr(directory));
    }

    pub fn wait_for_exit(mut self) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("o servidor continuou de pé");
    }

    /// O mesmo processo que subiu continua de pé.
    pub fn is_running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn connect(&self) -> Client {
        let settings = format!("host=127.0.0.1 port={} user=teste", self.port);
        Client::connect(&settings, NoTls).unwrap()
    }

    /// `Child::kill` manda SIGKILL no Unix: o processo não tem chance de arrumar nada.
    pub fn kill(mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Sobe um servidor que tem de se recusar a abrir o diretório e devolve o que ele disse.
pub fn refused_start(directory: &Path) -> String {
    for port in PORTS {
        let child = Command::new(env!("CARGO_BIN_EXE_pagebase"))
            .args(["servir", "--porta", &port.to_string(), "--dados"])
            .arg(directory)
            .stdout(Stdio::null())
            .stderr(File::create(stderr_path(directory)).unwrap())
            .spawn()
            .unwrap();
        let status = Server { child, port }.wait_for_exit();
        assert_eq!(status.code(), Some(1));
        let message = server_stderr(directory);
        if !message.contains("não foi possível escutar") {
            return message;
        }
    }
    panic!("nenhuma porta livre de 4221 a 4229");
}

fn stderr_path(directory: &Path) -> PathBuf {
    directory.with_extension("stderr")
}

/// O stderr do último servidor que `Server` subiu neste diretório.
pub fn server_stderr(directory: &Path) -> String {
    std::fs::read_to_string(stderr_path(directory)).unwrap()
}

pub fn fresh_directory(name: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    if directory.exists() {
        std::fs::remove_dir_all(&directory).unwrap();
    }
    directory
}

pub fn query(client: &mut Client, sql: &str) -> Vec<Vec<Option<String>>> {
    let messages = client.simple_query(sql).unwrap();
    let mut rows = Vec::new();
    for message in messages {
        if let SimpleQueryMessage::Row(row) = message {
            rows.push(
                (0..row.len())
                    .map(|index| row.get(index).map(str::to_owned))
                    .collect(),
            );
        }
    }
    rows
}

/// Fala o protocolo byte a byte, para ver o que a crate `postgres` esconde.
pub struct RawClient(pub TcpStream);

pub type Answer = Vec<(u8, Vec<u8>)>;

impl RawClient {
    /// Conexão aberta, ainda sem a apresentação.
    pub fn open(server: &Server) -> RawClient {
        let stream = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        RawClient(stream)
    }

    pub fn connect(server: &Server) -> RawClient {
        let mut client = RawClient::open(server);
        let answer = client.start();
        assert_eq!(answer.last(), Some(&(b'Z', b"I".to_vec())));
        client
    }

    pub fn start(&mut self) -> Answer {
        let body = b"\0\x03\0\0user\0teste\0\0";
        let length = (body.len() + 4) as u32;
        self.0.write_all(&length.to_be_bytes()).unwrap();
        self.0.write_all(body).unwrap();
        self.read_answer()
    }

    pub fn send(&mut self, kind: u8, body: &[u8]) {
        let length = (body.len() + 4) as u32;
        let mut message = vec![kind];
        message.extend_from_slice(&length.to_be_bytes());
        message.extend_from_slice(body);
        self.0.write_all(&message).unwrap();
    }

    /// As mensagens da resposta, até o `ReadyForQuery`.
    pub fn ask(&mut self, sql: &str) -> Answer {
        self.send(b'Q', format!("{sql}\0").as_bytes());
        self.read_answer()
    }

    /// `None` quando o servidor fechou a conexão.
    pub fn read_message(&mut self) -> Option<(u8, Vec<u8>)> {
        let mut header = [0; 5];
        self.0.read_exact(&mut header).ok()?;
        let length = u32::from_be_bytes(header[1..].try_into().unwrap());
        let mut body = vec![0; length as usize - 4];
        self.0.read_exact(&mut body).unwrap();
        Some((header[0], body))
    }

    /// Até o `ReadyForQuery` ou até o servidor fechar.
    pub fn read_answer(&mut self) -> Answer {
        let mut messages = Vec::new();
        while let Some(message) = self.read_message() {
            let is_last = message.0 == b'Z';
            messages.push(message);
            if is_last {
                break;
            }
        }
        messages
    }
}

/// O tipo de cada mensagem da resposta e o estado da transação no fim.
pub fn shape(answer: &[(u8, Vec<u8>)]) -> String {
    let kinds: String = answer.iter().map(|(kind, _)| *kind as char).collect();
    let status = String::from_utf8_lossy(&answer.last().unwrap().1);
    format!("{kinds}{status}")
}

/// O SQLSTATE do primeiro `ErrorResponse` da resposta.
pub fn error_code(answer: &[(u8, Vec<u8>)]) -> Option<String> {
    let (_, body) = answer.iter().find(|(kind, _)| *kind == b'E')?;
    body.split(|byte| *byte == 0)
        .find_map(|field| field.strip_prefix(b"C"))
        .map(|code| String::from_utf8_lossy(code).into_owned())
}
