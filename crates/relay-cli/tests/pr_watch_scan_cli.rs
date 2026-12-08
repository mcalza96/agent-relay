//! RUST-66-PR-WATCH-SCAN: `relay pr_watch <repo>` against a real repository
//! with an `origin` remote and a fake `gh` on the PATH (was `PRWatchTest`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

const GH: &str = "#!/bin/sh\n[ -f $GH_DIR/fail ] && { echo 503 >&2; exit 1; }\n\
                  echo x >> $GH_DIR/calls\ncat $GH_DIR/pages.json\n";

struct Mundo(#[allow(dead_code)] tempfile::TempDir, PathBuf);

fn pull(n: u64, sha: &str, extra: Value) -> Value {
    let mut p = json!({"number": n, "state": "open", "draft": false, "title": "T",
        "base": {"ref": "main", "repo": {"full_name": "owner/app"}}, "head": {"sha": sha},
        "html_url": format!("https://github.com/owner/app/pull/{n}")});
    extra
        .as_object()
        .unwrap()
        .iter()
        .for_each(|(k, v)| p[k] = v.clone());
    p
}

impl Mundo {
    fn sh(&self, cmd: &str) -> Vec<String> {
        let (b, relay) = (self.1.display(), env!("CARGO_BIN_EXE_relay"));
        let env =
            format!("GH_DIR={b}/gh PATH={b}/gh:$PATH SCRUM_GESTION={b}/gestion SCRUM_TEST_REPO=1");
        let mut c = Command::new("sh");
        c.args(["-c", &cmd.replace("relay", &format!("{env} {relay}"))])
            .current_dir(&self.1);
        let salida = String::from_utf8_lossy(&c.output().unwrap().stdout).to_string();
        salida.lines().map(str::to_string).collect()
    }

    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        std::fs::create_dir_all(base.join("gestion/inbox")).unwrap();
        std::fs::create_dir_all(base.join("gh")).unwrap();
        std::fs::write(base.join("gh/gh"), GH).unwrap();
        let m = Mundo(tmp, base);
        m.sh("git init -q app; chmod +x gh/gh; git -C app remote add origin https://github.com/owner/app.git");
        m.paginas(&json!([[pull(1, &"a".repeat(40), json!({}))]]));
        m
    }

    fn paginas(&self, pages: &Value) {
        std::fs::write(self.1.join("gh/pages.json"), pages.to_string()).unwrap();
    }

    fn scan(&self) -> Vec<String> {
        self.sh("relay pr_watch app")
    }

    fn leer(&self, nombre: &str) -> String {
        std::fs::read_to_string(self.1.join("gestion/inbox").join(nombre)).unwrap_or_default()
    }
}

#[test]
fn it_notifies_each_ready_pr_head_once_and_never_repeats_an_announced_one() {
    let m = Mundo::nuevo();
    let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let ok = |n| pull(n, &a, json!({}));
    let p2 = pull(2, &a, json!({"draft": true}));
    let p3 = pull(3, &a, json!({"state": "closed"}));
    let p4 = pull(4, &a, json!({"base": {"ref": "dev"}}));
    m.paginas(&json!([[ok(1), p2, p3], [p4, ok(5)]]));
    let lineas = m.scan();
    assert!(lineas.len() == 2 && lineas[0].contains(&format!("PR #1 {a}: PO avisado (")));
    let po = m.leer("PO.md");
    assert_eq!(
        po.matches("[encargo] PR listo para revisión").count(),
        2,
        "{po}"
    );
    assert!(po.contains(&format!("pull/1 — T. HEAD {a}. Revisa checks")));
    assert!(po.contains("no autoriza el merge") && !po.contains("pull/2"));
    assert!(!po.contains("pull/3") && !po.contains("pull/4"));
    let tokens = format!("[\"[pr:owner/app#1@{a}]\", \"[pr:owner/app#5@{a}]\"]");
    assert_eq!(
        m.leer(".pr-watch.json"),
        format!("{{\"notified\": {tokens}}}")
    );
    assert!(m.scan().is_empty());
    // A new head wakes the PO again.
    m.paginas(&json!([[pull(1, &b, json!({}))]]));
    assert_eq!(m.scan().len(), 1);
    assert!(m.leer("PO.md").contains(&format!("HEAD {b}")));
    // A head registrar-pr already announced to a signature mailbox is not sent twice.
    m.sh(&format!("relay inbox send --to claude --from registrar-pr gestion/inbox '[encargo] PR [pr:owner/app#1@{c}]'"));
    m.paginas(&json!([[pull(1, &c, json!({}))]]));
    assert!(m.scan()[0].contains("aviso previo recuperado; sin duplicar"));
    assert!(!m.leer("PO.md").contains(&c));
}

#[test]
fn a_failure_is_a_retryable_message_that_marks_nothing_and_creates_no_mailbox() {
    let m = Mundo::nuevo();
    let a = "a".repeat(40);
    let falla = |paginas: Value, texto: &str| {
        m.paginas(&paginas);
        assert!(m.scan()[0].contains(texto));
    };
    std::fs::write(m.1.join("gh/fail"), "").unwrap();
    assert!(m.scan()[0].starts_with("PRs: consulta/aviso falló; se reintentará: "));
    std::fs::remove_file(m.1.join("gh/fail")).unwrap();
    // The forge answering for another repository, or a malformed answer, never marks.
    let ajeno = json!({"base": {"ref": "main", "repo": {"full_name": "x/y"}}});
    falla(json!([[pull(1, &a, ajeno)]]), "falló");
    falla(json!({"not": "pages"}), "paginada inválida");
    assert!(m.leer(".pr-watch.json").is_empty() && m.leer("PO.md").is_empty());
    // A corrupt state is kept as it is and nothing is resent blindly.
    std::fs::write(m.1.join("gestion/inbox/.pr-watch.json"), "{not-json").unwrap();
    falla(json!([[pull(1, &a, json!({}))]]), "falló");
    assert_eq!(m.leer(".pr-watch.json"), "{not-json");
    assert!(m.leer("PO.md").is_empty());
    // The next sweep retries and delivers.
    m.sh("rm gestion/inbox/.pr-watch.json");
    assert_eq!(m.scan().len(), 1);
    // Without origin it asks nothing; without a mailbox it does not create one.
    let calls = m.sh("git -C app remote remove origin; cat gh/calls | wc -l");
    assert!(m.scan().is_empty() && m.sh("cat gh/calls | wc -l") == calls);
    m.sh("rm -r gestion/inbox");
    assert!(m.scan()[0].starts_with("PRs: buzón ausente: ") && !m.1.join("gestion/inbox").exists());
}

#[test]
fn concurrent_sweeps_deliver_a_single_notice() {
    let m = Mundo::nuevo();
    let n: usize = std::thread::scope(|s| {
        let hilos: Vec<_> = (0..3).map(|_| s.spawn(|| m.scan())).collect();
        hilos.into_iter().map(|h| h.join().unwrap().len()).sum()
    });
    assert_eq!((n, m.leer("PO.md").matches("[encargo]").count()), (1, 1));
}
