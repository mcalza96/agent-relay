//! `relay db` (DB-CONSULTAS-B): lectura con nombre de `eventos.db`.
//! Solo lectura (`mode=ro`, `query_only`), JSON, `--limite` (50).

use crate::args::tomar;
use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::cmp::Ordering;

const USO: &str = "uso: relay db (pedido <id> | ticket <T> | pr <N> | pendientes --de <BUZON> | esquema) [--limite N] [--inbox DIR]";

/// Raíz del inbox (`--inbox`, `RELAY_INBOX` o el cwd; la gestión resuelve sola).
/// An explicit `--inbox` goes through the single chokepoint (a flag or an
/// id answers the exact usage instead of opening a database under it);
/// the environment and the working directory keep today's resolution.
fn raiz(args: &[String]) -> Result<PathBuf, String> {
    if let Some(dir) = tomar(args, "--inbox") {
        return relay_core::inbox::require_inbox_arg(Some(&dir), USO);
    }
    let dir = Sistema
        .var("RELAY_INBOX")
        .unwrap_or_else(|| ".".to_string());
    Ok(relay_core::inbox::resolve_inbox(Path::new(&dir)))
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
fn primero(args: &[String]) -> Option<String> {
    crate::args::posicional(args, &["--limite", "--inbox", "--de"])
}

/// La base en solo lectura (`mode=ro` más `query_only`: nunca escribe ni migra).
fn abrir(raiz: &Path) -> Result<Connection, String> {
    let ruta = relay_log::ruta_db(raiz);
    relay_log::abrir_lectura(&ruta).map_err(|e| format!("sin base en {}: {e}", ruta.display()))
}

/// The live `entrega` row of `pedido` in the gate queue: a delivery row in
/// a live state whose `request_id` is the pedido. Among several, the most
/// recent enqueue wins.
fn fila_viva<'a>(
    filas: &'a [relay_gate::cola::Entrada],
    pedido: &str,
) -> Option<&'a relay_gate::cola::Entrada> {
    filas
        .iter()
        .filter(|f| {
            f.tipo == "entrega"
                && relay_gate::cola::VIVOS.contains(&f.estado.as_str())
                && f.resto.get("request_id").and_then(Value::as_str) == Some(pedido)
        })
        .max_by(|a, b| {
            a.encolado_ts
                .partial_cmp(&b.encolado_ts)
                .unwrap_or(Ordering::Equal)
                .then(a.seq.cmp(&b.seq))
                .then(a.id.cmp(&b.id))
        })
}

/// The `gate` field of one live delivery row: id, estado, seconds in the
/// queue and, when it waits for disk space, the motive
/// ([`crate::pendientes::motivo_espera_disco`], the one motive around).
fn gate_de_fila(fila: &relay_gate::cola::Entrada, ahora: f64) -> Value {
    let segundos: i64 = if fila.encolado_ts > 0.0 {
        (ahora - fila.encolado_ts).max(0.0) as i64
    } else {
        0
    };
    let mut gate = json!({
        "id": fila.id,
        "estado": fila.estado,
        "segundos_en_cola": segundos,
    });
    if let Some(motivo) = crate::pendientes::motivo_espera_disco(fila) {
        gate["motivo"] = Value::String(motivo);
    }
    gate
}

/// The `gate` field when the queue cannot be read: it says so, and nothing
/// else about the gate is claimed.
fn gate_error(e: &relay_gate::Error) -> Value {
    json!({"error": format!("no se pudo leer la cola: {e}")})
}

/// Adds `gate` to a `pedido`/`ticket` answer: to the pedido itself, or to
/// each intento of the ticket, when its delivery is live in the queue; to
/// the answer (and, for a ticket, to each intento) as an error field when
/// the queue cannot be read. Without a live row and a readable queue the
/// answer is untouched.
fn agregar_gate(mut valor: Value, es_ticket: bool, id: &str, root: &Path) -> Value {
    let ahora = relay_core::entorno::epoch_now_fijo();
    let gestion = relay_config::gestion_de(root);
    match relay_gate::cola_io::leer(&gestion) {
        Ok(filas) => {
            if es_ticket {
                if let Some(intentos) = valor.get_mut("intentos").and_then(Value::as_array_mut) {
                    for intento in intentos {
                        let pedido = intento
                            .get("pedido")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if let Some(fila) = fila_viva(&filas, &pedido) {
                            let gate = gate_de_fila(fila, ahora);
                            if let Some(o) = intento.as_object_mut() {
                                o.insert("gate".into(), gate);
                            }
                        }
                    }
                }
            } else if let Some(fila) = fila_viva(&filas, id) {
                let gate = gate_de_fila(fila, ahora);
                if let Some(o) = valor.as_object_mut() {
                    o.insert("gate".into(), gate);
                }
            }
            valor
        }
        Err(e) => {
            let gate = gate_error(&e);
            if es_ticket {
                if let Some(o) = valor.as_object_mut() {
                    o.insert("gate".into(), gate.clone());
                }
                if let Some(intentos) = valor.get_mut("intentos").and_then(Value::as_array_mut) {
                    for intento in intentos {
                        if let Some(o) = intento.as_object_mut() {
                            o.insert("gate".into(), gate.clone());
                        }
                    }
                }
            } else if let Some(o) = valor.as_object_mut() {
                o.insert("gate".into(), gate);
            }
            valor
        }
    }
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
    let root = match raiz(args) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
    let base = match abrir(&root) {
        Ok(b) => b,
        Err(motivo) => return crate::salida::falla("relay db", &motivo),
    };
    let resto = &args[1..];
    let resultado = match sub {
        "pedido" | "ticket" => {
            let Some(id) = primero(resto) else {
                return crate::salida::uso(USO);
            };
            let respuesta = if sub == "pedido" {
                relay_log::linea_pedido(&base, &id, tope)
            } else {
                relay_log::resumen_ticket(&base, &id, tope)
            };
            respuesta.map(|valor| agregar_gate(valor, sub == "ticket", &id, &root))
        }
        "pr" => match primero(resto).and_then(|n| n.parse::<i64>().ok()) {
            Some(n) => relay_log::resumen_pr(&base, n, tope),
            None => return crate::salida::uso(USO),
        },
        "pendientes" => match tomar(resto, "--de") {
            Some(buzon) => relay_log::pendientes_de(&base, &buzon, tope),
            None => return crate::salida::uso(USO),
        },
        _ => return crate::salida::uso(USO),
    };
    match resultado {
        Ok(valor) => {
            println!("{valor}");
            0
        }
        Err(e) => crate::salida::falla(&format!("relay db {sub}"), &e.to_string()),
    }
}
