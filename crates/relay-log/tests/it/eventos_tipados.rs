//! CONS-MAQUINA (ex EVENTOS-T1 cohort): every receipt write advances the
//! projection as typed domain events; a step the table refuses fails the
//! whole write and leaves nothing.

use relay_core::ids::PedidoId;
use relay_log::{
    conectar, proyeccion, registrar, registrar_recibo, registrar_recibo_con_quitar, ruta_db,
};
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

fn recibo(status: &str) -> Value {
    json!({
        "id": ID, "ticket": "T1A", "branch": "dev/T1A", "base": COMMIT, "intento": "I-1",
        "session": "ses-T1A", "status": status, "commit": COMMIT, "por": "dev-test",
    })
}

fn escribir(base: &mut Connection, raiz: &Path, datos: &Value) -> Result<Value, relay_log::Error> {
    let id = valor(PedidoId::nuevo(ID));
    let n: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    let origen = format!("test#{n}");
    registrar_recibo(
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
    let mut consulta =
        valor(base.prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id"));
    let filas = valor(consulta.query_map([ID], |f| f.get::<_, String>(0)));
    filas.map(valor).collect()
}

fn estado(base: &Connection) -> String {
    let id = valor(PedidoId::nuevo(ID));
    match valor(proyeccion::leer(base, &id)) {
        Some(p) => p.estado().nombre().to_string(),
        None => "none".to_string(),
    }
}

/// Criterion 1: launch, claim and delivery write one typed event per step,
/// and rewriting the same status adds none.
#[test]
fn receipts_write_one_typed_event_per_step() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    valor(escribir(&mut base, raiz, &recibo("pending")));
    valor(escribir(&mut base, raiz, &recibo("lanzado")));
    valor(escribir(&mut base, raiz, &recibo("delivered")));
    valor(escribir(&mut base, raiz, &recibo("delivered")));
    assert_eq!(tipos(&base), ["Lanzado", "Arrancado", "Entregado"]);
    assert_eq!(estado(&base), "Entregado");
}

/// Criterion 2: a write the table refuses fails and leaves nothing.
#[test]
fn refused_write_writes_nothing() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    valor(escribir(&mut base, raiz, &recibo("pending")));
    let mut descarte = recibo("descartado");
    descarte["motivo"] = json!("test");
    valor(escribir(&mut base, raiz, &descarte));
    let antes = tipos(&base);
    assert!(escribir(&mut base, raiz, &recibo("delivered")).is_err());
    assert_eq!(tipos(&base), antes);
    assert_eq!(estado(&base), "Descartado");
    // The receipt row keeps the discarded document, not the refused one.
    let id = valor(PedidoId::nuevo(ID));
    let fila = match valor(relay_log::mostrar_recibo(&base, raiz, &id)) {
        Some(v) => v,
        None => panic!("missing receipt row"),
    };
    assert_eq!(fila["status"], "descartado");
}

const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OTRO: &str = "cccccccccccccccccccccccccccccccccccccccc";

/// CAUSAS-Y-DESCARTE: a discard is terminal for its PR too: the transition
/// queues the close in the outbox, once (a repeat is idempotent).
#[test]
fn a_discard_queues_the_pr_close_once() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    valor(escribir(&mut base, raiz, &recibo("pending")));
    let mut descarte = recibo("descartado");
    descarte["motivo"] = json!("test");
    valor(escribir(&mut base, raiz, &descarte));
    let cierres = |base: &Connection| -> Vec<(String, Value)> {
        outbox(base)
            .into_iter()
            .filter(|(d, _)| d == "cerrar-pr")
            .collect()
    };
    assert_eq!(cierres(&base).len(), 1, "{:?}", cierres(&base));
    assert_eq!(cierres(&base)[0].1["pedido"], ID);
    valor(escribir(&mut base, raiz, &descarte));
    assert_eq!(
        cierres(&base).len(),
        1,
        "un descarte repetido no duplica el cierre"
    );
}

fn con_pr(head: &str) -> Value {
    let mut datos = recibo("delivered");
    datos["pr"] = json!(7);
    datos["pr_head"] = json!(head);
    datos
}

/// R2: opening the PR from `Entregado` is two typed steps (`ARevision`, then
/// `PrAbierta`); the live write path lands one at a time, so the fixture
/// writes `verified` (no PR fields yet) and then the PR document.
fn abrir_pr(base: &mut Connection, raiz: &Path, head: &str) {
    valor(escribir(base, raiz, &recibo("verified")));
    valor(escribir(base, raiz, &con_pr(head)));
}

/// An order already delivered: launch, claim, delivery.
fn entregado() -> (tempfile::TempDir, Connection) {
    let temporal = valor(tempdir());
    let mut base = valor(conectar(&ruta_db(temporal.path())));
    for status in ["pending", "lanzado", "delivered"] {
        valor(escribir(&mut base, temporal.path(), &recibo(status)));
    }
    (temporal, base)
}

