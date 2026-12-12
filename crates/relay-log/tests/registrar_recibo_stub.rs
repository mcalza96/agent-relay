//! RECIBO-STUB-GATE: a payload without `_ruta` over an already projected
//! receipt merges over the stored row; it never replaces it whole (the
//! 2026-12-12 incident: a red delivery gate projected the stub
//! `{"status":"lanzado","id":…}` and wiped the launch identity).

use relay_core::ids::PedidoId;
use relay_log::{conectar, mostrar_recibo, registrar_recibo, ruta_db};
use serde_json::{json, Value};
use std::fmt::Debug;
use tempfile::tempdir;

const ID: &str = "STUB-GATE--PM-test--001";
const BASE: &str = "dddddddddddddddddddddddddddddddddddddddd";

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

/// The complete launch receipt, as the launch wrote it (with `_ruta`).
/// R2: the fixture walks pending -> lanzado -> en_gate, one live transition
/// at a time, instead of seeding the delivered state in a single write.
fn lanzamiento() -> (tempfile::TempDir, rusqlite::Connection) {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let mut base = valor(conectar(&ruta_db(&raiz)));
    let ruta = raiz.join(".lanzar").join(format!("{ID}.delivery"));
    let mut datos = json!({
        "id": ID, "ticket": "STUB-GATE", "status": "en_gate",
        "branch": format!("dev/{ID}"), "base": BASE, "project": "/tmp/app",
        "gestion": "/tmp/gestion", "directory": "/tmp/wt", "session": "ses-1",
        "commit": "a".repeat(40), "por": "dev-test", "intento": "I-1",
        "_ruta": ruta.to_string_lossy(),
    });
    for (k, status) in ["pending", "lanzado", "en_gate"].iter().enumerate() {
        datos["status"] = json!(status);
        valor(registrar_recibo(
            &mut base,
            &raiz,
            &valor(PedidoId::nuevo(ID)),
            &datos,
            "2026-12-12T00:00:00Z",
            "dev-test",
            &format!("stub-launch-1#{k}"),
        ));
    }
    (temporal, base)
}

fn identidad_recibo() -> Value {
    json!({
        "branch": format!("dev/{ID}"), "base": BASE, "project": "/tmp/app",
        "gestion": "/tmp/gestion", "directory": "/tmp/wt", "session": "ses-1",
        "ticket": "STUB-GATE", "commit": "a".repeat(40),
    })
}

/// Criterion: the raw stub without `_ruta` over an existing row merges —
/// the launch identity survives, the status moves, and no orphan
/// `.json.claim` is left behind.
#[test]
fn stub_sin_ruta_fusiona_sobre_la_fila() {
    let (temporal, mut base) = lanzamiento();
    let raiz = temporal.path();
    let id = valor(PedidoId::nuevo(ID));
    let stub = json!({"id": ID, "status": "lanzado"});
    let proyectado = valor(registrar_recibo(
        &mut base,
        raiz,
        &id,
        &stub,
        "2026-12-12T00:01:00Z",
        "gate-cola",
        "stub-red-gate-1",
    ));
    assert_eq!(proyectado["status"], "lanzado");
    for (clave, esperado) in opcion(identidad_recibo().as_object()) {
        assert_eq!(&proyectado[clave], esperado, "{clave} survives the stub");
    }
    let leido = opcion(valor(mostrar_recibo(&base, raiz, &id)));
    for (clave, esperado) in opcion(identidad_recibo().as_object()) {
        assert_eq!(&leido[clave], esperado, "{clave} survives in the table");
    }
    assert!(
        !raiz
            .join(".lanzar")
            .join(format!("{ID}.json.claim"))
            .exists(),
        "no orphan claim file"
    );
    // FUENTE-UNICA-R4: no compat file is written any more; the merged
    // identity lives in the row `leido` above already asserts.
    assert!(
        !raiz.join(".lanzar").join(format!("{ID}.delivery")).exists(),
        "no compat file since the write cut"
    );
    assert_eq!(leido["status"], "lanzado");
    assert_eq!(leido["project"], "/tmp/app");
    assert_eq!(leido["branch"], format!("dev/{ID}"));
}

/// A partial payload without `status` keeps the stored status (the merge
/// answers `destino` from the fused document, not from the stub).
#[test]
fn parcial_sin_status_conserva_el_estado_guardado() {
    let (temporal, mut base) = lanzamiento();
    let raiz = temporal.path();
    let id = valor(PedidoId::nuevo(ID));
    let parcial = json!({"id": ID, "commit": "b".repeat(40)});
    let proyectado = valor(registrar_recibo(
        &mut base,
        raiz,
        &id,
        &parcial,
        "2026-12-12T00:02:00Z",
        "gate-cola",
        "stub-partial-1",
    ));
    assert_eq!(proyectado["status"], "en_gate");
    assert_eq!(proyectado["commit"], "b".repeat(40));
    assert_eq!(proyectado["project"], "/tmp/app");
}

/// Without a stored row there is nothing to merge over: the first
/// projection without `_ruta` projects the row at the state's suffix
/// (SUFIJOS `.delivery` for `delivered`) and writes no file (R4 cut).
/// R2: the fixture walks pending -> lanzado -> delivered (the intermediate
/// steps carry the launch identity; the final document is the original).
#[test]
fn primera_proyeccion_sin_ruta_proyecta_la_fila() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    let id = valor(PedidoId::nuevo(ID));
    let datos = json!({"id": ID, "status": "delivered", "commit": "a".repeat(40),
                       "project": "/tmp/app", "branch": format!("dev/{ID}")});
    let mut paso_a_paso = Vec::new();
    for status in ["pending", "lanzado"] {
        let mut intermedio = datos.clone();
        intermedio["status"] = json!(status);
        intermedio["ticket"] = json!("STUB-GATE");
        intermedio["base"] = json!(BASE);
        intermedio["session"] = json!("ses-1");
        intermedio["intento"] = json!("I-1");
        paso_a_paso.push(intermedio);
    }
    // The delivering step resolves its `.delivery` route (as the bridge
    // does): without it the stub merge would keep the queue suffix.
    let mut final_doc = datos.clone();
    final_doc["_ruta"] = json!(raiz
        .join(".lanzar")
        .join(format!("{ID}.delivery"))
        .to_string_lossy());
    paso_a_paso.push(final_doc);
    for (k, paso) in paso_a_paso.iter().enumerate() {
        valor(registrar_recibo(
            &mut base,
            raiz,
            &id,
            paso,
            "2026-12-12T00:03:00Z",
            "dev-test",
            &format!("stub-first-1#{k}"),
        ));
    }
    assert!(
        !raiz.join(".lanzar").join(format!("{ID}.delivery")).exists(),
        "no compat file since the write cut"
    );
    let sufijo: String = valor(base.query_row(
        "SELECT sufijo FROM recibos WHERE id = ?1",
        [ID],
        |fila| fila.get(0),
    ));
    assert_eq!(sufijo, ".delivery");
    let leido = opcion(valor(mostrar_recibo(&base, raiz, &id)));
    assert_eq!(leido["project"], "/tmp/app");
}
