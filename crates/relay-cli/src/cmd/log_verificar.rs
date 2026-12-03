//! `relay log verificar` (RUST-22): informa escrituras ajenas de la cola.
//!
//! El check registra su propio `check.tick` y lo consume como marca de agua:
//! `verificar` no depende de que el fondo dé una vuelta (M-26/M-95).

use relay_core::entorno::{Entorno, Reloj, Sistema};
use std::path::PathBuf;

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

/// `0` si informa (aunque haya ajenas), `1` si falla, `2` si mal uso.
pub fn ejecutar(args: &[String]) -> i32 {
    if !args.is_empty() && args.iter().any(|a| a == "--help") {
        eprintln!("uso: relay log verificar [--inbox DIR] [--actor NOMBRE] [--estricto]");
        return 2;
    }
    let raiz = raiz(args);
    let mut base = match relay_log::conectar(&relay_log::ruta_db(&raiz)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay log verificar: sin base ({e})");
            return 1;
        }
    };
    let sistema = Sistema;
    let instante = sistema.ahora();
    let actor = tomar(args, "--actor")
        .or_else(|| sistema.var("RELAY_ACTOR"))
        .unwrap_or_else(|| "relay-check".to_string());
    let siguiente: i64 = base
        .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |fila| {
            fila.get(0)
        })
        .unwrap_or(1);
    let origen = format!("check.tick/{}/{}", instante.as_str(), siguiente);
    if let Err(e) =
        relay_log::registrar_latido(&mut base, "check", &actor, instante.as_str(), &origen)
    {
        eprintln!("relay log verificar: no pude registrar el latido ({e})");
        return 1;
    }
    match relay_log::verificar(&base, &raiz) {
        Ok(informe) => {
            print!("{}", informe.a_texto());
            if args.iter().any(|a| a == "--estricto") && !informe.ajenas.is_empty() {
                1
            } else {
                0
            }
        }
        Err(e) => {
            eprintln!("relay log verificar: {e}");
            1
        }
    }
}
