//! File gather for the derivation: receipts, launch log, parts, liveness.
//!
//! Rust half of the `status.derivar` gather (`scripts/board/status.py`).
//! Live session observation stays Python-only: without receipt or queue
//! entry the file-visible state applies, fail-closed (see [`estado_visible`]).
#![forbid(unsafe_code)]

use super::status::{es_ticket, reject, Error};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Receipt states that never deliver (`SIN_ENTREGA`).
pub const SIN_ENTREGA: &[&str] = &["descartado", "superseded", "dropped"];

/// Closed motor states (`TERMINALES`).
pub const TERMINALES: &[&str] = &["cerrado", "sin_entrega", "descartado", "superseded"];

/// Whether the order is still open (`abierto`, fail-closed).
#[must_use]
pub fn abierto(estado: &str) -> bool {
    !TERMINALES.contains(&estado)
}

/// The ticket of a pedido id: the prefix before the first `--`.
#[must_use]
pub fn ticket_de_pedido(pedido_id: &str) -> Option<String> {
    let ticket = pedido_id.split("--").next().unwrap_or("");
    es_ticket(ticket).then(|| ticket.to_string())
}

/// One delivery receipt from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recibo {
    /// Receipt id (file stem when the receipt carries none).
    pub id: String,
    /// Ticket the receipt delivers.
    pub ticket: String,
    /// Full receipt body.
    pub datos: serde_json::Value,
}

/// Receipt paths: live `*.delivery` plus `archivo/**` (`_rutas_recibos`).
fn rutas_recibos(root: &Path) -> Vec<PathBuf> {
    let dir = root.join(".lanzar");
    let mut rutas = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entrada in rd.filter_map(Result::ok) {
            if entrada.file_name().to_string_lossy().ends_with(".delivery") {
                rutas.push(entrada.path());
            }
        }
    }
    let mut pila = vec![dir.join("archivo")];
    while let Some(d) = pila.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for entrada in rd.filter_map(Result::ok) {
            let ruta = entrada.path();
            if ruta.is_dir() {
                pila.push(ruta);
            } else if ruta.extension().is_some_and(|x| x == "delivery") {
                rutas.push(ruta);
            }
        }
    }
    rutas.sort();
    rutas.dedup();
    rutas
}

/// Receipts by id (`_recibos_de` without the memo).
pub fn recibos(root: &Path) -> BTreeMap<String, Recibo> {
    let mut salida = BTreeMap::new();
    for ruta in rutas_recibos(root) {
        let datos: serde_json::Value = match std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
        {
            Some(v) => v,
            None => continue,
        };
        let id = datos.get("id").and_then(|v| v.as_str()).map_or_else(
            || {
                ruta.file_stem()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned())
            },
            str::to_string,
        );
        let ticket = datos
            .get("ticket")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        salida.insert(id.clone(), Recibo { id, ticket, datos });
    }
    salida
}

/// Deliveries of a ticket, oldest first (`IndiceRecibos.entregas_de` minus
/// the memo: the ticket or the id prefix matches, `SIN_ENTREGA` excluded).
#[must_use]
pub fn entregas_de(recibos: &BTreeMap<String, Recibo>, ticket: &str) -> Vec<Recibo> {
    let mut salida = Vec::new();
    for (id, recibo) in recibos {
        let estado = recibo
            .datos
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if SIN_ENTREGA.contains(&estado) {
            continue;
        }
        let prefijo = ticket_de_pedido(id);
        if recibo.ticket == ticket || prefijo.as_deref() == Some(ticket) {
            salida.push(recibo.clone());
        }
    }
    salida.sort_by(|a, b| a.id.cmp(&b.id));
    salida
}

