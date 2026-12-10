//! Discard a PM line without merging: close its PR, retire the worktree and
//! branches under the launch lock, and name the delivered requests that go
//! back (`linea descartar`).
//!
//! Port of the git/GitHub/lock half of `worktree.lines.discard_line`
//! (RUST-66 tramo 3). The caller checks the worktree identity before and
//! projects the returned receipts after: the projection takes the same lock.

#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use relay_git::{Git, GitCli};
use serde_json::{json, Value};

use crate::lineas_retiro::retirar_linea;

/// How `gh` runs: `(repo, args) -> stdout`. Production is [`gh_cli`].
pub type Gh<'a> = &'a dyn Fn(&Path, &[&str]) -> Result<String, String>;

/// Discards `nombre` with `motivo` at `fecha`. Returns the retired record
/// under `linea` and the integrated requests that go back under `devueltos`.
pub fn descartar_linea(
    root: &Path,
    nombre: &str,
    motivo: &str,
    fecha: &str,
) -> Result<Value, String> {
    descartar_linea_con(root, nombre, motivo, fecha, &gh_cli)
}

/// [`descartar_linea`] with an injected `gh`.
pub fn descartar_linea_con(
    root: &Path,
    nombre: &str,
    motivo: &str,
    fecha: &str,
    gh: Gh<'_>,
) -> Result<Value, String> {
    let motivo = motivo.trim();
    if motivo.is_empty() {
        return Err("linea descartar exige --motivo no vacío".to_string());
    }
    let ruta = crate::lineas::ruta(root, nombre)?;
    if !ruta.is_file() {
        return Err(format!("la línea {nombre} no existe"));
    }
    let ln = leer(&ruta)?;
    let devueltos: Vec<String> = crate::recibos::recibos_con_ruta(root)
        .into_iter()
        .filter(|(_, _, d)| d.get("linea").and_then(Value::as_str) == Some(nombre))
        .filter(|(_, _, d)| {
            !d.get("status").and_then(Value::as_str).is_some_and(|s| {
                crate::register_pr::FINAL.contains(&relay_log::consultas::normalizar(s))
            })
        })
        .filter(|(_, _, d)| d.get("linea_integrada").is_some_and(verdadero))
        .map(|(id, _, _)| id)
        .collect();
    let campo = |k: &str| ln.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (project, branch) = (campo("project"), campo("branch"));
    let repo = Path::new(&project);
    let git = GitCli;
    let referencia = format!("refs/heads/{branch}");
    let tip = || {
        git.correr(repo, &["rev-parse", "--verify", &referencia])
            .ok()
            .map(|s| s.trim().to_string())
    };
    let head = tip();
    if let Some(pr) = crate::lineas::pr_de_linea(root, nombre) {
        cerrar_pr_abierta(&git, gh, repo, pr)?;
    }
    let _candado = candado_lanzar(root)?;
    if head.is_some() && tip() != head {
        return Err("la línea cambió durante el descarte; no se retiró localmente".to_string());
    }
    let actual = leer(&ruta)?;
    let estado = json!({"motivo": motivo, "fecha": fecha, "devueltos": devueltos});
    let linea = retirar_linea(root, &actual, &estado, true, head.as_deref())?;
    Ok(json!({"linea": linea, "devueltos": devueltos}))
}

fn verdadero(v: &Value) -> bool {
    !matches!(v, Value::Null | Value::Bool(false)) && v != &json!("") && v != &json!(0)
}

fn leer(ruta: &Path) -> Result<Value, String> {
    let texto = std::fs::read_to_string(ruta).map_err(|e| e.to_string())?;
    serde_json::from_str(&texto).map_err(|e| e.to_string())
}

/// Closes the PR only while it is open and unmerged.
fn cerrar_pr_abierta(git: &GitCli, gh: Gh<'_>, repo: &Path, pr: u64) -> Result<(), String> {
    let url = git
        .correr(repo, &["config", "--get", "remote.origin.url"])
        .map_err(|e| e.to_string())?;
    let nombre = relay_git::github::nombre_origen(url.trim())
        .ok_or_else(|| format!("origin no es un repositorio de GitHub: {}", url.trim()))?;
    let detalle: Value =
        serde_json::from_str(&gh(repo, &["api", &format!("repos/{nombre}/pulls/{pr}")])?)
            .map_err(|e| e.to_string())?;
    let abierta = detalle.get("state").and_then(Value::as_str) == Some("open");
    if abierta && detalle.get("merged") != Some(&Value::Bool(true)) {
        gh(repo, &["pr", "close", &pr.to_string()])?;
    }
    Ok(())
}

/// The real `gh` CLI, run in `repo`.
pub fn gh_cli(repo: &Path, args: &[&str]) -> Result<String, String> {
    let salida = std::process::Command::new("gh")
        .args(args)
        .current_dir(repo)
        .output()
        .map_err(|e| format!("gh {}: {e}", args.join(" ")))?;
    if !salida.status.success() {
        return Err(format!(
            "gh {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&salida.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&salida.stdout).to_string())
}

/// How many times this process holds the launch lock. On macOS two flocks
/// of one process on different descriptors block each other, so the counter
/// fails a nested take fast instead of deadlocking forever.
static EN_MANO: AtomicUsize = AtomicUsize::new(0);

/// The launch-queue lock: dropping the guard closes the file (which frees
/// the flock) and releases this process's hold.
#[derive(Debug)]
pub struct GuardiaLanzar {
    archivo: std::fs::File,
}

impl Drop for GuardiaLanzar {
    fn drop(&mut self) {
        EN_MANO.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The launch queue lock (`inbox.launch_lock`): the same flock Python takes.
///
/// Reentrancy-safe: a second take in this process returns `Err` at once
/// instead of blocking forever. A caller that already holds the guard
/// projects through `recibo_escritor::actualizar_con` instead of taking it
/// again.
pub fn candado_lanzar(root: &Path) -> Result<GuardiaLanzar, String> {
    if EN_MANO.fetch_add(1, Ordering::SeqCst) > 0 {
        EN_MANO.fetch_sub(1, Ordering::SeqCst);
        return Err("candado_lanzar: ya tomado por este proceso; pasa el guardia".to_string());
    }
    let tomado: Result<std::fs::File, String> = (|| {
        let dir = root.join(".lanzar");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let archivo = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(".lanzar.lock"))
            .map_err(|e| e.to_string())?;
        archivo.lock().map_err(|e| e.to_string())?;
        Ok(archivo)
    })();
    match tomado {
        Ok(archivo) => Ok(GuardiaLanzar { archivo }),
        Err(e) => {
            EN_MANO.fetch_sub(1, Ordering::SeqCst);
            Err(e)
        }
    }
}
