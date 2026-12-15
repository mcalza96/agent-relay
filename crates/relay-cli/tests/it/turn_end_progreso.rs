//! COMPROMISO-C2: the stop hook no longer plans from a mandate. Opening
//! a mandate ensures commitments for its scope, and `turn-end` holds the
//! turn while the holder's open commitment has no running work — on
//! every new turn, with no nudge cap and no systemMessage.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn temporal(nombre: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{nombre}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("inbox")).unwrap();
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.join("inbox").join(".relay")).unwrap();
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    dir
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
}

/// An epic board with one pending PO row plus a mandate over that epic:
/// opening the mandate ensures the PO's `ticket:T-1` commitment.
fn preparar(nombre: &str) -> (PathBuf, PathBuf) {
    let dir = temporal(nombre);
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "0"]);
    std::fs::create_dir_all(dir.join("epic-x")).unwrap();
    std::fs::write(
        dir.join("epic-x").join("STATUS.md"),
        "| Ticket | Lane | Depends on | Estado |\n| T-1 algo | PO | x | pending |\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["mandate", "open", "--inbox"])
        .arg(&inbox)
        .args([
            "--by",
            "owner",
            "--to",
            "PO",
            "--words",
            "keep going",
            "--epic",
            "epic-x",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    (inbox, repo)
}

/// One Stop event closing on a plain report; returns the hook's JSON (or Null).
fn parar(inbox: &Path, repo: &Path) -> serde_json::Value {
    parar_con(inbox, repo, "Subí el commit.", None)
}

/// A Stop event with its closing text and, optionally, a transcript tail.
fn parar_con(
    inbox: &Path,
    repo: &Path,
    cierre: &str,
    transcript: Option<&Path>,
) -> serde_json::Value {
    let mut hijo = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["turn-end", "--to", "PO", "--inbox"])
        .arg(inbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut evento = serde_json::json!({
        "last_assistant_message": cierre,
        "cwd": repo.to_str().unwrap(),
    });
    if let Some(ruta) = transcript {
        evento["transcript_path"] = serde_json::json!(ruta.to_str().unwrap());
    }
    hijo.stdin
        .take()
        .unwrap()
        .write_all(evento.to_string().as_bytes())
        .unwrap();
    let out = hijo.wait_with_output().unwrap();
    assert!(out.status.success());
    let texto = String::from_utf8_lossy(&out.stdout);
    if texto.trim().is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(texto.trim()).unwrap()
    }
}

/// One launched receipt row in `eventos.db`: running work for T-1
/// (COMPROMISO-DEV-VIVO: con sesión viva, la misma liveness del lanzador).
fn lanzar(inbox: &Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap();
    let vivo = std::process::id();
    let datos =
        serde_json::json!({"id":"T-1--PO--1","ticket":"T-1","status":"lanzado","session": vivo})
            .to_string();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', ?3)",
        rusqlite::params!["T-1--PO--1", datos, "2026-12-01 12:00 +0000"],
    )
    .unwrap();
}

#[test]
fn an_open_mandate_commitment_blocks_once_per_window_until_work_runs() {
    let (inbox, repo) = preparar("turn-end-compromiso");
    // EMPUJE-UNICO (12-12): the same line holds the turn once per window;
    // a new turn inside it closes, past it (memory gone) it blocks again,
    // always with the `compromiso mios` line as the reason.
    for i in 0..3 {
        if i > 0 {
            assert_eq!(parar(&inbox, &repo), serde_json::Value::Null, "stop {i}");
            std::fs::remove_dir_all(relay_log::ruta_db(&inbox).with_file_name("sondeo")).unwrap();
        }
        let r = parar(&inbox, &repo);
        assert_eq!(r["decision"], "block", "stop {i}: {r}");
        let reason = r["reason"].as_str().unwrap();
        assert!(
            reason.contains("[compromiso abierto] PO ticket:T-1"),
            "{reason}"
        );
        assert!(reason.contains("quiet-since"), "{reason}");
    }
    // Once work runs for the ticket the turn goes through.
    std::fs::remove_dir_all(relay_log::ruta_db(&inbox).with_file_name("sondeo")).unwrap();
    lanzar(&inbox);
    assert_eq!(parar(&inbox, &repo), serde_json::Value::Null);
}

/// A background wait is not running work for the ticket: the open
/// commitment still holds the turn.
#[test]
fn a_background_wait_does_not_let_an_open_commitment_close() {
    let (inbox, repo) = preparar("turn-end-compromiso-espera");
    let transcript = inbox.parent().unwrap().join("t.jsonl");
    std::fs::write(
        &transcript,
        "{\"x\":\"Command running in background with ID: b9merge. Output\"}\n",
    )
    .unwrap();
    let r = parar_con(&inbox, &repo, "Sigo con discard_line.", Some(&transcript));
    assert_eq!(r["decision"], "block", "{r}");
}

/// A close that asks the owner something is never held, commitment or not.
#[test]
fn a_closing_question_lets_an_open_commitment_turn_close() {
    let (inbox, repo) = preparar("turn-end-compromiso-pregunta");
    let r = parar_con(&inbox, &repo, "¿Mergeo #1206 o espero?", None);
    assert_eq!(r, serde_json::Value::Null);
}
