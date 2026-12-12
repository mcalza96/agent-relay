//! FUENTE-UNICA-S5 characterization: a gate result is one `gate.finished`
//! event in `eventos.db`; readers take the rows back through
//! `relay_log::consultas::gate_rows` with the same JSON shape the old
//! `gates.jsonl` rows carried. Retention is a `ts` criterion
//! (`gate_rows_since`), never a second file copy.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_log::{conectar, gate_rows, gate_rows_since, resumen_pr, ruta_db};
use serde_json::json;

fn row(inicio: &str, resultado: &str) -> serde_json::Value {
    json!({
        "inicio": inicio,
        "proyecto": "fixture",
        "pr": 901,
        "sha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "tree": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "etapa": "entrega",
        "modo": "incremental",
        "resultado": resultado,
        "fallos": [],
        "tests": {"corridos": 10, "fallidos": 0}
    })
}

#[test]
fn a_gate_row_is_one_event_and_reads_back_verbatim() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("inbox");
    let mut base = conectar(&ruta_db(&inbox)).expect("db");
    let fila = row("2026-12-01T00:00:00+00:00", "ok");
    let id = relay_log::gate::registrar(&mut base, &fila).expect("registrar");
    assert!(id > 0);
    assert_eq!(gate_rows(&base).expect("rows"), vec![fila.clone()]);
    // The fact never touches the request projection.
    let pedidos: i64 = base
        .query_row("SELECT COUNT(*) FROM pedidos", [], |f| f.get(0))
        .expect("count");
    assert_eq!(pedidos, 0);
    // The PR summary lists orders, not gate keys.
    let resumen = resumen_pr(&base, 901, 10).expect("resumen");
    assert!(resumen["pedidos"].as_array().expect("pedidos").is_empty());
    // A non-object row is refused without writing anything.
    assert!(relay_log::gate::registrar(&mut base, &json!([1, 2])).is_err());
    assert_eq!(gate_rows(&base).expect("rows").len(), 1);
}

#[test]
fn rows_keep_arrival_order_and_since_is_the_retention_criterion() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("inbox");
    let mut base = conectar(&ruta_db(&inbox)).expect("db");
    relay_log::gate::registrar(&mut base, &row("2026-11-01T00:00:00+00:00", "rojo")).expect("old");
    relay_log::gate::registrar(&mut base, &row("2026-12-01T00:00:00+00:00", "ok")).expect("new");
    let todas = gate_rows(&base).expect("rows");
    assert_eq!(todas.len(), 2);
    assert_eq!(
        todas[0]["resultado"], "rojo",
        "arrival order, like the book"
    );
    let recientes = gate_rows_since(&base, "2026-11-15T00:00:00+00:00").expect("since");
    assert_eq!(recientes.len(), 1);
    assert_eq!(recientes[0]["resultado"], "ok");
}

/// A database whose first fact is a gate event still auto-imports the
/// legacy receipts before the first `registrar` (FUENTE-UNICA-S5 cut
/// regression lock: `auto_importar` must not count gate facts).
#[test]
fn a_gate_first_database_still_auto_imports_legacy_receipts() {
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{IntentoId, PedidoId, SesionId};
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("lanzar");
    std::fs::create_dir_all(gestion.join(".sesiones")).expect("sesiones");
    std::fs::write(
        inbox.join(".lanzar/FIX-ENCOLADO.delivery"),
        r#"{"base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "branch": "dev/FIX-ENCOLADO", "created": "2026-12-01T00:00:00Z", "id": "FIX-ENCOLADO", "status": "encolado", "ticket": "FIX-ENCOLADO"}"#,
    )
    .expect("receipt");
    // The gate writes first: the database is born holding only gate facts.
    relay_log::gate::record_at(&gestion, &row("2026-12-01T00:00:00+00:00", "ok"))
        .expect("gate first");
    let mut base = conectar(&ruta_db(&inbox)).expect("db");
    let evento = Evento::Arrancado {
        pedido: PedidoId::nuevo("FIX-ENCOLADO".to_string()).expect("id"),
        intento: IntentoId::nuevo("I-1".to_string()).expect("intento"),
        sesion: SesionId::nuevo("ses-test".to_string()).expect("sesion"),
        actor: Actor::nuevo("test").expect("actor"),
        en: Instante::nuevo("2026-12-02T00:00:00Z").expect("instante"),
    };
    relay_log::registrar(&mut base, &evento, "origen-nuevo", None)
        .expect("the legacy receipt imports before the first real event");
}

#[test]
fn an_absent_database_reads_as_an_empty_book() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
    assert!(relay_log::gate::rows_for(&gestion).is_empty());
    assert!(relay_log::gate::connection_for(&gestion).is_none());
    // Recording through the root door creates the single database.
    let fila = row("2026-12-01T00:00:00+00:00", "ok");
    relay_log::gate::record_at(&gestion, &fila).expect("record");
    assert_eq!(relay_log::gate::rows_for(&gestion), vec![fila]);
}
