//! STATUS row scan: the single walk over `epic-*/STATUS.md`.
//!
//! Ports `board/auto_close.py` (`TICKET_RE`, `CELDA`, `_celdas`,
//! `ticket_de_pedido`) and the scan half of `board/status.py` (`filas`,
//! `hay_status`, `reportado`, `revisar`) plus `worktree/state.py::lane`.
//! Byte semantics match the Python: unescaped pipes split, `\|` survives
//! inside the cell, short tables pad to four cells.

use std::path::{Path, PathBuf};

/// `auto_close.TICKET_RE`: the id is the prefix of a launch id before `--`.
pub fn ticket_de_pedido(pedido_id: &str) -> Option<String> {
    let ticket = pedido_id.split_once("--").map_or(pedido_id, |(t, _)| t);
    if es_ticket(ticket) {
        Some(ticket.to_string())
    } else {
        None
    }
}

/// `^[A-Za-z0-9][A-Za-z0-9._-]*$`.
pub fn es_ticket(texto: &str) -> bool {
    let mut bytes = texto.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_alphanumeric() => (),
        _ => return false,
    }
    texto
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

/// Ticket id inside the first cell (`mailbox.TICKET_RE`, prefix match).
pub fn id_primera(primera: &str) -> Option<String> {
    let bytes = primera.as_bytes();
    let mut j = 0;
    while j < bytes.len() && bytes[j].is_ascii_alphanumeric() {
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
        while k < bytes.len() && bytes[k].is_ascii_alphanumeric() {
            k += 1;
            len += 1;
        }
        if len == 0 {
            break;
        }
        j = k;
    }
    if j == 0 {
        None
    } else {
        Some(primera[..j].to_string())
    }
}

/// Split a STATUS row on unescaped pipes (`auto_close._celdas`).
pub fn celdas(linea: &str) -> Option<Vec<String>> {
    let texto = linea.trim();
    if !texto.starts_with('|') {
        return None;
    }
    let mut partes = Vec::new();
    let mut actual = String::new();
    let mut chars = texto.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            actual.push('|');
            chars.next();
        } else if c == '|' {
            partes.push(actual.trim().to_string());
            actual = String::new();
        } else {
            actual.push(c);
        }
    }
    partes.push(actual.trim().to_string());
    if partes.first().is_some_and(String::is_empty) {
        partes.remove(0);
    }
    if partes.last().is_some_and(String::is_empty) {
        partes.pop();
    }
    if partes.is_empty() {
        None
    } else {
        Some(partes)
    }
}

/// Sorted `epic-*/<archivo>` under the gestion dir.
pub fn tableros(gestion: &Path, archivo: &str) -> Vec<PathBuf> {
    let mut rutas = Vec::new();
    let Ok(epicas) = std::fs::read_dir(gestion) else {
        return rutas;
    };
    let mut epicas: Vec<PathBuf> = epicas
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
        })
        .collect();
    epicas.sort();
    for epica in epicas {
        if archivo.contains('*') {
            let Ok(entradas) = std::fs::read_dir(&epica) else {
                continue;
            };
            let mut dentro: Vec<PathBuf> = entradas
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.is_file()
                        && p.file_name().is_some_and(|n| {
                            let n = n.to_string_lossy();
                            n.starts_with("STATUS") && n.ends_with(".md")
                        })
                })
                .collect();
            dentro.sort();
            rutas.extend(dentro);
        } else {
            let ruta = epica.join(archivo);
            if ruta.is_file() {
                rutas.push(ruta);
            }
        }
    }
    rutas
}

/// One board row: `(path, line index, cells padded to 4)`.
///
/// `ticket` filters by exact id or the `"<id> "` title prefix, like `filas`.
pub fn filas(
    gestion: &Path,
    ticket: Option<&str>,
    archivo: &str,
) -> Vec<(PathBuf, usize, Vec<String>)> {
    let mut salida = Vec::new();
    for ruta in tableros(gestion, archivo) {
        let Ok(texto) = std::fs::read_to_string(&ruta) else {
            continue;
        };
        for (i, linea) in texto.split('\n').enumerate() {
            let Some(mut cs) = celdas(linea) else {
                continue;
            };
            if cs.len() < 2 {
                continue;
            }
            if let Some(t) = ticket {
                if !(cs[0] == t || cs[0].starts_with(&format!("{t} "))) {
                    continue;
                }
            }
            while cs.len() < 4 {
                cs.push(String::new());
            }
            salida.push((ruta.clone(), i, cs));
        }
    }
    salida
}

