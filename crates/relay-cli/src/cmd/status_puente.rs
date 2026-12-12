//! `status_puente` (RUST-70-STATUS): bridge ops for the Python readers.
//!
//! `reportado|hay_status|tiene_fila|ticket_de_pedido|lane|estado_de|alta|partes|filas_derivadas`
//! over `--payload-json`; writes go through `status_escrituras::cmd_alta`.

use std::path::Path;

use relay_board::{derivar, filas, reunir};
use serde_json::{json, Value};

use crate::status::{gestion_raiz, tablero_de};
use crate::status_escrituras::cmd_alta;

/// Bridge ops for the Python readers that stay alive.
pub(super) fn puente(args: &[String]) -> i32 {
    let Some(i) = args.iter().position(|a| a == "--payload-json") else {
        eprintln!("uso: relay status --payload-json {{\"op\":OP, ...}}");
        return 2;
    };
    let crudo = args.get(i + 1).cloned().unwrap_or_default();
    let payload: Value = match serde_json::from_str(&crudo) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("relay status: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(|v| v.as_str()).unwrap_or("");
    let respuesta = match op {
        "reportado" => {
            let g = payload
                .get("gestion")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let t = payload.get("ticket").and_then(|v| v.as_str()).unwrap_or("");
            json!({"reportado": filas::reportado(Path::new(g), t)})
        }
        "hay_status" => {
            let g = payload
                .get("gestion")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            json!({"hay": filas::hay_status(Path::new(g))})
        }
        "tiene_fila" => {
            let g = payload
                .get("gestion")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let t = payload.get("ticket").and_then(|v| v.as_str()).unwrap_or("");
            json!({"tiene": !filas::filas(Path::new(g), Some(t), "STATUS.md").is_empty()})
        }
        "ticket_de_pedido" => {
            let pid = payload.get("id").and_then(|v| v.as_str()).unwrap_or("");
            json!({"ticket": filas::ticket_de_pedido(pid)})
        }
        "lane" => {
            let g = payload
                .get("gestion")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let t = payload.get("ticket").and_then(|v| v.as_str()).unwrap_or("");
            json!({"lane": filas::lane(Path::new(g), t)})
        }
        "estado_de" => {
            let c = payload.get("celda").and_then(|v| v.as_str()).unwrap_or("");
            json!({"estado": filas::estado_de(c)})
        }
        "partes" => {
            let g = payload
                .get("gestion")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let t = payload.get("ticket").and_then(|v| v.as_str()).unwrap_or("");
            let partes = relay_board::partes::partes(Path::new(g), t);
            json!({"partes": partes.iter().map(|(p, ds)| json!({"parte": p, "deps": ds})).collect::<Vec<_>>()})
        }
        "alta" => {
            // `delivery._exigir_lanzable` creates the missing row natively.
            let g = payload
                .get("gestion")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let t = payload
                .get("ticket")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let titulo = payload
                .get("titulo")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let pm = payload
                .get("pm")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let gestion = gestion_raiz(&g);
            let rc = cmd_alta(
                &gestion,
                &[t, "--titulo".to_string(), titulo, "--pm".to_string(), pm],
            );
            json!({"rc": rc})
        }
        "filas_derivadas" => {
            // One call per refresh: every live row with the derived cell.
            let g = payload
                .get("gestion")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let gestion = gestion_raiz(g);
            let tablero = tablero_de(&gestion);
            let partes = |t: &str| relay_board::partes::partes(&gestion, t).len();
            let mut filas_out = Vec::new();
            for (ruta, _, celdas) in &tablero.filas {
                let ticket = celdas
                    .first()
                    .map(|c| c.split_whitespace().next().unwrap_or("").to_string())
                    .unwrap_or_default();
                // Like `mailbox._filas_status`: the header row and the
                // separator carry no ticket (old `TICKET_RE.match` skips them).
                let crudo = celdas.first().map_or("", String::as_str).trim().to_string();
                if crudo.to_lowercase() == "ticket"
                    || !crudo
                        .bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_alphanumeric())
                {
                    continue;
                }
                let mut celdas = celdas.clone();
                let escrita =
                    filas::estado_de(celdas.get(3).map_or("", String::as_str)).unwrap_or_default();
                if derivar::DERIVADOS.contains(&escrita.as_str()) {
                    let (derivado, _) = reunir::derivar_ticket(
                        &tablero,
                        &ticket,
                        celdas.get(3).map_or("", String::as_str),
                        &partes,
                    );
                    if derivado != escrita {
                        let vieja = celdas.get(3).cloned().unwrap_or_default();
                        celdas[3] =
                            format!("{derivado}{}", vieja.get(escrita.len()..).unwrap_or(""));
                    }
                }
                let epica = ruta
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                filas_out.push(json!({"epic": epica, "ticket": ticket, "celdas": celdas}));
            }
            json!({"filas": filas_out})
        }
        _ => {
            eprintln!("relay status: op desconocida {op}");
            return 1;
        }
    };
    match serde_json::to_string(&respuesta) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(e) => {
            eprintln!("relay status: no se pudo serializar ({e})");
            1
        }
    }
}
