//! RUST-66 step 2: `relay dev_worktree cerrar_tras_merge` (was `close.cerrar_merge_pedido`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{correr, Mundo, ID};
use serde_json::{json, Value};
use std::process::Command;

fn cerrar(m: &Mundo) -> (i32, Value, String) {
    let root = m.root.to_string_lossy();
    let o = Command::new(env!("CARGO_BIN_EXE_relay"))
        .current_dir(&m.app)
        .env("AGENT_RELAY_GESTION", m.root.parent().unwrap())
        .env("AGENT_RELAY_TEST_REPO", "1") // no real consumer is woken
        .env_remove("AGENT_RELAY_BUZON")
        .args(["dev_worktree", "cerrar_tras_merge", &root])
        .args(["--pedido", ID, "--pr", "7", "--sha", &m.tip])
        .output()
        .unwrap();
    let v = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
    let err = String::from_utf8_lossy(&o.stderr).into();
    (o.status.code().unwrap_or(-1), v, err)
}

/// How many times `texto` appears in the mailbox of `buzon`.
fn avisos(m: &Mundo, buzon: &str, texto: &str) -> usize {
    let buzon = std::fs::read_to_string(m.root.join(format!("{buzon}.md")));
    buzon.map_or(0, |b| b.matches(texto).count())
}

fn entregada_en_main(m: &Mundo) {
    let mut recibo = m.entry.clone();
    recibo["status"] = json!("delivered");
    (recibo["commit"], recibo["pr_head"], recibo["pr"]) = (json!(m.tip), json!(m.tip), json!(7));
    std::fs::write(m.ruta(), recibo.to_string()).unwrap();
    let main = format!("{}:main", m.tip);
    correr(&m.app, "git", &["push", "-q", "origin", &main]);
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
}

/// AVISOS-RESULTADO-A-EVENTO: the merge is a result read with `relay
/// estado`, never a message.
#[test]
fn a_merged_request_closes_without_a_message() {
    let m = Mundo::nuevo();
    entregada_en_main(&m);
    let (code, v, err) = cerrar(&m);
    assert_eq!((code, v["status"].as_str()), (0, Some("closed")), "{err}");
    assert!(!m.dir.exists());
    assert_eq!(cerrar(&m).0, 0);
    assert_eq!(avisos(&m, "PM-a", "integrado: PR #7"), 0);
    assert_eq!(avisos(&m, "PO", "integrado: PR #7"), 0);
    let log = m.root.join(".consumidores").join("barrido_maquina.log");
    assert!(!log.exists(), "no post-merge sweep fires (SWEEP-OFF)");
}

/// CAUSAS-Y-DESCARTE: `cerrar` answers Ok over a superseded receipt, and
/// that close announces no «integrado» -- as the already-closed retry
/// never did. The leftover `sin-sincronizar` note must not resurrect it.
#[test]
fn a_superseded_request_closes_without_announcing_integrated() {
    let m = Mundo::nuevo();
    entregada_en_main(&m);
    let mut recibo = m.recibo();
    recibo["status"] = json!("superseded");
    recibo["sin-sincronizar"] = json!("checkout principal quedó atrás");
    std::fs::write(m.ruta(), recibo.to_string()).unwrap();
    let (code, v, err) = cerrar(&m);
    assert_eq!(
        (code, v["status"].as_str()),
        (0, Some("superseded")),
        "{err}"
    );
    assert_eq!(avisos(&m, "PM-a", "integrado: PR #7"), 0);
    assert_eq!(avisos(&m, "PO", "integrado: PR #7"), 0);
}

/// CIERRE-UN-DUENO: `mergear` leaves the pending close to the motor, which
/// owns its one notice: no `[encargo]` without an action, and no
/// `excepcion` written in the motor's name.
#[test]
fn a_failed_close_in_main_stays_pending_without_a_notice() {
    let m = Mundo::nuevo();
    entregada_en_main(&m);
    std::fs::write(m.dir.join("suelto.txt"), "x").unwrap();
    for _ in 0..2 {
        let (code, v, err) = cerrar(&m);
        assert_eq!((code, v["estado"].as_str()), (0, Some("ok")), "{err}");
        assert_eq!(
            (
                v["cierre-pendiente"]["pr"].as_u64(),
                v["cierre-pendiente"]["main"].as_str()
            ),
            (Some(7), Some(m.tip.as_str()))
        );
    }
    let recibo = m.recibo();
    assert_eq!(
        (recibo["status"].as_str(), recibo.get("excepcion")),
        (Some("delivered"), None)
    );
    assert!(recibo["cierre-pendiente"]["motivo"]
        .to_string()
        .contains("suelto.txt"));
    assert_eq!(avisos(&m, "PM-a", "con cierre pendiente"), 0);
}

#[test]
fn a_failed_close_outside_main_is_an_error_that_names_the_close() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    std::fs::write(m.dir.join("suelto.txt"), "x").unwrap();
    let (code, _, err) = cerrar(&m);
    assert!(
        code == 2 && err.contains("merge hecho") && err.contains("--integrado"),
        "{err}"
    );
    assert!(m.recibo().get("cierre-pendiente").is_none());
}

/// AVISOS-SOLO-ACCION (round 1): without a PM, the lagging-checkout
/// `[encargo]` aviso still reaches the PO box as the escalation class,
/// instead of being dropped by the PO filter as a `resultado`.
#[test]
fn without_a_pm_the_lagging_checkout_notice_reaches_the_po_box() {
    let m = Mundo::nuevo();
    let mut entry = m.entry.clone();
    entry["pm"] = json!("");
    std::fs::write(m.root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
    entregada_en_main(&m);
    // The main checkout holds an untracked file the incoming main would
    // create, so the fast-forward refuses and the checkout lags.
    std::fs::write(m.app.join("hecho.txt"), "local\n").unwrap();
    let (code, v, err) = cerrar(&m);
    assert_eq!((code, v["status"].as_str()), (0, Some("closed")), "{err}");
    let po = std::fs::read_to_string(m.root.join("PO.md")).unwrap_or_default();
    assert!(po.contains("sin sincronizar"), "{po}");
    assert!(po.contains("{clase:bloqueo}"), "{po}");
    assert_eq!(avisos(&m, "PM-a", "sin sincronizar"), 0);
}

/// AVISOS-RESULTADO-A-EVENTO: a request without a PM (the PO's own) no
/// longer sends the PO an «integrado» per merge.
#[test]
fn without_a_pm_the_merge_sends_the_po_nothing() {
    let m = Mundo::nuevo();
    let mut entry = m.entry.clone();
    entry["pm"] = json!("");
    std::fs::write(m.root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
    entregada_en_main(&m);
    assert_eq!(cerrar(&m).0, 0);
    assert_eq!(avisos(&m, "PO", "integrado: PR #7"), 0);
}
