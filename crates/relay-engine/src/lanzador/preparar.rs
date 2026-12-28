//! The request's worktree (RUST-91A-LANZADOR L3): ports the git half of
//! `delivery.prepare`. Creates or recovers only this request's worktree,
//! never touching the main checkout. The checks that depend on the
//! installation (canonical entries, self-hosted base, `[estado]`) come from
//! the caller as `Comprobaciones`.

use crate::delivery::{marker, MARKER};
use relay_core::json::texto;
use relay_engine_base::lanzamiento::ubicacion;
use relay_git::arbol::Git;
use serde_json::{json, Map, Value};
use std::path::Path;

/// What `prepare` asks of the world besides git.
pub trait Comprobaciones {
    /// Fresh `origin/main` sha (fetch then rev-parse).
    fn main_fresco(&self, project: &Path) -> Result<String, String>;
    /// Base checks (consumer or self-hosted) and the `[estado]` seed.
    fn validar_base(&self, project: &Path, base: &str, main: &str) -> Result<(), String>;
    fn sembrar(&self, project: &Path, dir: &Path);
}

/// The marker of the request's worktree, created if absent.
pub fn preparar(
    git: &impl Git,
    c: &impl Comprobaciones,
    root: &Path,
    project: &Path,
    entry: &Value,
) -> Result<Value, String> {
    let id = texto(entry, "id");
    let gestion = relay_core::fs::canonical(root).map_err(|e| e.to_string())?;
    let gestion = gestion.parent().unwrap_or(&gestion).to_path_buf();
    let main = c.main_fresco(project)?;
    let rama_pr = texto(entry, "rama_pr");
    let (dir, mut rama) = ubicacion(project, id);
    if !rama_pr.is_empty() {
        rama = rama_pr.to_string();
    }
    let (ps, gs, ds) = (
        project.to_string_lossy().to_string(),
        gestion.to_string_lossy().to_string(),
        dir.to_string_lossy().to_string(),
    );
    if dir.exists() {
        if let Some(actual) = marker(&dir)? {
            // Paths compare as resolved PathBufs, never as text: a marker
            // written by a previous binary spells `gestion` with the
            // Windows verbatim prefix `std::fs::canonicalize` added, and a
            // text comparison refused that worktree as another request's
            // when the order was relaunched after the binary changed.
            let ajeno = texto(&actual, "id") != id
                || texto(&actual, "branch") != rama
                || !relay_core::fs::misma_ruta(Path::new(texto(&actual, "project")), project)
                || !relay_core::fs::misma_ruta(Path::new(texto(&actual, "gestion")), &gestion)
                || !relay_core::fs::misma_ruta(Path::new(texto(&actual, "directory")), &dir);
            if ajeno {
                return Err("el directorio existente pertenece a otro pedido".into());
            }
            // A reused tree predates the cache (or its config): add what is missing.
            if let Err(e) = relay_config::cache_arbol::asegurar_proyecto(project, &dir, true) {
                eprintln!("relay: build cache not applied to {ds}: {e}");
            }
            if let Some(reason) = relay_engine_base::lanzador::mapa::sembrar_indices(project, &dir)
            {
                eprintln!("relay: map index seed skipped: {reason}");
            }
            return Ok(actual);
        }
    }
    if dir.exists() {
        return Err("el directorio del pedido ya existe sin metadata válida".into());
    }
    let g = |args: &[&str]| git.correr(project, args).map_err(|e| e.to_string());
    // DELIVER-NATIVE-UNBLOCK C2: a `--retry <sha>` worktree resumes at the
    // rescued commit; its base is the parent, so the rescued head delivers.
    let rescate = texto(entry, "retry_sha");
    let rescate = (!rescate.is_empty()).then(|| {
        let sha = g(&["rev-parse", &format!("{rescate}^{{commit}}")])?;
        let base = g(&["rev-parse", &format!("{sha}^{{commit}}^")])?;
        Ok::<(String, String), String>((sha, base))
    });
    let (rescate_sha, base_rescate): (Option<String>, Option<String>) = match rescate {
        Some(r) => {
            let (sha, base) = r?;
            (Some(sha), Some(base))
        }
        None => (None, None),
    };
    // RETRY-BASE-DE-ORIGIN: the local branch of an open PR may already be
    // gone while `origin/<rama>` (the PR head) lives. Recreate it here, the
    // one place that resolves a retry's base, so the base below, the
    // rescued-sha ancestry check and the worktree all read the PR head.
    // A failed fetch falls back to the remote-tracking ref; if neither
    // exists, the checks below fail with their usual errors.
    if !rama_pr.is_empty() {
        let local_ref = format!("refs/heads/{rama}^{{commit}}");
        if g(&["rev-parse", "--verify", &local_ref]).is_err() {
            let _ = g(&[
                "fetch",
                "origin",
                &format!("refs/heads/{rama}:refs/heads/{rama}"),
            ]);
            if g(&["rev-parse", "--verify", &local_ref]).is_err() {
                if let Ok(remota) = g(&[
                    "rev-parse",
                    &format!("refs/remotes/origin/{rama}^{{commit}}"),
                ]) {
                    let _ = g(&["update-ref", &format!("refs/heads/{rama}"), remota.trim()]);
                }
            }
        }
    }
    let base = if let Some(base) = base_rescate {
        base
    } else if !rama_pr.is_empty() {
        // The retry's PR branch exists neither locally nor on origin (the
        // recreation above is best-effort): fail loudly naming the branch
        // instead of falling back to `main` in silence.
        g(&["rev-parse", &format!("refs/heads/{rama}^{{commit}}")]).map_err(|e| {
            format!(
                "the PR branch {rama} does not exist locally or on origin: \
                 cannot prepare the retry worktree ({e})"
            )
        })?
    } else {
        main.clone()
    };
    // RETRY-DENTRO-DE-RAMA: with `--retry <sha>` and an inherited branch the
    // worktree is created on the branch, so the branch must contain the
    // rescued commit; otherwise the rescue would be silently ignored. The
    // branch wins only when it does.
    if !rama_pr.is_empty() {
        if let Some(sha) = rescate_sha.as_deref() {
            let rama_ref = format!("refs/heads/{rama}");
            match relay_git::ancestro(git, project, sha, &rama_ref) {
                Ok(true) => {}
                Ok(false) => {
                    let punta =
                        g(&["rev-parse", &rama_ref]).unwrap_or_else(|_| "desconocida".into());
                    return Err(format!(
                        "la rama heredada {rama} (punta {punta}) no contiene el commit rescatado \
                         {sha}: --retry reanuda en ese commit y la rama gana solo si lo contiene; \
                         relanza sin --retry"
                    ));
                }
                Err(e) => {
                    return Err(format!(
                        "no pude comprobar si la rama heredada {rama} contiene el commit \
                         rescatado {sha}: la rama o el commit no existen ({e})"
                    ));
                }
            }
        }
    }
    c.validar_base(project, &base, &main)?;
    if let Some(p) = dir.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    if rama_pr.is_empty() {
        let inicio = rescate_sha.as_deref().unwrap_or(&base);
        g(&["worktree", "add", "-b", &rama, &ds, inicio])?;
    } else {
        soltar_rama(git, project, &rama)?;
        g(&["worktree", "add", "--force", &ds, &rama])?;
    }
    // REINTENTO-AL-DIA: a tree that resumes earlier work (a rescued head or
    // an inherited PR branch) starts with fresh main merged in, so the dev
    // never works a whole round on a base main already left behind.
    let choque = (rescate_sha.is_some() || !rama_pr.is_empty())
        .then(|| al_dia_con_main(git, &dir, &main))
        .flatten();
    g(&[
        "worktree",
        "lock",
        "--reason",
        "pedido pendiente de integración y gate",
        &ds,
    ])?;
    let mut data = Map::new();
    for (k, v) in [
        ("id", id),
        ("project", &ps),
        ("branch", &rama),
        ("base", &base),
        ("gestion", &gs),
        ("directory", &ds),
    ] {
        data.insert(k.into(), json!(v));
    }
    if !rama_pr.is_empty() {
        data.insert("rama_pr".into(), json!(rama_pr));
    }
    if let Some(sha) = rescate_sha.as_deref() {
        data.insert("retry_sha".into(), json!(sha));
    }
    if let Some(archivos) = choque {
        data.insert(CHOQUE_MAIN.into(), json!(archivos));
    }
    escribir_marca(git, &dir, &data)?;
    c.sembrar(project, &dir);
    Ok(Value::Object(data))
}