fn hecho(base: &mut Connection, evento: &relay_core::evento::Evento) {
    let n: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    valor(registrar(base, evento, &format!("cmd#{n}"), None));
}

fn firmada(head: &str) -> relay_core::evento::Evento {
    relay_core::evento::Evento::Firmada {
        pedido: valor(PedidoId::nuevo(ID)),
        head: valor(relay_core::ids::Sha::nuevo(head)),
        actor: valor(relay_core::evento::Actor::nuevo("po")),
        en: valor(relay_core::evento::Instante::nuevo("2026-12-08T00:00:01Z")),
        harness: None,
        sesion: None,
        nota: None,
    }
}

/// Criterion: the PR fields `registrar-pr` adds open the PR as typed events.
#[test]
fn registered_pr_opens_the_pr() {
    let (temporal, mut base) = entregado();
    abrir_pr(&mut base, temporal.path(), HEAD);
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
}

/// Criterion: a signature survives a rewrite of the same head and falls
/// when the receipt brings a new head.
#[test]
fn signature_survives_same_head_and_falls_on_new_head() {
    let (temporal, mut base) = entregado();
    abrir_pr(&mut base, temporal.path(), HEAD);
    hecho(&mut base, &firmada(HEAD));
    valor(escribir(&mut base, temporal.path(), &con_pr(HEAD)));
    assert_eq!(estado(&base), "Approved");
    valor(escribir(&mut base, temporal.path(), &con_pr(OTRO)));
    assert_eq!(estado(&base), "PrAbierta");
}

/// Criterion: queued then closed reaches `Cerrado` (the close step itself
/// records no fabricated merge: closing from the queue is one typed step).
#[test]
fn queued_order_closes() {
    let (temporal, mut base) = entregado();
    abrir_pr(&mut base, temporal.path(), HEAD);
    hecho(&mut base, &firmada(HEAD));
    let cola = relay_core::evento::Evento::EncoladaMerge {
        pedido: valor(PedidoId::nuevo(ID)),
        actor: valor(relay_core::evento::Actor::nuevo("PM-test")),
        en: valor(relay_core::evento::Instante::nuevo("2026-12-08T00:00:02Z")),
    };
    hecho(&mut base, &cola);
    let mut cierre = con_pr(HEAD);
    cierre["status"] = json!("closed");
    valor(escribir(&mut base, temporal.path(), &cierre));
    let todos = tipos(&base);
    assert_eq!(&todos[todos.len() - 2..], ["EncoladaMerge", "Cerrado"]);
    assert_eq!(estado(&base), "Cerrado");
}

/// Criterion: a command's own event is recorded for every order (there is
/// no cohort gate any more).
#[test]
fn command_event_is_recorded() {
    let (temporal, mut base) = entregado();
    abrir_pr(&mut base, temporal.path(), HEAD);
    hecho(&mut base, &firmada(HEAD));
    assert!(tipos(&base).contains(&"Firmada".to_string()));
}

/// An order with its PR signed and queued for merge.
fn en_cola() -> (tempfile::TempDir, Connection) {
    let (temporal, mut base) = entregado();
    abrir_pr(&mut base, temporal.path(), HEAD);
    hecho(&mut base, &firmada(HEAD));
    let cola = relay_core::evento::Evento::EncoladaMerge {
        pedido: valor(PedidoId::nuevo(ID)),
        actor: valor(relay_core::evento::Actor::nuevo("PM-test")),
        en: valor(relay_core::evento::Instante::nuevo("2026-12-08T00:00:02Z")),
    };
    hecho(&mut base, &cola);
    (temporal, base)
}

fn veredicto(verde: bool) -> relay_core::evento::Evento {
    relay_core::evento::Evento::GateTerminado {
        pedido: valor(PedidoId::nuevo(ID)),
        head: valor(relay_core::ids::Sha::nuevo(HEAD)),
        verde,
        actor: valor(relay_core::evento::Actor::nuevo("gate-cola")),
        en: valor(relay_core::evento::Instante::nuevo("2026-12-08T00:00:03Z")),
    }
}

fn outbox(base: &Connection) -> Vec<(String, Value)> {
    let mut consulta =
        valor(base.prepare("SELECT destinatario, cuerpo FROM outbox ORDER BY rowid"));
    let filas =
        valor(consulta.query_map([], |f| Ok((f.get::<_, String>(0)?, f.get::<_, String>(1)?))));
    filas
        .map(valor)
        .map(|(d, c)| (d, valor(serde_json::from_str::<Value>(&c))))
        .collect()
}

