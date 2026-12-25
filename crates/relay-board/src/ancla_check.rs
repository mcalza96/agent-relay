//! Focus lint for `relay ancla` flags (RUST-ANCLA).
//!
//! Native port of the per-file `board/focus.py::check`: what lets an
//! objective drift, one flag per line. `check_dir` (folder lint, stale
//! lines, decisiones) is NOT part of the anchor: `ancla_flags` only calls
//! this on the files the anchor included.

use super::ancla::{encabezado, estado, lineas_ancla};

/// Row of the directives table.
#[derive(Debug, Clone)]
pub struct Directiva {
    /// `D-<n>` id.
    pub id: String,
    /// objective, constraint, nuance or decision.
    pub clase: String,
    /// Date cell.
    pub fecha: String,
    /// Status cell.
    pub estado: String,
    /// Line number (1-based) in the anchor.
    pub linea: usize,
    /// Supersedes cell, when the table has the column.
    pub sustituye: Option<String>,
    /// Scope cell (`Scope` column, or the third cell in the plain shape).
    pub ambito: String,
    /// Human's words cell (`Human's words` column, or the fourth cell).
    pub texto: String,
    /// `When` cell: empty when the table has no such column (always).
    pub cuando: String,
}

impl Directiva {
    /// Whether the row only applies when creating tickets.
    #[must_use]
    pub fn es_solo_ticket(&self) -> bool {
        cuando_es_ticket(&self.cuando)
    }

    /// Whether the `When` value is one of the known values.
    #[must_use]
    pub fn cuando_conocido(&self) -> bool {
        cuando_conocido(&self.cuando)
    }
}

/// `ticket` in a `When` cell (surrounding space does not count).
#[must_use]
pub fn cuando_es_ticket(cuando: &str) -> bool {
    cuando.trim().eq_ignore_ascii_case("ticket")
}

/// Known `When` values: always (empty, `—` or `-`) or `ticket`.
#[must_use]
pub fn cuando_conocido(cuando: &str) -> bool {
    let v = cuando.trim();
    v.is_empty() || v == "—" || v == "-" || cuando_es_ticket(v)
}

const CLASES: [&str; 4] = ["constraint", "decision", "nuance", "objective"];
const MAX_FILA: usize = 1500;

/// A directive id: `D-` plus alphanumerics and inner dashes (`D-51`,
/// `D-3b`, `D-CIFRAS`, `D-PO1` in the real files), starting and ending
/// on an alphanumeric.
fn es_id(texto: &str) -> bool {
    let Some(resto) = texto.strip_prefix("D-") else {
        return false;
    };
    !resto.is_empty()
        && resto.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && resto
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && resto
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric())
}

/// Split a table row through the one board reader (`\|` stays inside its
/// cell). A row without outer pipes keeps the plain `strip("|")` split.
fn celdas(linea: &str) -> Vec<String> {
    relay_core::status_table::cells(linea).unwrap_or_else(|| {
        linea
            .trim()
            .trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect()
    })
}

/// Rows of the directives table over the anchor lines.
#[must_use]
pub fn directivas(ancla: &[&str]) -> Vec<Directiva> {
    let mut encontradas = Vec::new();
    let mut cols: Option<Vec<String>> = None;
    for (i, linea) in ancla.iter().enumerate() {
        let cs = celdas(linea);
        if cs.first().is_some_and(|c| c == "Id") {
            cols = Some(cs);
        } else if cs.len() >= 6 && es_id(&cs[0]) {
            let n = i + 1;
            let con_columnas = match cols {
                Some(ref columnas) => {
                    cs.len() == columnas.len()
                        && columnas.contains(&"Date".to_string())
                        && columnas.contains(&"Status".to_string())
                }
                None => false,
            };
            if con_columnas {
                let Some(ref columnas) = cols else { continue };
                let fila: std::collections::HashMap<&str, &str> = columnas
                    .iter()
                    .zip(cs.iter())
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                encontradas.push(Directiva {
                    id: cs[0].clone(),
                    clase: cs[1].clone(),
                    fecha: fila.get("Date").unwrap_or(&"").to_string(),
                    estado: fila.get("Status").unwrap_or(&"").to_string(),
                    linea: n,
                    sustituye: fila.get("Supersedes").map(|s| s.to_string()),
                    ambito: fila.get("Scope").unwrap_or(&"").to_string(),
                    texto: fila.get("Human's words").unwrap_or(&"").to_string(),
                    cuando: fila.get("When").map(|s| s.to_string()).unwrap_or_default(),
                });
            } else {
                encontradas.push(Directiva {
                    id: cs[0].clone(),
                    clase: cs[1].clone(),
                    fecha: cs[cs.len() - 2].clone(),
                    estado: cs[cs.len() - 1].clone(),
                    linea: n,
                    sustituye: None,
                    ambito: cs.get(2).cloned().unwrap_or_default(),
                    texto: cs.get(3).cloned().unwrap_or_default(),
                    cuando: String::new(),
                });
            }
        }
    }
    encontradas
}