/// Writes the marker of the worktree `dir`: the one writer behind every
/// worktree a request owns. Without it the close cannot tell whose worktree
/// it is and refuses to retire it.
///
/// # Errors
/// The git dir that cannot be resolved, or the write that failed.
pub fn escribir_marca(git: &dyn Git, dir: &Path, data: &Map<String, Value>) -> Result<(), String> {
    let gitdir = git
        .correr(dir, &["rev-parse", "--path-format=absolute", "--git-dir"])
        .map_err(|e| e.to_string())?;
    let texto = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    std::fs::write(Path::new(gitdir.trim()).join(MARKER), texto + "\n").map_err(|e| e.to_string())
}

/// Marker key: files that conflicted when merging main into a resumed tree.
pub const CHOQUE_MAIN: &str = "choque_main";

/// Merges `main` into the fresh worktree `dir` (REINTENTO-AL-DIA). `None`
/// when the tree is up to date afterwards (clean merge or nothing to merge);
/// on a conflict the merge is aborted, the tree stays at its start, and the
/// conflicting paths come back for the dev's prompt. A merge that fails
/// without naming a conflict changes nothing and says nothing: the tree is
/// exactly what it was before this step.
fn al_dia_con_main(git: &impl Git, dir: &Path, main: &str) -> Option<Vec<String>> {
    if git.correr(dir, &["merge", "--no-edit", main]).is_ok() {
        return None;
    }
    let archivos: Vec<String> = git
        .correr(dir, &["diff", "--name-only", "--diff-filter=U"])
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    let _ = git.correr(dir, &["merge", "--abort"]);
    (!archivos.is_empty()).then_some(archivos)
}

