//! RUST-66-PR-WATCH-SCAN: `relay pr_watch <repo>` (was `pr_watch.scan`).
//!
//! Unix only: the fixture sets the world up through `sh` and the `gh`
//! double is a `#!/bin/sh` script, which Windows cannot exec as a program.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::{fs, process::Command};

struct Mundo(tempfile::TempDir);

/// `kind` bends one field: draft | closed | dev (base) | other (repo) | url.
fn pull(n: u64, sha: &str, kind: &str) -> Value {
    let (url, repo) = (
        format!("https://github.com/owner/app/pull/{n}"),
        "owner/app",
    );
    json!({"number": n, "title": "T", "head": {"sha": sha}, "draft": kind == "draft",
        "state": if kind == "closed" { "closed" } else { "open" },
        "base": {"ref": if kind == "dev" { "dev" } else { "main" },
            "repo": {"full_name": if kind == "other" { "other/app" } else { repo }}},
        "html_url": if kind == "url" { "x" } else { &url }})
}

fn sh(script: &str) -> std::process::Output {
    Command::new("sh").args(["-c", script]).output().unwrap()
}

impl Mundo {
    fn nuevo() -> Mundo {
        let m = Mundo(tempfile::tempdir().unwrap());
        let d = m.0.path().display().to_string();
        // `gh` is the forge: it prints the canned slurped pages.
        sh(&format!(
            "cd {d} && mkdir -p app gestion/inbox bin && git -C app init -q && \
             git -C app remote add origin https://github.com/owner/app.git && \
             printf '#!/bin/sh\\ncat {d}/bin/p.json\\n' > bin/gh && chmod +x bin/gh"
        ));
        m.paginas(&json!([[pull(1, &"a".repeat(40), "")]]));
        m
    }

    fn paginas(&self, paginas: &Value) {
        fs::write(self.0.path().join("bin/p.json"), paginas.to_string()).unwrap();
    }

    fn escanear(&self) -> Vec<String> {
        let d = self.0.path().display();
        let path = std::env::var("PATH").unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .env("PATH", format!("{d}/bin:{path}"))
            .env("AGENT_RELAY_GESTION", format!("{d}/gestion"))
            .env("AGENT_RELAY_TEST_REPO", "1") // no real consumer is woken
            .args(["pr_watch", &format!("{d}/app")])
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        out.lines().map(str::to_string).collect()
    }

    fn inbox(&self, rel: &str) -> std::path::PathBuf {
        self.0.path().join("gestion/inbox").join(rel)
    }

    fn leer(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.inbox(rel)).ok()
    }

    fn po(&self) -> String {
        self.leer("PO.md").unwrap_or_default()
    }
}

#[test]
fn avisa_una_vez_por_head_solo_abiertas_listas_para_main_de_todas_las_paginas() {
    let m = Mundo::nuevo();
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    m.paginas(&json!([
        [pull(1, &a, ""), pull(2, &a, "draft"), pull(3, &a, "closed")],
        [pull(4, &a, "dev"), pull(5, &a, "")]
    ]));
    let hechas = m.escanear();
    assert!(hechas.len() == 2 && hechas[0].starts_with(&format!("PR #1 {a}: PO avisado (")));
    let (po, t) = (m.po(), |n| format!("[pr:owner/app#{n}@{a}]"));
    let avisos = po.matches("[encargo] PR listo para revisión: https://");
    assert_eq!(avisos.count(), 2);
    assert!(po.contains(&t(5)) && po.contains("no autoriza el merge"));
    let estado = format!("{{\"notified\": [\"{}\", \"{}\"]}}", t(1), t(5));
    assert_eq!(m.leer(".pr-watch.json").unwrap(), estado);
    assert!(m.escanear().is_empty(), "same heads: no second notice");
    m.paginas(&json!([[pull(1, &b, "")]]));
    assert!(m.escanear().len() == 1 && m.po().contains(&format!("HEAD {b}")));
}

#[test]
fn head_ya_avisado_por_registrar_pr_vivo_o_archivado_no_se_duplica() {
    let m = Mundo::nuevo();
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    let fila =
        |h: &str| format!("| M-1 | x | 2026-12-01 10:00 +0000 | [pr:owner/app#1@{h}] | unread |\n");
    fs::write(m.inbox("claude.md"), fila(&a)).unwrap();
    let previo = format!("PR #1 {a}: aviso previo recuperado; sin duplicar");
    assert_eq!(m.escanear(), [previo]);
    fs::create_dir(m.inbox("archivo")).unwrap(); // archived with the PO's mailbox
    fs::write(m.inbox("archivo/PO-2026-11.md"), fila(&b)).unwrap();
    m.paginas(&json!([[pull(1, &b, "")]]));
    assert!(m.escanear()[0].contains("recuperado") && m.po().is_empty());
}

#[test]
fn fallos_blandos_quedan_reintentables_sin_marcar_ni_crear_buzones() {
    let m = Mundo::nuevo();
    let a = "a".repeat(40);
    for (sha, kind) in [(&a[..], "other"), ("no-sha", ""), (&a[..], "url")] {
        m.paginas(&json!([[pull(1, sha, kind)]]));
        assert!(m.escanear()[0].starts_with("PRs: consulta/aviso falló; se reintentará: "));
        assert!(m.po().is_empty() && m.leer(".pr-watch.json").is_none());
    }
    m.paginas(&json!({"not": "pages"}));
    assert!(m.escanear()[0].contains("paginada inválida"));
    fs::write(m.inbox(".pr-watch.json"), "{not-json").unwrap(); // kept for review
    m.paginas(&json!([[pull(1, &a, "")]]));
    assert!(m.escanear()[0].contains("falló") && m.po().is_empty());
    assert_eq!(m.leer(".pr-watch.json").unwrap(), "{not-json");
    fs::remove_file(m.inbox(".pr-watch.json")).unwrap();
    assert_eq!(m.escanear().len(), 1, "the next sweep retries");
    let app = m.0.path().join("app");
    sh(&format!("git -C {} remote remove origin", app.display()));
    assert!(m.escanear().is_empty(), "no origin: asks nothing");
    fs::remove_dir_all(m.inbox("")).unwrap();
    assert!(m.escanear()[0].starts_with("PRs: buzón ausente: ") && !m.inbox("").exists());
}

#[test]
fn barridos_concurrentes_entregan_un_solo_aviso() {
    let m = Mundo::nuevo();
    let hechas: Vec<String> = std::thread::scope(|s| {
        let hilos: Vec<_> = (0..3).map(|_| s.spawn(|| m.escanear())).collect();
        hilos.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(
        hechas.iter().filter(|l| l.contains("PO avisado")).count(),
        1
    );
    assert_eq!(m.po().matches("[encargo] PR listo").count(), 1);
}
