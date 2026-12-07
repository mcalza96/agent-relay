//! TURN-END-PROGRESO: the Stop hook counts nudges only while nothing moves.
//! A commit between two nudges starts the count over, so a PO that works
//! through a long ticket is never let go by the cap; a PO that stops working
//! is let go once, and that close is shown to the owner.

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

fn abrir_mandato(inbox: &Path) {
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["mandate", "open", "--inbox"])
        .arg(inbox)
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

fn preparar(nombre: &str) -> (PathBuf, PathBuf) {
    let dir = temporal(nombre);
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "0"]);
    abrir_mandato(&inbox);
    (inbox, repo)
}

#[test]
fn a_commit_between_nudges_keeps_the_turn_every_time() {
    let (inbox, repo) = preparar("turn-end-avanza");
    for i in 0..6 {
        let r = parar(&inbox, &repo);
        assert_eq!(r["decision"], "block", "stop {i}: {r}");
        git(
            &repo,
            &["commit", "-q", "--allow-empty", "-m", &format!("{i}")],
        );
    }
}

#[test]
fn no_progress_is_cut_at_the_cap_and_shown_to_the_owner_once() {
    let (inbox, repo) = preparar("turn-end-quieto");
    // TOPE_EMPUJES = 2 (owner 2026-12-07).
    for i in 0..2 {
        assert_eq!(parar(&inbox, &repo)["decision"], "block", "stop {i}");
    }
    let tope = parar(&inbox, &repo);
    assert!(tope.get("decision").is_none(), "{tope}");
    let aviso = tope["systemMessage"].as_str().unwrap();
    assert!(aviso.contains("PO stopped with mandate"), "{aviso}");
    assert_eq!(parar(&inbox, &repo), serde_json::Value::Null);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "back"]);
    assert_eq!(parar(&inbox, &repo)["decision"], "block");
}

/// TURN-END-HECHOS (owner 2026-12-07): «Sigo con X» while an unrelated merge
/// runs in the background closed the turn with nothing of X running. With a
/// live mandate a background task is waiting, not mandate work: the turn stays.
#[test]
fn a_background_wait_does_not_let_a_mandate_turn_close() {
    let (inbox, repo) = preparar("turn-end-espera");
    let transcript = inbox.parent().unwrap().join("t.jsonl");
    std::fs::write(
        &transcript,
        "{\"x\":\"Command running in background with ID: b9merge. Output\"}\n",
    )
    .unwrap();
    let r = parar_con(&inbox, &repo, "Sigo con discard_line.", Some(&transcript));
    assert_eq!(r["decision"], "block", "{r}");
}

/// TURN-END-TOPE-2 (owner 2026-12-07): waiting on an own background task is
/// not a stall. Past the cap the turn closes quietly (no owner notice), and a
/// stall once the task has reported starts its own count, with its notice.
#[test]
fn a_background_wait_past_the_cap_closes_without_a_notice() {
    let (inbox, repo) = preparar("turn-end-espera-tope");
    let transcript = inbox.parent().unwrap().join("t.jsonl");
    std::fs::write(
        &transcript,
        "{\"x\":\"Command running in background with ID: b9gate. Output\"}\n",
    )
    .unwrap();
    let parar_t = || parar_con(&inbox, &repo, "El gate sigue.", Some(&transcript));
    for i in 0..2 {
        assert_eq!(parar_t()["decision"], "block", "stop {i}");
    }
    assert_eq!(parar_t(), serde_json::Value::Null);
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    writeln!(f, "{{\"x\":\"<task-id>b9gate</task-id>\"}}").unwrap();
    for i in 0..2 {
        assert_eq!(parar_t()["decision"], "block", "after the notice, stop {i}");
    }
    let tope = parar_t();
    assert!(tope["systemMessage"].as_str().is_some(), "{tope}");
}

/// A close that asks the owner something is never held, mandate or not.
#[test]
fn a_closing_question_lets_a_mandate_turn_close() {
    let (inbox, repo) = preparar("turn-end-pregunta");
    let r = parar_con(&inbox, &repo, "¿Mergeo #1206 o espero?", None);
    assert_eq!(r, serde_json::Value::Null);
}