/// Launch log records (`launch_records`): one JSON object per line.
#[must_use]
pub fn lanzamientos(root: &Path) -> Vec<serde_json::Value> {
    let mut salida = Vec::new();
    let texto = match std::fs::read_to_string(root.join(".lanzar").join("log")) {
        Ok(t) => t,
        Err(_) => return salida,
    };
    for linea in texto.lines() {
        if linea.trim().is_empty() {
            continue;
        }
        if let Ok(serde_json::Value::Object(_)) = serde_json::from_str::<serde_json::Value>(linea) {
            salida.push(serde_json::from_str(linea).unwrap_or(serde_json::Value::Null));
        }
    }
    salida
}

/// A dependency id (`DEP_ID_RE`): groups of uppercase alphanumerics on dashes.
#[must_use]
pub fn es_dependencia(texto: &str) -> bool {
    let mut grupos = texto.split('-');
    let primero = grupos.next().unwrap_or("");
    if primero.is_empty()
        || !primero
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
        || !primero
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return false;
    }
    let resto: Vec<&str> = grupos.collect();
    !resto.is_empty()
        && resto.iter().all(|g| {
            !g.is_empty()
                && g.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
}

/// A ticket-file part name (`[A-Za-z0-9][\w.-]*`, like the Python row branch).
fn es_nombre(texto: &str) -> bool {
    let mut letras = texto.chars();
    if !letras.next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    texto
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

/// A word char for the dependency boundary (`\w`): letters, digits, `_`.
fn es_palabra(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Dependency ids inside prose (`DEP_ID_RE.findall`, order kept,
/// deduplicated): uppercase groups on dashes between word boundaries.
fn dependencias_de(resto: &str) -> Vec<String> {
    let letras: Vec<char> = resto.chars().collect();
    let mut salida = Vec::new();
    let mut i = 0;
    while i < letras.len() {
        let abre = i == 0 || !es_palabra(letras[i - 1]);
        if abre && letras[i].is_ascii_uppercase() {
            let mut j = i + 1;
            while j < letras.len() && (letras[j].is_ascii_uppercase() || letras[j].is_ascii_digit())
            {
                j += 1;
            }
            let mut fin = j;
            while fin < letras.len() && letras[fin] == '-' {
                let mut k = fin + 1;
                while k < letras.len()
                    && (letras[k].is_ascii_uppercase() || letras[k].is_ascii_digit())
                {
                    k += 1;
                }
                if k == fin + 1 {
                    break;
                }
                fin = k;
            }
            if fin > j && (fin == letras.len() || !es_palabra(letras[fin])) {
                let id: String = letras[i..fin].iter().collect();
                if !salida.contains(&id) {
                    salida.push(id);
                }
                i = fin;
                continue;
            }
        }
        i += 1;
    }
    salida
}

/// `## Partes` of a ticket file: `(name, deps)` (`partes`).
pub fn partes(gestion: &Path, ticket: &str) -> Vec<(String, Vec<String>)> {
    let mut rutas = Vec::new();
    let Ok(epicas) = std::fs::read_dir(gestion) else {
        return Vec::new();
    };
    for epica in epicas.filter_map(Result::ok) {
        let nombre = epica.file_name().to_string_lossy().into_owned();
        if !nombre.starts_with("epic-") {
            continue;
        }
        let candidato = epica.path().join("tickets").join(format!("{ticket}.md"));
        if candidato.is_file() {
            rutas.push(candidato);
        }
    }
    rutas.sort();
    let Some(ruta) = rutas.first() else {
        return Vec::new();
    };
    let contenido = match std::fs::read_to_string(ruta) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    parsear_partes(&contenido)
}

/// One `## Partes` row: bullet name or the first table column plus its prose.
fn fila_parte(linea: &str) -> Option<(String, String)> {
    let recorte = linea.trim();
    if recorte.starts_with('-') || recorte.starts_with('*') {
        if !recorte[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace())
        {
            return None;
        }
        let cuerpo = recorte[1..].trim_start();
        let fin = cuerpo
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-'))
            .unwrap_or(cuerpo.len());
        let (nombre, resto) = cuerpo.split_at(fin);
        es_nombre(nombre).then(|| (nombre.to_string(), resto.to_string()))
    } else if recorte.starts_with('|') {
        let cs = super::status::celdas(linea)?;
        (cs.len() >= 2 && es_nombre(&cs[0])).then(|| (cs[0].clone(), cs[1..].join(" ")))
    } else {
        None
    }
}

/// Split `## Partes` out of a ticket file (pure, for the bridge and tests).
#[must_use]
pub fn parsear_partes(contenido: &str) -> Vec<(String, Vec<String>)> {
    let mut salida = Vec::new();
    let mut dentro = false;
    for linea in contenido.lines() {
        let recorte = linea.trim();
        if recorte.to_lowercase().starts_with("## ") {
            dentro = recorte[3..].trim().to_lowercase() == "partes";
            continue;
        }
        if !dentro {
            continue;
        }
        if let Some((nombre, resto)) = fila_parte(linea) {
            salida.push((nombre, dependencias_de(&resto)));
        }
    }
    salida
}

/// Sessions the reap already processed (`.aviso-dev`, one id per line).
#[must_use]
pub fn procesados(root: &Path) -> BTreeSet<String> {
    match std::fs::read_to_string(root.join(".lanzar").join(".aviso-dev")) {
        Ok(t) => t
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        Err(_) => BTreeSet::new(),
    }
}

/// File-visible motor state of a queue entry (no live session observed:
/// fail-closed `lanzado`; the Python motor may retire dead sessions first).
#[must_use]
pub fn estado_visible(
    recibo: Option<&serde_json::Value>,
    sufijo_cola: Option<&str>,
    en_log: bool,
    sid: Option<&str>,
    procesados: &BTreeSet<String>,
) -> &'static str {
    if let Some(datos) = recibo {
        let sit = datos.get("status").and_then(|v| v.as_str()).unwrap_or("");
        match sit {
            "encolado" => return "encolado",
            "bloqueado" => return "bloqueado",
            "lanzado" => return "lanzado",
            "en_gate" => return "en_gate",
            "closed" => return "cerrado",
            "superseded" => return "superseded",
            "descartado" | "discarded" | "dropped" => return "descartado",
            _ => {}
        }
        if datos.get("excepcion").is_some() {
            return "excepcion";
        }
        if datos.get("merged_at").is_some() {
            return "mergeado";
        }
        if datos
            .get("pr")
            .and_then(serde_json::Value::as_u64)
            .is_some()
        {
            if datos
                .get("firmado")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                return "firmado";
            }
            if datos.get("linea_integrada").is_some_and(|v| {
                v.as_bool().unwrap_or(false) || v.as_str().is_some_and(|s| !s.is_empty())
            }) {
                return "integrado";
            }
            return "registrado";
        }
        return "entregado";
    }
    match sufijo_cola {
        Some(".json") | Some(".json.claim") => {
            if en_log {
                return "lanzado";
            }
            return "encolado";
        }
        Some(".json.blocked") => return "bloqueado",
        Some(".json.discarded") => return "descartado",
        _ => {}
    }
    if let Some(sid) = sid {
        if !sid.is_empty() && procesados.contains(sid) {
            return "sin_entrega";
        }
    }
    "lanzado"
}

/// Queue suffix of a launch entry (`pid.json`, `.claim`, `.blocked`...).
#[must_use]
pub fn sufijo_cola(root: &Path, pid: &str) -> Option<String> {
    let dir = root.join(".lanzar");
    for sufijo in [".json", ".json.claim", ".json.blocked", ".json.discarded"] {
        let base = format!("{pid}{sufijo}");
        if dir.join(&base).is_file() {
            return Some(sufijo.to_string());
        }
    }
    None
}

/// Read a board-adjacent gestion file or fail with the ticket context.
pub fn leer_para(ticket: &str, ruta: &Path) -> Result<String, Error> {
    std::fs::read_to_string(ruta).map_err(|e| {
        reject(format!(
            "{ticket}: no se pudo leer {} ({e})",
            ruta.display()
        ))
    })
}
