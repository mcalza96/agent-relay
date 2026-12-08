//! Guard-block signatures (RUST-84B).
//!
//! [`bloqueo_guard`] groups re-offenses of the guard by rule (catalog
//! [`REGLAS_GUARD`]); [`bloqueo_no_parsean`] counts lines that yield no
//! signature and [`bloqueo_primera_vez`] counts the single first-time line.
//! The line parser [`linea_bloqueo`] mirrors the Python
//! `_linea_bloqueo`/`_DESESCAPE` pair without regex.
#![forbid(unsafe_code)]

use super::texto::{normalizar_clave_bloqueo, normalizar_comando};
use super::Firma;
use serde_json::Value;
use std::collections::BTreeMap;

/// The only rule catalog the guard really emits (reader chokepoint).
pub const REGLAS_GUARD: &[&str] = &[
    "escritura-principal",
    "subagente-rol",
    "servidor-duplicado",
    "tope-servidores",
    "segundo-plano",
    "sleep-loop",
    "sleep-umbral",
    "espera-vacia",
    "launchctl-barrido",
    "copia-repo",
    "pkill-bloqueado",
    "kill-lsof-bloqueado",
    "kill-protegido",
    "kill-ajeno",
    "git-stash",
    "git-checkout",
    "git-reset-hard",
    "git-clean",
    "git-add-todo",
    "git-commit-todo",
    "git-cierre-administrado",
    "integrar-a-main",
    "pm-sesion-directa",
    "mensaje-dolar",
    "skill-instalada",
    "sesion-solo-po",
    "error-plugin",
    "question",
    "sesion-relevada",
    "publicar-solo-dueno",
    "mergear-solo-po",
    "status-solo-statuspy",
    "away-owner-only",
    "skill-forzar-po",
];

/// Whether the rule belongs to the catalog.
fn en_catalogo(regla: &str) -> bool {
    REGLAS_GUARD.contains(&regla)
}

/// `fecha sid "cmd" regla resto` -> `(sid, cmd, regla)`.
///
/// Understands the current `logBloqueo` escaped quotes (`\"` is a literal
/// `"`, `\\` is a literal `\`; any other `\x` stays intact). A bare `"`
/// still closes the field, like the pre-DREAM-F7 lines.
pub fn linea_bloqueo(linea: &str) -> Option<(String, String, String)> {
    let texto = linea.trim();
    let (_fecha, resto) = ficha(texto)?;
    let (sid, resto) = ficha(resto)?;
    // Both gaps the Python pattern requires: whitespace before the quote
    // (`"cmd"x` never parses) and whitespace after it (`sid"cmd"` neither).
    if !resto.starts_with(char::is_whitespace) {
        return None;
    }
    let resto = resto.trim_start_matches(char::is_whitespace);
    let resto = resto.strip_prefix('"')?;
    let (cmd, resto) = tomar_campo(resto)?;
    if !resto.starts_with(char::is_whitespace) {
        return None;
    }
    let (regla, _) = ficha(resto)?;
    Some((sid.to_string(), desescape(cmd), regla.to_string()))
}

/// Leading non-blank token and the rest (`None` on blank input).
fn ficha(texto: &str) -> Option<(&str, &str)> {
    let inicio = texto.find(|c: char| !c.is_whitespace())?;
    let fin = texto[inicio..]
        .find(char::is_whitespace)
        .map_or(texto.len(), |i| inicio + i);
    Some((&texto[inicio..fin], &texto[fin..]))
}

/// Reads up to the closing unescaped `"` (backslash escapes any next char).
fn tomar_campo(texto: &str) -> Option<(String, &str)> {
    let mut cmd = String::new();
    let mut chars = texto.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some((_, siguiente)) => {
                    cmd.push('\\');
                    cmd.push(siguiente);
                }
                None => return None,
            }
        } else if c == '"' {
            return Some((cmd, &texto[i + 1..]));
        } else {
            cmd.push(c);
        }
    }
    None
}

/// `\\(["\\])` -> the char itself; any other `\x` stays intact.
fn desescape(cmd: String) -> String {
    let mut salida = String::with_capacity(cmd.len());
    let mut chars = cmd.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(siguiente @ ('"' | '\\')) => salida.push(siguiente),
                Some(otro) => {
                    salida.push('\\');
                    salida.push(otro);
                }
                None => salida.push('\\'),
            }
        } else {
            salida.push(c);
        }
    }
    salida
}

/// The log lines as a list (the bridge accepts one string or a list).
fn lineas(bloqueos: &Value) -> Vec<String> {
    match bloqueos {
        Value::String(s) => s.lines().map(str::to_string).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Catalog `(cmd, regla)` lines of the session, without background ones.
fn lineas_sesion(bloqueos: &Value, sid: Option<&str>) -> Vec<(String, String)> {
    let mut salida = Vec::new();
    for linea in lineas(bloqueos) {
        let (lsid, cmd, regla) = match linea_bloqueo(&linea) {
            Some(p) => p,
            None => continue,
        };
        if sid.is_some_and(|s| s != lsid) {
            continue;
        }
        if regla == "segundo-plano" || !en_catalogo(&regla) {
            continue;
        }
        salida.push((cmd, regla));
    }
    salida
}

/// Guard re-offenses in the session (n≥2), without background ones.
///
/// Key = guard rule ([`normalizar_clave_bloqueo`]). Only catalog rules
/// count: an unknown rule yields no signature (see [`bloqueo_no_parsean`]).
/// Each blocked line counts in `n`; the evidence keeps the first 3
/// normalized commands.
pub fn bloqueo_guard(bloqueos: &Value, sid: Option<&str>) -> Vec<Firma> {
    let mut grupos: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for linea in lineas(bloqueos) {
        let (lsid, cmd, regla) = match linea_bloqueo(&linea) {
            Some(p) => p,
            None => continue,
        };
        if sid.is_some_and(|s| s != lsid) {
            continue;
        }
        if regla == "segundo-plano" || !en_catalogo(&regla) {
            continue;
        }
        grupos
            .entry(normalizar_clave_bloqueo(&regla))
            .or_default()
            .push(normalizar_comando(&cmd));
    }
    grupos
        .into_iter()
        .filter(|(_, items)| items.len() >= 2)
        .map(|(clave, items)| {
            Firma::nueva(
                "bloqueo_guard",
                clave,
                items.len(),
                items.into_iter().take(3).collect(),
            )
        })
        .collect()
}

/// Lines that yield no signature: unparseable ones plus catalog-outside
/// rules (`segundo-plano` excluded: understood and excluded by design).
pub fn bloqueo_no_parsean(bloqueos: &Value, sid: Option<&str>) -> usize {
    let mut n = 0;
    for linea in lineas(bloqueos) {
        let (lsid, _, regla) = match linea_bloqueo(&linea) {
            Some(p) => p,
            None => {
                n += 1;
                continue;
            }
        };
        if sid.is_some_and(|s| s != lsid) {
            continue;
        }
        if regla == "segundo-plano" {
            continue;
        }
        if !en_catalogo(&regla) {
            n += 1;
        }
    }
    n
}

/// 1 when the session has exactly one guard line (first time).
pub fn bloqueo_primera_vez(bloqueos: &Value, sid: Option<&str>) -> usize {
    usize::from(lineas_sesion(bloqueos, sid).len() == 1)
}
