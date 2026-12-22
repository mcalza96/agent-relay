//! RUST-66 step 2 (MD-4): `relay dev_worktree cerrar --pedido` over a real
//! repository: a bare `origin`, the application checkout, the managed dev
//! worktree, its launch record and receipt. Replaces the Python unit tests
//! that drove `close.close` with doubles.

use relay_core::testkit::repo::Repo;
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
    _repo: Repo,
    app: PathBuf,
    root: PathBuf,
    dir: PathBuf,
    bin: PathBuf,
    tip: String,
}

impl Mundo {
    /// Application with `main` pushed to `origin`, and the request's worktree
    /// on `dev/<ID>` with one delivered commit, also pushed.
    fn nuevo() -> Result<Self, String> {
        Self::nuevo_con(false)
    }

    /// Like `nuevo`, but the request's worktree is planted in the legacy
    /// beside-the-repo root, as a request born before the registry move.
    fn nuevo_legado() -> Result<Self, String> {
        Self::nuevo_con(true)
    }

    fn nuevo_con(legada: bool) -> Result<Self, String> {
        let repo = Repo::new().map_err(|e| e.to_string())?;
        let base = repo.base().to_path_buf();
        let app = repo.app().to_path_buf();
        let root = base.join("gestion").join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"])?;
        let dir = if legada {
            relay_core::fs::legacy_worktrees_root(&app).join(ID)
        } else {
            relay_core::fs::worktrees_root(&app).join(ID)
        };
        let rama = format!("dev/{ID}");
        let dir_s = dir.to_string_lossy().to_string();
        correr(
            &app,
            "git",
            &["worktree", "add", "-q", "-b", &rama, &dir_s, "main"],
        )?;
        std::fs::write(dir.join("hecho.txt"), "x").map_err(|e| e.to_string())?;
        correr(&dir, "git", &["add", "hecho.txt"])?;
        correr(&dir, "git", &["commit", "-q", "-m", "entrega"])?;
        correr(&dir, "git", &["push", "-q", "origin", &rama])?;
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"])?;
        let app_s = app.to_string_lossy().to_string();
        let entry = json!({"id": ID, "project": app_s, "branch": rama, "base": base_sha,
            "gestion": base.join("gestion"), "directory": dir_s, "session": "ses-1",
            "harness": "sin-lector"});
        let gitdir = app.join(".git").join("worktrees").join(ID);
        std::fs::write(gitdir.join("relay-dev.json"), entry.to_string())
            .map_err(|e| e.to_string())?;
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n"))
            .map_err(|e| e.to_string())?;
        // The reap already processed the session: the close does not wait on it.
        relay_log::notice::mark_dev(
            &relay_log::conectar(&relay_log::ruta_db(&root)).map_err(|e| e.to_string())?,
            "ses-1",
            "2026-01-01 00:00 +0000",
        )
        .map_err(|e| e.to_string())?;
        let mut recibo = entry.clone();
        recibo["status"] = json!("delivered");
        recibo["commit"] = json!(tip);
        std::fs::write(
            root.join(".lanzar").join(format!("{ID}.delivery")),
            recibo.to_string(),
        )
        .map_err(|e| e.to_string())?;
        let bin = base.join("bin");
        std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
        std::fs::write(bin.join("gh"), "#!/bin/sh\necho '[]'\n").map_err(|e| e.to_string())?;
        correr(&bin, "chmod", &["755", "gh"])?;
        Ok(Mundo {
            _repo: repo,
            app,
            root,
            dir,
            bin,
            tip,
        })
    }

