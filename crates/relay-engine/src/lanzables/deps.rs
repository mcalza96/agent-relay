//! Lane, mark and `Depends on` parsers.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;

/// Whether any cell carries the «NO lanzar» mark (word-boundaried, ASCII).
pub fn sin_lanzar(celdas: &str) -> bool {
    let lower = celdas.to_lowercase();
    for marca in ["no lanzar", "sin lanzar", "no se lanza"] {
        let mut i = 0;
        while let Some(pos) = lower[i..].find(marca) {
            let ini = i + pos;
            let fin = ini + marca.len();
            let antes = lower[..ini]
                .chars()
                .next_back()
                .is_some_and(relay_core::texto::es_palabra);
            let despues = lower[fin..]
                .chars()
                .next()
                .is_some_and(relay_core::texto::es_palabra);
            if !antes && !despues {
                return true;
            }
            i = fin;
        }
    }
    false
}

/// Raw dependencies of a row (`_deps_fila`): the field wins, else the prose.
///
/// No closed filtering: the caller decides what is still open (a dep is open
/// while its row is neither `closed` nor `dropped`).
pub fn deps_crudos(depende: &str, ticket: &str) -> Vec<String> {
    deps_fila(depende, ticket, &BTreeSet::new())
}

/// Open dependencies of a row: the explicit `depende:` field wins, otherwise
/// the prose scan. Closed tickets are filtered out.
pub fn deps_fila(depende: &str, ticket: &str, cerradas: &BTreeSet<String>) -> Vec<String> {
    let texto = sin_campos(depende);
    let mut deps: Vec<String> = Vec::new();
    if let Some(campo) = campo_depende(&texto) {
        for parte in campo.split([',', ';']) {
            if let Some(id) = id_al_inicio(parte) {
                if id != ticket && !deps.contains(&id) {
                    deps.push(id);
                }
            }
        }
        deps.sort();
    } else {
        deps = relay_core::ticket_id::ids_en_prosa(&texto)
            .into_iter()
            .filter(|id| id != ticket)
            .collect();
    }
    deps.into_iter().filter(|d| !cerradas.contains(d)).collect()
}

/// The raw `depende:` field value (`\bdepende\s*:\s*(.+)`, case-insensitive).
fn campo_depende(texto: &str) -> Option<String> {
    let bytes = texto.as_bytes();
    let mut i = 0;
    while i + 7 <= bytes.len() {
        if bytes[i..].len() >= 7
            && texto
                .get(i..)
                .and_then(|r| r.get(..7))
                .is_some_and(|s| s.eq_ignore_ascii_case("depende"))
        {
            let antes = i > 0 && {
                let c = texto[..i].chars().next_back().unwrap_or(' ');
                c == '_' || c.is_alphanumeric()
            };
            let mut j = i + 7;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if !antes && bytes.get(j) == Some(&b':') {
                return Some(texto[j + 1..].to_string());
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    None
}

/// Uppercase ticket id at the start of a list item (`depende: T1, T2`).
///
/// The hyphenated tail is optional, so `PRED` matches as well as `T-UNO`.
pub(crate) fn id_al_inicio(parte: &str) -> Option<String> {
    let t = parte.trim_start();
    let bytes = t.as_bytes();
    let j = relay_core::ticket_id::largo_id(bytes)?;
    if j < bytes.len() && {
        let c = bytes[j] as char;
        c == '_' || c.is_alphanumeric()
    } {
        return None;
    }
    Some(t[..j].to_string())
}

/// Drops the new `espera:`/`al-cumplirse:` fields: `depende:` reads deps only.
pub fn sin_campos(texto: &str) -> String {
    let mut partes: Vec<&str> = Vec::new();
    for segmento in texto.split(';') {
        if es_campo_nuevo(segmento) {
            continue;
        }
        partes.push(segmento);
    }
    partes.join(";")
}

/// A segment starting with `espera:` or `al-cumplirse:` (case-insensitive).
fn es_campo_nuevo(segmento: &str) -> bool {
    let t = segmento.trim_start();
    for nombre in ["espera", "al-cumplirse"] {
        if t.len() > nombre.len() && t[..nombre.len()].eq_ignore_ascii_case(nombre) {
            let mut j = nombre.len();
            let bytes = t.as_bytes();
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if bytes.get(j) == Some(&b':') {
                return true;
            }
        }
    }
    false
}
