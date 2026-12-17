//! Atomic install and shared snapshots of the installed skill (RUST-56).
//!
//! A reader sees the old tree complete or the new tree complete, never a
//! mix: the staged tree publishes through `<skill>.nuevo` with one rename,
//! and gate children keep running on snapshots under `<base>/skill/<sha12>`
//! guarded by a shared lock while [`podar`] needs an exclusive one.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;
use thiserror::Error;

/// Snapshot pruning: entries older than this go away when unused.
pub const CONSERVAR_HORAS: u64 = 24;

/// Staging suffix the atomic install swaps in.
pub const SUFIJO_NUEVO: &str = ".nuevo";

/// Backup suffix of the displaced tree, cleaned best-effort.
pub const SUFIJO_VIEJO: &str = ".viejo";

/// What can fail while publishing or snapshotting the skill.
#[derive(Debug, Error)]
pub enum Error {
    /// A filesystem step failed.
    #[error("skill {paso}: {detalle}")]
    Fs {
        /// Step being performed (`publicar`, `snapshot`, `podar`).
        paso: &'static str,
        /// OS detail.
        detalle: String,
    },
    /// The staged tree is not installable.
    #[error("skill no instalable en {ruta}: {motivo}")]
    NoInstalable {
        /// Staged tree.
        ruta: String,
        /// Why it cannot publish.
        motivo: String,
    },
}

fn fs(paso: &'static str, e: std::io::Error) -> Error {
    Error::Fs {
        paso,
        detalle: e.to_string(),
    }
}

/// Snapshot directory for `sha` under the machine `base`.
#[must_use]
pub fn ruta(base: &Path, sha: &str) -> PathBuf {
    base.join("skill").join(&sha[..sha.len().min(12)])
}

/// Existing snapshot for `sha`, if materialized.
#[must_use]
pub fn existente(base: &Path, sha: &str) -> Option<PathBuf> {
    let ruta = ruta(base, sha);
    ruta.is_dir().then_some(ruta)
}

/// Shared-use guard of a snapshot: coexists with other readers, blocks the
/// prune. Lock releases on drop.
pub struct Uso {
    _candado: File,
}

/// Acquires the shared lock of a snapshot (blocks like the Python `usar`).
pub fn adquirir(ruta: &Path) -> Result<Uso, Error> {
    // Read+write: Windows cannot lock an append-only handle.
    let candado = relay_core::fs::open_lock(&ruta.join(".uso")).map_err(|e| fs("snapshot", e))?;
    relay_core::fs::acquire_shared(&candado).map_err(|e| fs("snapshot", e))?;
    Ok(Uso { _candado: candado })
}

/// Prunes snapshots older than [`CONSERVAR_HORAS`] nobody uses.
///
/// `ahora` is injected so tests age entries without touching the clock.
/// Returns how many entries went away. Temporary staging directories
/// (`.tmp-…`) are never touched.
pub fn podar(base: &Path, conservar: &Path, ahora: u64) -> Result<usize, Error> {
    let raiz = base.join("skill");
    let mut fuera = 0;
    let entradas = fs::read_dir(&raiz).map_err(|e| fs("podar", e))?;
    for entrada in entradas {
        let entrada = entrada.map_err(|e| fs("podar", e))?;
        let ruta = entrada.path();
        if ruta == conservar || !ruta.is_dir() {
            continue;
        }
        if entrada.file_name().to_string_lossy().starts_with(".tmp-") {
            continue;
        }
        // The use marker carries the last use: a snapshot opened by a
        // reader updates it, and Windows can read a file's mtime where it
        // cannot even open a directory. Older snapshots without it age by
        // the directory itself (Unix) or read as fresh (Windows): the
        // shared lock below still protects them.
        let marca = ruta.join(".uso");
        let vieja = fs::metadata(&marca)
            .or_else(|_| fs::metadata(&ruta))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| ahora.saturating_sub(d.as_secs()) > CONSERVAR_HORAS * 3600)
            .unwrap_or(false);
        if !vieja {
            continue;
        }
        // Lock only a marker a reader may hold: creating one here would
        // leave an open file inside the tree being removed.
        let _candado = if marca.exists() {
            match relay_core::fs::try_lock_path(&marca) {
                Ok(candado) => Some(candado),
                Err(_) => continue,
            }
        } else {
            None
        };
        if fs::remove_dir_all(&ruta).is_err() {
            continue;
        }
        fuera += 1;
    }
    Ok(fuera)
}

