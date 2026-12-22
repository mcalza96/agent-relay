//! Firmas parity (RUST-84B R6): one inline test per detector over `ejecutar`.
//! Expectations equal the deleted fixture's Python outputs; the 4 divergent
//! cases are production-shape drops listed in the R6 report.
#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used)]
use relay_observe::firmas::{ejecutar, normalizar_comando, REGLAS};
use serde_json::{json, Value};
fn corre(op: &str, p: Value) -> Value {
    ejecutar(op, &p).expect("op")
}
#[test]
fn repeticion_agrupa_y_umbral() {
    let ev =
        |cmd: &str, salida: &str| json!({"comando": cmd, "salida": salida, "herramienta": "bash"});
    let p = json!({"eventos": [ev("pytest a.py", "FAILED"), ev("pytest a.py", "FAILED"), ev("pytest a.py", "FAILED"), ev("make test", "ok"), ev("make test", "ok")]});
    assert_eq!(
        corre("repetition", p),
        json!({"firmas": [{"clase": "repeticion", "clave": "pytest a.py obs:8d33f306", "n": 3, "evidencia": ["pytest a.py", "pytest a.py", "pytest a.py"]}]})
    );
}
#[test]
fn error_herramienta_tipos() {
    let p = json!({"eventos": [
        {"herramienta": "shell", "comando": "python3 scripts/dev_worktree.py entregar", "salida": "usage: dev_worktree.py x", "exit": 2},
        {"herramienta": "edit", "comando": "edit a.py", "error": "Could not find oldString in x"},
        {"herramienta": "shell", "comando": "sleep 45", "error": "bloqueado: sleep-umbral (sleep 45 > 5)"},
        {"herramienta": "shell", "comando": "pytest a.py", "salida": "FAILED", "exit": 1},
        {"herramienta": "", "comando": "", "error": "e"}]});
    assert_eq!(
        corre("tool_error", p),
        json!({"firmas": [
        {"clase": "error_herramienta", "clave": "dev_worktree.py entregar:uso", "n": 1, "evidencia": ["usage: dev_worktree.py x"]},
        {"clase": "error_herramienta", "clave": "edit:oldString", "n": 1, "evidencia": ["Could not find oldString in x"]},
        {"clase": "error_herramienta", "clave": "sleep 45:bloqueo-sleep-umbral", "n": 1, "evidencia": ["bloqueado: sleep-umbral (sleep 45 > 5)"]}]})
    );
}
#[test]
fn error_turno_agrupa_cadenas() {
    let p = json!({"errores": ["aborted", "", "  ", 42, {"type": "x"}, "aborted"]});
    let f = json!([{"clase": "error_turno", "clave": "aborted", "n": 2, "evidencia": []}]);
    assert_eq!(corre("turn_error", p)["firmas"], f);
}
#[test]
fn compactacion_cuenta() {
    let f = json!([{"clase": "compactacion", "clave": "compaction", "n": 2, "evidencia": []}]);
    assert_eq!(corre("compaction", json!({"eventos": 2}))["firmas"], f);
}
#[test]
fn guard_block_reincide() {
    let b = "2026-01-01T00:00:00 s1 \"sleep 30; cat out\" sleep-umbral (x)\n2026-01-01T00:00:00 s1 \"sleep 60\" sleep-umbral (x)\n2026-01-01T00:00:00 s1 \"sleep 5\" segundo-plano (x)\n2026-01-01T00:00:00 s1 \"git stash\" regla-inventada (x)\n2026-01-01T00:00:00 s2 \"sleep 30\" sleep-umbral (x)";
    assert_eq!(
        corre("guard_block", json!({"bloqueos": b, "sid": "s1"})),
        json!({"firmas": [{"clase": "bloqueo_guard", "clave": "sleep-umbral", "n": 2, "evidencia": ["sleep 30; cat out", "sleep 60"]}]})
    );
}
#[test]
fn guard_first_seen() {
    let una = "2026-01-01T00:00:00 s1 \"sleep 30\" sleep-umbral (x)";
    let dos = format!("{una}\n{una}");
    let p = json!({"bloqueos": una, "sid": "s1"});
    assert_eq!(corre("guard_first_seen", p)["n"], json!(1));
    let q = json!({"bloqueos": dos, "sid": "s1"});
    assert_eq!(corre("guard_first_seen", q)["n"], json!(0));
    assert!(ejecutar("no-existe", &json!({})).is_err());
}
#[test]
fn normalizadores_y_catalogo() {
    assert_eq!(normalizar_comando("pytest /tmp/x/a.py"), "pytest <wt>");
    assert_eq!(
        normalizar_comando("cat /Users/u/f /home/h/g"),
        "cat <wt> <wt>"
    );
    assert_eq!(normalizar_comando(&"x".repeat(300)).chars().count(), 200);
    assert_eq!(REGLAS.split('|').count(), 38);
    assert!(REGLAS.contains("sleep-umbral"));
    assert!(REGLAS.split('|').any(|r| r == "sondeo"));
}
