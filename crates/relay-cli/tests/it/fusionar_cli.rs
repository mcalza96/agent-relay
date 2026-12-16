//! `relay dev_worktree fusionar` runs the whole merge row in the binary
//! (RUST-66-B, was `close._ejecutar_merge`): build F over the base, gate F,
//! push F in order, then confirm GitHub marks the PR MERGED. One test per
//! ticket criterion; the `gh` double is a `PATH` script answering
//! `pr view --json state,mergeCommit` and `api repos/o/app/pulls/N`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_file(dir: &Path, name: &str, body: &str) -> String {
    if let Some(padre) = Path::new(name)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(dir.join(padre)).unwrap();
    }
    std::fs::write(dir.join(name), body).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", name]);
    git(dir, &["rev-parse", "HEAD"])
}

const PUERTA: &str = r#"#!/bin/sh
mkdir -p r
if [ -f a.txt ] && [ -f b.txt ] && [ ! -f junta-verde ]; then
  printf '%s' '<testsuite tests="1" failures="1" errors="0"><testcase classname="m" name="roto"><failure message="rompe">junta</failure></testcase></testsuite>' > r/a.xml
else
  if [ -f b.txt ] && [ -f lento ]; then sleep 2; fi
  printf '%s' '<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="ok"/></testsuite>' > r/a.xml
fi
"#;

const GH: &str = r#"#!/bin/sh
if [ "$1" = "api" ]; then
  n=$(printf '%s' "$2" | sed 's#.*/pulls/##')
  head=$(cat "$GH_DIR/head_$n")
  printf '{"number":%s,"state":"open","draft":false,"merged":false,"title":"T-%s","html_url":"https://github.com/o/app/pull/%s","base":{"ref":"main","repo":{"full_name":"o/app"}},"head":{"ref":"rama-%s","sha":"%s","repo":{"full_name":"o/app"}}}' "$n" "$n" "$n" "$n" "$head"
  exit 0
fi
if [ "$1" = "pr" ] && [ "$2" = "view" ]; then
  cabeza=$(cat "$GH_DIR/head_$3" 2>/dev/null)
  if [ "$(cat "$GH_DIR/state")" != "OPEN" ] && [ -n "$cabeza" ] && git --git-dir="$GH_DIR/../origin.git" log --merges --format=%P main 2>/dev/null | awk -v h="$cabeza" 'NF>1 && $2==h {f=1} END{exit !f}'; then
    printf '{"state":"MERGED","mergeCommit":null}'
  else
    printf '{"state":"OPEN","mergeCommit":null}'
  fi
  exit 0
fi
echo "unexpected gh call: $*" >&2
exit 1
"#;

