//! `pendientes_puente` (RUST-70-STATUS): the read-only text projection plus the waker bridge ops.

use super::pendientes::gather_lanzables;
use super::pendientes::{abiertas_de, hoy_texto, noleidos_de, uso};
use super::pendientes_secciones::{seccion_pm, seccion_po};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use relay_board::{pendientes as p, reunir};
use serde_json::{json, Value};

pub(crate) fn texto_pendientes(
    root: &Path,
    gestion: &Path,
    buzon: &str,
    hoy: &str,
    ahora: f64,
    args: &[String],
) -> String {
    let lanz = gather_lanzables(gestion, args);
    // Board rows: (epic, ticket, cells); derivados graft `estado_derivado`
    // like `mailbox._filas_status` so plans count main like Python.
    let tablero = crate::status::tablero_de(gestion);
    let mut filas_tab: Vec<(String, String, Vec<String>)> = Vec::new();
    for (ruta, _, celdas) in &tablero.filas {
        let epic = ruta
            .parent()
            .and_then(|q| q.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ticket = celdas.first().cloned().unwrap_or_default();
        let ticket = ticket.split_whitespace().next().unwrap_or("").to_string();
        // Header and separator rows carry no ticket (old `TICKET_RE.match`).
        if ticket.is_empty()
            || ticket.to_lowercase() == "ticket"
            || !ticket
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric())
        {
            continue;
        }
        filas_tab.push((epic, ticket, celdas.clone()));
    }
    let mut derivados: HashMap<String, String> = HashMap::new();
    for (_, ticket, celdas) in &filas_tab {
        if derivados.contains_key(ticket) {
            continue;
        }
        let celda = celdas.get(3).map_or("", String::as_str);
        let (derivado, _) = reunir::derivar_ticket(&tablero, ticket, celda, &|t| {
            relay_board::partes::partes(gestion, t).len()
        });
        derivados.insert(ticket.clone(), derivado);
    }
    let es_po = buzon == "PO" || buzon.ends_with("/PO") || buzon == "po";
    if es_po {
        seccion_po(gestion, root, hoy, ahora, &lanz, &filas_tab, &derivados).join("\n") + "\n"
    } else {
        let abiertas = abiertas_de(root);
        let noleidos = noleidos_de(root, buzon);
        seccion_pm(gestion, buzon, &lanz, &abiertas, &noleidos).join("\n") + "\n"
    }
}

/// Bridge ops: `bloque` (capped, like `pending.bloque`) and `texto`.
pub(crate) fn puente(args: &[String]) -> i32 {
    let Some(i) = args.iter().position(|a| a == "--payload-json") else {
        return uso();
    };
    let crudo = args.get(i + 1).cloned().unwrap_or_default();
    let payload: Value = match serde_json::from_str(&crudo) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("relay pendientes: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(|v| v.as_str()).unwrap_or("");
    let root = payload
        .get("root")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let inbox = if root.join("inbox").is_dir() {
        root.join("inbox")
    } else {
        root.clone()
    };
    let gestion = if root.join("inbox").is_dir() {
        root.clone()
    } else {
        root.parent().map(Path::to_path_buf).unwrap_or(root.clone())
    };
    let buzon = payload
        .get("buzon")
        .and_then(|v| v.as_str())
        .unwrap_or("PO");
    let respuesta = match op {
        "bloque" | "texto" => {
            let hoy = hoy_texto();
            let ahora = relay_core::entorno::epoch_now_fijo();
            let texto = texto_pendientes(&inbox, &gestion, buzon, &hoy, ahora, args);
            if op == "bloque" {
                json!({"bloque": p::bloque_con_texto(&texto)})
            } else {
                json!({"texto": texto})
            }
        }
        _ => {
            eprintln!("relay pendientes: op desconocida {op}");
            return 1;
        }
    };
    match serde_json::to_string(&respuesta) {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(e) => {
            eprintln!("relay pendientes: no se pudo serializar ({e})");
            1
        }
    }
}