/// Live rows, or the archived STATUS when the ticket already left the board.
///
/// The archived board is history, not gone for the derivation: a freshly
/// archived row would flip `closed` to `pending` while its receipts are
/// intact. The live row wins when the ticket is in both.
pub fn filas_derivadas_fuente(gestion: &Path, ticket: &str) -> Vec<(PathBuf, usize, Vec<String>)> {
    let vivas = filas(gestion, Some(ticket), "STATUS.md");
    if vivas.is_empty() {
        filas(gestion, Some(ticket), "STATUS-archivo.md")
    } else {
        vivas
    }
}

/// Any `epic-*/STATUS.md` at all (`status.hay_status`).
pub fn hay_status(gestion: &Path) -> bool {
    !tableros(gestion, "STATUS.md").is_empty()
}

/// Written `reported` row of the ticket, or a `reported` substring in the
/// first cells (`status.reportado`, over `STATUS.md` and `STATUS-*.md`).
pub fn reportado(gestion: &Path, ticket: &str) -> bool {
    if ticket.is_empty() || ticket == "?" {
        return false;
    }
    for archivo in ["STATUS.md", "STATUS-*.md"] {
        for (_, _, cs) in filas(gestion, Some(ticket), archivo) {
            if estado_de(celdas_segura(&cs, 3)).as_deref() == Some("reported") {
                return true;
            }
            if cs.iter().take(4).skip(1).any(|c| c.contains("reported")) {
                return true;
            }
        }
    }
    false
}

fn celdas_segura(cs: &[String], i: usize) -> &str {
    cs.get(i).map(String::as_str).unwrap_or("")
}

/// Board states, longest first (`status.CONOCIDOS`).
pub const CONOCIDOS: [&str; 7] = [
    "in progress",
    "reported",
    "deferred",
    "returned",
    "pending",
    "dropped",
    "closed",
];

/// The state a cell opens with (`closed (auto: …)` → `closed`), or `None`.
pub fn estado_de(celda: &str) -> Option<String> {
    let texto = celda.trim().trim_matches('*').trim();
    for estado in CONOCIDOS {
        if let Some(resto) = texto.get(..estado.len()) {
            if resto == estado
                && texto[estado.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| c != '_' && !c.is_alphanumeric() && c != '-')
            {
                return Some(estado.to_string());
            }
        }
    }
    None
}

/// Rows with an unrecognized state (`status.revisar`, TABLERO-EN-CODIGO).
pub fn revisar(gestion: &Path) -> Vec<String> {
    let mut flags = Vec::new();
    for (ruta, i, cs) in filas(gestion, None, "STATUS.md") {
        if cs[0] == "Ticket" || cs[0].is_empty() {
            continue;
        }
        if cs
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|c| c == '-'))
        {
            continue;
        }
        if estado_de(&cs[3]).is_none() {
            flags.push(format!(
                "{}:{}: {}: la fila dice «{}», fuera del flujo (usa uno de: {})",
                ruta.display(),
                i + 1,
                cs[0].chars().take(40).collect::<String>().trim(),
                cs[3].chars().take(80).collect::<String>().trim(),
                CONOCIDOS.join(", "),
            ));
        }
    }
    flags
}

/// Normalized Lane of the ticket's only row (`worktree/state.py::lane`).
pub fn lane(gestion: &Path, ticket: &str) -> Option<String> {
    let filas = filas(gestion, Some(ticket), "STATUS.md");
    if filas.len() != 1 || filas[0].2.len() < 2 {
        return None;
    }
    Some(
        filas[0].2[1]
            .trim_matches(|c| c == '*' || c == ' ')
            .to_lowercase()
            .replace('-', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}
