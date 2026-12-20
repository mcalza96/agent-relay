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

use rusqlite::{params, Connection};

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
}
