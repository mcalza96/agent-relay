//! CERRAR-MERGEADA-REBASADA: `cerrar --integrado` closes a delivery whose
//! PR GitHub merged with a rebased head (the merge commit in
//! `origin/main` has that head as a parent, but the head does not descend
//! from the delivered tip), recording `Mergeada` before `Cerrado`. An open
//! PR with a head that does not contain the delivery keeps today's
//! refusal. The world mirrors `cerrar_cli` (bare origin, app checkout,
//! managed worktree, launch record, receipt) plus a `gh` stub that
//! answers the PR read from the forge.
// The `gh` stub is a `/bin/sh` script, which Windows cannot run: the
// forge read comes back empty there (WIN-CI-BLOQUEANTE).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const ID: &str = "TK-1--PM-a--001";

fn correr(dir: &Path, prog: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!(
            "{prog} {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

struct Mundo {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    root: PathBuf,
    dir: PathBuf,
    bin: PathBuf,
    merge_sha: String,
}

impl Mundo {
    /// `main` advanced over the delivery, the PR head was rebased onto it
    /// with a resolved conflict (a different patch than the tip), and a
    /// merge commit with that head as second parent reached
    /// `origin/main`. `mergeada` sets what the `gh` stub reports. `crecida`
    /// builds the other forge shape: the PR grew on the worktree after the
    /// receipt (whose `pr_head` stays the tip) and was squashed into a
    /// single-parent commit (#1932).
    fn nuevo(mergeada: bool, crecida: bool) -> Result<Self, String> {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let base = relay_core::fs::canonical(tmp.path()).map_err(|e| e.to_string())?;
        let (app, remoto) = (base.join("app"), base.join("origin.git"));
        let root = base.join("gestion").join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&app).map_err(|e| e.to_string())?;
        correr(&base, "git", &["init", "-q", "--bare", "origin.git"])?;
        let remoto_s = relay_core::fs::url_git_local(&remoto);
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.test"],
            &["config", "user.name", "T"],
            &["config", "core.hooksPath", "/dev/null"],
            &["remote", "add", "origin", &remoto_s],
        ] {
            correr(&app, "git", args)?;
        }
        std::fs::write(app.join("hecho.txt"), "base\n").map_err(|e| e.to_string())?;
        correr(&app, "git", &["add", "hecho.txt"])?;
        correr(&app, "git", &["commit", "-q", "-m", "base"])?;
        correr(&app, "git", &["push", "-q", "origin", "main"])?;
        correr(&app, "git", &["fetch", "-q", "origin"])?;
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"])?;
        // The delivery: tip over the base, on its managed worktree.
        let dir = base.join(".scrum-worktrees").join("app").join(ID);
        let rama = format!("dev/{ID}");
        let dir_s = dir.to_string_lossy().to_string();
        correr(
            &app,
            "git",
            &["worktree", "add", "-q", "-b", &rama, &dir_s, "main"],
        )?;
        std::fs::write(dir.join("hecho.txt"), "entrega\n").map_err(|e| e.to_string())?;
        correr(&dir, "git", &["add", "hecho.txt"])?;
        correr(&dir, "git", &["commit", "-q", "-m", "entrega"])?;
        correr(&dir, "git", &["push", "-q", "origin", &rama])?;
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"])?;
        let (pr_head, head_rebasado, merge_sha) = if crecida {
            std::fs::write(dir.join("hecho.txt"), "crecida\n").map_err(|e| e.to_string())?;
            correr(&dir, "git", &["commit", "-q", "-am", "retoque"])?;
            std::fs::write(app.join("hecho.txt"), "crecida\n").map_err(|e| e.to_string())?;
            correr(&app, "git", &["commit", "-q", "-am", "TK-1 (#7)"])?;
            correr(&app, "git", &["push", "-q", "origin", "main"])?;
            correr(&app, "git", &["fetch", "-q", "origin"])?;
            let head = correr(&dir, "git", &["rev-parse", "HEAD"])?;
            (
                tip.clone(),
                head,
                correr(&app, "git", &["rev-parse", "HEAD"])?,
            )
        } else {
            // Main advances over the same file; the PR head is rebased onto it
            // resolving the conflict to a third content: the head's patch is
            // not the tip's, so neither cherry nor an empty fusion integrates
            // the tip — only the forge merge witnesses the integration.
            std::fs::write(app.join("hecho.txt"), "main2\n").map_err(|e| e.to_string())?;
            correr(&app, "git", &["commit", "-q", "-am", "main2"])?;
            correr(&app, "git", &["push", "-q", "origin", "main"])?;
            let prhead = base.join("prhead");
            correr(
                &app,
                "git",
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    "pr-head",
                    &prhead.to_string_lossy(),
                    "main",
                ],
            )?;
            std::fs::write(prhead.join("hecho.txt"), "entrega-rebasada\n")
                .map_err(|e| e.to_string())?;
            correr(&prhead, "git", &["commit", "-q", "-am", "entrega rebasada"])?;
            correr(&prhead, "git", &["push", "-q", "origin", "pr-head"])?;
            let head_rebasado = correr(&prhead, "git", &["rev-parse", "HEAD"])?;
            // The forge merge: second parent is the rebased head.
            correr(
                &app,
                "git",
                &[
                    "merge",
                    "-q",
                    "--no-ff",
                    "-m",
                    "Merge pull request #7",
                    "pr-head",
                ],
            )?;
            let merge_sha = correr(&app, "git", &["rev-parse", "HEAD"])?;
            correr(&app, "git", &["push", "-q", "origin", "main"])?;
            correr(&app, "git", &["fetch", "-q", "origin"])?;
            (head_rebasado.clone(), head_rebasado, merge_sha)
        };
        let app_s = app.to_string_lossy().to_string();
        let entry = json!({"id": ID, "project": app_s, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir_s, "session": "ses-1",
            "harness": "sin-lector"});
        let gitdir = app.join(".git").join("worktrees").join(ID);
        std::fs::write(gitdir.join("scrum-dev.json"), entry.to_string())
            .map_err(|e| e.to_string())?;
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n"))
            .map_err(|e| e.to_string())?;
        relay_log::notice::mark_dev(
            &relay_log::conectar(&relay_log::ruta_db(&root)).map_err(|e| e.to_string())?,
            "ses-1",
            "2026-01-01 00:00 +0000",
        )
        .map_err(|e| e.to_string())?;
        let mut recibo = entry.clone();
        recibo["status"] = json!("delivered");
        recibo["commit"] = json!(tip);
        recibo["pr"] = json!(7);
        recibo["pr_repo"] = json!("owner/repo");
        recibo["pr_branch"] = json!("pr-head");
        recibo["pr_head"] = json!(pr_head);
        std::fs::write(
            root.join(".lanzar").join(format!("{ID}.delivery")),
            recibo.to_string(),
        )
        .map_err(|e| e.to_string())?;
        let bin = base.join("bin");
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        let pr_json = if mergeada {
            json!({"number": 7, "state": "closed", "merged": true,
                "merged_at": "2026-12-13T00:00:00Z", "merge_commit_sha": merge_sha,
                "title": "TK-1",
                "base": {"ref": "main", "repo": {"full_name": "owner/repo"}},
                "head": {"ref": "pr-head", "sha": head_rebasado,
                         "repo": {"full_name": "owner/repo"}}})
        } else {
            json!({"number": 7, "state": "open", "merged": false,
                "merged_at": Value::Null, "merge_commit_sha": Value::Null,
                "title": "TK-1",
                "base": {"ref": "main", "repo": {"full_name": "owner/repo"}},
                "head": {"ref": "pr-head", "sha": head_rebasado,
                         "repo": {"full_name": "owner/repo"}}})
        };
        let stub = format!(
            "#!/bin/sh\ncase \"$*\" in\n*api*repos/owner/repo/pulls/7*) cat <<'JSON'\n{pr_json}\nJSON\n;;\n*) echo '[]' ;;\nesac\n"
        );
        std::fs::write(bin.join("gh"), stub).map_err(|e| e.to_string())?;
        correr(&bin, "chmod", &["755", "gh"])?;
        Ok(Mundo {
            _tmp: tmp,
            app,
            root,
            dir,
            bin,
            merge_sha,
        })
    }

    fn cerrar(&self, integrado: &str) -> (i32, String) {
        let ruta = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.app)
            .env("PATH", ruta)
            .env("SCRUM_GESTION", self.root.parent().unwrap_or(&self.root))
            .env_remove("AGENT_RELAY_BUZON")
            .args([
                "dev_worktree",
                "cerrar",
                &self.root.to_string_lossy(),
                "--pedido",
                ID,
                "--integrado",
                integrado,
                "--completo",
            ])
            .output();
        match o {
            Ok(o) => (
                o.status.code().unwrap_or(-1),
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
            ),
            Err(e) => (-1, e.to_string()),
        }
    }

    fn recibo(&self) -> Value {
        if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&self.root)) {
            if let Ok(pid) = relay_core::ids::PedidoId::nuevo(ID) {
                if let Ok(Some(v)) = relay_log::mostrar_recibo(&base, &self.root, &pid) {
                    return v;
                }
            }
        }
        std::fs::read_to_string(self.root.join(".lanzar").join(format!("{ID}.delivery")))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    }

    /// Typed event types recorded for the request, in order.
    fn eventos(&self) -> Vec<String> {
        let base =
            relay_log::connect_if_present(&relay_log::ruta_db(&self.root)).expect("event base");
        let mut consulta = base
            .prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id")
            .expect("query");
        let filas = consulta
            .query_map([ID], |fila| fila.get::<_, String>(0))
            .expect("rows");
        filas.filter_map(Result::ok).collect()
    }
}

