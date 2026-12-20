//! CONS-MAQUINA production pins: a request walks `Lanzado…Cerrado` as
//! typed domain events in `eventos`, the `recibos` row is its projection,
//! a refused step writes nothing, and no crate outside `relay-log` calls
//! the old receipt projector.

use relay_core::ids::PedidoId;
use relay_log::{conectar, mostrar_recibo, proyeccion, registrar_recibo, ruta_db};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use tempfile::tempdir;

const ID: &str = "CONS-MAQUINA--PM-test--001";
const SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn valor<T, E: Debug>(resultado: Result<T, E>) -> T {
    match resultado {
        Ok(valor) => valor,
        Err(error) => panic!("failed: {error:?}"),
    }
}

fn opcion<T>(opcional: Option<T>) -> T {
    match opcional {
        Some(valor) => valor,
        None => panic!("missing value"),
    }
}

fn recibo(status: &str) -> Value {
    json!({
        "id": ID, "ticket": "CONS-MAQUINA", "branch": format!("dev/{ID}"),
        "base": SHA, "session": "ses-1", "status": status, "commit": HEAD,
        "intento": "I-1", "por": "dev-test",
    })
}

fn recibo_con_pr(status: &str) -> Value {
    let mut datos = recibo(status);
    datos["pr"] = json!(7);
    datos["pr_head"] = json!(HEAD);
    datos
}

/// R2: the full walk lands one live transition at a time; the queue and
/// merge steps are the typed events the merge path emits (`registrar`),
/// not receipt writes. Statuses: pending, lanzado, en_gate, verified,
/// registrado, firmado, [EncoladaMerge, Mergeada], closed.
fn caminar(base: &mut Connection, raiz: &Path) {
    for status in ["pending", "lanzado", "en_gate", "verified"] {
        valor(escribir(base, raiz, &recibo(status)));
    }
    for status in ["registrado", "firmado"] {
        valor(escribir(base, raiz, &recibo_con_pr(status)));
    }
    let pid = valor(PedidoId::nuevo(ID));
    let actor = valor(relay_core::evento::Actor::nuevo("dev-test"));
    let en = valor(relay_core::evento::Instante::nuevo("2026-12-12T00:00:00Z"));
    for (k, evento) in [
        relay_core::evento::Evento::EncoladaMerge {
            pedido: pid.clone(),
            actor: actor.clone(),
            en: en.clone(),
        },
        relay_core::evento::Evento::Mergeada {
            pedido: pid,
            actor: actor.clone(),
            en,
            nota: None,
        },
    ]
    .iter()
    .enumerate()
    {
        valor(relay_log::registrar(
            base,
            evento,
            &format!("walk-typed#{k}"),
            None,
        ));
    }
    valor(escribir(base, raiz, &recibo_con_pr("closed")));
}

fn escribir(base: &mut Connection, raiz: &Path, datos: &Value) -> Result<Value, relay_log::Error> {
    let id = valor(PedidoId::nuevo(ID));
    let n: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    registrar_recibo(
        base,
        raiz,
        &id,
        datos,
        "2026-12-12T00:00:00Z",
        "dev-test",
        &format!("walk#{n}"),
    )
}

fn tipos(base: &Connection) -> Vec<String> {
    let mut consulta =
        valor(base.prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id"));
    let filas = valor(consulta.query_map([ID], |f| f.get::<_, String>(0)));
    filas.map(valor).collect()
}

fn mundo() -> (tempfile::TempDir, PathBuf, Connection) {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let base = valor(conectar(&ruta_db(&raiz)));
    (temporal, raiz, base)
}

/// Criterion 3 shape: one full walk `Lanzado…Cerrado` through the receipt
/// statuses the commands write, each step a typed domain event.
#[test]
fn a_request_walks_lanzado_to_cerrado_as_typed_events() {
    let (_temporal, raiz, mut base) = mundo();
    caminar(&mut base, &raiz);
    assert_eq!(
        tipos(&base),
        [
            "Lanzado",
            "Arrancado",
            "Entregado",
            "ARevision",
            "PrAbierta",
            "Approved",
            "EncoladaMerge",
            "Mergeada",
            "Cerrado"
        ]
    );
    // No mirror event any more.
    assert!(!tipos(&base).contains(&"recibo.escrito".to_string()));
    let id = valor(PedidoId::nuevo(ID));
    let fila = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(fila["status"], "closed");
    let pedido = valor(proyeccion::leer(&base, &id));
    assert_eq!(
        pedido.map(|p| p.estado().nombre().to_string()),
        Some("Cerrado".into())
    );
}

/// Criterion 1 (fail-closed): a step the table does not allow fails and
/// writes nothing — no event, no receipt row change.
#[test]
fn a_refused_step_writes_nothing() {
    let (_temporal, raiz, mut base) = mundo();
    caminar(&mut base, &raiz);
    let antes = tipos(&base);
    assert!(escribir(&mut base, &raiz, &recibo("delivered")).is_err());
    assert_eq!(tipos(&base), antes);
    let id = valor(PedidoId::nuevo(ID));
    let fila = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(fila["status"], "closed");
}

/// Payload-only update (non-state data): the row moves, no event is added.
#[test]
fn a_payload_only_update_writes_no_event() {
    let (_temporal, raiz, mut base) = mundo();
    for status in ["pending", "lanzado", "en_gate"] {
        valor(escribir(&mut base, &raiz, &recibo(status)));
    }
    let antes = tipos(&base);
    let mut datos = recibo("en_gate");
    datos["reporte"] = json!("informe.md");
    datos["gate_pedido"] = json!("gate-1");
    valor(escribir(&mut base, &raiz, &datos));
    assert_eq!(tipos(&base), antes);
    let id = valor(PedidoId::nuevo(ID));
    let fila = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(fila["reporte"], "informe.md");
    assert_eq!(fila["gate_pedido"], "gate-1");
}

/// Criterion 2 (architecture lock): no `src` outside `relay-log` calls the
/// old receipt projector. Reintroducing a call breaks this test.
#[test]
fn no_src_outside_relay_log_calls_the_old_projector() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let crates = raiz.join("crates");
    let mut offenders = Vec::new();
    fn walk(dir: &Path, offenders: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, offenders);
            } else if path.extension().is_some_and(|e| e == "rs") {
                if let Ok(texto) = std::fs::read_to_string(&path) {
                    if texto.contains("proyectar_recibo(") {
                        offenders.push(path.display().to_string());
                    }
                }
            }
        }
    }
    let Ok(entries) = std::fs::read_dir(&crates) else {
        panic!("crates dir missing: {}", crates.display());
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if dir.file_name().is_some_and(|n| n == "relay-log") {
            continue;
        }
        walk(&dir.join("src"), &mut offenders);
    }
    assert!(offenders.is_empty(), "old projector calls: {offenders:?}");
}
