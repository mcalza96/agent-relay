//! CIERRE-UNICO D3: a PR merged by hand outside the queue owes no gate, but
//! it does owe its close — the gate row's turn runs the one close instead of
//! reporting `reemplazado: sin gate` and leaving the order open until
//! someone closes it by hand. The production `gate_cola ejecutar` runs over
//! a real repo with a `gh` stub reporting PR 7 merged; the order ends
//! `closed` with `Mergeada` before `Cerrado`, and no fusion is pushed.
// The `gh` stub is a `/bin/sh` script, which Windows cannot run.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const REQUEST_ID: &str = "TK-1--PM-x--001";
const PR: u64 = 7;

fn git(home: &Path, dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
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

struct Mundo {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    bare: PathBuf,
    gestion: PathBuf,
    root: PathBuf,
    casa: PathBuf,
    home: PathBuf,
    ghbin: PathBuf,
    skill: PathBuf,
    directory: PathBuf,
    merge_sha: String,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base: PathBuf = relay_core::fs::canonical(tmp.path()).unwrap();
        let app = base.join("app");
        let bare = base.join("origin.git");
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        let casa = base.join("casa");
        let home = base.join("home");
        let ghbin = base.join("ghbin");
        let skill = base.join("skill");
        for dir in [
            &root.join(".lanzar"),
            &gestion.join(".sesiones"),
            &casa,
            &home,
            &ghbin,
            &app,
            &skill,
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        git(
            &home,
            &base,
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        git(&home, &app, &["init", "-q", "-b", "main"]);
        git(
            &home,
            &app,
            &["remote", "add", "origin", "https://github.com/o/app.git"],
        );
        git(
            &home,
            &app,
            &[
                "config",
                &format!("url.{}.insteadOf", relay_core::fs::url_git_local(&bare)),
                "https://github.com/o/app.git",
            ],
        );
        std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            format!(
                "gate = [\"bash fx/puerta.sh\"]\njunit = [\"r/a.xml\"]\ngestion = '{}'\n[topes]\ngate_tope_s = 60\n",
                gestion.display()
            ),
        )
        .unwrap();
        std::fs::create_dir_all(app.join("fx")).unwrap();
        std::fs::write(
            app.join("fx/puerta.sh"),
            "#!/bin/sh\nmkdir -p r\nprintf '%s' '<testsuite tests=\"1\" failures=\"0\" errors=\"0\"><testcase classname=\"m\" name=\"ok\"/></testsuite>' > r/a.xml\n",
        )
        .unwrap();
        relay_gate::arbol_generado::escribir_vigente(&app).unwrap();
        std::fs::write(app.join("a.txt"), "uno\n").unwrap();
        git(&home, &app, &["add", "-A"]);
        git(&home, &app, &["commit", "-q", "-m", "base"]);
        git(&home, &app, &["push", "-q", "origin", "main"]);
        let main_sha = git(&home, &app, &["rev-parse", "HEAD"]);

        // The delivery on its managed worktree, then the hand merge: PR 7
        // merged on the forge with this head, merge commit on main, pushed.
        let (directory, branch) = relay_engine::lanzamiento::ubicacion(&app, REQUEST_ID);
        if let Some(parent) = directory.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        git(
            &home,
            &app,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &branch,
                &directory.to_string_lossy(),
                "main",
            ],
        );
        std::fs::write(directory.join("hecho.txt"), "entrega\n").unwrap();
        git(&home, &directory, &["add", "hecho.txt"]);
        git(&home, &directory, &["commit", "-q", "-m", "entrega"]);
        git(&home, &directory, &["push", "-q", "origin", &branch]);
        let head = git(&home, &directory, &["rev-parse", "HEAD"]);
        git(
            &home,
            &app,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                "Merge pull request #7",
                &branch,
            ],
        );
        let merge_sha = git(&home, &app, &["rev-parse", "HEAD"]);
        git(&home, &app, &["push", "-q", "origin", "main"]);
        git(&home, &app, &["fetch", "-q", "origin"]);

        // One launch record plus its delivered receipt, and the reap mark
        // so the close does not wait on the stub session.
        let identidad = json!({
            "id": REQUEST_ID, "ticket": "TK-1", "pm": "PM-x",
            "project": app.to_string_lossy(), "branch": branch,
            "base": main_sha, "gestion": gestion.to_string_lossy(),
            "directory": directory.to_string_lossy(), "session": "ses-1",
            "harness": "sin-lector",
        });
        std::fs::write(root.join(".lanzar/log"), format!("{identidad}\n")).unwrap();
        // The launch marker in the worktree gitdir, as a real launch writes.
        let gitdir = app.join(".git").join("worktrees").join(REQUEST_ID);
        std::fs::write(gitdir.join("scrum-dev.json"), identidad.to_string()).unwrap();
        let mut recibo = identidad;
        recibo["status"] = json!("delivered");
        recibo["commit"] = json!(head);
        recibo["pr"] = json!(PR);
        recibo["pr_repo"] = json!("o/app");
        recibo["pr_branch"] = json!(branch);
        recibo["pr_head"] = json!(head);
        std::fs::write(
            root.join(".lanzar").join(format!("{REQUEST_ID}.delivery")),
            recibo.to_string(),
        )
        .unwrap();
        relay_log::notice::mark_dev(
            &relay_log::conectar(&relay_log::ruta_db(&root)).unwrap(),
            "ses-1",
            "2026-01-01 00:00 +0000",
        )
        .unwrap();

        // The forge stub: PR 7 already merged by hand.
        let pr_json = json!({"number": PR, "state": "closed", "merged": true,
            "merged_at": "2026-12-21T00:00:00Z", "merge_commit_sha": merge_sha,
            "title": "TK-1",
            "base": {"ref": "main", "repo": {"full_name": "o/app"}},
            "head": {"ref": branch, "sha": head, "repo": {"full_name": "o/app"}}});
        let stub = format!(
            "#!/bin/sh\ncase \"$*\" in\n*api*repos/o/app/pulls/{PR}*) cat <<'JSON'\n{pr_json}\nJSON\n;;\n*) echo '[]' ;;\nesac\n"
        );
        std::fs::write(ghbin.join("gh"), stub).unwrap();
        relay_core::fs::make_executable(&ghbin.join("gh")).unwrap();

        // One queued merge row, as `mergear` enqueues it.
        let fila = json!({
            "id": "G-1", "seq": 1, "proyecto": "app", "nombre": "app",
            "sha": head, "tipo": "merge", "head": head, "pr": PR,
            "ticket": "TK-1", "clase": "mejora", "quien": "PM-x",
            "etapa": "merge", "estado": "encolado",
            "encolado_ts": 1_700_000_000.0,
            "encolado": "2024-01-01T00:00:00+00:00",
            "root": root.to_string_lossy(), "project": app.to_string_lossy(),
            "base": main_sha,
            "origen": {"request_id": REQUEST_ID, "pr": PR},
        });
        std::fs::write(
            gestion.join(".sesiones/gate-cola.jsonl"),
            format!("{fila}\n"),
        )
        .unwrap();

        Mundo {
            _tmp: tmp,
            app,
            bare,
            gestion,
            root,
            casa,
            home,
            ghbin,
            skill,
            directory,
            merge_sha,
        }
    }

    fn ejecutar_gate(&self) -> (i32, String, String) {
        let path = format!(
            "{}:{}",
            self.ghbin.display(),
            std::env::var("PATH").unwrap()
        );
        let out = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.app)
            .args([
                "gate_cola",
                "ejecutar",
                &self.gestion.to_string_lossy(),
                "G-1",
            ])
            .env("PATH", path)
            .env("HOME", &self.home)
            .env("SCRUM_SKILL", &self.skill)
            .env("SCRUM_TEST_REPO", "1")
            .env("AGENT_RELAY_DIR", &self.casa)
            .env_remove("AGENT_RELAY_BUZON")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("SCRUM_GESTION")
            .env_remove("GESTION")
            .env_remove("SCRUM_SELF_HOSTED")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn fila_estado(&self) -> String {
        let texto =
            std::fs::read_to_string(self.gestion.join(".sesiones/gate-cola.jsonl")).unwrap();
        let fila: Value = texto
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v["id"] == "G-1")
            .unwrap();
        fila["estado"].as_str().unwrap().to_string()
    }

    fn recibo(&self) -> Value {
        let base = relay_log::conectar(&relay_log::ruta_db(&self.root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo(REQUEST_ID).unwrap();
        relay_log::mostrar_recibo(&base, &self.root, &pid)
            .unwrap()
            .unwrap_or(Value::Null)
    }

    fn eventos(&self) -> Vec<String> {
        let base = relay_log::conectar(&relay_log::ruta_db(&self.root)).unwrap();
        let mut consulta = base
            .prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id")
            .unwrap();
        let filas = consulta
            .query_map([REQUEST_ID], |f| f.get::<_, String>(0))
            .unwrap();
        filas.filter_map(Result::ok).collect()
    }

    fn bare_main(&self) -> String {
        git(&self.home, &self.bare, &["rev-parse", "refs/heads/main"])
    }
}

#[test]
fn a_hand_merged_pr_closes_its_order_without_a_gate_or_a_manual_close() {
    let m = Mundo::nuevo();
    // The hand merge is on the forge (bare main already holds it) but this
    // repo's `origin/main` still points at the pre-merge main: the gate's
    // turn must bring main over before the one close can read the merge.
    let antes = git(&m.home, &m.app, &["rev-parse", "HEAD^1"]);
    git(
        &m.home,
        &m.app,
        &["update-ref", "refs/remotes/origin/main", &antes],
    );
    let (code, out, err) = m.ejecutar_gate();
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert_eq!(m.fila_estado(), "ok", "the queue row closed: {out}");
    assert_eq!(
        m.bare_main(),
        m.merge_sha,
        "no gate fusion was pushed over the hand merge"
    );
    let recibo = m.recibo();
    assert_eq!(recibo["status"], "closed", "{recibo}");
    assert_eq!(recibo["verified"], json!(m.merge_sha), "{recibo}");
    assert!(!m.directory.exists(), "worktree retired by the one close");
    let eventos = m.eventos();
    assert_eq!(
        eventos.iter().filter(|t| t.as_str() == "Mergeada").count(),
        1,
        "exactly one Mergeada: {eventos:?}"
    );
    assert_eq!(
        eventos.iter().filter(|t| t.as_str() == "Cerrado").count(),
        1,
        "exactly one Cerrado: {eventos:?}"
    );
    let mergeada = eventos.iter().position(|t| t == "Mergeada").unwrap();
    let cerrado = eventos.iter().position(|t| t == "Cerrado").unwrap();
    assert!(
        mergeada < cerrado,
        "Mergeada lands before Cerrado: {eventos:?}"
    );
}
