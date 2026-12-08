//! Command and rule normalization (RUST-84B).
//!
//! [`normalizar_comando`] gives the abstract shape of a command (worktree and
//! absolute paths become `<wt>`); [`normalizar_clave_bloqueo`] gives the
//! single point for the `bloqueo_guard` key (the guard rule, never the
//! command). Both mirror `scripts/core/signatures.py` with the same regex
//! literals, compiled once.
#![forbid(unsafe_code)]

use regex::Regex;
use sha1::{Digest, Sha1};
use std::sync::LazyLock;

fn builtin(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(re) => re,
        Err(_) => panic!("invalid builtin pattern"),
    }
}

/// Python `_WT = re.compile(r"[^\s'\"]*\.scrum-worktrees/[^\s'\"]*")`.
static WT: LazyLock<Regex> = LazyLock::new(|| builtin(r#"[^\s'"]*\.scrum-worktrees/[^\s'"]*"#));
/// Python `_ABS = re.compile(r"(?:/tmp|/private/tmp|/Users|/home)[^\s'\"]*")`.
static ABS: LazyLock<Regex> =
    LazyLock::new(|| builtin(r#"(?:/tmp|/private/tmp|/Users|/home)[^\s'"]*"#));
/// Python `re.sub(r"\s+", " ", ...)`.
static WS: LazyLock<Regex> = LazyLock::new(|| builtin(r"\s+"));
/// Python `re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", ...)`.
static RULE: LazyLock<Regex> = LazyLock::new(|| builtin(r"^[A-Za-z0-9][A-Za-z0-9_-]*$"));

/// Abstract shape of a command: worktree and absolute paths become `<wt>`.
pub fn normalizar_comando(cmd: &str) -> String {
    let cmd = WT.replace_all(cmd, "<wt>");
    let cmd = ABS.replace_all(cmd.as_ref(), "<wt>");
    let cmd = WS.replace_all(cmd.as_ref(), " ");
    cmd.trim().chars().take(200).collect()
}

/// Single point for the `bloqueo_guard` key: the guard rule, or `sin-regla`.
pub fn normalizar_clave_bloqueo(regla: &str) -> String {
    let clave = WS.replace_all(regla, " ");
    let clave = clave.trim();
    if clave.chars().count() < 2 || !RULE.is_match(clave) {
        return "sin-regla".to_string();
    }
    clave.to_string()
}

/// `sha1(output)` hex digest, first 8 chars: the repetition observation id.
pub fn obs_id(salida: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(salida.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(40);
    for byte in digest {
        hex.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        hex.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    hex[..8].to_string()
}
