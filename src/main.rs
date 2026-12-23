//! Entrada do binário `pagebase`: instala o gancho de pânico e passa a vez à linha de comando.
//!
//! Pânico em qualquer thread mata o processo, em qualquer perfil de compilação: depois dele o estado
//! em memória não é confiável, e religar passa pela recuperação.
#![forbid(unsafe_code)]

mod cli;

use std::io::{Write, stderr};
use std::process::ExitCode;

fn main() -> ExitCode {
    abort_on_panic();
    #[cfg(debug_assertions)]
    if std::env::var_os("PAGEBASE_TESTE_PANICO").is_some() {
        let _ = std::thread::spawn(|| panic!("pânico pedido por PAGEBASE_TESTE_PANICO")).join();
    }

    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            // `eprintln!` entraria em pânico com o stderr fechado.
            let _ = writeln!(stderr(), "pagebase: {message}");
            ExitCode::FAILURE
        }
    }
}

fn abort_on_panic() {
    let print_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        print_panic(info);
        std::process::abort();
    }));
}
