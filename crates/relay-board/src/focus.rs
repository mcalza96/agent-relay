//! Focus files: anchors and checks as pure text transforms.
//!
//! Ports the pure half of `scripts/board/focus.py`: `anchor_lines`,
//! `anchor_text`, `tickets_header`, `avance_plan`, `clase_ticket`,
//! `errores_cabecera` and the per-file `check`. IO stays in the CLI layer;
//! `pm_lines`/`focus_dir` resolution too (needs the `roles` registry).
//! No `std::env`, no clock.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// End of the anchor: everything from here on is history (`## Archived`/`## Log`).
pub fn es_fin_ancla(linea: &str) -> bool {
    let t = linea.trim();
    if !t.starts_with("##") {
        return false;
    }
    let titulo = t.trim_start_matches('#').trim().to_lowercase();
    titulo == "archived" || titulo == "log"
}

/// Anchor lines: everything above `## Archived` (or legacy `## Log`).
pub fn anchor_lines(texto: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for linea in texto.lines() {
        if es_fin_ancla(linea) {
            break;
        }
        out.push(linea);
    }
    out
}

/// `<!-- path -->\n` plus the anchor lines, right-trimmed (`anchor_text`).
pub fn anchor_text(ruta: &str, texto: &str) -> String {
    format!(
        "<!-- {ruta} -->\n{}",
        anchor_lines(texto).join("\n").trim_end()
    )
}

/// `**Name:** value` header, or `None`.
pub fn header(texto: &str, nombre: &str) -> Option<String> {
    for linea in texto.lines() {
        let t = linea.trim();
        let pref = format!("**{nombre}:**");
        if let Some(resto) = t.strip_prefix(&pref) {
            return Some(resto.trim().to_string());
        }
    }
    None
}

