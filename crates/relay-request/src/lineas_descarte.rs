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
    let ln =
        crate::lineas::leer(root, nombre).map_err(|_| format!("la línea {nombre} no existe"))?;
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
    let actual = crate::lineas::leer(root, nombre)?;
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
    relay_log::receipts_with_path_at(root)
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
    candado_en(dir.join(".lanzar.lock"))
}

/// The machine-wide launch lock (`<agent-relay>/.lanzar-maquina.lock`): the
/// count, the quota decision and the claim of one slot happen under it, so
/// two gestiones ticking at once cannot pass the same free slot (2026-12-14:
/// `sin cupo de máquina (14/12)` — the per-gestion `candado_lanzar` above
/// does not exclude another gestion). Keep the per-gestion lock for the
/// rest of the tick. Without a machine dir (tests without `AGENT_RELAY_DIR`)
/// it falls back to the inbox queue dir, like before.
pub fn candado_maquina(root: &Path) -> Result<Guardia, String> {
    let base = relay_core::entorno::agent_relay_dir().unwrap_or_else(|| root.join(".lanzar"));
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    candado_en(base.join(".lanzar-maquina.lock"))
}

fn candado_en(ruta: PathBuf) -> Result<Guardia, String> {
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
    if let Err(e) = relay_core::fs::acquire(&archivo).map_err(|e| e.to_string()) {
        if let Ok(mut en_mano) = EN_MANO.lock() {
            en_mano.remove(&llave);
        }
        return Err(e);
    }
    Ok(Guardia { archivo, llave })
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;

    struct Casa {
        anterior: Option<std::ffi::OsString>,
    }

    impl Casa {
        fn fijar(dir: &Path) -> Self {
            let anterior = std::env::var_os("AGENT_RELAY_DIR");
            std::env::set_var("AGENT_RELAY_DIR", dir);
            Self { anterior }
        }
    }

    impl Drop for Casa {
        fn drop(&mut self) {
            match &self.anterior {
                Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
                None => std::env::remove_var("AGENT_RELAY_DIR"),
            }
        }
    }

    fn tomas(dir: &Path) -> usize {
        std::fs::read_dir(dir).map(|rd| rd.count()).unwrap_or(0)
    }

    /// El candado de máquina vive en el dir agent-relay (uno solo por
    /// máquina) y no se puede retomar en el mismo proceso.
    #[test]
    fn maquina_usa_un_solo_archivo() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let _casa = Casa::fijar(&tmp.path().join("casa"));
        let raiz = tmp.path().to_path_buf();
        let guardia = candado_maquina(&raiz).expect("candado");
        assert!(tmp
            .path()
            .join("casa")
            .join(".lanzar-maquina.lock")
            .is_file());
        assert!(
            candado_maquina(&raiz).is_err(),
            "retomar en el proceso falla"
        );
        drop(guardia);
        assert!(candado_maquina(&raiz).is_ok(), "liberado se retoma");
    }

    /// La causa del 14/12: con un candado por gestión (el `candado_lanzar`
    /// de antes) dos ticks a la vez cuentan antes de que el otro tome, y
    /// ambos pasan el mismo cupo libre.
    #[test]
    fn candados_por_gestion_no_se_excluyen() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cuenta = tmp.path().join("tomas");
        std::fs::create_dir_all(&cuenta).expect("dir");
        let barrera = std::sync::Arc::new(std::sync::Barrier::new(2));
        let hilos: Vec<_> = (0..2)
            .map(|i| {
                let (b, c) = (barrera.clone(), cuenta.clone());
                let ruta = tmp.path().join(format!("gestion-{i}.lock"));
                std::thread::spawn(move || {
                    let _guardia = candado_en(ruta).expect("candado");
                    let vistos = tomas(&c);
                    b.wait();
                    if vistos < 1 {
                        std::fs::write(c.join(format!("toma-{i}")), "").expect("toma");
                    }
                })
            })
            .collect();
        for h in hilos {
            h.join().expect("hilo");
        }
        assert_eq!(tomas(&cuenta), 2, "ambos pasaron el mismo cupo");
    }
}