struct Mundo {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    gestion: PathBuf,
    gh: PathBuf,
    main: String,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base: PathBuf = std::fs::canonicalize(tmp.path()).unwrap();
        let app = base.join("app");
        let bare = base.join("origin.git");
        let gh = base.join("ghbin");
        let gestion = base.join("gestion");
        std::fs::create_dir_all(&gh).unwrap();
        std::fs::create_dir_all(gestion.join("inbox")).unwrap();
        std::fs::write(gh.join("gh"), GH).unwrap();
        std::fs::write(gh.join("state"), "MERGED").unwrap();
        Command::new("chmod")
            .arg("+x")
            .arg(gh.join("gh"))
            .output()
            .unwrap();
        std::fs::create_dir_all(&app).unwrap();
        git(&base, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        git(&bare, &["config", "receive.denyNonFastForwards", "true"]);
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "t@t"],
            vec!["config", "user.name", "t"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["remote", "add", "origin", "https://github.com/o/app.git"],
        ] {
            git(&app, &args);
        }
        git(
            &app,
            &[
                "config",
                &format!("url.{}.insteadOf", bare.display()),
                "https://github.com/o/app.git",
            ],
        );
        std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            "gate = [\"bash fx/puerta.sh\"]\njunit = [\"r/a.xml\"]\n[topes]\ngate_tope_s = 60\n",
        )
        .unwrap();
        std::fs::create_dir_all(app.join("fx")).unwrap();
        std::fs::write(app.join("fx/puerta.sh"), PUERTA).unwrap();
        let gen = Command::new(env!("CARGO_BIN_EXE_relay"))
            .args(["generar"])
            .arg(&app)
            .output()
            .unwrap();
        assert!(
            gen.status.success(),
            "{}",
            String::from_utf8_lossy(&gen.stderr)
        );
        git(&app, &["add", "-A"]);
        git(&app, &["commit", "-q", "-m", "base"]);
        git(&app, &["push", "-q", "origin", "main"]);
        git(&app, &["fetch", "-q", "origin"]);
        let main = git(&app, &["rev-parse", "HEAD"]);
        Mundo {
            _tmp: tmp,
            app,
            gestion,
            gh,
            main,
        }
    }
    fn cabezas(&self, pares: &[(&str, &str)]) {
        for (n, sha) in pares {
            std::fs::write(self.gh.join(format!("head_{n}")), sha).unwrap();
            // `fusionar` judges the head before merging (FUSIONAR-FIRMA-HEAD):
            // this world has no config signature policy beyond the default
            // (no receipts, no zones), which wants the `po` signature.
            let ruta = self.gestion.join(".sesiones").join("aprobaciones.jsonl");
            std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
            let pr: u64 = n.parse().unwrap();
            let linea = json!({"pr": pr, "sha": sha, "por": "po"}).to_string() + "\n";
            let mut previo = std::fs::read_to_string(&ruta).unwrap_or_default();
            previo.push_str(&linea);
            std::fs::write(&ruta, previo).unwrap();
        }
    }
    fn fila(&self, id: &str, seq: u64, pr: u64, head: &str) {
        let ruta = self.gestion.join(".sesiones").join("gate-cola.jsonl");
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        let fila = json!({"id": id, "seq": seq, "proyecto": "app", "tipo": "merge",
            "estado": "encolado", "encolado_ts": 1.0, "pr": pr, "head": head,
            "project": self.app});
        let linea = fila.to_string() + "\n";
        let mut previo = std::fs::read_to_string(&ruta).unwrap_or_default();
        previo.push_str(&linea);
        std::fs::write(&ruta, previo).unwrap();
    }
    fn filas(&self) -> Vec<Value> {
        std::fs::read_to_string(self.gestion.join(".sesiones").join("gate-cola.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
    fn correr(&self, args: &[&str], extra: &[(&str, &str)]) -> (i32, String, String) {
        let path = format!("{}:{}", self.gh.display(), std::env::var("PATH").unwrap());
        let home = self._tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_relay"))
            .args(["dev_worktree", "fusionar", "x", "--project"])
            .arg(&self.app)
            .args(args)
            .env("PATH", path)
            .env("HOME", home)
            .env("SCRUM_GESTION", &self.gestion)
            .env("GH_DIR", &self.gh)
            .envs(extra.iter().copied())
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    }
    fn fusion_salida(out: &str) -> String {
        serde_json::from_str::<Value>(out).unwrap()["fusion"]
            .as_str()
            .unwrap()
            .to_string()
    }
    fn padres(&self, sha: &str) -> Vec<String> {
        git(&self.app, &["rev-list", "--parents", "-n", "1", sha])
            .split_whitespace()
            .skip(1)
            .map(str::to_string)
            .collect()
    }
}

#[test]
fn a_deleted_assertion_without_reason_refuses_before_the_gate() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("app");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    let main = commit_file(
        &repo,
        "tests/test_a.py",
        "def test_a(self):\n    self.assertTrue(1)\n    self.assertTrue(2)\n",
    );
    git(&repo, &["update-ref", "refs/remotes/origin/main", &main]);
    let head = commit_file(
        &repo,
        "tests/test_a.py",
        "def test_a(self):\n    self.assertTrue(1)\n",
    );
    let refs_before = git(&repo, &["for-each-ref"]);
    let count_before = git(&repo, &["rev-list", "--all", "--count"]);
    let out = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(["dev_worktree", "fusionar", "x", "--project"])
        .arg(&repo)
        .args(["--pr", "1", "--head", &head, "--base", &main])
        .env("HOME", tmp.path())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.starts_with("error: candados: el PR borra"), "{err}");
    assert_eq!(
        git(&repo, &["rev-parse", "origin/main"]),
        main,
        "nothing pushed"
    );
    assert_eq!(
        git(&repo, &["for-each-ref"]),
        refs_before,
        "refusal before the chain writes no ref"
    );
    assert_eq!(
        git(&repo, &["rev-list", "--all", "--count"]),
        count_before,
        "refusal before the chain writes no commit"
    );
    assert_eq!(
        git(&repo, &["status", "--porcelain"]),
        "",
        "refusal leaves the worktree untouched"
    );
}

#[test]
fn the_tested_commit_enters_with_the_github_message_and_parents() {
    let m = Mundo::nuevo();
    let head = commit_file(&m.app, "a.txt", "a");
    m.cabezas(&[("7", &head)]);
    let vista = json!({"dueno": "o", "rama": "rama-x", "titulo": "Haz esto"}).to_string();
    let (code, out, err) = m.correr(
        &[
            "--pr",
            "7",
            "--head",
            head.as_str(),
            "--base",
            m.main.as_str(),
            "--vista",
            &vista,
        ],
        &[],
    );
    assert_eq!(code, 0, "{err}");
    let f = Mundo::fusion_salida(&out);
    assert_eq!(
        git(&m.app, &["log", "-1", "--format=%B", &f]),
        "Merge pull request #7 from o/rama-x\n\nHaz esto"
    );
    assert_eq!(m.padres(&f), vec![m.main.clone(), head.clone()]);
    assert_eq!(git(&m.app, &["rev-parse", "origin/main"]), f);
}

