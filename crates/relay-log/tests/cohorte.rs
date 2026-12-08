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

const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OTRO: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn con_pr(head: &str) -> Value {
    let mut datos = recibo("delivered", false);
    datos["pr"] = json!(7);
    datos["pr_head"] = json!(head);
    datos
}

/// A cohort order already delivered: launch, claim, delivery.
fn entregado() -> (tempfile::TempDir, Connection) {
    let temporal = valor(tempdir());
    let mut base = valor(conectar(&ruta_db(temporal.path())));
    for (status, marca) in [("pending", true), ("lanzado", false), ("delivered", false)] {
        valor(escribir(&mut base, temporal.path(), &recibo(status, marca)));
    }
    (temporal, base)
}

fn hecho(base: &mut Connection, evento: &relay_core::evento::Evento) -> bool {
    valor(cohorte::registrar_si_cohorte(base, evento)).is_some()
}

fn firmada(head: &str) -> relay_core::evento::Evento {
    relay_core::evento::Evento::Firmada {
        pedido: valor(PedidoId::nuevo(ID)),
        head: valor(relay_core::ids::Sha::nuevo(head)),
        actor: valor(relay_core::evento::Actor::nuevo("po")),
        en: valor(relay_core::evento::Instante::nuevo("2026-12-08T00:00:01Z")),
    }
}

fn obligaciones(base: &Connection) -> Vec<String> {
    let mut consulta =
        valor(base.prepare("SELECT nominal FROM obligaciones WHERE pedido = ?1 ORDER BY nominal"));
    let filas = valor(consulta.query_map([ID], |f| f.get::<_, String>(0)));
    filas.map(valor).collect()
}

/// T1b criterion 1: the PR fields `registrar-pr` adds open the PR as typed
/// events and open the review and signature obligations.
#[test]
fn registered_pr_opens_the_pr_with_its_obligations() {
    let (temporal, mut base) = entregado();
    valor(escribir(&mut base, temporal.path(), &con_pr(HEAD)));
    assert_eq!(
        tipos(&base),
        [
            "Lanzado",
            "Arrancado",
            "Entregado",
            "ARevision",
            "PrAbierta"
        ]
    );
    assert_eq!(estado(&base), "PrAbierta");
    assert_eq!(obligaciones(&base), ["firma", "revision_min"]);
}

/// T1b criterion 2: a signature survives a rewrite of the same head and
/// falls when the receipt brings a new head.
#[test]
fn signature_survives_same_head_and_falls_on_new_head() {
    let (temporal, mut base) = entregado();
    valor(escribir(&mut base, temporal.path(), &con_pr(HEAD)));
    assert!(hecho(&mut base, &firmada(HEAD)));
    valor(escribir(&mut base, temporal.path(), &con_pr(HEAD)));
    assert_eq!(estado(&base), "Firmada");
    valor(escribir(&mut base, temporal.path(), &con_pr(OTRO)));
    assert_eq!(estado(&base), "PrAbierta");
}

/// T1b criterion 3: queued then closed walks `Mergeada` and `Cerrado`.
#[test]
fn queued_order_closes_through_merged() {
    let (temporal, mut base) = entregado();
    valor(escribir(&mut base, temporal.path(), &con_pr(HEAD)));
    assert!(hecho(&mut base, &firmada(HEAD)));
    let cola = relay_core::evento::Evento::EncoladaMerge {
        pedido: valor(PedidoId::nuevo(ID)),
        actor: valor(relay_core::evento::Actor::nuevo("PM-test")),
        en: valor(relay_core::evento::Instante::nuevo("2026-12-08T00:00:02Z")),
    };
    assert!(hecho(&mut base, &cola));
    let mut cierre = con_pr(HEAD);
    cierre["status"] = json!("closed");
    valor(escribir(&mut base, temporal.path(), &cierre));
    let todos = tipos(&base);
    assert_eq!(
        &todos[todos.len() - 4..],
        ["Firmada", "EncoladaMerge", "Mergeada", "Cerrado"]
    );
}

/// T1b criterion 4: a command's event for an order outside the cohort is
/// left to the legacy path and writes nothing.
#[test]
fn command_event_outside_the_cohort_writes_nothing() {
    let temporal = valor(tempdir());
    let mut base = valor(conectar(&ruta_db(temporal.path())));
    valor(escribir(&mut base, temporal.path(), &con_pr(HEAD)));
    assert!(!hecho(&mut base, &firmada(HEAD)));
    assert!(tipos(&base).is_empty());
}
