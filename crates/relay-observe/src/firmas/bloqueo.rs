//! Guard-block signatures (RUST-84B).
//!
//! [`bloqueo_guard`] groups re-offenses of the guard by rule (catalog
//! [`REGLAS_GUARD`]); [`bloqueo_no_parsean`] counts lines that yield no
//! signature and [`bloqueo_primera_vez`] counts the single first-time line.
//! The line parser [`linea_bloqueo`] mirrors the Python `_linea_bloqueo` /
//! `_DESESCAPE` pair with the same regex literals, compiled once.
#![forbid(unsafe_code)]

use super::texto::{normalizar_clave_bloqueo, normalizar_comando};
use super::Firma;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::LazyLock;

fn builtin(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(re) => re,
        Err(_) => panic!("invalid builtin pattern"),
    }
}

/// Python `_LINEA_BLOQUEO` (matched against the stripped line, like
/// `re.match`: hence the leading `^`).
static LINEA: LazyLock<Regex> =
    LazyLock::new(|| builtin(r#"^(\S+)\s+(\S+)\s+"((?:[^"\\]|\\.)*)"\s+(\S+)(.*)$"#));
/// Python `_DESESCAPE = re.compile(r'\\(["\\])')`.
static DESESCAPE: LazyLock<Regex> = LazyLock::new(|| builtin(r#"\\(["\\])"#));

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
    let caps = LINEA.captures(texto)?;
    let sid = caps.get(2)?.as_str().to_string();
    let cmd = DESESCAPE
        .replace_all(caps.get(3)?.as_str(), "$1")
        .to_string();
    let regla = caps.get(4)?.as_str().to_string();
    Some((sid, cmd, regla))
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
    for (cmd, regla) in lineas_sesion(bloqueos, sid) {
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