/// MD-7: a red merge gate returns the order and asks for the red
/// `agent-relay/gate` status; the red is a result, not a table notice
/// (AVISOS-RESULTADO-A-EVENTO).
#[test]
fn red_merge_gate_returns_the_order() {
    let (_temporal, mut base) = en_cola();
    hecho(&mut base, &veredicto(false));
    assert_eq!(estado(&base), "Devuelto");
    let filas = outbox(&base);
    let a = |quien: &str| {
        filas
            .iter()
            .any(|(d, c)| d == quien && c["tipo"] == "GateTerminado")
    };
    assert!(!a("pm") && !a("tecnica"), "{filas:?}");
    let github = filas.iter().filter(|(d, _)| d == "github").map(|(_, c)| c);
    assert_eq!(
        github.collect::<Vec<_>>(),
        [&json!({"pedido": ID, "tipo": "PublicarEstado", "head": HEAD, "verde": false})]
    );
}

/// MD-7: a green merge gate only asks for the green status; the order
/// stays queued and nobody is noticed.
#[test]
fn green_merge_gate_publishes_without_moving_the_order() {
    let (_temporal, mut base) = en_cola();
    let antes = outbox(&base).len();
    hecho(&mut base, &veredicto(true));
    assert_eq!(estado(&base), "EnColaMerge");
    let nuevas = outbox(&base).split_off(antes);
    assert_eq!(nuevas.len(), 1, "{nuevas:?}");
    assert_eq!(nuevas[0].0, "github");
    assert_eq!(nuevas[0].1["verde"], true);
}

/// A verdict for an order not queued for merge is refused by the table and
/// writes nothing.
#[test]
fn verdict_outside_the_merge_queue_is_refused() {
    let (temporal, mut base) = entregado();
    abrir_pr(&mut base, temporal.path(), HEAD);
    let antes = tipos(&base);
    let n: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    assert!(registrar(&mut base, &veredicto(false), &format!("cmd#{n}"), None).is_err());
    assert_eq!((tipos(&base), estado(&base)), (antes, "PrAbierta".into()));
}

/// R2 (c): a direct `Entregado` -> `Mergeada` jump needs intermediate steps
/// nobody emitted, so the live write fails closed naming the order and the
/// stored state, and writes nothing (no event, no receipt row change).
#[test]
fn delivered_to_merged_jump_fails_without_writing() {
    let (temporal, mut base) = entregado();
    let antes = tipos(&base);
    let error = match escribir(&mut base, temporal.path(), &recibo("mergeado")) {
        Ok(_) => panic!("the jump must fail"),
        Err(e) => e,
    };
    let texto = error.to_string();
    assert!(texto.contains(ID), "{texto}");
    assert!(texto.contains("Entregado"), "{texto}");
    assert!(texto.contains("Mergeado"), "{texto}");
    assert_eq!(tipos(&base), antes);
    assert_eq!(estado(&base), "Entregado");
    let id = valor(PedidoId::nuevo(ID));
    let fila = match valor(relay_log::mostrar_recibo(&base, temporal.path(), &id)) {
        Some(v) => v,
        None => panic!("missing receipt row"),
    };
    assert_eq!(fila["status"], "delivered");
}

/// R2 (c): starting an attempt (`Arrancado`) requires a session; a document
/// that carries none (and no pinned session on the stored attempt) fails
/// closed and writes nothing — no imported-session fill-in is invented.
#[test]
fn missing_session_on_the_start_transition_fails_without_writing() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    valor(escribir(&mut base, raiz, &recibo("pending")));
    let mut arranque = recibo("lanzado");
    // The session leaves the stored row through the explicit removal, so
    // the start document itself carries none — and must not invent one.
    arranque["_ruta"] = json!(raiz.join("x.delivery").to_string_lossy());
    arranque.as_object_mut().map(|m| m.remove("session"));
    let id_quita = valor(PedidoId::nuevo(ID));
    let n_quita: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    let error = match registrar_recibo_con_quitar(
        &mut base,
        raiz,
        &id_quita,
        &arranque,
        &["session"],
        "2026-12-08T00:00:00Z",
        "dev-test",
        &format!("test#{n_quita}"),
    ) {
        Ok(_) => panic!("the start without a session must fail"),
        Err(e) => e,
    };
    let texto = error.to_string();
    assert!(texto.contains(ID), "{texto}");
    assert!(texto.contains("Encolado"), "{texto}");
    assert!(texto.contains("Trabajando"), "{texto}");
    assert_eq!(tipos(&base), ["Lanzado"]);
    let id = valor(PedidoId::nuevo(ID));
    let fila = match valor(relay_log::mostrar_recibo(&base, raiz, &id)) {
        Some(v) => v,
        None => panic!("missing receipt row"),
    };
    assert_eq!(fila["status"], "pending");
    // No fill-in session was recorded anywhere.
    let datos: Vec<String> = {
        let mut consulta =
            valor(base.prepare("SELECT datos FROM eventos WHERE pedido = ?1 ORDER BY id"));
        let filas = valor(consulta.query_map([ID], |f| f.get::<_, String>(0)));
        filas.map(valor).collect()
    };
    assert!(
        !datos.iter().any(|d| d.contains("ses-importada")),
        "{datos:?}"
    );
}
