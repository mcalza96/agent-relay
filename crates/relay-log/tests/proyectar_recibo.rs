//! RUST-22: la proyección del recibo y la detección de escrituras ajenas.

use relay_core::ids::PedidoId;
use relay_log::{conectar, proyectar_recibo, registrar_latido, ruta_db, verificar};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Debug;
use tempfile::tempdir;

const ID: &str = "RUST22-PARIDAD--PM-test--001";
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Tests sin `unwrap`/`expect`: el lint del workspace los prohíbe hasta aquí.
fn valor<T, E: Debug>(resultado: Result<T, E>) -> T {
    match resultado {
        Ok(valor) => valor,
        Err(error) => panic!("falló: {error:?}"),
    }
}

fn opcion<T>(opcional: Option<T>) -> T {
    match opcional {
        Some(valor) => valor,
        None => panic!("sin valor"),
    }
}

fn datos(status: &str, commit: &str) -> Value {
    json!({"id": ID, "status": status, "commit": commit, "por": "dev-test"})
}

fn proyecto(
    status: &str,
    commit: &str,
    origen: &str,
) -> (tempfile::TempDir, std::path::PathBuf, rusqlite::Connection) {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let mut base = valor(conectar(&ruta_db(&raiz)));
    let id = valor(PedidoId::nuevo(ID));
    valor(proyectar_recibo(
        &mut base,
        &raiz,
        &id,
        &datos(status, commit),
        "2026-12-03T00:00:00Z",
        "dev-test",
        origen,
    ));
    (temporal, raiz, base)
}

/// Snapshot capturado sobre `worktree.transition.transicionar` antes del corte:
/// salida real de la fixture con `status=delivered` y `commit=aaaa...`.
#[test]
fn proyeccion_igual_a_la_fixture_de_python() {
    let (_temporal, raiz, _base) = proyecto("delivered", COMMIT, "paridad-py-1");
    let ruta = raiz.join(".lanzar").join(format!("{ID}.delivery"));
    let escrito: Value = valor(serde_json::from_str(&valor(std::fs::read_to_string(&ruta))));
    let mut ordenado = BTreeMap::new();
    for (clave, valor) in opcion(escrito.as_object()) {
        ordenado.insert(clave.clone(), valor.clone());
    }
    let texto = valor(serde_json::to_string_pretty(&ordenado)) + "\n";
    insta::assert_snapshot!(texto, @r###"
    {
      "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "id": "RUST22-PARIDAD--PM-test--001",
      "por": "dev-test",
      "status": "delivered"
    }
    "###);
}

/// Un recibo escrito a mano (sin pasar por el puente) se informa como ajeno.
#[test]
fn verificar_informa_escritura_ajena() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "paridad-py-2");
    let ruta = raiz.join(".lanzar").join(format!("{ID}.delivery"));
    let ajeno = json!({"id": ID, "status": "delivered", "commit": "b".repeat(40), "por": "otro"});
    valor(std::fs::write(&ruta, valor(serde_json::to_string(&ajeno))));
    let informe = valor(verificar(&base, &raiz));
    assert_eq!(informe.ajenas.len(), 1, "{informe:?}");
    assert!(
        informe.a_texto().contains("escritura ajena:"),
        "{informe:?}"
    );
}

/// El puente elige la ruta del recibo: el sufijo de la vista no cambia.
#[test]
fn respeta_la_ruta_del_puente() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let ruta = raiz.join(".lanzar").join(format!("{ID}.delivery"));
    let mut carga = datos("encolado", "");
    opcion(carga.as_object_mut()).insert(
        "_ruta".to_string(),
        Value::String(ruta.to_string_lossy().to_string()),
    );
    let mut base = valor(conectar(&ruta_db(&raiz)));
    let id = valor(PedidoId::nuevo(ID));
    valor(proyectar_recibo(
        &mut base,
        &raiz,
        &id,
        &carga,
        "2026-12-03T00:00:00Z",
        "dev-test",
        "puente-ruta",
    ));
    assert!(ruta.is_file(), "el puente escribió otra ruta");
    let informe = valor(verificar(&base, &raiz));
    assert_eq!(informe.revisados, 1, "{informe:?}");
    assert!(informe.ajenas.is_empty(), "{informe:?}");
}

/// Un cierre manual sin PR sigue escribiendo: la tabla tipada no bloquea la vista.
#[test]
fn cierra_sin_pr_no_bloquea_la_vista() {
    let (_temporal, raiz, base) = proyecto("closed", COMMIT, "cierre-manual");
    let ruta = raiz.join(".lanzar").join(format!("{ID}.delivery"));
    assert!(ruta.is_file(), "el cierre manual no proyectó el recibo");
    let informe = valor(verificar(&base, &raiz));
    assert_eq!(informe.revisados, 1, "{informe:?}");
}

/// El check consume su evento propio: dos latidos dejan una marca de agua.
#[test]
fn check_tick_marca_el_verificado() {
    let (_temporal, raiz, mut base) = proyecto("delivered", COMMIT, "paridad-py-3");
    valor(registrar_latido(
        &mut base,
        "check",
        "reloj",
        "2026-12-03T00:00:01Z",
        "tick-1",
    ));
    valor(registrar_latido(
        &mut base,
        "check",
        "reloj",
        "2026-12-03T00:00:02Z",
        "tick-2",
    ));
    let informe = valor(verificar(&base, &raiz));
    assert!(informe.eventos_desde_tick >= 1, "{informe:?}");
    assert!(informe.revisados == 1, "{informe:?}");
}