/// `superseded by <id>` search (the lint cites drift, it never edits).
fn cita_sustituido(texto: &str) -> Option<String> {
    for (i, _) in texto.char_indices() {
        if let Some(cola) = texto[i..].strip_prefix("superseded by D-") {
            let id = id_desde(cola);
            if !id.is_empty() {
                return Some(format!("D-{id}"));
            }
        }
    }
    None
}

/// DID tail at the start of `cola` (`[A-Z]*\d+` prefix).
fn id_desde(cola: &str) -> String {
    let mut fin = 0;
    for c in cola.chars() {
        if c.is_ascii_uppercase() {
            fin += c.len_utf8();
        } else {
            break;
        }
    }
    let mut digitos = 0;
    for c in cola[fin..].chars() {
        if c.is_ascii_digit() {
            digitos += c.len_utf8();
        } else {
            break;
        }
    }
    if digitos == 0 {
        return String::new();
    }
    cola[..fin + digitos].to_string()
}

/// Whether a status cell counts as in force (`STATUS_OK.match`, prefix).
fn estado_ok(estado: &str) -> bool {
    if estado == "in force" {
        return true;
    }
    if let Some(resto) = estado.strip_prefix("in force") {
        if resto
            .chars()
            .next()
            .is_some_and(|c| !c.is_alphanumeric() && c != '_')
        {
            return true;
        }
    }
    for prefijo in ["superseded by D-", "suspended by D-"] {
        if let Some(cola) = estado.strip_prefix(prefijo) {
            if !id_desde(cola).is_empty() {
                return true;
            }
        }
    }
    if let Some(cola) = estado.strip_prefix("executed (") {
        if cola.find(')').is_some_and(|cierre| cierre > 0) {
            return true;
        }
    }
    false
}