    /// Fast-forwards `origin/main` to the delivered tip (the merge).
    fn integrar(&self) -> Result<String, String> {
        correr(
            &self.app,
            "git",
            &[
                "push",
                "-q",
                "origin",
                &format!("{}:refs/heads/main", self.tip),
            ],
        )?;
        correr(&self.app, "git", &["fetch", "-q", "origin"])?;
        Ok(self.tip.clone())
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
            .env(
                "AGENT_RELAY_GESTION",
                self.root.parent().unwrap_or(&self.root),
            )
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

    /// Current receipt: the `recibos` row first (FUENTE-UNICA-R4: staging
    /// writes a legacy file, the operation under test projects the row);
    /// the staged file only when no row exists yet.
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

    fn rama(&self, r: &str) -> bool {
        correr(&self.app, "git", &["rev-parse", "--verify", "-q", r]).is_ok()
    }
}

#[test]
fn a_merged_delivery_closes_and_retires_worktree_branch_and_remote_once() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    let recibo = m.recibo();
    assert_eq!(recibo["status"], "closed", "{recibo}");
    assert_eq!(recibo["verified"], json!(sha));
    assert!(!m.dir.exists(), "worktree retired");
    assert!(
        !m.rama(&format!("refs/heads/dev/{ID}")),
        "local branch deleted"
    );
    correr(&m.app, "git", &["fetch", "-q", "--prune", "origin"])?;
    assert!(
        !m.rama(&format!("refs/remotes/origin/dev/{ID}")),
        "remote branch deleted"
    );
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "a second close is a success: {salida}");
    assert_eq!(m.recibo(), recibo, "and changes nothing");
    Ok(())
}

#[test]
fn a_merged_delivery_without_worktree_still_closes() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    correr(
        &m.app,
        "git",
        &["worktree", "remove", &m.dir.to_string_lossy()],
    )?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    assert!(!m.rama(&format!("refs/heads/dev/{ID}")));
    Ok(())
}

/// RECIBO-TIENE-PR: a receipt with `"pr": null` closes like one without
/// the key: no `Mergeada` step is recorded for a PR it does not have.
#[test]
fn un_recibo_con_pr_nula_cierra_como_sin_pr_y_sin_mergeada() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let ruta = m.root.join(".lanzar").join(format!("{ID}.delivery"));
    let mut recibo = m.recibo();
    recibo["pr"] = Value::Null;
    std::fs::write(&ruta, recibo.to_string()).map_err(|e| e.to_string())?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).map_err(|e| e.to_string())?;
    assert!(
        !relay_log::mergeada_registrada(&base, ID).map_err(|e| e.to_string())?,
        "sin PR no se registra Mergeada"
    );
    Ok(())
}

/// A receipt that lost `session` (launcher regression, 2026-12-12) still
/// closes: the launch record keeps it and nothing contradicts it.
#[test]
fn a_merged_delivery_whose_receipt_lost_its_session_closes() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let ruta = m.root.join(".lanzar").join(format!("{ID}.delivery"));
    let mut recibo = m.recibo();
    recibo.as_object_mut().map(|o| o.remove("session"));
    std::fs::write(&ruta, recibo.to_string()).map_err(|e| e.to_string())?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    Ok(())
}

#[test]
fn a_vanished_worktree_outside_main_is_refused_and_nothing_is_deleted() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let mut recibo = m.recibo();
    recibo["preview"] = json!({"sin-preview": true});
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    correr(
        &m.app,
        "git",
        &["worktree", "remove", &m.dir.to_string_lossy()],
    )?;
    let main = correr(&m.app, "git", &["rev-parse", "refs/remotes/origin/main"])?;
    let (rc, salida) = m.cerrar(&main);
    assert_eq!(rc, 2);
    assert!(
        salida.contains("el worktree desapareció antes del cierre"),
        "{salida}"
    );
    assert_eq!(m.recibo()["status"], "delivered");
    assert!(m.rama(&format!("refs/heads/dev/{ID}")), "branch kept");
    Ok(())
}

#[test]
fn a_vanished_legacy_worktree_outside_main_is_refused_and_nothing_is_deleted() -> Result<(), String>
{
    let m = Mundo::nuevo_legado()?;
    let mut recibo = m.recibo();
    recibo["preview"] = json!({"sin-preview": true});
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    correr(
        &m.app,
        "git",
        &["worktree", "remove", &m.dir.to_string_lossy()],
    )?;
    let main = correr(&m.app, "git", &["rev-parse", "refs/remotes/origin/main"])?;
    let (rc, salida) = m.cerrar(&main);
    assert_eq!(rc, 2);
    assert!(
        salida.contains("el worktree desapareció antes del cierre"),
        "{salida}"
    );
    assert_eq!(m.recibo()["status"], "delivered");
    assert!(m.rama(&format!("refs/heads/dev/{ID}")), "branch kept");
    Ok(())
}

