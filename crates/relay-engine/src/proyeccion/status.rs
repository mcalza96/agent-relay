//! STATUS tables: board rows, written states and archived tickets.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::path::Path;

use super::rutas::glob_simple;

/// Lane of a read-only ticket (`state.SOLO_LECTURA`).
pub const SOLO_LECTURA: &str = "solo lectura";

/// The normalized Lane of the ticket's only row in `epic-*/STATUS.md`;
/// `None` without exactly one row (`state.lane`).
#[must_use]
pub fn lane(gestion: &Path, ticket: &str) -> Option<String> {
    let filas: Vec<_> = filas_status(gestion)
        .into_iter()
        .filter(|(_, t, _)| t == ticket)
        .collect();
    let [(_, _, celdas)] = filas.as_slice() else {
        return None;
    };
    let celda = celdas.get(1)?.trim_matches(|c| c == '*' || c == ' ');
    Some(
        celda
            .to_lowercase()
            .replace('-', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// One board row: (epic, ticket, cells).
pub fn filas_status(gestion: &Path) -> Vec<(String, String, Vec<String>)> {
    let mut filas = Vec::new();
    let patron = gestion.join("epic-*");
    let epicas = glob_simple(&patron).unwrap_or_default();
    for epica in epicas {
        let ruta = epica.join("STATUS.md");
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(t) => t,
            Err(_) => continue,
        };
        let nombre = epica
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        for linea in texto.lines() {
            if !es_fila(linea) {
                continue;
            }
            let celdas = celdas_de(linea);
            if celdas.first().is_some_and(|c| c.to_lowercase() == "ticket") {
                continue;
            }
            let primero = celdas.first().cloned().unwrap_or_default();
            if let Some(ticket) = id_ticket(&primero) {
                filas.push((nombre.clone(), ticket, celdas));
            }
        }
    }
    filas
}

fn es_fila(linea: &str) -> bool {
    let t = linea.trim();
    t.starts_with('|') && t.ends_with('|')
}

/// Split a STATUS row on unescaped pipes (`CELDA`), like `board.status`.
pub fn celdas_de(linea: &str) -> Vec<String> {
    let t = linea.trim();
    let dentro = t
        .strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .unwrap_or(t);
    let mut celdas = Vec::new();
    let mut actual = String::new();
    let mut chars = dentro.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            actual.push('|');
            chars.next();
        } else if c == '|' {
            celdas.push(actual.trim().to_string());
            actual = String::new();
        } else {
            actual.push(c);
        }
    }
    celdas.push(actual.trim().to_string());
    celdas
}

/// Ticket id of the first cell (`mailbox.TICKET_RE`, prefix match).
fn id_ticket(primera: &str) -> Option<String> {
    let bytes = primera.as_bytes();
    let mut j = 0;
    while j < bytes.len() && (bytes[j] as char).is_ascii_alphanumeric() {
        j += 1;
    }
    if j == 0 {
        return None;
    }
    loop {
        if bytes.get(j) != Some(&b'-') {
            break;
        }
        let mut k = j + 1;
        let mut len = 0;
        while k < bytes.len() && (bytes[k] as char).is_ascii_alphanumeric() {
            k += 1;
            len += 1;
        }
        if len == 0 {
            break;
        }
        j = k;
    }
    if j == 0 {
        return None;
    }
    Some(primera[..j].to_string())
}

/// Written state of a cell (`closed (auto: …)` → `closed`), like `estado_de`.
pub fn estado_escrito(celda: &str) -> Option<String> {
    let texto = celda.trim().trim_matches('*').trim();
    for estado in [
        "in progress",
        "reported",
        "returned",
        "deferred",
        "dropped",
        "closed",
        "pending",
        // `_empieza(_estado(c), "open", "pending")`: `open` rows are launchable too.
        "open",
    ] {
        if let Some(resto) = texto.get(..estado.len()) {
            if resto.eq_ignore_ascii_case(estado)
                && texto[estado.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !(c == '_' || c.is_alphanumeric() || c == '-'))
            {
                return Some(estado.to_string());
            }
        }
    }
    None
}

pub(crate) fn celda(celdas: &[String], i: usize) -> &str {
    celdas.get(i).map(String::as_str).unwrap_or("")
}

/// `(tickets in STATUS-archivo, tickets in STATUS vivo)` — only the first is used.
pub fn tickets_de_status(gestion: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut archivados = BTreeSet::new();
    let mut vivos = BTreeSet::new();
    let patron = gestion.join("epic-*");
    let epicas = glob_simple(&patron).unwrap_or_default();
    for epica in epicas {
        let entradas = match std::fs::read_dir(&epica) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for entrada in entradas.filter_map(|e| e.ok()) {
            let nombre = entrada.file_name().to_string_lossy().into_owned();
            if !nombre.starts_with("STATUS") || !nombre.ends_with(".md") {
                continue;
            }
            let destino = if nombre.ends_with("-archivo.md") {
                &mut archivados
            } else if nombre == "STATUS.md" {
                &mut vivos
            } else {
                continue;
            };
            let texto = match std::fs::read_to_string(entrada.path()) {
                Ok(t) => t,
                Err(_) => continue,
            };
            for linea in texto.lines() {
                if !es_fila(linea) {
                    continue;
                }
                let celdas = celdas_de(linea);
                let primera = celdas.first().cloned().unwrap_or_default();
                if let Some(id) = id_archivo(&primera) {
                    destino.insert(id);
                }
            }
        }
    }
    (archivados, vivos)
}

/// Strict archive id (`^[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+`).
fn id_archivo(primera: &str) -> Option<String> {
    let token = primera.split_whitespace().next().unwrap_or("");
    let bytes = token.as_bytes();
    if bytes.is_empty() || !(bytes[0] as char).is_ascii_uppercase() {
        return None;
    }
    let mut j = 0;
    while j < bytes.len() && (bytes[j] as char).is_ascii_uppercase() {
        j += 1;
    }
    while j < bytes.len() && (bytes[j] as char).is_ascii_digit() {
        j += 1;
    }
    let mut grupos = 0;
    loop {
        if bytes.get(j) != Some(&b'-') {
            break;
        }
        let mut k = j + 1;
        let mut len = 0;
        while k < bytes.len()
            && ((bytes[k] as char).is_ascii_uppercase() || (bytes[k] as char).is_ascii_digit())
        {
            k += 1;
            len += 1;
        }
        if len == 0 {
            break;
        }
        j = k;
        grupos += 1;
    }
    if grupos == 0 {
        return None;
    }
    Some(token[..j].to_string())
}
