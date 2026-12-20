//! What an agent reports about itself (ESTADO-POR-HOOKS): one row per
//! provider session in the `estado_agente` table of `eventos.db`, the latest
//! report wins.
//!
//! The harness hooks call `relay borde` with `working|idle|waiting|ended`,
//! the pid of the agent process and its start time; this module is the only
//! writer. Like the `sesiones` rows, a report never passes through the
//! request state machine. A report naming a process counts only while that
//! process (same pid, same start time) runs, except the terminal `ended`:
//! the reader checks it.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::Error;

/// Creates the table on an existing store. Additive and idempotent, run on
/// every connect like `sesiones::migrar`: older binaries ignore it.
pub(crate) fn migrar(base: &Connection) -> Result<(), Error> {
    base.execute_batch(
        "CREATE TABLE IF NOT EXISTS estado_agente(
           sesion TEXT PRIMARY KEY,
           estado TEXT NOT NULL,
           pid INTEGER,
           inicio INTEGER,
           ts TEXT NOT NULL
         );",
    )?;
    Ok(())
}

/// One report as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reporte {
    /// `working`, `idle`, `waiting` or `ended`.
    pub estado: String,
    /// The reporting agent process and its start time (epoch seconds), when
    /// the hook could name it.
    pub proceso: Option<(u32, u64)>,
    pub ts: String,
}

/// Records the latest report of `sesion`, replacing the previous one.
pub fn reportar(
    base: &Connection,
    sesion: &str,
    estado: &str,
    proceso: Option<(u32, u64)>,
    ts: &str,
) -> Result<(), Error> {
    let (pid, inicio) = proceso.map_or((None, None), |(p, i)| {
        (Some(i64::from(p)), i64::try_from(i).ok())
    });
    base.execute(
        "INSERT INTO estado_agente(sesion, estado, pid, inicio, ts)
         VALUES(?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(sesion) DO UPDATE SET
           estado = excluded.estado, pid = excluded.pid,
           inicio = excluded.inicio, ts = excluded.ts",
        params![sesion, estado, pid, inicio, ts],
    )?;
    Ok(())
}

/// Every stored report by session. A store without the table (older
/// schema, read-only connection) answers empty.
#[must_use]
pub fn todos(base: &Connection) -> BTreeMap<String, Reporte> {
    let Ok(mut consulta) =
        base.prepare("SELECT sesion, estado, pid, inicio, ts FROM estado_agente")
    else {
        return BTreeMap::new();
    };
    let filas = consulta.query_map([], |f| {
        let pid: Option<i64> = f.get(2)?;
        let inicio: Option<i64> = f.get(3)?;
        let proceso = pid
            .and_then(|p| u32::try_from(p).ok())
            .zip(inicio.and_then(|i| u64::try_from(i).ok()));
        Ok((
            f.get::<_, String>(0)?,
            Reporte {
                estado: f.get(1)?,
                proceso,
                ts: f.get(4)?,
            },
        ))
    });
    filas.map_or_else(|_| BTreeMap::new(), |it| it.flatten().collect())
}

/// One report kept on disk while the store cannot take it (SPOOL).
/// Serde keeps it readable by the next binary; `pid`/`inicio` repeat the
/// process pair `estado_agente` stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Linea {
    sesion: String,
    estado: String,
    #[serde(default)]
    pid: Option<u32>,
    #[serde(default)]
    inicio: Option<u64>,
    ts: String,
}

impl Linea {
    fn proceso(&self) -> Option<(u32, u64)> {
        self.pid.zip(self.inicio)
    }
}

/// Folder of the per-session spool files.
fn spool_dir(inbox: &Path) -> PathBuf {
    inbox.join(".relay").join("spool")
}

/// Lock shared by the spool writer (a hook) and the replay: the replay moves
/// pending files out of the way under it, so a line appended while another
/// process replays is never lost.
fn spool_lock(inbox: &Path) -> Result<std::fs::File, Error> {
    candado(&inbox.join(".relay").join("spool.lock"))
}

/// Lock held for a whole replay: two replays never apply the same file.
fn apply_lock(inbox: &Path) -> Result<std::fs::File, Error> {
    candado(&inbox.join(".relay").join("spool.apply.lock"))
}

fn candado(ruta: &Path) -> Result<std::fs::File, Error> {
    if let Some(padre) = ruta.parent() {
        std::fs::create_dir_all(padre).map_err(|e| Error::Io {
            ruta: padre.display().to_string(),
            motivo: e.to_string(),
        })?;
    }
    relay_core::fs::lock_path(ruta).map_err(|e| Error::Io {
        ruta: ruta.display().to_string(),
        motivo: e.to_string(),
    })
}

