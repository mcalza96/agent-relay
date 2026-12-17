//! `lineas_limpia::exigir_limpia` against a real repo and board
//! (LINEA-CIERRE-LIMPIO point 4): a line carrying a discarded ticket outside
//! main is refused with the discard command; syncs alone are clean.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_request::lineas_limpia::exigir_limpia;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

struct Caso {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    gestion: PathBuf,
}

/// A repo whose `origin/main` is its first commit, a board and an inbox.
fn caso() -> Caso {
    let tmp = tempfile::tempdir().unwrap();
    let raiz = relay_core::fs::canonical(tmp.path()).unwrap();
    let (repo, gestion) = (raiz.join("app"), raiz.join("g"));
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lineas")).unwrap();
    std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"]);
    git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    Caso {
        _tmp: tmp,
        root,
        repo,
        gestion,
    }
}

impl Caso {
    fn fila(&self, ticket: &str, estado: &str) {
        let ruta = self.gestion.join("epic-x/STATUS.md");
        let previo = std::fs::read_to_string(&ruta).unwrap_or_else(|_| {
            "| Ticket | PM | Notas | Estado |\n|---|---|---|---|\n".to_string()
        });
        std::fs::write(
            ruta,
            format!("{previo}| {ticket} | PM-x | - | {estado} |\n"),
        )
        .unwrap();
    }

    /// The line's record and its branch with one empty commit per subject.
    fn linea(&self, nombre: &str, subjects: &[&str]) {
        let datos = serde_json::json!({
            "linea": nombre, "pm": "PM-x", "project": self.repo, "branch": format!("pm/{nombre}"),
            "gestion": self.gestion, "status": "open",
        });
        std::fs::write(
            self.root.join(format!(".lineas/{nombre}.json")),
            datos.to_string(),
        )
        .unwrap();
        git(&self.repo, &["checkout", "-qb", &format!("pm/{nombre}")]);
        for s in subjects {
            git(&self.repo, &["commit", "-q", "--allow-empty", "-m", s]);
        }
        git(&self.repo, &["checkout", "-q", "main"]);
    }
}

#[test]
fn a_line_with_a_dropped_ticket_outside_main_is_refused_with_the_discard_command() {
    let c = caso();
    c.fila("T-VIEJO", "dropped 2026-11-20 (sin salida)");
    c.linea("heredada", &["Integra T-VIEJO (T-VIEJO--PM-x--001)"]);
    let error = exigir_limpia(&c.root, "heredada").unwrap_err();
    assert!(error.contains("T-VIEJO"), "{error}");
    assert!(error.contains("linea descartar"), "{error}");
    assert!(error.contains("--linea heredada"), "{error}");
}

#[test]
fn main_is_the_remote_ref_never_the_local_branch() {
    let c = caso();
    c.fila("T-VIEJO", "dropped 2026-11-20 (sin salida)");
    c.linea("local", &["Integra T-VIEJO (T-VIEJO--PM-x--001)"]);
    // The local main already holds the line; origin/main does not.
    git(&c.repo, &["merge", "-q", "--ff-only", "pm/local"]);
    let error = exigir_limpia(&c.root, "local").unwrap_err();
    assert!(error.contains("T-VIEJO"), "{error}");
}

#[test]
fn a_closed_ticket_counts_and_a_live_one_does_not() {
    let c = caso();
    c.fila("T-CERRADO", "**closed** (auto: entrega en origin/main)");
    c.fila("T-VIVO", "in progress");
    c.linea("mixta", &["Integra T-VIVO (p)", "Reintegra T-CERRADO (q)"]);
    let error = exigir_limpia(&c.root, "mixta").unwrap_err();
    assert!(error.contains("T-CERRADO"), "{error}");
    assert!(!error.contains("T-VIVO"), "{error}");
}

#[test]
fn a_line_with_only_syncs_and_live_tickets_returns_its_record() {
    let c = caso();
    c.fila("T-VIVO", "in progress");
    c.linea(
        "limpia",
        &["Sincroniza pm/limpia con main abc", "Integra T-VIVO (p)"],
    );
    let ln = exigir_limpia(&c.root, "limpia").unwrap();
    assert_eq!(ln["linea"], "limpia");
}

#[test]
fn a_line_whose_branch_is_gone_is_refused() {
    let c = caso();
    c.linea("sin-rama", &[]);
    git(&c.repo, &["branch", "-q", "-D", "pm/sin-rama"]);
    let error = exigir_limpia(&c.root, "sin-rama").unwrap_err();
    assert!(error.contains("su rama pm/sin-rama no existe"), "{error}");
}
