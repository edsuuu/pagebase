//! Servidor do protocolo PostgreSQL v3: aceita conexões e dá uma thread a cada uma.
//!
//! No máximo 32 conexões atendidas. As que passam disso ouvem `53300` depois da apresentação e, com
//! o dobro aberto, são fechadas sem resposta, para as threads não crescerem sem teto.

mod connection;
mod messages;

use std::io::{ErrorKind, Write, stderr};
use std::net::TcpListener;
use std::process;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::database::Database;

const MAX_CONNECTIONS: usize = 32;

/// Atende até o processo morrer. Não existe desligamento limpo: parar é matar, e religar passa
/// sempre pela recuperação. Se o disco falhar, o cliente recebe a resposta e o processo termina com
/// código 1, porque só religar descobre o que ficou gravado.
pub fn serve(listener: &TcpListener, database: Arc<Database>) -> ! {
    // Cada thread segura uma cópia até terminar: a contagem delas é a de conexões abertas.
    let slots = Arc::new(());
    loop {
        let accepted = listener.accept().and_then(|(stream, _)| {
            let open = Arc::strong_count(&slots) - 1;
            if open >= 2 * MAX_CONNECTIONS {
                return Ok(());
            }
            let is_full = open >= MAX_CONNECTIONS;
            let slot = Arc::clone(&slots);
            let database = Arc::clone(&database);
            thread::Builder::new().spawn(move || {
                let _slot = slot;
                if let Err(error) = connection::handle(stream, &database, is_full)
                    && error.kind() != ErrorKind::UnexpectedEof
                {
                    warn(&format!("conexão encerrada: {error}"));
                }
                if let Some(failure) = database.failure() {
                    warn(&format!(
                        "pagebase: o disco falhou e o servidor parou, religue para recuperar o banco: {failure}"
                    ));
                    process::exit(1);
                }
            })?;
            Ok(())
        });
        if let Err(error) = accepted {
            warn(&format!("não foi possível atender uma conexão: {error}"));
            // Falta de descritores se repete na hora: sem a pausa, o laço ocuparia um núcleo.
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// `eprintln!` entra em pânico quando o stderr está fechado, e pânico aqui derruba o servidor.
fn warn(message: &str) {
    let _ = writeln!(stderr(), "{message}");
}
