//! RUST-22: la proyección del recibo y la detección de escrituras ajenas.

use relay_core::ids::PedidoId;
use relay_log::{
    conectar, mostrar_recibo, mostrar_recibos, proyectar_recibo, registrar_latido, ruta_db,
    verificar,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Debug;
use tempfile::tempdir;

const ID: &str = "RUST22-PARIDAD--PM-test--001";
const ID_CIERRE: &str = "RUST22-PARIDAD-CIERRE--PM-test--001";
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
    proyecto_datos(datos(status, commit), ID, origen)
}

fn proyecto_datos(
    carga: Value,
    id_texto: &str,
    origen: &str,
) -> (tempfile::TempDir, std::path::PathBuf, rusqlite::Connection) {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let mut base = valor(conectar(&ruta_db(&raiz)));
    let id = valor(PedidoId::nuevo(id_texto));
    let mut carga = carga;
    // El puente siempre pasa `_ruta`: sin él, un descarte elegiría `.json.discarded`
    // y no el `.delivery` que Python dejó. La fixture replica ese contrato.
    if carga.get("_ruta").is_none() {
        let ruta = raiz.join(".lanzar").join(format!("{id_texto}.delivery"));
        opcion(carga.as_object_mut()).insert(
            "_ruta".to_string(),
            Value::String(ruta.to_string_lossy().to_string()),
        );
    }
    valor(proyectar_recibo(
        &mut base,
        &raiz,
        &id,
        &carga,
        "2026-12-03T00:00:00Z",
        "dev-test",
        origen,
    ));
    (temporal, raiz, base)
}

/// Recibo escrito, ordenado como en la fixture de Python (`json.dumps(..., sort_keys=True)`).
fn escrito_ordenado(raiz: &std::path::Path, id: &str) -> String {
    let ruta = raiz.join(".lanzar").join(format!("{id}.delivery"));
    let escrito: Value = valor(serde_json::from_str(&valor(std::fs::read_to_string(&ruta))));
    let mut ordenado = BTreeMap::new();
    for (clave, valor) in opcion(escrito.as_object()) {
        ordenado.insert(clave.clone(), valor.clone());
    }
    valor(serde_json::to_string_pretty(&ordenado)) + "\n"
}

/// Snapshot capturado sobre `worktree.transition.transicionar` antes del corte:
/// salida real de la fixture con `status=delivered` y `commit=aaaa...`.
#[test]
fn proyeccion_igual_a_la_fixture_de_python() {
    let (_temporal, raiz, _base) = proyecto("delivered", COMMIT, "paridad-py-1");
    let texto = escrito_ordenado(&raiz, ID);
    insta::assert_snapshot!(texto, @r###"
    {
      "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "id": "RUST22-PARIDAD--PM-test--001",
      "por": "dev-test",
      "status": "delivered"
    }
    "###);
}

/// Cierre desde `delivered` con PR: snapshot capturado de Python (base
/// `98fe92b4`, `close.close` → `verified` → `closed`) antes de tocar el proyector.
#[test]
fn cierre_desde_delivered_con_pr_igual_a_python() {
    let datos = json!({
        "id": ID_CIERRE, "ticket": "SIM", "branch": "dev/SIM",
        "base": "d".repeat(40), "project": "/tmp/app", "gestion": "/tmp/gestion",
        "directory": "/tmp/wt", "session": "ses-SIM",
        "status": "closed", "commit": COMMIT, "pr": 1, "pr_repo": "owner/app",
        "pr_branch": "dev/SIM", "pr_head": "b".repeat(40), "por": "dev-test",
        "verified": "b".repeat(40),
        "cerrado-por": format!("integracion-en-main {}", "b".repeat(40)),
        "despliegue": {"estado": "sin_estado"},
    });
    let (_temporal, raiz, _base) = proyecto_datos(datos, ID_CIERRE, "paridad-cierre-py");
    let texto = escrito_ordenado(&raiz, ID_CIERRE);
    insta::assert_snapshot!(texto, @r###"
    {
      "base": "dddddddddddddddddddddddddddddddddddddddd",
      "branch": "dev/SIM",
      "cerrado-por": "integracion-en-main bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "despliegue": {
        "estado": "sin_estado"
      },
      "directory": "/tmp/wt",
      "gestion": "/tmp/gestion",
      "id": "RUST22-PARIDAD-CIERRE--PM-test--001",
      "por": "dev-test",
      "pr": 1,
      "pr_branch": "dev/SIM",
      "pr_head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "pr_repo": "owner/app",
      "project": "/tmp/app",
      "session": "ses-SIM",
      "status": "closed",
      "ticket": "SIM",
      "verified": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    }
    "###);
}

/// Descarte con motivo: snapshot capturado de Python sobre la misma base,
/// antes de tocar el proyector. `motivo` viaja intacto al recibo proyectado.
#[test]
fn descarte_con_motivo_igual_a_python() {
    let datos = json!({
        "id": ID_CIERRE, "ticket": "SIM", "branch": "dev/SIM",
        "base": "d".repeat(40), "project": "/tmp/app", "gestion": "/tmp/gestion",
        "directory": "/tmp/wt", "session": "ses-SIM",
        "status": "descartado", "commit": COMMIT, "pr": 1, "pr_repo": "owner/app",
        "pr_branch": "dev/SIM", "pr_head": "b".repeat(40), "por": "dev-test",
        "motivo": "PR #1 cerrada sin merge",
        "fecha": "2026-12-03T00:00:00+00:00",
    });
    let (_temporal, raiz, _base) = proyecto_datos(datos, ID_CIERRE, "paridad-descarte-py");
    let texto = escrito_ordenado(&raiz, ID_CIERRE);
    insta::assert_snapshot!(texto, @r###"
    {
      "base": "dddddddddddddddddddddddddddddddddddddddd",
      "branch": "dev/SIM",
      "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "directory": "/tmp/wt",
      "fecha": "2026-12-03T00:00:00+00:00",
      "gestion": "/tmp/gestion",
      "id": "RUST22-PARIDAD-CIERRE--PM-test--001",
      "motivo": "PR #1 cerrada sin merge",
      "por": "dev-test",
      "pr": 1,
      "pr_branch": "dev/SIM",
      "pr_head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "pr_repo": "owner/app",
      "project": "/tmp/app",
      "session": "ses-SIM",
      "status": "descartado",
      "ticket": "SIM"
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

/// RUST-25B: `request show` lee lo proyectado por el camino real (`recibos`).
#[test]
fn mostrar_devuelve_lo_proyectado() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-show-1");
    let id = valor(PedidoId::nuevo(ID));
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("delivered"),
        "{recibo:?}"
    );
    assert_eq!(
        recibo.get("id").and_then(Value::as_str),
        Some(ID),
        "{recibo:?}"
    );
}

/// RUST-25B: sin fila, el archivo vivo cubre lo nunca proyectado.
#[test]
fn mostrar_repliega_al_archivo_vivo() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let base = valor(conectar(&ruta_db(&raiz)));
    let id = valor(PedidoId::nuevo(ID));
    assert!(
        valor(mostrar_recibo(&base, &raiz, &id)).is_none(),
        "sin nada no hay recibo"
    );
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    valor(std::fs::write(
        raiz.join(".lanzar").join(format!("{ID}.delivery")),
        serde_json::to_string(&datos("encolado", "")).unwrap_or_default(),
    ));
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("encolado"),
        "{recibo:?}"
    );
}