#[test]
fn a_merged_legacy_delivery_without_worktree_still_closes() -> Result<(), String> {
    let m = Mundo::nuevo_legado()?;
    let sha = m.integrar()?;
    correr(
        &m.app,
        "git",
        &["worktree", "remove", &m.dir.to_string_lossy()],
    )?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    assert!(!m.rama(&format!("refs/heads/dev/{ID}")));
    Ok(())
}

/// CIERRE-UNICO: a dev that cannot be proven stopped (unprocessed session
/// over a dirty worktree, harness without an interrupt) keeps the close
/// refused — but the stop was attempted with proof recorded
/// (`detencion_incierta`), never silently skipped.
#[test]
fn an_unprovable_dev_stop_keeps_the_close_refused_and_records_it() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    // Undo the reap mark and dirty the worktree: the session is neither
    // processed nor delivered-over-clean, so the idle check fails.
    {
        let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).map_err(|e| e.to_string())?;
        base.execute("DELETE FROM aviso_dev WHERE sesion = 'ses-1'", [])
            .map_err(|e| e.to_string())?;
    }
    std::fs::write(m.dir.join("suelto.txt"), "y").map_err(|e| e.to_string())?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 2, "{salida}");
    assert!(
        salida.contains("no está observada"),
        "the idle refusal stands: {salida}"
    );
    let recibo = m.recibo();
    assert_eq!(recibo["status"], "delivered", "{recibo}");
    assert_eq!(
        recibo["detencion"], "detencion_incierta",
        "the unproven stop is recorded: {recibo}"
    );
    assert!(m.dir.exists(), "worktree kept while the stop is unproven");
    Ok(())
}

#[test]
fn a_dirty_worktree_is_refused_and_kept() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    std::fs::write(m.dir.join("suelto.txt"), "y").map_err(|e| e.to_string())?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 2, "{salida}");
    assert!(m.dir.exists(), "dirty worktree kept");
    assert_eq!(m.recibo()["status"], "delivered");
    Ok(())
}

#[test]
fn a_merged_delivery_with_merge_step_residue_still_closes() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.integrar()?;
    let main = main_avanza(&m, "de-main.txt")?;
    // The merge step leaves the worktree on merged main with the PR-head
    // tree stamped over it: HEAD moved past the tip, the other files read
    // as dirt. Merged implies integrado, so the close still lands.
    correr(&m.dir, "git", &["fetch", "-q", "origin"])?;
    correr(&m.dir, "git", &["checkout", "-q", &main])?;
    std::fs::remove_file(m.dir.join("de-main.txt")).map_err(|e| e.to_string())?;
    let (rc, salida) = m.cerrar(&main);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    assert!(!m.dir.exists(), "residue retired with the worktree");
    Ok(())
}

#[test]
fn an_integrated_sha_outside_origin_main_gets_the_recipe() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let (rc, salida) = m.cerrar(&m.tip);
    assert_eq!(rc, 2);
    assert!(salida.contains("--integrado"), "{salida}");
    assert!(m.dir.exists());
    Ok(())
}

/// CAUSAS-Y-DESCARTE (19:30): `cerrar` over a superseded delivery is a
/// terminal no-op — it returns the superseded receipt and retires the
/// remains through the one path instead of refusing and inviting a retry
/// loop.
#[test]
fn cerrar_over_a_superseded_delivery_retires_it() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let mut recibo = m.recibo();
    recibo["status"] = json!("superseded");
    recibo["superseded_by"] = json!("TK-1--PM-a--002");
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "superseded");
    assert!(!m.dir.exists(), "the remains retire");
    Ok(())
}

