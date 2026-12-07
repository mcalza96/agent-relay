//! Session observation over a throwaway opencode store, and the `_idle` rule.

use relay_harness::sesion::{exigir_terminada, Estado, NoObservada, ObservarSesion, Opencode};
use rusqlite::Connection;

type Fila<'a> = (&'a str, Option<i64>, Option<i64>, Option<i64>);

fn store(filas: &[Fila]) -> (tempfile::TempDir, Opencode) {
    let dir = tempfile::tempdir().unwrap();
    let ruta = dir.path().join("opencode.db");
    let db = Connection::open(&ruta).unwrap();
    db.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_busy integer, time_idle integer);",
    )
    .unwrap();
    for (id, archivada, ocupada, libre) in filas {
        db.execute(
            "insert into session_v2 (id, time_archived, time_busy, time_idle) values (?1, ?2, ?3, ?4)",
            rusqlite::params![id, archivada, ocupada, libre],
        )
        .unwrap();
    }
    (dir, Opencode::en(ruta))
}

#[test]
fn opencode_reads_dead_idle_and_busy_from_session_v2() {
    let (_dir, oc) = store(&[
        ("archivada", Some(5), Some(9), Some(1)),
        ("libre", None, Some(10), Some(20)),
        ("ocupada", None, Some(30), Some(20)),
        ("nueva", None, None, None),
    ]);
    assert_eq!(oc.estado("archivada"), Ok(Estado::Muerta));
    assert_eq!(oc.estado("libre"), Ok(Estado::Inactiva));
    assert_eq!(oc.estado("ocupada"), Ok(Estado::Ocupada));
    assert_eq!(oc.estado("nueva"), Ok(Estado::Inactiva));
    assert_eq!(oc.estado("no-existe"), Ok(Estado::Muerta));
}

#[test]
fn a_store_without_the_table_or_file_is_not_observed() {
    let dir = tempfile::tempdir().unwrap();
    let ruta = dir.path().join("opencode.db");
    Connection::open(&ruta)
        .unwrap()
        .execute_batch("create table otra (x)")
        .unwrap();
    assert!(Opencode::en(&ruta).estado("s").is_err());
    assert!(Opencode::en(dir.path().join("falta.db"))
        .estado("s")
        .is_err());
}

struct Fijo(Result<Estado, NoObservada>);

impl ObservarSesion for Fijo {
    fn estado(&self, _: &str) -> Result<Estado, NoObservada> {
        self.0.clone()
    }
}

#[test]
fn idle_rule_lets_finished_sessions_through_and_stops_busy_ones() {
    for e in [Estado::Muerta, Estado::Inactiva] {
        assert_eq!(exigir_terminada(&Fijo(Ok(e)), "s", false, false), Ok(()));
    }
    let ocupada = Fijo(Ok(Estado::Ocupada));
    assert!(exigir_terminada(&ocupada, "s", false, false)
        .unwrap_err()
        .contains("terminada/idle"));
    assert!(exigir_terminada(&ocupada, "s", true, true)
        .unwrap_err()
        .contains("repite cuando termine"));
}

#[test]
fn an_unobserved_session_passes_only_when_delivered_or_reaped() {
    let ciega = Fijo(Err(NoObservada("sin base".into())));
    assert_eq!(exigir_terminada(&ciega, "s", true, false), Ok(()));
    assert_eq!(exigir_terminada(&ciega, "s", false, true), Ok(()));
    assert!(exigir_terminada(&ciega, "s", false, false)
        .unwrap_err()
        .contains("sin base"));
}