/// Snapshot of the skill checkout at its HEAD for one gate child
/// (GATE-HIJO-SKILL-AL-DIA): `git archive` extracted beside the others and
/// renamed into `<base>/skill/<sha12>` in one step, or the existing one,
/// touched so the 24 h prune never takes it while a gate uses it. Old
/// unused snapshots are pruned. Any failure is an error and the caller
/// runs the installed skill instead (fail-open, as before).
pub fn instantanea(skill: &Path, base: &Path, ahora: u64) -> Result<PathBuf, Error> {
    use std::process::{Command, Stdio};
    let fallo = |detalle: String| Error::Fs {
        paso: "snapshot",
        detalle,
    };
    let salida = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(skill)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|e| fallo(e.to_string()))?;
    let sha = String::from_utf8_lossy(&salida.stdout).trim().to_string();
    if !salida.status.success() || sha.is_empty() {
        return Err(fallo("la skill no es un checkout de git".into()));
    }
    let raiz = base.join("skill");
    fs::create_dir_all(&raiz).map_err(|e| fs("snapshot", e))?;
    let destino = ruta(base, &sha);
    if destino.is_dir() {
        // The use marker, not the directory: Windows cannot open a dir.
        let _ = relay_core::fs::open_lock(&destino.join(".uso"))
            .and_then(|d| d.set_modified(SystemTime::now()));
    } else {
        let tmp = raiz.join(format!(".tmp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).map_err(|e| fs("snapshot", e))?;
        let extraido = (|| {
            let mut git = relay_core::entorno::entorno_git()
                .arg("-C")
                .arg(skill)
                .args(["archive", &sha])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let tubo = git.stdout.take().ok_or("git archive sin salida")?;
            let tar = Command::new("tar")
                .arg("-x")
                .arg("-C")
                .arg(&tmp)
                .stdin(tubo)
                .status()
                .map_err(|e| e.to_string())?;
            let git = git.wait().map_err(|e| e.to_string())?;
            if git.success() && tar.success() {
                Ok(())
            } else {
                Err(format!("git archive {git}, tar {tar}"))
            }
        })();
        if let Err(detalle) = extraido {
            let _ = fs::remove_dir_all(&tmp);
            return Err(fallo(detalle));
        }
        if let Err(e) = fs::rename(&tmp, &destino) {
            let _ = fs::remove_dir_all(&tmp);
            if !destino.is_dir() {
                return Err(fs("snapshot", e));
            }
        }
    }
    let _ = podar(base, &destino, ahora);
    Ok(destino)
}

/// Publishes the staged tree with one rename: readers see the old tree
/// complete or the new one complete, never a mix.
///
/// The displaced tree moves aside first (rollback of a crashed run removes
/// a stale backup), then the staged tree swaps in and the backup goes away
/// best-effort: the next publish finishes the cleanup.
pub fn publicar(nuevo: &Path, skill: &Path) -> Result<(), Error> {
    if !nuevo.is_dir() {
        return Err(Error::NoInstalable {
            ruta: nuevo.to_string_lossy().into_owned(),
            motivo: "sin árbol preparado".to_string(),
        });
    }
    let nombre = skill
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| Error::NoInstalable {
            ruta: skill.to_string_lossy().into_owned(),
            motivo: "ruta sin nombre".to_string(),
        })?;
    let padre = skill.parent().unwrap_or_else(|| Path::new("."));
    let viejo = padre.join(format!("{nombre}{}", SUFIJO_VIEJO));
    if viejo.exists() {
        relay_core::fs::remove_dir_all(&viejo).map_err(|e| fs("publicar", e))?;
    }
    if skill.exists() {
        relay_core::fs::rename(skill, &viejo).map_err(|e| fs("publicar", e))?;
    }
    if let Err(e) = relay_core::fs::rename(nuevo, skill) {
        let _ = relay_core::fs::rename(&viejo, skill);
        return Err(fs("publicar", e));
    }
    let _ = relay_core::fs::remove_dir_all(&viejo);
    Ok(())
}