/// Pushes a commit to `origin/main` that the delivery does not have.
fn main_avanza(m: &Mundo, archivo: &str) -> Result<String, String> {
    let otro = m.app.join("otro");
    let otro_s = otro.to_string_lossy().to_string();
    correr(&m.app, "git", &["fetch", "-q", "origin"])?;
    correr(
        &m.app,
        "git",
        &["worktree", "add", "-q", "--detach", &otro_s, "origin/main"],
    )?;
    std::fs::write(otro.join(archivo), "y").map_err(|e| e.to_string())?;
    correr(&otro, "git", &["add", archivo])?;
    correr(&otro, "git", &["commit", "-q", "-m", "main avanza"])?;
    correr(
        &otro,
        "git",
        &["push", "-q", "origin", "HEAD:refs/heads/main"],
    )?;
    correr(&m.app, "git", &["worktree", "remove", "--force", &otro_s])?;
    correr(&m.app, "git", &["fetch", "-q", "origin"])?;
    correr(&m.app, "git", &["rev-parse", "origin/main"])
}

/// 2026-12-09: RUST-92-DIST synced main into its worktree after delivering;
/// the close refused «avanzó» though the head carried no work of its own.
#[test]
fn a_head_that_only_synced_main_after_delivery_closes() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    m.integrar()?;
    let main = main_avanza(&m, "de-main.txt")?;
    correr(&m.dir, "git", &["fetch", "-q", "origin"])?;
    correr(
        &m.dir,
        "git",
        &["merge", "-q", "--no-ff", "-m", "sync", "origin/main"],
    )?;
    let (rc, salida) = m.cerrar(&main);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    Ok(())
}

#[test]
fn a_head_with_its_own_commit_after_delivery_is_refused() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    std::fs::write(m.dir.join("tarde.txt"), "z").map_err(|e| e.to_string())?;
    correr(&m.dir, "git", &["add", "tarde.txt"])?;
    correr(&m.dir, "git", &["commit", "-q", "-m", "trabajo tardío"])?;
    let (rc, salida) = m.cerrar(&sha);
    assert_ne!(rc, 0, "{salida}");
    assert!(salida.contains("avanzó después de entregar"), "{salida}");
    assert!(m.dir.exists(), "the late work is kept");
    Ok(())
}

/// 2026-12-09: six PRs merged by squash stayed `delivered` (files and
/// dependants blocked): the delivered commit never enters main's ancestry,
/// so the forge's word that the PR merged that head is the evidence.
#[test]
fn a_squash_merged_pr_closes_on_the_forge_word() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    // The squash: main gets the delivered change as a new commit.
    let otro = m.app.join("sq");
    let otro_s = otro.to_string_lossy().to_string();
    correr(
        &m.app,
        "git",
        &["worktree", "add", "-q", "--detach", &otro_s, "origin/main"],
    )?;
    std::fs::write(otro.join("hecho.txt"), "x").map_err(|e| e.to_string())?;
    correr(&otro, "git", &["add", "hecho.txt"])?;
    correr(&otro, "git", &["commit", "-q", "-m", "entrega (#7)"])?;
    correr(
        &otro,
        "git",
        &["push", "-q", "origin", "HEAD:refs/heads/main"],
    )?;
    correr(&m.app, "git", &["worktree", "remove", "--force", &otro_s])?;
    correr(&m.app, "git", &["fetch", "-q", "origin"])?;
    let merge = correr(&m.app, "git", &["rev-parse", "origin/main"])?;
    let ruta = m.root.join(".lanzar").join(format!("{ID}.delivery"));
    let mut recibo = m.recibo();
    recibo["pr"] = json!(7);
    recibo["pr_repo"] = json!("o/app");
    recibo["pr_branch"] = json!(format!("dev/{ID}"));
    recibo["pr_head"] = json!(m.tip);
    std::fs::write(&ruta, recibo.to_string()).map_err(|e| e.to_string())?;
    let pr = json!({"number": 7, "state": "closed", "merged_at": "2026-12-09T00:00:00Z",
        "merge_commit_sha": merge, "head": {"sha": m.tip, "ref": format!("dev/{ID}")},
        "base": {"ref": "main", "repo": {"full_name": "o/app"}}});
    std::fs::write(
        m.bin.join("gh"),
        format!("#!/bin/sh\ncase \"$*\" in *pulls/7*) echo '{pr}';; *) echo '[]';; esac\n"),
    )
    .map_err(|e| e.to_string())?;
    let (rc, salida) = m.cerrar(&merge);
    assert_eq!(rc, 0, "{salida}");
    assert_eq!(m.recibo()["status"], "closed");
    Ok(())
}

