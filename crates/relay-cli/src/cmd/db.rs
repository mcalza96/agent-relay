//! `relay db` (DB-CONSULTAS-B): lectura con nombre de `eventos.db`.
//! Solo lectura (`mode=ro`, `query_only`), JSON, `--limite` (50).

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use rusqlite::{Connection, OpenFlags};

pub(crate) fn uso() -> i32 {
    eprintln!(
        "uso: relay db (pedido <id> | ticket <T> | pr <N> | pendientes --de <BUZON> | esquema) [--limite N] [--inbox DIR]"
    );
    2
}

/// Valor de `flag` (`--flag valor`).
fn tomar(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

/// Raíz del inbox (`--inbox`, `RELAY_INBOX` o el cwd; la gestión resuelve sola).
fn raiz(args: &[String]) -> PathBuf {
    let dir = tomar(args, "--inbox")
        .or_else(|| Sistema.var("RELAY_INBOX"))
        .unwrap_or_else(|| ".".to_string());
    relay_core::inbox::resolve_inbox(Path::new(&dir))
}

/// `--limite N` (`N >= 1`; 50 por defecto).
fn limite(args: &[String]) -> Result<i64, i32> {
    let Some(txt) = tomar(args, "--limite") else {
        return Ok(50);
    };
    let tope = txt.parse::<i64>().ok().filter(|n| *n >= 1);
    if tope.is_none() {
        eprintln!("relay db: --limite debe ser un entero >= 1");
    }
    tope.ok_or(2)
}

/// Primer posicional (salta `--flag valor` y flags sueltas).
fn primero(args: &[String]) -> Option<&str> {
    let mut i = 0;
    while i < args.len() {
        if ["--limite", "--inbox", "--de"].contains(&args[i].as_str()) {
            i += 2;
            continue;
        }
        if !args[i].starts_with('-') {
            return Some(&args[i]);
        }
        i += 1;
    }
    None
}

/// La base en solo lectura (`mode=ro` más `query_only`: nunca escribe ni migra).
fn abrir(raiz: &Path) -> Result<Connection, String> {
    let ruta = relay_log::ruta_db(raiz);
    let base = Connection::open_with_flags(&ruta, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("sin base en {}: {e}", ruta.display()))?;
    base.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")
        .map_err(|e| format!("no abre {}: {e}", ruta.display()))?;
    Ok(base)
}

/// `0` con el JSON en stdout; `1` en fallo; `2` en mal uso.
pub fn run(args: &[String]) -> i32 {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if sub == "esquema" {
        let objetos: Vec<serde_json::Value> = relay_log::esquema::ESQUEMA
            .iter()
            .map(|o| {
                serde_json::json!({
                    "nombre": o.0,
                    "descripcion": o.1,
                    "columnas": o.2.iter().map(|c| serde_json::json!({"nombre": c.0, "descripcion": c.1})).collect::<Vec<_>>(),
                })
            })
            .collect();
        println!("{}", serde_json::json!({"objetos": objetos}));
        return 0;
    }
    let tope = match limite(args) {
        Ok(n) => n,
        Err(c) => return c,
    };
    let base = match abrir(&raiz(args)) {
        Ok(b) => b,
        Err(motivo) => {
            eprintln!("relay db: {motivo}");
            return 1;
        }
    };
    let resto = &args[1..];
    let resultado = match sub {
        "pedido" | "ticket" => {
            let Some(id) = primero(resto) else {
                return uso();
            };
            if sub == "pedido" {
                relay_log::linea_pedido(&base, id, tope)
            } else {
                relay_log::resumen_ticket(&base, id, tope)
            }
        }
        "pr" => match primero(resto).and_then(|n| n.parse::<i64>().ok()) {
            Some(n) => relay_log::resumen_pr(&base, n, tope),
            None => return uso(),
        },
        "pendientes" => match tomar(resto, "--de") {
            Some(buzon) => relay_log::pendientes_de(&base, &buzon, tope),
            None => return uso(),
        },
        _ => return uso(),
    };
    match resultado {
        Ok(valor) => {
            println!("{valor}");
            0
        }
        Err(e) => {
            eprintln!("relay db {sub}: {e}");
            1
        }
    }
}
