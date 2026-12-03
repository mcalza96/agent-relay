//! `relay log importar [--seco] [--inbox DIR]` (RUST-21).
//!
//! Trae los recibos, firmas y libro del gate al registro de eventos.
//! `--seco` solo informa: no crea ni escribe la base.

use relay_core::entorno::{Entorno, Sistema};
use std::path::PathBuf;

fn uso() -> i32 {
    eprintln!("uso: relay log importar [--seco] [--inbox DIR]");
    2
}

fn tomar(args: &[String], bandera: &str) -> Option<String> {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == bandera {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

fn raiz(args: &[String]) -> PathBuf {
    if let Some(dir) = tomar(args, "--inbox") {
        return PathBuf::from(dir);
    }
    let sistema = Sistema;
    sistema
        .var("RELAY_INBOX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `0` si importa (o informa en seco), `1` si falla, `2` si mal uso.
pub fn ejecutar(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some("verificar") {
        return crate::log_verificar::ejecutar(&args[1..]);
    }
    if args.first().map(String::as_str) != Some("importar") {
        return uso();
    }
    let raiz = raiz(args);
    let resultado = if args.iter().any(|a| a == "--seco") {
        relay_log::importar_seco(&raiz)
    } else {
        let ruta = relay_log::ruta_db(&raiz);
        match relay_log::conectar(&ruta) {
            Ok(mut base) => relay_log::importar(&mut base, &raiz),
            Err(e) => {
                eprintln!("relay log importar: sin base ({e})");
                return 1;
            }
        }
    };
    match resultado {
        Ok(informe) => {
            print!("{}", informe.a_texto());
            0
        }
        Err(e) => {
            eprintln!("relay log importar: {e}");
            1
        }
    }
}
