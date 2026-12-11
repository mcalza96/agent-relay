//! Discard a PM line without merging: close its PR, retire the worktree and
//! branches under the launch lock, and name the delivered requests that go
//! back (`linea descartar`).
//!
//! Port of the git/GitHub/lock half of `worktree.lines.discard_line`
//! (RUST-66 tramo 3). The caller checks the worktree identity before and
//! projects the returned receipts after: the projection takes the same lock.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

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
    let devueltos: Vec<String> = devueltos_de(root, nombre);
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

/// Non-final receipts of the line carrying a truthy `linea_integrada`.
/// The table answers when it exists, the files otherwise.
fn devueltos_de(root: &Path, nombre: &str) -> Vec<String> {
    if let Some(base) = crate::recibos::base_si_hay(root) {
        return relay_log::recibos_de_linea(&base, nombre)
            .unwrap_or_default()
            .into_iter()
            .filter(|f| {
                !f.datos
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|s| {
                        crate::register_pr::FINAL.contains(&relay_log::consultas::normalizar(s))
                    })
            })
            .filter(|f| f.datos.get("linea_integrada").is_some_and(verdadero))
            .map(|f| f.id)
            .collect();
    }
    crate::recibos::recibos_con_ruta(root)
        .into_iter()
        .filter(|(_, _, d)| d.get("linea").and_then(Value::as_str) == Some(nombre))
        .filter(|(_, _, d)| {
            !d.get("status").and_then(Value::as_str).is_some_and(|s| {
                crate::register_pr::FINAL.contains(&relay_log::consultas::normalizar(s))
            })
        })
        .filter(|(_, _, d)| d.get("linea_integrada").is_some_and(verdadero))
        .map(|(id, _, _)| id)
        .collect()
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

/// Lock files held by this process (CANDADO-LANZAR-REENTRADA): on macOS two
/// `flock`s of the same process on different descriptors of the same file
/// block each other forever, so retaking the same lock in the same process
/// fails fast instead of hanging the dev for hours. Different lock files
/// take independently, and cross-process exclusion is untouched: another
/// process still waits on the `flock` as before.
static EN_MANO: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// The launch-queue lock, held until dropped. Retaking the same lock while
/// it is already held by this process is an instant `Err`; pass the guard to
/// [`crate::recibo_escritor::actualizar_con`] instead of locking again.
pub struct Guardia {
    archivo: std::fs::File,
    llave: PathBuf,
}

impl Drop for Guardia {
    fn drop(&mut self) {
        let _ = &self.archivo;
        if let Ok(mut en_mano) = EN_MANO.lock() {
            en_mano.remove(&self.llave);
        }
    }
}

fn llave(ruta: &Path) -> PathBuf {
    std::fs::canonicalize(ruta).unwrap_or_else(|_| ruta.to_path_buf())
}

/// The launch queue lock (`inbox.launch_lock`): the same flock Python takes.
/// Retaking the same lock in the same process returns `Err` at once (pass
/// the guard around instead); a lock held by another process still blocks
/// here.
pub fn candado_lanzar(root: &Path) -> Result<Guardia, String> {
    let dir = root.join(".lanzar");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ruta = dir.join(".lanzar.lock");
    let archivo = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ruta)
        .map_err(|e| e.to_string())?;
    let llave = llave(&ruta);
    {
        let mut en_mano = EN_MANO.lock().map_err(|e| e.to_string())?;
        if en_mano.contains(&llave) {
            return Err("candado_lanzar: ya tomado por este proceso; pasa el guardia".into());
        }
        en_mano.insert(llave.clone());
    }
    if let Err(e) = archivo.lock().map_err(|e| e.to_string()) {
        if let Ok(mut en_mano) = EN_MANO.lock() {
            en_mano.remove(&llave);
        }
        return Err(e);
    }
    Ok(Guardia { archivo, llave })
}
