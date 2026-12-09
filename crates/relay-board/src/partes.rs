//! `## Partes` items: `(nombre, dependencias)` of a ticket.
//!
//! Ports `board/status.py::partes` (with the `DEP_ID_RE` prose scan).
//! Only ids with a hyphen count: `M-NNN`/`D-NN` decisions cited in prose
//! do not.

use std::path::Path;

use crate::filas::celdas;

/// Uppercase hyphenated ids in prose (`DEP_ID_RE`).
pub fn ids_dep(texto: &str) -> Vec<String> {
    let bytes = texto.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_uppercase() {
            let ini = i;
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_uppercase() {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_digit() {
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
                    && (bytes[k].is_ascii_uppercase() || bytes[k].is_ascii_digit())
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
            if grupos > 0 {
                let antes = ini > 0 && {
                    let c = bytes[ini - 1];
                    c == b'_' || c.is_ascii_alphanumeric()
                };
                let despues = j < bytes.len() && {
                    let c = bytes[j];
                    c == b'_' || c.is_ascii_alphanumeric()
                };
                if !antes && !despues && !out.contains(&texto[ini..j].to_string()) {
                    out.push(texto[ini..j].to_string());
                }
            }
            i = j.max(ini + 1);
        } else {
            i += 1;
        }
    }
    out.sort();
    out
}

fn es_titulo_partes(linea: &str) -> bool {
    let t = linea.trim_start();
    if !t.starts_with("##") {
        return false;
    }
    let titulo = t.trim_start_matches('#').trim().to_lowercase();
    titulo == "partes" || titulo.starts_with("partes ")
}

fn es_titulo(linea: &str) -> bool {
    linea.trim_start().starts_with("##")
}

/// Bullet name: `[A-Za-z0-9][\w.-]*` after the marker.
fn nombre_vineta(resto: &str) -> Option<(&str, &str)> {
    let mut fin = 0;
    for (i, c) in resto.char_indices() {
        let ok = c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-';
        if i == 0 && !c.is_ascii_alphanumeric() {
            return None;
        }
        if !ok {
            break;
        }
        fin = i + c.len_utf8();
    }
    if fin == 0 {
        return None;
    }
    Some((&resto[..fin], &resto[fin..]))
}

/// `## Partes` items of the ticket's file: `(nombre, dependencias)`.
pub fn partes(gestion: &Path, ticket: &str) -> Vec<(String, Vec<String>)> {
    let patron = gestion.join(format!("epic-*/tickets/{ticket}.md"));
    let mut rutas: Vec<std::path::PathBuf> = Vec::new();
    if let Some(padre) = patron.parent() {
        if let Ok(epicas) = std::fs::read_dir(gestion) {
            let mut epicas: Vec<_> = epicas
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
                })
                .collect();
            epicas.sort();
            let nombre = patron
                .file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned());
            for epica in epicas {
                let _ = padre;
                let p = epica.join("tickets").join(&nombre);
                if p.is_file() {
                    rutas.push(p);
                }
            }
        }
    }
    rutas.sort();
    let Some(ruta) = rutas.first() else {
        return Vec::new();
    };
    let Ok(texto) = std::fs::read_to_string(ruta) else {
        return Vec::new();
    };
    let mut dentro = false;
    let mut salida = Vec::new();
    for linea in texto.lines() {
        if es_titulo_partes(linea) {
            dentro = true;
            continue;
        }
        if dentro && es_titulo(linea) {
            break;
        }
        if !dentro {
            continue;
        }
        let t = linea.trim_start();
        if let Some(resto) = t.strip_prefix('-').or_else(|| t.strip_prefix('*')) {
            let resto = resto.trim_start();
            if let Some((nombre, cola)) = nombre_vineta(resto) {
                salida.push((nombre.to_string(), ids_dep(cola)));
                continue;
            }
        }
        if let Some(cs) = celdas(linea) {
            if cs.len() >= 2
                && !cs[0].is_empty()
                && cs[0]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
                && cs[0]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
            {
                salida.push((cs[0].clone(), ids_dep(&cs[1..].join(" "))));
            }
        }
    }
    salida
}