#[test]
fn merged_con_head_rebasado_cierra_y_registra_mergeada_y_cerrado() -> Result<(), String> {
    let m = Mundo::nuevo(true, false)?;
    let (rc, salida) = m.cerrar(&m.merge_sha);
    assert_eq!(rc, 0, "{salida}");
    let recibo = m.recibo();
    assert_eq!(recibo["status"], "closed", "{recibo}");
    assert_eq!(recibo["verified"], json!(m.merge_sha));
    assert!(!m.dir.exists(), "worktree retired");
    let eventos = m.eventos();
    let mergeada = eventos.iter().position(|t| t == "Mergeada");
    let cerrado = eventos.iter().position(|t| t == "Cerrado");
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
    assert!(
        mergeada < cerrado,
        "Mergeada lands before Cerrado: {eventos:?}"
    );
    // Nobody signed the rebased head: the forge merged it with no
    // signature, so the rebuilt Firmada carries the honest note under the
    // `cerrar` actor instead of passing as a real signature.
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&m.root)).expect("event base");
    let firmas = relay_log::firmas(&base).expect("firmas");
    let firmada = firmas
        .iter()
        .find(|f| f.get("pedido").and_then(Value::as_str) == Some(ID))
        .expect("rebuilt Firmada");
    assert_eq!(
        firmada.get("nota").and_then(Value::as_str),
        Some("reconstruida por cerrar: merge por forja sin firma del head"),
        "honest note: {firmada:?}"
    );
    assert_eq!(
        firmada.get("por").and_then(Value::as_str),
        Some("cerrar"),
        "rebuilt by cerrar: {firmada:?}"
    );
    // A second close changes nothing and stacks no second Mergeada.
    let (rc, salida) = m.cerrar(&m.merge_sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(
        m.eventos()
            .iter()
            .filter(|t| t.as_str() == "Mergeada")
            .count(),
        1,
        "no second Mergeada on re-close"
    );
    Ok(())
}

#[test]
fn abierta_con_head_que_no_contiene_la_entrega_sigue_rechazada() -> Result<(), String> {
    let m = Mundo::nuevo(false, false)?;
    let (rc, salida) = m.cerrar(&m.merge_sha);
    assert_eq!(rc, 2, "{salida}");
    assert_eq!(m.recibo()["status"], "delivered");
    assert!(m.dir.exists(), "worktree kept");
    let eventos = m.eventos();
    assert!(
        !eventos.iter().any(|t| t == "Mergeada" || t == "Cerrado"),
        "nothing recorded on refusal: {eventos:?}"
    );
    Ok(())
}

#[test]
fn squash_de_una_pr_que_crecio_tras_el_recibo_cierra() -> Result<(), String> {
    let m = Mundo::nuevo(true, true)?;
    let (rc, salida) = m.cerrar(&m.merge_sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    Ok(())
}