/// Serves the `skill.snapshot`/`skill.publicar` bridge calls.
///
/// Prune bookkeeping goes through here so the gate child and the installer
/// share one implementation; the archive/extract effects stay in Python.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "skill: la carga trae {\"op\": …}".to_string())?;
    match op {
        "skill.snapshot" => {
            let ahora = payload.get("ahora").and_then(Value::as_u64).unwrap_or(0);
            let base = Path::new(payload.get("base").and_then(Value::as_str).unwrap_or(""));
            let sha = super::skill::texto_de(payload, "sha");
            let podados = podar(base, &ruta(base, &sha), ahora).unwrap_or(0);
            let ruta = existente(base, &sha);
            Ok(serde_json::json!({
                "existe": ruta.is_some(),
                "ruta": ruta.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                "podados": podados,
            }))
        }
        "skill.publicar" => {
            let nuevo = super::skill::texto_de(payload, "nuevo");
            let skill = super::skill::texto_de(payload, "skill");
            publicar(Path::new(&nuevo), Path::new(&skill)).map_err(|e| e.to_string())?;
            Ok(serde_json::json!({"ok": true}))
        }
        _ => Err(format!("skill: op desconocida ({op})")),
    }
}

/// Staging directory of an install: `<skill>.nuevo`, clean of crashed runs.
#[must_use]
pub fn staged(skill: &Path) -> PathBuf {
    let nombre = skill
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    skill
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{nombre}{SUFIJO_NUEVO}"))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests_snapshot {
    use super::{adquirir, existente, podar, publicar, ruta, staged};
    use std::time::{Duration, SystemTime};

    fn vieja(base: &std::path::Path, nombre: &str, horas: u64) {
        let dir = base.join("skill").join(nombre);
        std::fs::create_dir_all(&dir).expect("fixture dir");
        let mtime = SystemTime::now() - Duration::from_secs(horas * 3600);
        let marca = dir.join("f.txt");
        std::fs::write(&marca, "x").expect("fixture file");
        relay_core::fs::set_modified(&marca, mtime).expect("age fixture");
        relay_core::fs::set_modified(&dir, mtime).expect("age dir");
    }

    #[test]
    fn prune_keeps_the_live_snapshot_and_fresh_entries() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path();
        vieja(base, &"a".repeat(12), 25);
        vieja(base, &"b".repeat(12), 1);
        let conservar = ruta(base, &"a".repeat(40));
        let _uso = adquirir(&conservar).expect("shared lock");
        // The lock, not the age, is what keeps it: age the use marker too.
        let mtime = SystemTime::now() - Duration::from_secs(25 * 3600);
        relay_core::fs::set_modified(&conservar.join(".uso"), mtime).expect("age use");
        let fuera = podar(base, &conservar, relay_core::entorno::epoch_now_secs()).expect("podar");
        assert_eq!(fuera, 0);
        assert!(conservar.is_dir());
        assert!(ruta(base, &"b".repeat(40)).is_dir());
    }

    #[test]
    fn prune_removes_only_old_and_unused_snapshots() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path();
        vieja(base, &"a".repeat(12), 25);
        vieja(base, &"b".repeat(12), 26);
        vieja(base, &"c".repeat(12), 1);
        std::fs::create_dir_all(base.join("skill").join(".tmp-x")).expect("tmp");
        let conservar = base.join("skill").join("nueva");
        let fuera = podar(base, &conservar, relay_core::entorno::epoch_now_secs()).expect("podar");
        assert_eq!(fuera, 2);
        assert!(!ruta(base, &"a".repeat(40)).exists());
        assert!(!ruta(base, &"b".repeat(40)).exists());
        assert!(ruta(base, &"c".repeat(40)).is_dir());
        assert!(base.join("skill").join(".tmp-x").is_dir());
    }

    #[test]
    fn missing_snapshot_reports_none() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(tmp.path().join("skill")).expect("skill dir");
        assert!(existente(tmp.path(), &"a".repeat(40)).is_none());
    }

    #[test]
    fn publish_swaps_old_for_new_in_one_rename() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let skill = tmp.path().join("skill");
        std::fs::create_dir_all(skill.join("bin")).expect("old tree");
        std::fs::write(skill.join("version"), "vieja\n").expect("old version");
        let nuevo = staged(&skill);
        std::fs::create_dir_all(&nuevo).expect("new tree");
        std::fs::write(nuevo.join("version"), "nueva\n").expect("new version");
        publicar(&nuevo, &skill).expect("publicar");
        assert_eq!(
            std::fs::read_to_string(skill.join("version")).expect("read"),
            "nueva\n"
        );
        assert!(!nuevo.exists());
    }

    #[test]
    fn publish_without_a_staged_tree_fails_closed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let skill = tmp.path().join("skill");
        let err = publicar(&tmp.path().join("nada"), &skill).expect_err("must fail");
        assert!(err.to_string().contains("sin árbol preparado"));
    }

    #[test]
    fn publish_recovers_a_stale_backup() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let skill = tmp.path().join("skill");
        std::fs::create_dir_all(&skill).expect("old tree");
        std::fs::write(skill.join("version"), "vieja\n").expect("old version");
        let padre = skill.parent().expect("parent");
        let nombre = skill
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        std::fs::create_dir_all(padre.join(format!("{nombre}.viejo"))).expect("stale");
        let nuevo = staged(&skill);
        std::fs::create_dir_all(&nuevo).expect("new tree");
        std::fs::write(nuevo.join("version"), "nueva\n").expect("new version");
        publicar(&nuevo, &skill).expect("publicar");
        assert_eq!(
            std::fs::read_to_string(skill.join("version")).expect("read"),
            "nueva\n"
        );
    }

    #[test]
    fn instantanea_extrae_el_head_una_vez_y_la_reusa() {
        let tmp = tempfile::tempdir().expect("tmp");
        let skill = tmp.path().join("skill-repo");
        std::fs::create_dir_all(&skill).expect("skill dir");
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&skill)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .status()
                .expect("git")
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(skill.join("version"), "uno\n").expect("write");
        git(&["add", "version"]);
        git(&["commit", "-q", "-m", "uno"]);
        let base = tmp.path().join("casa");
        let ahora = relay_core::entorno::epoch_now_secs();
        let primera = super::instantanea(&skill, &base, ahora).expect("snapshot");
        assert_eq!(
            std::fs::read_to_string(primera.join("version")).expect("read"),
            "uno\n"
        );
        std::fs::write(skill.join("version"), "sucio\n").expect("write");
        let otra = super::instantanea(&skill, &base, ahora).expect("snapshot");
        assert_eq!(otra, primera);
        assert_eq!(
            std::fs::read_to_string(otra.join("version")).expect("read"),
            "uno\n"
        );
        let sobrantes = std::fs::read_dir(base.join("skill"))
            .expect("dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".tmp-"))
            .count();
        assert_eq!(sobrantes, 0);
    }

    #[test]
    fn instantanea_sin_git_es_error() {
        let tmp = tempfile::tempdir().expect("tmp");
        assert!(super::instantanea(tmp.path(), &tmp.path().join("casa"), 0).is_err());
    }
}