/// The seed of a new worktree (`build_cache.fijar_en_worktree` plus
/// `_estado`): a Rust tree compiles in its own `target` unless the user set
/// `CARGO_TARGET_DIR` or the project declares `[entorno_dev]
/// CARGO_TARGET_DIR` (TARGET-COMPARTIDO: opt-in shared target), through the
/// project's build cache ([`relay_config::cache_arbol`]), and the project's
/// `[estado]` is cloned in.
///
/// Precedence for the written `target-dir`: the user's own
/// `CARGO_TARGET_DIR` first (what the user set still wins), then the
/// project's declared one, then the tree's own `target` (today's default:
/// without the key nothing changes).
///
/// Why sharing does not reintroduce BUILD-POR-ÁRBOL (#1034, incident
/// #1050): the shared directory is never the silent default — it only
/// applies when the project opts in with the key. Concurrent writers are
/// serialized by cargo's own target-dir file lock (the wait is measured,
/// never silent), and different commits still rebuild (fingerprints key on
/// mtimes, rustc and flags). Residual: same-commit trees reuse each
/// other's artifacts, so a project whose tests embed absolute build paths
/// (what #1050 proved red) must not declare the key.
pub fn sembrar(project: &Path, dir: &Path) -> Result<(), String> {
    let usuario = std::env::var("CARGO_TARGET_DIR")
        .ok()
        .filter(|v| !v.is_empty());
    sembrar_con(project, dir, usuario.as_deref())
}

/// [`sembrar`] with the user's `CARGO_TARGET_DIR` injected (tests).
pub fn sembrar_con(project: &Path, dir: &Path, usuario: Option<&str>) -> Result<(), String> {
    let config = dir.join(".cargo/config.toml");
    if dir.join("Cargo.toml").is_file() && !config.exists() {
        let declarado = relay_config::proyecto::dev_env_en(project).remove("CARGO_TARGET_DIR");
        let destino = usuario
            .map(str::to_string)
            .or(declarado)
            .unwrap_or_else(|| {
                let real = relay_core::fs::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
                relay_core::fs::ruta_externa(&real.join("target"))
            });
        let mut build = toml::Table::new();
        build.insert("target-dir".into(), toml::Value::String(destino));
        let mut tabla = toml::Table::new();
        tabla.insert("build".into(), toml::Value::Table(build));
        std::fs::create_dir_all(dir.join(".cargo")).map_err(|e| e.to_string())?;
        std::fs::write(&config, toml::to_string(&tabla).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    relay_config::cache_arbol::asegurar_proyecto(project, dir, true)?;
    let conf = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    let estado =
        relay_gate::tree::State::from_config(conf.estado.as_ref()).map_err(|e| e.to_string())?;
    // Dependencies go through the deposit (rename when a folder with the
    // same key and seal is held, clone otherwise); caches keep cloning
    // from the store exactly as before.
    let devs_maquina = crate::lanzador::cupo_maquina::tope(relay_engine_base::cupo::Tipo::Dev);
    relay_gate::tree::seed_worktree(project, dir, &estado, devs_maquina);
    if let Some(reason) = crate::seed::seed_build_dirs(project, dir) {
        eprintln!("relay: build-dir seed skipped: {reason}");
    }
    // CODEGRAPH-SIN-INDICE: the checkout's code index reaches the
    // worktree exactly like the build cache.
    if let Some(reason) = relay_engine_base::lanzador::mapa::sembrar_indices(project, dir) {
        eprintln!("relay: map index seed skipped: {reason}");
    }
    Ok(())
}

/// RAMA-COMPARTIDA: an inherited PR branch may still be checked out in the
/// worktree of the attempt it comes from. Two worktrees on one branch make
/// the old one look dirty and ahead of the remote after every commit of the
/// new one, and the launcher then asks to rescue work that is already here
/// (2026-12-21, SETUP-AISLADO-A-TODOS). Each holder is detached at its own
/// commit first: its files and its uncommitted work stay as they are, and
/// the branch moves only in the new worktree.
fn soltar_rama(git: &impl Git, project: &Path, rama: &str) -> Result<(), String> {
    let lista = git
        .correr(project, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    for dir in con_rama(&lista, rama) {
        git.correr(Path::new(&dir), &["switch", "--detach", "--quiet"])
            .map_err(|e| format!("no pude soltar la rama {rama} del worktree {dir}: {e}"))?;
    }
    Ok(())
}

/// Worktrees of `worktree list --porcelain` that have `rama` checked out.
#[must_use]
pub fn con_rama(porcelain: &str, rama: &str) -> Vec<String> {
    let objetivo = format!("branch refs/heads/{rama}");
    let mut actual: Option<&str> = None;
    let mut out = Vec::new();
    for linea in porcelain.lines() {
        if let Some(dir) = linea.strip_prefix("worktree ") {
            actual = Some(dir);
        } else if linea == objetivo {
            if let Some(dir) = actual {
                out.push(dir.to_string());
            }
        }
    }
    out
}