#[test]
fn a_moved_main_retests_and_enters() {
    let m = Mundo::nuevo();
    let head = commit_file(&m.app, "a.txt", "a");
    let vieja = m.main.clone();
    let nueva = commit_file(&m.app, "externo.txt", "externo");
    git(
        &m.app,
        &["push", "-q", "origin", &format!("{nueva}:refs/heads/main")],
    );
    git(&m.app, &["fetch", "-q", "origin"]);
    m.cabezas(&[("7", &head)]);
    let (code, out, err) = m.correr(
        &[
            "--pr",
            "7",
            "--head",
            head.as_str(),
            "--base",
            vieja.as_str(),
        ],
        &[],
    );
    assert_eq!(code, 0, "{err}");
    let f = Mundo::fusion_salida(&out);
    assert_eq!(
        m.padres(&f),
        vec![nueva.clone(), head.clone()],
        "rebuilt on the moved main"
    );
    assert_eq!(git(&m.app, &["rev-parse", "origin/main"]), f);
}

#[test]
fn two_clean_prs_that_break_together_leave_the_second_red() {
    let m = Mundo::nuevo();
    let h1 = commit_file(&m.app, "a.txt", "a");
    let h2 = commit_file(&m.app, "b.txt", "b");
    m.cabezas(&[("1", &h1), ("2", &h2)]);
    m.fila("G-1", 1, 1, &h1);
    let (code, out, err) = m.correr(&["--pr", "1", "--head", h1.as_str(), "--fila", "G-1"], &[]);
    assert_eq!(code, 0, "{err}");
    let f1 = Mundo::fusion_salida(&out);
    m.fila("G-2", 2, 2, &h2);
    let (code, _, err) = m.correr(&["--pr", "2", "--head", h2.as_str(), "--fila", "G-2"], &[]);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.lines().next().unwrap_or("").starts_with("error: "),
        "{err}"
    );
    assert_eq!(
        git(&m.app, &["rev-parse", "origin/main"]),
        f1,
        "the red fusion never enters"
    );
    assert!(m.filas().iter().find(|f| f["id"] == "G-2").unwrap()["empujado"].is_null());
}

/// A red the base also has is inherited only when main holds that base.
/// The fusion of a row ahead has no verdict yet: 12-16, #1887 passed with
/// the red of #1886's fusion as "inherited" and its push carried #1886
/// into main, which stayed red 6.5 h.
#[test]
fn a_red_shared_with_an_unmerged_base_waits_and_pushes_nothing() {
    let m = Mundo::nuevo();
    git(&m.app, &["checkout", "-q", "-b", "adelante"]);
    commit_file(&m.app, "a.txt", "a");
    let adelante = commit_file(&m.app, "b.txt", "b");
    git(&m.app, &["checkout", "-q", "main"]);
    let head = commit_file(&m.app, "c.txt", "c");
    m.cabezas(&[("2", &head)]);
    let (code, _, err) = m.correr(
        &[
            "--pr",
            "2",
            "--head",
            head.as_str(),
            "--base",
            adelante.as_str(),
        ],
        &[],
    );
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("fusión de adelante"), "{err}");
    assert_eq!(
        git(&m.app, &["ls-remote", "origin", "refs/heads/main"])
            .split_whitespace()
            .next()
            .unwrap_or(""),
        m.main,
        "neither the fusion nor the unverified base enters main"
    );
}

#[test]
fn an_outside_advance_rebuilds_from_the_first_fusion_and_enters() {
    let m = Mundo::nuevo();
    let h1 = commit_file(&m.app, "a.txt", "a");
    std::fs::write(m.app.join("junta-verde"), "ok").unwrap();
    let h2 = commit_file(&m.app, "b.txt", "b");
    m.cabezas(&[("1", &h1), ("2", &h2)]);
    m.fila("G-1", 1, 1, &h1);
    let (code, out, err) = m.correr(&["--pr", "1", "--head", h1.as_str(), "--fila", "G-1"], &[]);
    assert_eq!(code, 0, "{err}");
    let f1 = Mundo::fusion_salida(&out);
    git(&m.app, &["checkout", "-q", &f1]);
    let nueva = commit_file(&m.app, "externo.txt", "externo");
    git(
        &m.app,
        &["push", "-q", "origin", &format!("{nueva}:refs/heads/main")],
    );
    git(&m.app, &["fetch", "-q", "origin"]);
    m.fila("G-2", 2, 2, &h2);
    let (code, out, err) = m.correr(&["--pr", "2", "--head", h2.as_str(), "--fila", "G-2"], &[]);
    assert_eq!(code, 0, "{err}");
    let f2 = Mundo::fusion_salida(&out);
    assert_eq!(m.padres(&f2), vec![nueva.clone(), h2.clone()]);
    assert_eq!(git(&m.app, &["rev-parse", "origin/main"]), f2);
}