/// Tickets of a `tickets: A, B, C` decision header, in order.
pub fn tickets_header(texto: &str) -> Vec<String> {
    for linea in texto.lines() {
        let t = linea.trim();
        for pref in ["tickets:", "Tickets:"] {
            if let Some(resto) = t.strip_prefix(pref) {
                return resto
                    .split(',')
                    .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
    }
    Vec::new()
}

/// Plan progress: closed count, total, and the first ticket still open.
pub struct Avance {
    pub main: usize,
    pub total: usize,
    pub sigue: Option<String>,
    pub motivo: String,
}

/// Advance of a plan over written states (`focus.avance_plan`).
pub fn avance_plan(
    tickets: &[String],
    estados: &HashMap<String, String>,
    motivos: &HashMap<String, String>,
) -> Avance {
    let main = tickets
        .iter()
        .filter(|t| crate::pendientes::is_closed(estados.get(*t).map_or("", String::as_str)))
        .count();
    let sigue = tickets
        .iter()
        .find(|t| !crate::pendientes::is_closed(estados.get(*t).map_or("", String::as_str)))
        .cloned();
    let motivo = sigue
        .as_ref()
        .map(|t| {
            motivos
                .get(t)
                .filter(|m| !m.trim().is_empty())
                .cloned()
                .or_else(|| estados.get(t).filter(|m| !m.trim().is_empty()).cloned())
                .unwrap_or_else(|| "sin fila".to_string())
        })
        .unwrap_or_default();
    Avance {
        main,
        total: tickets.len(),
        sigue,
        motivo,
    }
}

/// Ticket class from its file text (`mejora` default).
pub fn clase_de_texto(texto: &str) -> String {
    for linea in texto.lines() {
        let t = linea.trim().to_lowercase();
        if let Some(resto) = t.strip_prefix("clase:") {
            let v = resto.trim();
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    "mejora".to_string()
}

/// `clase_ticket`: only a header-valid ticket with a validated `bug` class
/// keeps `bug`, else `mejora` (mirrors `focus._cabecera_ticket`).
pub fn clase_ticket(texto: &str, buzones: &[String]) -> String {
    let (campos, flags) = cabecera_ticket(texto, buzones);
    if flags.is_empty()
        && campos.get("clase").is_some_and(|c| c == "bug")
        && campos
            .get("clase-validada")
            .is_some_and(|v| buzones.iter().any(|b| b == v))
    {
        "bug".to_string()
    } else {
        "mejora".to_string()
    }
}

/// Header keys of a ticket file with their validity flags.
fn cabecera_ticket(
    texto: &str,
    buzones: &[String],
) -> (std::collections::HashMap<String, String>, Vec<String>) {
    let mut campos = std::collections::HashMap::new();
    let mut flags = Vec::new();
    let mut resto = texto.trim_start();
    if resto.starts_with("# ") {
        resto = resto.split_once('\n').map_or("", |(_, r)| r).trim_start();
    }
    for linea in resto.lines() {
        let t = linea.trim_end();
        if t.trim().is_empty() || t.starts_with('#') || t.starts_with("```") || t.starts_with("~~~")
        {
            break;
        }
        let (clave, valor) = match parse_clave(t) {
            Some(kv) => kv,
            None => continue,
        };
        let admitida = if clave == "clase" {
            ["bug".to_string(), "mejora".to_string()].contains(&valor)
        } else {
            buzones.contains(&valor)
        };
        if campos.contains_key(&clave) {
            flags.push(format!("cabecera {clave}: clave repetida"));
        }
        if !admitida {
            flags.push(format!("cabecera {clave}: {valor:?} no admitido"));
        }
        campos.insert(clave, valor);
    }
    (campos, flags)
}

/// `**clase:** v` or `clase: v` for the ticket header keys.
fn parse_clave(linea: &str) -> Option<(String, String)> {
    let t = linea.trim();
    for clave in ["clase-validada", "clase"] {
        let negrita = format!("**{clave}:**");
        if let Some(resto) = t.strip_prefix(&negrita) {
            return Some((clave.to_string(), resto.trim().to_string()));
        }
        let plano = format!("{clave}:");
        if let Some(resto) = t.strip_prefix(&plano) {
            // `clase: v` but not `clase-validada:` when asking for `clase`.
            if clave == "clase" && resto.starts_with("-validada") {
                continue;
            }
            return Some((clave.to_string(), resto.trim().to_string()));
        }
    }
    None
}

/// Header errors of a ticket file (`errores_cabecera`): empty = valid.
pub fn errores_cabecera(texto: &str) -> Vec<String> {
    let mut errores = Vec::new();
    let clase = header(texto, "clase").or_else(|| {
        texto.lines().find_map(|l| {
            let t = l.trim();
            t.strip_prefix("clase:").map(|r| r.trim().to_string())
        })
    });
    match clase {
        None => errores.push("falta `clase:` (bug|mejora|chore)".to_string()),
        Some(c) if !["bug", "mejora", "chore"].contains(&c.to_lowercase().as_str()) => {
            errores.push(format!("clase inválida {c:?} (bug|mejora|chore)"));
        }
        _ => {}
    }
    errores
}

/// Kinds a directive row may declare.
pub const KINDS: [&str; 4] = ["objective", "constraint", "nuance", "decision"];

/// Check one focus file text; returns flag lines (`check` per file).
///
/// Mirrors `board/focus.py::check` messages (English) so `relay focus check`
/// matches the Python snapshot: level/state shape, duplicate ids, kinds,
/// statuses, executed/superseded rows still in the anchor, row length and
/// zero-or-several objectives in force.
pub fn check_texto(nombre: &str, texto: &str) -> Vec<String> {
    let mut flags = Vec::new();
    let estado = header(texto, "State").unwrap_or_default();
    let estado_ok = ["active", "paused"].contains(&estado.to_lowercase().as_str())
        || (estado.to_lowercase().starts_with("closed (") && estado.ends_with(')'));
    // Python reports missing/invalid state first.
    if header(texto, "State").is_none() {
        flags.push("no \"**State:**\" line (active, paused, or closed (YYYY-MM-DD))".to_string());
    } else if !estado_ok {
        flags.push(format!(
            "state {estado:?}: expected active, paused, or closed (YYYY-MM-DD)"
        ));
    }
    let nivel = header(texto, "Level").unwrap_or_default();
    if nivel == "epic" {
        flags.push(
            "level 'epic': the epic level is gone; its objective lives in the epic's EPIC.md"
                .to_string(),
        );
    } else if nivel != "project" && nivel != "line" {
        flags.push(format!(
            "level {nivel:?}: expected a \"**Level:**\" line with project or line"
        ));
    }
    // Directive rows in the anchor only (like `directives(anchor)`).
    let ancla = anchor_lines(texto);
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut en_fuerza: Vec<String> = Vec::new();
    for (i, linea) in ancla.iter().enumerate() {
        let t = linea.trim();
        if !t.starts_with('|') || t.contains("---") {
            continue;
        }
        let mut celdas: Vec<&str> = t.split('|').map(str::trim).collect();
        if celdas.first().is_some_and(|c| c.is_empty()) {
            celdas.remove(0);
        }
        while celdas.last().is_some_and(|c| c.is_empty()) {
            celdas.pop();
        }
        if celdas.len() < 2 {
            continue;
        }
        let id = celdas[0].trim();
        if id.eq_ignore_ascii_case("id") || id.is_empty() || !id.starts_with("D-") {
            continue;
        }
        let linea_n = i + 1;
        if let Some(primera) = ids.get(id) {
            flags.push(format!(
                "line {linea_n}: {id} repeats (first at line {primera})"
            ));
        } else {
            ids.insert(id.to_string(), linea_n);
        }
        let kind = celdas.get(1).map_or("", |s| s.trim()).to_lowercase();
        if !KINDS.contains(&kind.as_str()) {
            flags.push(format!(
                "line {linea_n}: {id} has kind {kind:?}, expected one of {}",
                ["constraint", "decision", "nuance", "objective"].join(", ")
            ));
        }
        let estado_fila = celdas.last().map_or("", |s| s.trim()).to_string();
        let estado_bajo = estado_fila.to_lowercase();
        let valido = estado_bajo == "in force"
            || estado_bajo.starts_with("superseded by d-")
            || estado_bajo.starts_with("suspended by d-")
            || (estado_bajo.starts_with("executed (") && estado_bajo.ends_with(')'));
        if !valido {
            flags.push(format!(
                "line {linea_n}: {id} has status {estado_fila:?}, expected in force, superseded or suspended by D-<n>, or executed (<report>)"
            ));
        }
        if estado_bajo.starts_with("executed") || estado_bajo.starts_with("superseded") {
            let verbo = estado_bajo.split_whitespace().next().unwrap_or("executed");
            flags.push(format!(
                "line {linea_n}: {id} is {verbo}: move it to ## Archived"
            ));
        }
        if linea.len() > 1500 {
            flags.push(format!(
                "line {linea_n}: {id} row is {} chars (max 1500): one directive per row",
                linea.len()
            ));
        }
        if kind == "objective" && estado_bajo == "in force" {
            en_fuerza.push(id.to_string());
        }
    }
    if en_fuerza.len() != 1 {
        let nombres = if en_fuerza.is_empty() {
            "none".to_string()
        } else {
            en_fuerza.join(", ")
        };
        flags.push(format!(
            "{} objectives in force ({nombres}): exactly one is expected",
            en_fuerza.len()
        ));
    }
    // Prefix with the file name like `check_dir` does (`{f}: {x}`); the CLI
    // adds the outer `FLAG `.
    flags
        .into_iter()
        .map(|f| format!("{nombre}: {f}"))
        .collect()
}

/// Focus dir of a path: the path itself when it holds `PROJECT.md`.
pub fn focus_dir_es(path: &Path) -> PathBuf {
    path.to_path_buf()
}