/// CAUSAS-Y-DESCARTE (19:00/19:30): an already-closed close is a no-op
/// with its receipt — and retires the remains through the one path
/// instead of keeping the worktree. The stored receipt stays untouched.
#[test]
fn an_already_closed_close_retires_the_remains() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let sha = m.integrar()?;
    // An old close that kept its worktree: closed receipt, tree still here.
    let mut recibo = m.recibo();
    recibo["status"] = json!("closed");
    recibo["verified"] = json!(sha);
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(m.dir.join("target")).map_err(|e| e.to_string())?;
    std::fs::write(m.dir.join("target").join("blob.o"), vec![0u8; 300])
        .map_err(|e| e.to_string())?;
    std::fs::write(m.dir.join("codigo.rs"), b"code").map_err(|e| e.to_string())?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    let v: Value =
        serde_json::from_str(salida.lines().next().unwrap_or("null")).map_err(|e| e.to_string())?;
    assert_eq!(v["status"], "closed", "{v}");
    assert!(!m.dir.exists(), "the repeated close retires the worktree");
    assert_eq!(m.recibo(), recibo, "the stored closed receipt is untouched");
    Ok(())
}

/// RETIRO-TERMINAL-PARIDAD: a terminal retry (`cerrar` over a superseded
/// receipt) demands the same idle session as the first retire. With the
/// session unprocessed and unobservable, it refuses and keeps the worktree.
#[test]
fn a_terminal_retry_with_a_busy_session_refuses_and_keeps_the_worktree() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let mut recibo = m.recibo();
    recibo["status"] = json!("superseded");
    recibo["superseded_by"] = json!("TK-1--PM-a--002");
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    {
        let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).map_err(|e| e.to_string())?;
        base.execute("DELETE FROM aviso_dev WHERE sesion = 'ses-1'", [])
            .map_err(|e| e.to_string())?;
    }
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 2, "{salida}");
    assert!(salida.contains("no está observada"), "{salida}");
    assert!(m.dir.exists(), "worktree kept while the session is busy");
    assert_eq!(m.recibo()["status"], "superseded");
    Ok(())
}

/// RETIRO-TERMINAL-PARIDAD: a terminal retry propagates the preview refusal
/// («el worktree de preview cambió; se conserva») like the first retire,
/// instead of swallowing it and retiring the remains anyway.
#[test]
fn a_terminal_retry_propagates_the_preview_change_refusal() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    let preview = m.root.join("preview-cambiado");
    std::fs::create_dir_all(&preview).map_err(|e| e.to_string())?;
    let mut recibo = m.recibo();
    recibo["status"] = json!("superseded");
    recibo["superseded_by"] = json!("TK-1--PM-a--002");
    recibo["preview"] = json!({"cwd": preview.to_string_lossy(), "sha": m.tip});
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.delivery")),
        recibo.to_string(),
    )
    .map_err(|e| e.to_string())?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 2, "{salida}");
    assert!(
        salida.contains("el worktree de preview cambió; se conserva"),
        "{salida}"
    );
    assert!(m.dir.exists(), "worktree kept when the preview changed");
    assert_eq!(m.recibo()["status"], "superseded");
    Ok(())
}

/// RETIRO-TERMINAL-PARIDAD: the first `cerrar` reports the freed `target/`
/// bytes in its output when the worktree had a `target/`.
#[test]
fn a_first_close_reports_the_freed_target_bytes() -> Result<(), String> {
    let m = Mundo::nuevo()?;
    std::fs::create_dir_all(m.dir.join("target")).map_err(|e| e.to_string())?;
    std::fs::write(m.dir.join("target").join("blob.o"), vec![0u8; 1234])
        .map_err(|e| e.to_string())?;
    let sha = m.integrar()?;
    let (rc, salida) = m.cerrar(&sha);
    assert_eq!(rc, 0, "{salida}");
    let v: Value =
        serde_json::from_str(salida.lines().next().unwrap_or("null")).map_err(|e| e.to_string())?;
    assert!(
        v["target_liberado"].as_u64().is_some_and(|n| n >= 1234),
        "{v}"
    );
    assert!(!m.dir.exists(), "worktree retired");
    assert_eq!(m.recibo()["status"], "closed");
    Ok(())
}
