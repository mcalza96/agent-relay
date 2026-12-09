//! The request's worktree (RUST-91A-LANZADOR L3): ports the git half of
//! `delivery.prepare`. Creates or recovers only this request's worktree,
//! never touching the main checkout. The checks that depend on the
//! installation (canonical entries, self-hosted base, `[estado]`) come from
//! the caller as `Comprobaciones`.

use crate::delivery::{marker, MARKER};
use crate::lanzamiento::ubicacion;
use relay_git::arbol::Git;
use serde_json::{json, Map, Value};
use std::path::Path;

/// What `prepare` asks of the world besides git.
pub trait Comprobaciones {
    /// Fresh `origin/main` sha (fetch then rev-parse).
    fn main_fresco(&self, project: &Path) -> Result<String, String>;
    /// `_exigir_lanzable`: one launchable row, predecessors closed.
    fn lanzable(&self, gestion: &Path, entry: &Value) -> Result<(), String>;
    /// `(branch, pm, project)` of a line, syncing it with main first.
    fn linea_al_dia(&self, entry: &Value, project: &Path, main: &str) -> Result<String, String>;
    /// Base checks (consumer or self-hosted) and the `[estado]` seed.
    fn validar_base(&self, project: &Path, base: &str, main: &str) -> Result<(), String>;
    fn sembrar(&self, project: &Path, dir: &Path);
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The marker of the request's worktree, created if absent.
pub fn preparar(
    git: &impl Git,
    c: &impl Comprobaciones,
    root: &Path,
    project: &Path,
    entry: &Value,
) -> Result<Value, String> {
    let id = s(entry, "id");
    let gestion = root.canonicalize().map_err(|e| e.to_string())?;
    let gestion = gestion.parent().unwrap_or(&gestion).to_path_buf();
    let main = c.main_fresco(project)?;
    let rama_pr = s(entry, "rama_pr");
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
            let esperado = [
                ("id", id),
                ("project", &ps),
                ("branch", &rama),
                ("gestion", &gs),
                ("directory", &ds),
            ];
            if esperado.iter().any(|(k, v)| s(&actual, k) != *v) {
                return Err("el directorio existente pertenece a otro pedido".into());
            }
            return Ok(actual);
        }
    }
    c.lanzable(&gestion, entry)?;
    if dir.exists() {
        return Err("el directorio del pedido ya existe sin metadata válida".into());
    }
    let g = |args: &[&str]| git.correr(project, args).map_err(|e| e.to_string());
    let base = if !rama_pr.is_empty() {
        g(&["rev-parse", &format!("refs/heads/{rama}^{{commit}}")])?
    } else if !s(entry, "linea").is_empty() {
        let rama_linea = c.linea_al_dia(entry, project, &main)?;
        g(&["rev-parse", &format!("refs/heads/{rama_linea}^{{commit}}")])?
    } else {
        main.clone()
    };
    c.validar_base(project, &base, &main)?;
    if let Some(p) = dir.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    if rama_pr.is_empty() {
        g(&["worktree", "add", "-b", &rama, &ds, &base])?;
    } else {
        g(&["worktree", "add", "--force", &ds, &rama])?;
    }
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
    let gitdir = git
        .correr(&dir, &["rev-parse", "--path-format=absolute", "--git-dir"])
        .map_err(|e| e.to_string())?;
    let texto =
        serde_json::to_string_pretty(&Value::Object(data.clone())).map_err(|e| e.to_string())?;
    std::fs::write(Path::new(&gitdir).join(MARKER), texto + "\n").map_err(|e| e.to_string())?;
    c.sembrar(project, &dir);
    Ok(Value::Object(data))
}

/// The seed of a new worktree (`build_cache.fijar_en_worktree` plus
/// `_estado`): a Rust tree compiles in its own `target` unless the user set
/// `CARGO_TARGET_DIR`, and the project's `[estado]` is cloned in.
///
/// The project's `[resources.cache]` env goes into that cargo config too
/// (`RUSTC_WRAPPER` as `build.rustc-wrapper`, the rest under `[env]`): a
/// dev's commands run inside the harness service, not under the launcher's
/// env, so without it every dev compiled the whole workspace from scratch
/// (2026-12-09: a dev rebuilding `libsqlite3-sys` with clang).
pub fn sembrar(project: &Path, dir: &Path) -> Result<(), String> {
    let conf = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    let config = dir.join(".cargo/config.toml");
    if dir.join("Cargo.toml").is_file() && !config.exists() {
        let destino = std::env::var("CARGO_TARGET_DIR")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                let real = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
                real.join("target").to_string_lossy().to_string()
            });
        let (cache, _) = relay_config::proyecto::cache_env(&conf);
        std::fs::create_dir_all(dir.join(".cargo")).map_err(|e| e.to_string())?;
        std::fs::write(&config, config_cargo(&destino, &cache)).map_err(|e| e.to_string())?;
    }
    let estado =
        relay_gate::tree::State::from_config(conf.estado.as_ref()).map_err(|e| e.to_string())?;
    relay_gate::tree::clone_state(project, dir, &estado);
    Ok(())
}

/// TOML basic string for `v`.
fn toml_texto(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The worktree's `.cargo/config.toml`: its own target plus the project's
/// cache env (`PATH`, owned by the heavy-command shims, stays out).
#[must_use]
pub fn config_cargo(destino: &str, cache: &std::collections::BTreeMap<String, String>) -> String {
    let mut texto = format!("[build]\ntarget-dir = {}\n", toml_texto(destino));
    if let Some(wrapper) = cache.get("RUSTC_WRAPPER") {
        texto.push_str(&format!("rustc-wrapper = {}\n", toml_texto(wrapper)));
    }
    let resto: Vec<_> = cache
        .iter()
        .filter(|(k, _)| k.as_str() != "RUSTC_WRAPPER" && k.as_str() != "PATH")
        .collect();
    if !resto.is_empty() {
        texto.push_str("\n[env]\n");
        for (k, v) in resto {
            texto.push_str(&format!("{k} = {}\n", toml_texto(v)));
        }
    }
    texto
}