/// File name of a session: every byte outside `[A-Za-z0-9.-]` becomes
/// `_XX`, so the encoding is injective and no session can escape the folder.
fn nombre_de(sesion: &str) -> String {
    let mut out = String::with_capacity(sesion.len());
    for b in sesion.bytes() {
        if b.is_ascii_alphanumeric() || b == b'-' || b == b'.' {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("_{b:02x}"));
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

/// Keeps the line on disk, in order, when the store cannot take it. The
/// hook never fails its turn over this: the caller prints the notice and
/// exits zero.
fn anotar_en_spool(
    inbox: &Path,
    sesion: &str,
    estado: &str,
    proceso: Option<(u32, u64)>,
    ts: &str,
) -> Result<(), Error> {
    let _candado = spool_lock(inbox)?;
    let dir = spool_dir(inbox);
    std::fs::create_dir_all(&dir).map_err(|e| Error::Io {
        ruta: dir.display().to_string(),
        motivo: e.to_string(),
    })?;
    let ruta = dir.join(format!("{}.jsonl", nombre_de(sesion)));
    let linea = Linea {
        sesion: sesion.to_string(),
        estado: estado.to_string(),
        pid: proceso.map(|p| p.0),
        inicio: proceso.map(|p| p.1),
        ts: ts.to_string(),
    };
    let texto = serde_json::to_string(&linea).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let mut archivo = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ruta)
        .map_err(|e| Error::Io {
            ruta: ruta.display().to_string(),
            motivo: e.to_string(),
        })?;
    writeln!(archivo, "{texto}").map_err(|e| Error::Io {
        ruta: ruta.display().to_string(),
        motivo: e.to_string(),
    })
}

/// Replays every spool file in order, oldest line first, and removes it
/// once applied. Idempotent: a line is skipped when the store already holds
/// a report at least as new (a crash mid-replay applies the rest next time),
/// so replaying twice leaves the same final state. Returns how many lines
/// landed. A missing spool folder is nothing to do.
pub fn drenar_spool(inbox: &Path, base: &Connection) -> Result<usize, Error> {
    if !spool_dir(inbox).is_dir() {
        return Ok(0);
    }
    let _aplicacion = apply_lock(inbox)?;
    drenar(inbox, base)
}

/// [`drenar_spool`] without waiting for another replay: the hook path never
/// blocks its turn, and a skipped replay is done by the next call or the
/// motor pass.
pub fn drenar_spool_sin_espera(inbox: &Path, base: &Connection) -> Result<usize, Error> {
    if !spool_dir(inbox).is_dir() {
        return Ok(0);
    }
    match relay_core::fs::try_lock_path(&inbox.join(".relay").join("spool.apply.lock")) {
        Ok(_aplicacion) => drenar(inbox, base),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(0),
        Err(e) => Err(Error::Io {
            ruta: inbox
                .join(".relay")
                .join("spool.apply.lock")
                .display()
                .to_string(),
            motivo: e.to_string(),
        }),
    }
}

fn drenar(inbox: &Path, base: &Connection) -> Result<usize, Error> {
    let dir = spool_dir(inbox);
    if !dir.is_dir() {
        return Ok(0);
    }
    // Short lock: move every pending file out of the writers' reach. The
    // writers append under the same lock, so nothing lands in a file this
    // replay is about to remove.
    let mut rutas: Vec<PathBuf> = {
        let _candado = spool_lock(inbox)?;
        let mut rutas: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| Error::Io {
                ruta: dir.display().to_string(),
                motivo: e.to_string(),
            })?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".jsonl") || n.ends_with(".replay"))
            })
            .collect();
        rutas.sort();
        let mut tomadas = Vec::with_capacity(rutas.len());
        for ruta in rutas {
            let es_pendiente = ruta
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".jsonl"));
            if es_pendiente {
                let mut nombre = ruta.file_name().unwrap_or_default().to_os_string();
                nombre.push(format!(".{}.replay", std::process::id()));
                let destino = ruta.with_file_name(nombre);
                std::fs::rename(&ruta, &destino).map_err(|e| Error::Io {
                    ruta: ruta.display().to_string(),
                    motivo: e.to_string(),
                })?;
                tomadas.push(destino);
            } else {
                tomadas.push(ruta);
            }
        }
        tomadas
    };
    rutas.sort();
    let mut vistos: BTreeMap<String, String> =
        todos(base).into_iter().map(|(k, v)| (k, v.ts)).collect();
    let mut aplicadas = 0;
    for ruta in rutas {
        let texto = std::fs::read_to_string(&ruta).map_err(|e| Error::Io {
            ruta: ruta.display().to_string(),
            motivo: e.to_string(),
        })?;
        for cruda in texto.lines().filter(|l| !l.trim().is_empty()) {
            // A torn last line from a killed hook is dropped, never guessed.
            let Ok(linea) = serde_json::from_str::<Linea>(cruda) else {
                continue;
            };
            // Only a strictly newer stored report wins: lines of the same
            // second replay in file order, the last one keeping the state.
            if vistos
                .get(&linea.sesion)
                .is_some_and(|ts| ts.as_str() > linea.ts.as_str())
            {
                continue;
            }
            reportar(
                base,
                &linea.sesion,
                &linea.estado,
                linea.proceso(),
                &linea.ts,
            )?;
            vistos.insert(linea.sesion, linea.ts);
            aplicadas += 1;
        }
        std::fs::remove_file(&ruta).map_err(|e| Error::Io {
            ruta: ruta.display().to_string(),
            motivo: e.to_string(),
        })?;
    }
    Ok(aplicadas)
}