/// Flags of one focus file (empty when the file is clean).
#[must_use]
pub fn revisar(texto: &str, max_lineas: usize, max_bytes: usize) -> Vec<String> {
    let mut flags = Vec::new();
    match estado(texto) {
        None => flags
            .push("no \"**State:**\" line (active, paused, or closed (YYYY-MM-DD))".to_string()),
        Some(e) => {
            let cerrada = (e == "active" || e == "paused")
                || (e.starts_with("closed (")
                    && e.ends_with(')')
                    && e.len() == "closed (YYYY-MM-DD)".len()
                    && e[8..18].chars().enumerate().all(|(i, c)| {
                        if [4, 7].contains(&i) {
                            c == '-'
                        } else {
                            c.is_ascii_digit()
                        }
                    }));
            if !cerrada {
                flags.push(format!(
                    "state '{e}': expected active, paused, or closed (YYYY-MM-DD)"
                ));
            }
        }
    }
    match encabezado(texto, "Level") {
        Some(nivel) if nivel == "line" => flags.push(
            "level 'line': the line level is gone; its directives live in the epic's EPIC.md"
                .to_string(),
        ),
        Some(nivel) if nivel == "project" || nivel == "epic" => {}
        Some(nivel) => flags.push(format!(
            "level '{nivel}': expected a \"**Level:**\" line with project or epic"
        )),
        None => flags
            .push("level 'None': expected a \"**Level:**\" line with project or epic".to_string()),
    }
    let ancla = lineas_ancla(texto);
    if ancla.len() > max_lineas {
        flags.push(format!(
            "anchor is {} lines (max {max_lineas}): archive superseded directives, or the work has too many open fronts (rule 7)",
            ancla.len()
        ));
    }
    let tamano = ancla.join("\n").len();
    if tamano > max_bytes {
        flags.push(format!(
            "anchor is {tamano} bytes (max {max_bytes}): archive executed and superseded directives; never summarize the human's words to fit"
        ));
    }
    let ds = directivas(&ancla);
    let mut todas: std::collections::HashMap<String, Directiva> = std::collections::HashMap::new();
    for d in directivas(&texto.lines().collect::<Vec<_>>()) {
        todas.insert(d.id.clone(), d);
    }
    if !ds.is_empty() && ds.iter().all(|d| d.sustituye.is_none()) {
        flags.push(
            "the directives table has no Supersedes column: add it before Status and fill each row with the ids it makes obsolete, or — after checking"
                .to_string(),
        );
    }
    flags.extend(banderas_sustituye(&ds, &todas));
    let mut vistas: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for d in &ds {
        if let Some(primera) = vistas.insert(d.id.as_str(), d.linea) {
            flags.push(format!(
                "line {}: {} repeats (first at line {primera})",
                d.linea, d.id
            ));
        }
        if !CLASES.contains(&d.clase.as_str()) {
            flags.push(format!(
                "line {}: {} has kind '{}', expected one of constraint, decision, nuance, objective",
                d.linea, d.id, d.clase
            ));
        }
        if !d.cuando_conocido() {
            flags.push(format!(
                "line {}: {} has When '{}', expected empty, —, - or ticket (treated as always)",
                d.linea,
                d.id,
                d.cuando.trim()
            ));
        }
        if !estado_ok(&d.estado) {
            flags.push(format!(
                "line {}: {} has status '{}', expected in force, superseded or suspended by D-<n>, or executed (<report>)",
                d.linea, d.id, d.estado
            ));
        }
        let verbo = d.estado.split_whitespace().next().unwrap_or("");
        if verbo == "executed" || verbo == "superseded" {
            flags.push(format!(
                "line {}: {} is {verbo}: move it to ## Archived",
                d.linea, d.id
            ));
        }
        if ancla[d.linea - 1].chars().count() > MAX_FILA {
            flags.push(format!(
                "line {}: {} row is {} chars (max {MAX_FILA}): one directive per row",
                d.linea,
                d.id,
                ancla[d.linea - 1].chars().count()
            ));
        }
    }
    // A superseded status naming an id that does not exist is drift.
    let todos_ids: std::collections::HashSet<&str> =
        todas.values().map(|d| d.id.as_str()).collect();
    let mut por_linea: Vec<&Directiva> = todas.values().collect();
    por_linea.sort_by_key(|d| d.linea);
    for d in por_linea {
        let Some(citado) = cita_sustituido(&d.estado) else {
            continue;
        };
        if !todos_ids.contains(citado.as_str()) {
            flags.push(format!(
                "line {}: {} is superseded by {citado}, which does not exist",
                d.linea, d.id
            ));
        }
    }
    let vigentes: Vec<&Directiva> = ds
        .iter()
        .filter(|d| d.clase == "objective" && d.estado == "in force")
        .collect();
    if vigentes.len() != 1 {
        let nombres = vigentes
            .iter()
            .map(|d| d.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let nombres = if nombres.is_empty() {
            "none".to_string()
        } else {
            nombres
        };
        flags.push(format!(
            "{} objectives in force ({nombres}): exactly one is expected",
            vigentes.len()
        ));
    }
    flags
}

/// A new directive names what it makes obsolete, and each name it cites is
/// marked superseded by it.
fn banderas_sustituye(
    ds: &[Directiva],
    todas: &std::collections::HashMap<String, Directiva>,
) -> Vec<String> {
    let mut flags = Vec::new();
    for d in ds {
        let Some(sust) = d.sustituye.as_deref() else {
            continue;
        };
        let v = sust.trim();
        if v.is_empty() {
            flags.push(format!(
                "line {}: {} has an empty Supersedes: write the ids it makes obsolete, or — after checking the directives in force",
                d.linea, d.id
            ));
            continue;
        }
        if v == "—" || v == "-" {
            continue;
        }
        for viejo in v
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            if !es_id(viejo) {
                flags.push(format!(
                    "line {}: {} supersedes '{viejo}': expected D-<n> ids or —",
                    d.linea, d.id
                ));
            } else if !todas.contains_key(viejo) {
                flags.push(format!(
                    "line {}: {} supersedes {viejo}, which does not exist",
                    d.linea, d.id
                ));
            } else if todas[viejo].estado != format!("superseded by {}", d.id) {
                flags.push(format!(
                    "line {}: {} supersedes {viejo}, which is still '{}': mark it superseded by {} and move it to ## Archived",
                    d.linea, d.id, todas[viejo].estado, d.id
                ));
            }
        }
    }
    flags
}