#[test]
fn parallel_merges_push_in_order() {
    // Two queue rows merge concurrently. Whichever fusion pushes first
    // becomes the base of the other (the push-time `MainAvanzo` rebuild),
    // so the final stack is F1-on-F2 only when G-1 wins the race: G-2's
    // gate sleeps 2 s, and a G-1 stalled past that (load on the CI
    // runner did it in runs 49571854018 and 49588839361) lets G-2 push
    // first and G-1 rebuild on top. Both orders are a valid
    // serialization — no push is lost — so the test accepts either stack
    // instead of assuming G-1 always wins.
    let m = Mundo::nuevo();
    let h1 = commit_file(&m.app, "a.txt", "a");
    std::fs::write(m.app.join("junta-verde"), "ok").unwrap();
    // Only this race slows G-2's gate (2 s): the other tests that commit
    // b.txt + junta-verde paid 10 s per gate for nothing (TESTS-LENTOS).
    std::fs::write(m.app.join("lento"), "ok").unwrap();
    let h2 = commit_file(&m.app, "b.txt", "b");
    m.cabezas(&[("1", &h1), ("2", &h2)]);
    m.fila("G-1", 1, 1, &h1);
    m.fila("G-2", 2, 2, &h2);
    std::thread::scope(|s| {
        let g1 = s.spawn(|| m.correr(&["--pr", "1", "--head", h1.as_str(), "--fila", "G-1"], &[]));
        let g2 = s.spawn(|| m.correr(&["--pr", "2", "--head", h2.as_str(), "--fila", "G-2"], &[]));
        let (r1, r2) = (g1.join().unwrap(), g2.join().unwrap());
        assert_eq!(r1.0, 0, "{}", r1.2);
        assert_eq!(r2.0, 0, "{}", r2.2);
        let (f1, f2) = (Mundo::fusion_salida(&r1.1), Mundo::fusion_salida(&r2.1));
        let (p1, p2) = (m.padres(&f1), m.padres(&f2));
        let ultimo = git(&m.app, &["rev-parse", "origin/main"]);
        assert!(
            (p1 == vec![m.main.clone(), h1.clone()]
                && p2 == vec![f1.clone(), h2.clone()]
                && ultimo == f2)
                || (p2 == vec![m.main.clone(), h2.clone()]
                    && p1 == vec![f2.clone(), h1.clone()]
                    && ultimo == f1),
            "the two fusions stack in either order: \
             f1={f1} {p1:?}, f2={f2} {p2:?}, main={ultimo}",
        );
    });
}

#[test]
fn a_clean_merge_without_a_row_merges_and_gates_the_fusion() {
    let m = Mundo::nuevo();
    let head = commit_file(&m.app, "a.txt", "a");
    m.cabezas(&[("7", &head)]);
    let (code, out, err) = m.correr(
        &[
            "--pr",
            "7",
            "--head",
            head.as_str(),
            "--base",
            m.main.as_str(),
        ],
        &[],
    );
    assert_eq!(code, 0, "{err}");
    let f = Mundo::fusion_salida(&out);
    assert_eq!(git(&m.app, &["rev-parse", "origin/main"]), f);
    let libro = relay_log::gate::rows_for(&m.gestion);
    assert!(
        libro
            .iter()
            .any(|r| r["sha"] == f && r["modo"] == "completa"),
        "the gate ran on the fusion"
    );
}

#[test]
fn an_unmerged_pr_exits_2_and_closes_nothing() {
    let m = Mundo::nuevo();
    let head = commit_file(&m.app, "a.txt", "a");
    m.cabezas(&[("7", &head)]);
    std::fs::write(m.gh.join("state"), "OPEN").unwrap();
    m.fila("G-7", 7, 7, &head);
    let (code, out, err) = m.correr(
        &["--pr", "7", "--head", head.as_str(), "--fila", "G-7"],
        &[],
    );
    assert_eq!(code, 2, "{err} {out}");
    assert_eq!(err.trim(), "error: main avanzó con la fusión de la PR #7 pero GitHub no la marcó mergeada: {\"state\": \"OPEN\", \"mergeCommit\": null}; cuando GitHub la marque, `mergear` retoma el cierre");
    let g7 = m.filas().into_iter().find(|f| f["id"] == "G-7").unwrap();
    assert_eq!(g7["estado"], "encolado", "no verdict, no close");
    assert_eq!(
        g7["empujado"].as_str().unwrap(),
        git(&m.app, &["rev-parse", "origin/main"]),
        "the push happened before the failed confirmation"
    );
}
