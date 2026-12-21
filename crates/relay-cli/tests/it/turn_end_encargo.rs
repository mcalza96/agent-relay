//! TURNO-CON-ENCARGO-ABIERTO: `relay turn-end` also holds the turn while the
//! PM's own open obligation (with object) has no running work behind it.
//!
//! End to end over the built binary: an `[encargo]` with `ticket:` object and
//! nothing running blocks once with `[encargo abierto]`; a launched pedido in
//! `eventos.db` lets the close through, while a `delivered` row still blocks
//! (it waits on the PM). The pendientes branch is gone (COMPROMISO-C2):
//! a delivered receipt with no open commitment no longer holds the turn.
#![allow(clippy::expect_used)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

const CUANDO: &str = "2026-12-01 12:00 +0000";

fn temporal(nombre: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{nombre}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("inbox")).expect("inbox");
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.join("inbox").join(".relay")).expect("marker");
    std::fs::create_dir_all(dir.join("inbox").join(".agent-relay")).expect("config dir");
    std::fs::write(
        dir.join("inbox").join(".agent-relay/proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-x\"\n",
    )
    .expect("config");
    std::fs::create_dir_all(dir.join("repo")).expect("repo");
    dir
}

fn relay(inbox: &Path, args: &[&str]) -> std::process::Output {
    relay_core::testkit::bin::relay!()
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn encargar(inbox: &Path, objeto: &str) -> String {
    let root = inbox.to_string_lossy().into_owned();
    let out = relay(
        inbox,
        &[
            "inbox",
            "send",
            root.as_str(),
            "--to",
            "PM-x",
            "--from",
            "claude",
            "--objeto",
            objeto,
            "[encargo] registra la T-1",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// One Stop event closing with a plain report; returns the hook's JSON (Null
/// when it prints nothing).
fn parar(inbox: &Path, repo: &Path, activo: bool) -> serde_json::Value {
    let mut hijo = relay_core::testkit::bin::relay!()
        .args(["turn-end", "--to", "PM-x", "--inbox"])
        .arg(inbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("turn-end runs");
    let evento = serde_json::json!({
        "last_assistant_message": "Listo, queda registrar.",
        "stop_hook_active": activo,
        "cwd": repo.to_str().expect("cwd"),
    });
    hijo.stdin
        .take()
        .expect("stdin")
        .write_all(evento.to_string().as_bytes())
        .expect("write");
    let out = hijo.wait_with_output().expect("output");
    assert!(out.status.success());
    let texto = String::from_utf8_lossy(&out.stdout);
    if texto.trim().is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(texto.trim()).expect("hook json")
    }
}

#[test]
fn an_open_encargo_without_work_blocks_once_then_lets_through() {
    let dir = temporal("turn-end-encargo");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    let id = encargar(&inbox, "ticket:T-1");

    let r = parar(&inbox, &repo, false);
    assert_eq!(r["decision"], "block", "{r}");
    assert!(
        r["reason"]
            .as_str()
            .is_some_and(|s| s.contains("[compromiso abierto]")
                && s.contains(id.as_str())
                && s.contains(&format!("--re {id}"))),
        "{r}"
    );

    // One injection per turn: the second stop of the same turn never injects.
    assert_eq!(parar(&inbox, &repo, true), serde_json::Value::Null);

    // EMPUJE-UNICO (12-12): a new turn inside the window lets the same
    // line close; past it (memory gone) the open commitment asks again.
    assert_eq!(parar(&inbox, &repo, false), serde_json::Value::Null);
    std::fs::remove_dir_all(relay_log::ruta_db(&inbox).with_file_name("sondeo")).unwrap();
    let r = parar(&inbox, &repo, false);
    assert_eq!(r["decision"], "block", "{r}");
}

#[test]
fn a_launched_pedido_in_the_db_lets_the_turn_close() {
    let dir = temporal("turn-end-encargo-vivo");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    encargar(&inbox, "ticket:T-1");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    // COMPROMISO-DEV-VIVO: el `lanzado` solo deja pasar con sesión viva.
    let vivo = std::process::id();
    let datos =
        serde_json::json!({"id":"T-1--PM-x--1","ticket":"T-1","status":"lanzado","session": vivo})
            .to_string();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params!["T-1--PM-x--1", datos, "h", ".delivery", CUANDO],
    )
    .expect("recibo");
    assert_eq!(parar(&inbox, &repo, false), serde_json::Value::Null);
}

#[test]
fn a_delivered_receipt_blocks_the_turn() {
    let dir = temporal("turn-end-encargo-entregado");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    let id = encargar(&inbox, "ticket:T-1");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            "T-1--PM-x--1",
            r#"{"id":"T-1--PM-x--1","ticket":"T-1","status":"delivered"}"#,
            "h",
            ".delivery",
            CUANDO
        ],
    )
    .expect("recibo");
    let r = parar(&inbox, &repo, false);
    assert_eq!(r["decision"], "block", "{r}");
    assert!(
        r["reason"]
            .as_str()
            .is_some_and(|s| s.contains("[compromiso abierto]")
                && s.contains(id.as_str())
                && s.contains(&format!("--re {id}"))),
        "{r}"
    );
}

#[test]
fn no_obligations_closes_like_today() {
    let dir = temporal("turn-end-encargo-vacio");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    assert_eq!(parar(&inbox, &repo, false), serde_json::Value::Null);
}
