//! TURNO-CON-ENCARGO-ABIERTO: `relay turn-end` also holds the turn while the
//! PM's own open obligation (with object) has no running work behind it.
//!
//! End to end over the built binary: an `[encargo]` with `ticket:` object and
//! nothing running blocks once with `[encargo abierto]`; a launched pedido in
//! `eventos.db` lets the close through, while a `delivered` row still blocks
//! (it waits on the PM).
#![allow(clippy::expect_used)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const CUANDO: &str = "2026-12-01 12:00 +0000";

fn temporal(nombre: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{nombre}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("inbox")).expect("inbox");
    std::fs::create_dir_all(dir.join("repo")).expect("repo");
    dir
}

fn relay(inbox: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("SCRUM_TEST_REPO", inbox)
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
    let mut hijo = Command::new(env!("CARGO_BIN_EXE_relay"))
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
            .is_some_and(|s| s.contains("[encargo abierto]")
                && s.contains(id.as_str())
                && s.contains(&format!("--re {id}"))),
        "{r}"
    );

    // One injection per turn: the second stop of the same turn never injects.
    assert_eq!(parar(&inbox, &repo, true), serde_json::Value::Null);

    // Already pushed without a new fact: the next turn also goes through.
    assert_eq!(parar(&inbox, &repo, false), serde_json::Value::Null);
}

#[test]
fn a_launched_pedido_in_the_db_lets_the_turn_close() {
    let dir = temporal("turn-end-encargo-vivo");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    encargar(&inbox, "ticket:T-1");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            "T-1--PM-x--1",
            r#"{"id":"T-1--PM-x--1","ticket":"T-1","status":"lanzado"}"#,
            "h",
            ".delivery",
            CUANDO
        ],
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
            .is_some_and(|s| s.contains("[encargo abierto]")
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

/// A delivered file receipt plus its launch-log row, the same pair the
/// `pendientes` projection reads (`plan.entregas_abiertas`).
fn entregar(inbox: &Path, pid: &str, ticket: &str, status: &str) {
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");
    std::fs::write(
        inbox.join(".lanzar").join(format!("{pid}.delivery")),
        serde_json::json!({"id": pid, "ticket": ticket, "status": status}).to_string(),
    )
    .expect("delivery");
    std::fs::write(
        inbox.join(".lanzar").join("log"),
        serde_json::json!({"id": pid, "ticket": ticket, "pm": "PM-x"}).to_string() + "\n",
    )
    .expect("log");
}

#[test]
fn a_delivered_receipt_without_review_blocks_with_its_revisar_command() {
    let dir = temporal("turn-end-pendientes-entregado");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    entregar(&inbox, "T-1--PM-x--1", "T-1", "delivered");
    let r = parar(&inbox, &repo, false);
    assert_eq!(r["decision"], "block", "{r}");
    assert_eq!(r["pendientes"], 1, "{r}");
    assert!(
        r["reason"]
            .as_str()
            .is_some_and(|s| s.contains("T-1--PM-x--1") && s.contains("revisar")),
        "{r}"
    );
}

#[test]
fn a_blocked_receipt_blocks_with_its_answer_command() {
    let dir = temporal("turn-end-pendientes-bloqueado");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    entregar(&inbox, "T-2--PM-x--1", "T-2", "blocked");
    let r = parar(&inbox, &repo, false);
    assert_eq!(r["decision"], "block", "{r}");
    assert!(
        r["reason"]
            .as_str()
            .is_some_and(|s| s.contains("T-2--PM-x--1") && s.contains("--re T-2--PM-x--1")),
        "{r}"
    );
}

#[test]
fn a_running_gate_for_the_ticket_lets_the_turn_close() {
    let dir = temporal("turn-end-pendientes-gate");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    entregar(&inbox, "T-9--PM-x--1", "T-9", "delivered");
    std::fs::create_dir_all(dir.join(".sesiones")).expect("sesiones");
    std::fs::write(
        dir.join(".sesiones").join("gate-cola.jsonl"),
        r#"{"id":"G-1","seq":1,"proyecto":"p","tipo":"entrega","estado":"corriendo","encolado_ts":0,"ticket":"T-9"}"#,
    )
    .expect("gate queue");
    assert_eq!(parar(&inbox, &repo, false), serde_json::Value::Null);
}

#[test]
fn an_open_dependency_lets_the_turn_close() {
    let dir = temporal("turn-end-pendientes-dep");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    entregar(&inbox, "T-2--PM-x--1", "T-2", "delivered");
    std::fs::create_dir_all(dir.join("epic-x")).expect("epic");
    std::fs::write(
        dir.join("epic-x").join("STATUS.md"),
        "| Ticket | Lane | Depends on | Estado |\n\
         | T-2 algo | PM-x | T-9 | pending |\n\
         | T-9 otra | PM-x | — | pending |\n",
    )
    .expect("board");
    assert_eq!(parar(&inbox, &repo, false), serde_json::Value::Null);
}

#[test]
fn the_same_list_without_progress_closes_with_a_system_message_past_the_cap() {
    let dir = temporal("turn-end-pendientes-tope");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    entregar(&inbox, "T-1--PM-x--1", "T-1", "delivered");
    for i in 0..2 {
        let r = parar(&inbox, &repo, false);
        assert_eq!(r["decision"], "block", "stop {i}: {r}");
    }
    let tope = parar(&inbox, &repo, false);
    assert!(tope.get("decision").is_none(), "{tope}");
    assert!(
        tope["systemMessage"]
            .as_str()
            .is_some_and(|s| s.contains("pending")),
        "{tope}"
    );
    assert_eq!(tope["tope"], "pendientes", "{tope}");
}
