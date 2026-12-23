//! Friction signatures (RUST-84B R6): native port of `scripts/core/signatures.py`.
#![forbid(unsafe_code)]
use regex::Regex;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::{collections::BTreeMap, sync::LazyLock};
fn rx(patron: &str) -> Regex {
    Regex::new(patron).unwrap_or_else(|e| panic!("firma: regex inválida: {e}"))
}
static WT: LazyLock<Regex> = LazyLock::new(|| {
    rx(&format!(
        r#"[^\s'"]*{}/[^\s'"]*"#,
        regex::escape(relay_core::fs::WORKTREES)
    ))
});
static ABS: LazyLock<Regex> = LazyLock::new(|| rx(r#"(?:/tmp|/private/tmp|/Users|/home)[^\s'"]*"#));
static WS: LazyLock<Regex> = LazyLock::new(|| rx(r"\s+"));
static USO: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"(?i)usage:|unrecognized arguments|unexpected (?:positional )?argument|invalid choice")
});
static BLOQ: LazyLock<Regex> = LazyLock::new(|| rx(r"bloqueado:\s*([A-Za-z0-9][A-Za-z0-9_-]*)"));
static LINEA: LazyLock<Regex> =
    LazyLock::new(|| rx(r#"^(\S+)\s+(\S+)\s+"((?:[^"\\]|\\.)*)"\s+(\S+)(.*)$"#));
static DES: LazyLock<Regex> = LazyLock::new(|| rx(r#"\\(["\\])"#));
static TOK: LazyLock<Regex> = LazyLock::new(|| rx(r#""([^"\\]|\\.)*"|'[^']*'|\S+"#));
static ESPERA: LazyLock<Regex> = LazyLock::new(|| rx(r"^\s*(?:.*/)?(true|echo|ps|sleep)(\s|$)"));
static CATALOGO: LazyLock<Regex> = LazyLock::new(|| rx(&format!("^(?:{REGLAS})$")));
pub const REGLAS: &str = "escritura-principal|subagente-rol|servidor-duplicado|tope-servidores|segundo-plano|sleep-loop|sleep-umbral|espera-vacia|sondeo|launchctl-barrido|copia-repo|pkill-bloqueado|kill-lsof-bloqueado|kill-protegido|kill-ajeno|git-stash|git-checkout|git-reset-hard|git-clean|git-add-todo|git-commit-todo|git-cierre-administrado|git-interactive-editor|integrar-a-main|pm-sesion-directa|mensaje-dolar|skill-instalada|sesion-solo-po|error-plugin|question|sesion-relevada|publicar-solo-dueno|mergear-solo-po|status-solo-statuspy|away-owner-only|maqueta-aprobar-solo-dueno|skill-forzar-po|full-suite-dev|unbounded-scan";
fn nueva(clase: &str, clave: String, e: Vec<String>) -> Value {
    json!({"clase": clase, "clave": clave, "n": e.len(), "evidencia": &e[..e.len().min(3)]})
}
fn cuenta(clase: &str, clave: String, n: usize) -> Value {
    json!({"clase": clase, "clave": clave, "n": n, "evidencia": []})
}
fn junta(g: BTreeMap<String, Vec<String>>, clase: &str) -> Vec<Value> {
    g.into_iter().map(|(k, v)| nueva(clase, k, v)).collect()
}
fn cad<'a>(e: &'a Value, k: &str) -> &'a str {
    e.get(k).and_then(Value::as_str).unwrap_or("")
}
pub fn normalizar_comando(cmd: &str) -> String {
    let a = WT.replace_all(cmd, "<wt>").into_owned();
    let b = ABS.replace_all(&a, "<wt>");
    let c = WS.replace_all(&b, " ");
    c.trim().chars().take(200).collect()
}
fn base(ruta: &str) -> &str {
    ruta.rsplit('/').next().unwrap_or(ruta)
}
fn toks(cmd: &str) -> impl Iterator<Item = &str> {
    TOK.find_iter(cmd)
        .map(|m| m.as_str().trim_matches(['"', '\'']))
}
const INTERPS: &[&str] = &["python3", "python", "node", "deno", "bun", "bash", "sh"];
fn clave_cli(cmd: &str) -> String {
    let mut t: Vec<&str> = toks(cmd).collect();
    let n = t.iter().take_while(|x| INTERPS.contains(x)).count();
    t.drain(..n);
    for (j, x) in t.iter().enumerate() {
        if [".py", ".js", ".sh"].iter().any(|e| base(x).ends_with(e)) {
            let b = base(x);
            return match t.get(j + 1).filter(|s| !s.starts_with('-')) {
                Some(s) => format!("{b} {s}"),
                None => b.into(),
            };
        }
    }
    match t[..] {
        [] => String::new(),
        [a] => base(a).into(),
        [a, b, ..] if !b.starts_with('-') => format!("{} {b}", base(a)),
        [a, ..] => base(a).into(),
    }
}
fn herramienta(e: &Value) -> String {
    let d = cad(e, "herramienta");
    if matches!(d.split(':').next(), Some("shell") | Some("bash")) {
        return clave_cli(cad(e, "comando"));
    }
    d.into()
}
const LITERALES: &[(&str, &str)] = &[
    ("Could not find oldString", "oldString"),
    ("No changes to apply", "sin-cambios"),
    ("matches for oldString", "oldstring-multiple"),
];
fn tipo(salida: &str, error: &str, exit: Option<i64>) -> String {
    let t = format!("{error} {salida}");
    if let Some((_, n)) = LITERALES.iter().find(|(a, _)| t.contains(a)) {
        return n.to_string();
    }
    if USO.is_match(&t) {
        return "uso".to_string();
    }
    if let Some(r) = BLOQ.captures(&t).and_then(|c| c.get(1)) {
        return format!("bloqueo-{}", r.as_str());
    }
    exit.filter(|&n| n != 0)
        .map(|n| format!("exit-{n}"))
        .unwrap_or_else(|| "error".into())
}
fn repeticion(eventos: &[Value], umbral: usize) -> Vec<Value> {
    let mut g: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in eventos {
        let cmd = cad(e, "comando");
        if cmd.is_empty() || ESPERA.is_match(cmd) {
            continue;
        }
        let h = format!("{:x}", Sha1::digest(cad(e, "salida").as_bytes()));
        let nc = normalizar_comando(cmd);
        let k = format!("{nc} obs:{}", &h[..8]);
        g.entry(k).or_default().push(nc);
    }
    g.retain(|_, v| v.len() >= umbral);
    junta(g, "repeticion")
}
fn error_herramienta(eventos: &[Value]) -> Vec<Value> {
    let mut g: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in eventos {
        let s = cad(e, "salida");
        let err = cad(e, "error");
        let x = e.get("exit").and_then(Value::as_i64);
        let t = format!("{err} {s}");
        let mala = err.is_empty() && !(x.is_some_and(|n| n != 0) && USO.is_match(&t));
        if mala || herramienta(e).is_empty() {
            continue;
        }
        let k = format!("{}:{}", herramienta(e), tipo(s, err, x));
        let mut ev: String = s.chars().take(120).collect();
        if ev.is_empty() {
            ev = cad(e, "error").chars().take(120).collect();
        }
        g.entry(k).or_default().push(ev);
    }
    junta(g, "error_herramienta")
}
fn error_turno(errores: &[Value]) -> Vec<Value> {
    let mut g: BTreeMap<&str, usize> = BTreeMap::new();
    for e in errores.iter().filter_map(Value::as_str) {
        if e.trim().is_empty() {
            continue;
        }
        *g.entry(e).or_default() += 1;
    }
    g.into_iter()
        .map(|(k, n)| cuenta("error_turno", k.into(), n))
        .collect()
}
fn compactacion(eventos: &Value) -> Vec<Value> {
    let n = eventos.as_u64().unwrap_or(0) as usize;
    Vec::from_iter((n != 0).then(|| cuenta("compactacion", "compaction".into(), n)))
}
fn linea_bloqueo(linea: &str) -> Option<(String, String, String)> {
    let c = LINEA.captures(linea.trim())?;
    let cmd = DES.replace_all(c.get(3)?.as_str(), "$1").into_owned();
    Some((c.get(2)?.as_str().into(), cmd, c.get(4)?.as_str().into()))
}
fn sesion(bloqueos: &Value, sid: Option<&str>) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for l in bloqueos.as_str().unwrap_or("").lines() {
        if let Some((s, c, r)) = linea_bloqueo(l) {
            if !sid.is_some_and(|x| x != s) && r != "segundo-plano" && CATALOGO.is_match(&r) {
                v.push((c, r));
            }
        }
    }
    v
}
fn bloqueo_guard(bloqueos: &Value, sid: Option<&str>) -> Vec<Value> {
    let mut g: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (cmd, regla) in sesion(bloqueos, sid) {
        let k = WS.replace_all(&regla, " ").trim().to_string();
        g.entry(k).or_default().push(normalizar_comando(&cmd));
    }
    g.retain(|_, v| v.len() >= 2);
    junta(g, "bloqueo_guard")
}
fn arr(p: &Value, k: &str) -> Vec<Value> {
    match p.get(k) {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}
pub fn ejecutar(op: &str, p: &Value) -> Result<Value, String> {
    let b = p.get("bloqueos").cloned().unwrap_or(Value::Null);
    let s = p.get("sid").and_then(Value::as_str);
    let ev = arr(p, "eventos");
    let u = p.get("umbral").and_then(Value::as_u64).unwrap_or(3) as usize;
    let c = p.get("eventos").cloned().unwrap_or(Value::Null);
    match op {
        "repetition" => Ok(json!({"firmas": repeticion(&ev, u)})),
        "tool_error" => Ok(json!({"firmas": error_herramienta(&ev)})),
        "turn_error" => Ok(json!({"firmas": error_turno(&arr(p, "errores"))})),
        "compaction" => Ok(json!({"firmas": compactacion(&c)})),
        "guard_block" => Ok(json!({"firmas": bloqueo_guard(&b, s)})),
        "guard_first_seen" => Ok(json!({"n": usize::from(sesion(&b, s).len() == 1)})),
        _ => Err(format!("signatures: unknown op {op:?}")),
    }
}
#[cfg(test)]
mod pruebas {
    use super::*;
    #[test]
    fn wt_normalization_keeps_the_historical_signature() {
        let path = format!("/h/{}/app/T-1", relay_core::fs::WORKTREES);
        assert_eq!(
            normalizar_comando(&format!("git -C {path} status")),
            "git -C <wt> status"
        );
        assert_eq!(
            normalizar_comando(&format!("cat '{path}/a.py'")),
            "cat '<wt>'"
        );
    }
}
