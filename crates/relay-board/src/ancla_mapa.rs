//! PO line map for the focus anchor (RUST-ANCLA).
//!
//! Line → PM → state → active tickets → PR, computed when printed
//! (`board/focus_mantener.py::mapa_lineas` over `board/status.py::filas`).
//! A broken STATUS never blocks the anchor: the first short row ends the
//! loop, like the Python `except Exception: pass` around it.

use std::path::{Path, PathBuf};

use relay_core::entorno::Entorno;

use super::ancla::{encabezado, estado};
use super::ancla_ruta::{leer, norma, Error};

/// Ticket prefix of the first cell (`[A-Za-z0-9]+(-[A-Za-z0-9]+)*`).
fn ticket_de(celda: &str) -> Option<String> {
    let texto = celda.trim();
    let mut fin = 0;
    for c in texto.chars() {
        if c.is_ascii_alphanumeric() {
            fin += c.len_utf8();
        } else {
            break;
        }
    }
    if fin == 0 {
        return None;
    }
    let mut ticket = texto[..fin].to_string();
    loop {
        let resto = &texto[ticket.len()..];
        let Some(guion) = resto.strip_prefix('-') else {
            break;
        };
        let mut extra = 0;
        for c in guion.chars() {
            if c.is_ascii_alphanumeric() {
                extra += c.len_utf8();
            } else {
                break;
            }
        }
        if extra == 0 {
            break;
        }
        ticket.push('-');
        ticket.push_str(&guion[..extra]);
    }
    Some(ticket)
}

/// The sibling gestion holding `epic-*/STATUS.md`
/// (`board/focus.py::status_dir_for`).
fn dir_status(raiz: &Path) -> Option<PathBuf> {
    if !raiz.is_dir() {
        return None;
    }
    let mut cands = Vec::new();
    let abs = norma(raiz);
    if abs.file_name().is_some_and(|n| n == "focus") {
        cands.push(abs.parent().map(Path::to_path_buf).unwrap_or(abs.clone()));
    }
    cands.push(raiz.to_path_buf());
    cands.into_iter().find(|c| {
        std::fs::read_dir(c).is_ok_and(|entradas| {
            entradas.flatten().any(|e| {
                e.path().is_dir()
                    && e.file_name().to_string_lossy().starts_with("epic-")
                    && e.path().join("STATUS.md").is_file()
            })
        })
    })
}

const MAX_MAPA: usize = 40;

/// Line → PM → state → active tickets → PR, computed when printed
/// (`board/focus_mantener.py::mapa_lineas`).
pub fn mapa_lineas(ent: &dyn Entorno, raiz: &Path, foco: &Path) -> Result<String, Error> {
    let _ = ent;
    if !foco.is_dir() {
        return Ok(String::new());
    }
    let mut archivos: Vec<PathBuf> = Vec::new();
    if let Ok(entradas) = std::fs::read_dir(foco.join("lines")) {
        for entrada in entradas.flatten() {
            let ruta = entrada.path();
            if ruta.extension().is_some_and(|e| e == "md")
                && !ruta
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                archivos.push(ruta);
            }
        }
    }
    archivos.sort();
    // [linea, pm, estado, tickets, pr]
    let mut filas: Vec<[String; 5]> = Vec::new();
    for ruta in &archivos {
        let nombre = ruta
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let texto = leer(ruta)?.unwrap_or_default();
        filas.push([
            nombre.clone(),
            encabezado(&texto, "PM").unwrap_or(nombre),
            estado(&texto).unwrap_or_else(|| "sin estado".to_string()),
            String::new(),
            "—".to_string(),
        ]);
    }
    if filas.is_empty() {
        return Ok(String::new());
    }
    let mut poner = |linea: &str, campo: usize, valor: &str| {
        for fila in filas.iter_mut() {
            if fila[0] == linea || fila[1] == linea || fila[1].ends_with(&format!("-{linea}")) {
                if fila[campo].is_empty() || fila[campo] == "—" {
                    fila[campo] = valor.to_string();
                } else {
                    fila[campo] = format!("{} {valor}", fila[campo]).trim().to_string();
                }
                return;
            }
        }
    };
    let gd = dir_status(raiz).unwrap_or_else(|| {
        norma(foco)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| foco.to_path_buf())
    });
    // A short row never blocks the anchor: it is skipped.
    for (_, _, c) in relay_core::status_table::board_rows(&gd) {
        if c.len() < 4 {
            continue;
        }
        let primero = c[0].trim().to_string();
        let tercero = c[3].trim().to_string();
        if !(tercero.starts_with("in progress") || tercero.starts_with("reported")) {
            continue;
        }
        if let Some(ticket) = ticket_de(&primero) {
            let linea = c[1].trim().rsplit('/').next().unwrap_or("").to_string();
            poner(&linea, 3, &ticket);
        }
    }
    {
        let inbox = gd.join("inbox");
        let registros =
            relay_log::lineas_todas(relay_log::lineas::connection_for(&inbox).as_ref(), &inbox);
        for d in &registros {
            let abierto = d.get("status").and_then(|v| v.as_str()) == Some("open");
            let pr = d
                .get("pr")
                .filter(|v| truthy(v))
                .or_else(|| d.get("pr_numero").filter(|v| truthy(v)));
            if !abierto || pr.is_none() {
                continue;
            }
            let linea = d
                .get("linea")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(numero) = pr {
                poner(&linea, 4, &format!("#{}", valor_json(numero)));
            }
        }
    }
    let sobran = filas.len().saturating_sub(MAX_MAPA - 3);
    let tope = MAX_MAPA - 2 - usize::from(sobran > 0);
    let mut salida = vec![
        "| Línea | PM | Estado | Tickets activos | PR |".to_string(),
        "|---|---|---|---|---|".to_string(),
    ];
    for f in filas.iter().take(tope) {
        salida.push(format!("| {} |", f.join(" | ")));
    }
    if sobran > 0 {
        salida.push(format!("| +{sobran} | … | | | |"));
    }
    Ok(format!(
        "Mapa de líneas (generado al imprimir, no guardado):\n\n{}",
        salida.join("\n")
    ))
}

/// Python truthiness of a JSON value (for `d.get("pr") or d.get("pr_numero")`).
fn truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(o) => !o.is_empty(),
    }
}

/// `f"#{v}"` for a JSON scalar.
fn valor_json(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        serde_json::Value::Number(n) => n.to_string(),
        _ => serde_json::to_string(v).unwrap_or_default(),
    }
}