/// Records one report, spooling it when the store cannot take it (SPOOL):
/// the hook path never blocks its turn. `true` when it landed, `false` when
/// it was kept on disk for the next replay; the error says why the store
/// refused, for the caller's notice.
pub fn anotar(
    inbox: &Path,
    sesion: &str,
    estado: &str,
    proceso: Option<(u32, u64)>,
    ts: &str,
) -> Result<bool, Error> {
    let intento = (|| -> Result<(), Error> {
        let base = crate::conectar(&crate::ruta_db(inbox))?;
        // A hook waits at most half a second on a busy writer; past that the
        // line goes to the spool and the turn goes on.
        let _ = base.busy_timeout(std::time::Duration::from_millis(500));
        let _ = drenar_spool_sin_espera(inbox, &base);
        reportar(&base, sesion, estado, proceso, ts)
    })();
    match intento {
        Ok(()) => Ok(true),
        Err(e) => {
            anotar_en_spool(inbox, sesion, estado, proceso, ts)?;
            Err(e)
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_report_of_a_session_wins() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".relay")).expect("dirs");
        let base = crate::conectar(&crate::ruta_db(&inbox)).expect("store");
        reportar(&base, "s-1", "working", Some((42, 7)), "t1").expect("write");
        reportar(&base, "s-1", "idle", Some((42, 7)), "t2").expect("write");
        reportar(&base, "s-2", "waiting", None, "t3").expect("write");
        let r = todos(&base);
        assert_eq!(r["s-1"].estado, "idle");
        assert_eq!(r["s-1"].proceso, Some((42, 7)));
        assert_eq!(r["s-2"].proceso, None);
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn a_spooled_report_replays_once_in_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".relay")).expect("dirs");
        anotar_en_spool(&inbox, "s-1", "idle", None, "t1").expect("spool");
        anotar_en_spool(&inbox, "s-1", "working", Some((42, 7)), "t2").expect("spool");
        let base = crate::conectar(&crate::ruta_db(&inbox)).expect("store");
        assert_eq!(drenar_spool(&inbox, &base).expect("replay"), 2);
        assert_eq!(todos(&base)["s-1"].estado, "working");
        assert_eq!(todos(&base)["s-1"].proceso, Some((42, 7)));
        // Nothing left: a second pass applies nothing and changes nothing.
        assert_eq!(drenar_spool(&inbox, &base).expect("replay"), 0);
        assert_eq!(todos(&base)["s-1"].estado, "working");
    }

    #[test]
    fn a_refused_store_keeps_the_line_for_the_next_replay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        // A directory where the database should be: every open refuses.
        std::fs::create_dir_all(inbox.join(".relay").join("eventos.db")).expect("blocked");
        assert!(anotar(&inbox, "s-1", "idle", None, "t1").is_err());
        std::fs::remove_dir_all(inbox.join(".relay").join("eventos.db")).expect("unblock");
        let base = crate::conectar(&crate::ruta_db(&inbox)).expect("store");
        assert_eq!(drenar_spool(&inbox, &base).expect("replay"), 1);
        assert_eq!(todos(&base)["s-1"].estado, "idle");
    }

    #[test]
    fn the_next_successful_report_replays_the_spool_first() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".relay").join("eventos.db")).expect("blocked");
        assert!(anotar(&inbox, "s-1", "idle", None, "t1").is_err());
        std::fs::remove_dir_all(inbox.join(".relay").join("eventos.db")).expect("unblock");
        assert!(matches!(
            anotar(&inbox, "s-1", "working", None, "t2"),
            Ok(true)
        ));
        let base = crate::conectar(&crate::ruta_db(&inbox)).expect("store");
        // The spooled idle landed first and the live working won: in order.
        assert_eq!(todos(&base)["s-1"].estado, "working");
        let quedan = std::fs::read_dir(spool_dir(&inbox))
            .map(|d| {
                d.flatten()
                    .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(
            quedan, 0,
            "the spool was not drained by the successful call"
        );
    }
}
