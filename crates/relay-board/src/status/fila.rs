//! One STATUS row: parsing, reading and rewriting cells.
#![forbid(unsafe_code)]

use super::CONOCIDOS;

/// Split a STATUS row on unescaped pipes (`CELDA`).
fn partir(trozos: &mut Vec<String>, linea: &str) {
    let mut actual = String::new();
    let mut anterior = '\0';
    for c in linea.chars() {
        if c == '|' && anterior != '\\' {
            trozos.push(std::mem::take(&mut actual));
        } else {
            actual.push(c);
        }
        anterior = c;
    }
    trozos.push(actual);
}

/// Parse a STATUS row into cells (`_celdas`).
#[must_use]
pub fn celdas(linea: &str) -> Option<Vec<String>> {
    let texto = linea.trim();
    if !texto.starts_with('|') {
        return None;
    }
    let mut trozos = Vec::new();
    partir(&mut trozos, texto);
    let mut celdas: Vec<String> = trozos.iter().map(|c| c.trim().to_string()).collect();
    if celdas.first().is_some_and(String::is_empty) {
        celdas.remove(0);
    }
    if celdas.last().is_some_and(String::is_empty) {
        celdas.pop();
    }
    if celdas.is_empty() {
        None
    } else {
        Some(celdas)
    }
}

fn es_limite(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The state a cell opens with (`closed (auto: …)` → `closed`), if any.
#[must_use]
pub fn estado_de(celda: &str) -> Option<String> {
    let texto = celda.trim().trim_matches('*').trim();
    for estado in CONOCIDOS {
        if let Some(resto) = texto.strip_prefix(estado) {
            if resto.chars().next().is_none_or(|c| !es_limite(c)) {
                return Some((*estado).to_string());
            }
        }
    }
    None
}

/// A ticket id (`TICKET_RE`): ASCII alphanumerics, dots, underscores, dashes.
#[must_use]
pub fn es_ticket(texto: &str) -> bool {
    let mut letras = texto.chars();
    if !letras.next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    texto
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}