/// RUST-25B: sin fila ni archivo, el puente responde vacío, no error.
#[test]
fn mostrar_desconocido_da_none() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let base = valor(conectar(&ruta_db(&raiz)));
    let id = valor(PedidoId::nuevo("NADIE--PM-test--999"));
    assert!(valor(mostrar_recibo(&base, &raiz, &id)).is_none());
}

/// RUST-25B: el repliegue también cubre el archivado.
#[test]
fn mostrar_repliega_al_archivado() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let base = valor(conectar(&ruta_db(&raiz)));
    let id = valor(PedidoId::nuevo(ID));
    let dir = raiz.join(".lanzar").join("archivo").join("2026-11");
    valor(std::fs::create_dir_all(&dir));
    valor(std::fs::write(
        dir.join(format!("{ID}.delivery")),
        serde_json::to_string(&datos("closed", "")).unwrap_or_default(),
    ));
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("closed"),
        "{recibo:?}"
    );
}

/// RUST-25B: the `.delivery` file wins over a lagging DB row.
#[test]
fn mostrar_prefiere_el_archivo() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-show-2");
    valor(std::fs::write(
        raiz.join(".lanzar").join(format!("{ID}.delivery")),
        serde_json::to_string(&datos("encolado", "")).unwrap_or_default(),
    ));
    let id = valor(PedidoId::nuevo(ID));
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("encolado"),
        "{recibo:?}"
    );
}

/// PANEL-RECIBOS-LOTE: the batch answers each id exactly as `mostrar_recibo`
/// does alone: live file, archived file (live wins), DB row, or nothing.
#[test]
fn mostrar_recibos_en_lote_igual_que_uno_a_uno() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-lote");
    let lanzar = raiz.join(".lanzar");
    let archivo = lanzar.join("archivo").join("2026-12");
    valor(std::fs::create_dir_all(&archivo));
    let escribir = |ruta: std::path::PathBuf, id: &str, status: &str| {
        let texto = json!({"id": id, "status": status}).to_string();
        valor(std::fs::write(ruta, texto));
    };
    escribir(
        archivo.join("T-ARCH--PM-x--1.delivery"),
        "T-ARCH--PM-x--1",
        "closed",
    );
    escribir(
        archivo.join("T-AMBOS--PM-x--1.delivery"),
        "T-AMBOS--PM-x--1",
        "closed",
    );
    escribir(
        lanzar.join("T-AMBOS--PM-x--1.delivery"),
        "T-AMBOS--PM-x--1",
        "delivered",
    );
    valor(std::fs::write(lanzar.join("T-ROTO--PM-x--1.delivery"), "{"));
    let nombres = [
        ID,
        "T-ARCH--PM-x--1",
        "T-AMBOS--PM-x--1",
        "T-ROTO--PM-x--1",
        "T-NADA--PM-x--1",
    ];
    let ids: Vec<PedidoId> = nombres.iter().map(|n| valor(PedidoId::nuevo(*n))).collect();
    let lote = valor(mostrar_recibos(Some(&base), &raiz, &ids));
    assert_eq!(lote.len(), nombres.len());
    for id in &ids {
        let solo = valor(mostrar_recibo(&base, &raiz, id));
        assert_eq!(lote.get(id.as_str()), Some(&solo), "{}", id.as_str());
    }
    let ambos = opcion(lote.get("T-AMBOS--PM-x--1").cloned().flatten());
    assert_eq!(
        ambos.get("status").and_then(Value::as_str),
        Some("delivered")
    );
    assert_eq!(lote.get("T-NADA--PM-x--1"), Some(&None));
}
