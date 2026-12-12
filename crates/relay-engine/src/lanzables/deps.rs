//! Lane, mark and `Depends on` parsers (mirror `board.launchable`).

#![forbid(unsafe_code)]

use std::collections::BTreeSet;

/// Owning mailbox of a lane cell (`pm/ejecutable` → `PM-ejecutable`).
///
/// Case-insensitive like `re.match(r"(?i)pm[/-](.+)", token)`; without the
/// prefix the token itself must name a mailbox.
pub fn pm_de_lane(lane: &str, pms: &[String]) -> Option<String> {
    let token = lane
        .split(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("");
    let mut rest = None;
    for prefijo in ["pm/", "pm-", "PM/", "PM-"] {
        if let Some(r) = token.strip_prefix(prefijo) {
            if !r.is_empty() {
                rest = Some(r);
            }
            break;
        }
    }
    // `Pm/` and other cases: ASCII case-insensitive `pm[/-]`.
    let resto = rest.or_else(|| {
        if token.len() > 3
            && token[..2].eq_ignore_ascii_case("pm")
            && (token.as_bytes()[2] == b'/' || token.as_bytes()[2] == b'-')
            && !token[3..].is_empty()
        {
            Some(&token[3..])
        } else {
            None
        }
    });
    let candidatos: Vec<String> = match resto {
        Some(r) => vec![format!("PM-{r}")],
        None => vec![token.to_string()],
    };
    for cand in candidatos {
        for pm in pms {
            if pm.eq_ignore_ascii_case(&cand) {
                return Some(pm.clone());
            }
        }
    }
    None
}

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
/// the historic prose scan (`DEP_RE`). Closed tickets are filtered out.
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
        let mut vistos = BTreeSet::new();
        for id in ids_en_prosa(&texto) {
            if id != ticket {
                vistos.insert(id);
            }
        }
        deps = vistos.into_iter().collect();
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
/// Like the Python field parser (`([A-Z][A-Z0-9]*(?:-[A-Z0-9]+)*)\b`): the
/// hyphenated tail is optional, so `PRED` matches as well as `T-UNO`.
pub(crate) fn id_al_inicio(parte: &str) -> Option<String> {
    let t = parte.trim_start();
    let bytes = t.as_bytes();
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
    if j == 0 {
        return None;
    }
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
    }
    let cabeza = &t[..j];
    if j < bytes.len() && {
        let c = bytes[j] as char;
        c == '_' || c.is_alphanumeric()
    } {
        return None;
    }
    Some(cabeza.to_string())
}

/// Historic prose scan: uppercase `A-Z…(-…)+` ids (`DEP_RE`).
fn ids_en_prosa(texto: &str) -> Vec<String> {
    let bytes = texto.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if (bytes[i] as char).is_ascii_uppercase() {
            let ini = i;
            let mut j = i;
            while j < bytes.len() && (bytes[j] as char).is_ascii_uppercase() {
                j += 1;
            }
            while j < bytes.len() && (bytes[j] as char).is_ascii_digit() {
                j += 1;
            }
            let mut con_guion = false;
            loop {
                if bytes.get(j) != Some(&b'-') {
                    break;
                }
                let mut k = j + 1;
                let mut len = 0;
                while k < bytes.len()
                    && ((bytes[k] as char).is_ascii_uppercase()
                        || (bytes[k] as char).is_ascii_digit())
                {
                    k += 1;
                    len += 1;
                }
                if len == 0 {
                    break;
                }
                j = k;
                con_guion = true;
            }
            if con_guion {
                let antes = ini > 0 && {
                    let c = bytes[ini - 1] as char;
                    c == '_' || c.is_alphanumeric()
                };
                let despues = j < bytes.len() && {
                    let c = bytes[j] as char;
                    c == '_' || c.is_alphanumeric()
                };
                if !antes && !despues {
                    out.push(texto[ini..j].to_string());
                }
            }
            i = j.max(ini + 1);
        } else {
            i += 1;
        }
    }
    out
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
