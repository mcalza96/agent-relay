//! EVENTOS-T1a: cohort receipts advance the projection as typed events.

use relay_core::ids::PedidoId;
use relay_log::{cohorte, conectar, proyeccion, proyectar_recibo, ruta_db};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fmt::Debug;
use std::path::Path;
use tempfile::tempdir;

const ID: &str = "T1A-COHORTE--PM-test--001";
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn valor<T, E: Debug>(resultado: Result<T, E>) -> T {
    match resultado {
        Ok(valor) => valor,
        Err(error) => panic!("failed: {error:?}"),
    }
}

fn recibo(status: &str, cohorte: bool) -> Value {
    let mut datos = json!({
        "id": ID, "ticket": "T1A", "branch": "dev/T1A", "base": COMMIT,
        "session": "ses-T1A", "status": status, "commit": COMMIT, "por": "dev-test",
    });
    if cohorte {
        datos[cohorte::MARCA] = json!(true);
    }
    datos
}

fn escribir(base: &mut Connection, raiz: &Path, datos: &Value) -> Result<Value, relay_log::Error> {
    // Callers pass a unique `origen` per write (it keys the `recibo.escrito` row).
    let id = valor(PedidoId::nuevo(ID));
    let n: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    let origen = format!("test#{n}");
    proyectar_recibo(
        base,
        raiz,
        &id,
        datos,
        "2026-12-08T00:00:00Z",
        "dev-test",
        &origen,
    )
}

fn tipos(base: &Connection) -> Vec<String> {
    let mut consulta = valor(
        base.prepare("SELECT tipo FROM eventos WHERE pedido = ?1 AND origen LIKE ?2 ORDER BY id"),
    );
    let filas = valor(
        consulta.query_map([ID, &format!("{}:%", cohorte::ORIGEN)], |f| {
            f.get::<_, String>(0)
        }),
    );
    filas.map(valor).collect()
}

fn estado(base: &Connection) -> String {
    let id = valor(PedidoId::nuevo(ID));
    match valor(proyeccion::leer(base, &id)) {
        Some(p) => p.estado().nombre().to_string(),
        None => "none".to_string(),
    }
}

/// Criterion 1: launch, claim and delivery of a cohort order write one typed
/// event per step, and rewriting the same status adds none.
#[test]
fn cohort_receipts_write_one_typed_event_per_step() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    valor(escribir(&mut base, raiz, &recibo("pending", true)));
    // Later writes no longer carry the mark: membership comes from the log.
    valor(escribir(&mut base, raiz, &recibo("lanzado", false)));
    valor(escribir(&mut base, raiz, &recibo("delivered", false)));
    valor(escribir(&mut base, raiz, &recibo("delivered", false)));
    assert_eq!(tipos(&base), ["Lanzado", "Arrancado", "Entregado"]);
    assert_eq!(estado(&base), "Entregado");
}

/// Criterion 2: a cohort write the table refuses fails and leaves nothing.
#[test]
fn cohort_write_refused_by_the_table_writes_nothing() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    valor(escribir(&mut base, raiz, &recibo("pending", true)));
    let mut descarte = recibo("descartado", false);
    descarte["motivo"] = json!("test");
    valor(escribir(&mut base, raiz, &descarte));
    let antes = tipos(&base);
    assert!(escribir(&mut base, raiz, &recibo("delivered", false)).is_err());
    assert_eq!(tipos(&base), antes);
    assert_eq!(estado(&base), "Descartado");
}

/// Criterion 3: an order outside the cohort keeps the snapshot path.
#[test]
fn order_outside_the_cohort_keeps_the_snapshot() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    valor(escribir(&mut base, raiz, &recibo("delivered", false)));
    assert!(tipos(&base).is_empty());
    assert_eq!(estado(&base), "Entregado");
}
