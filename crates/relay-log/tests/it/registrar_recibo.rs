//! RUST-22: la proyección del recibo.

use relay_core::ids::PedidoId;
use relay_log::{
    annotate_queued, conectar, mostrar_recibo, mostrar_recibos, mostrar_todos, proyectos_cola,
    queue_sustains, recibos_cerrados_con_ruta, recibos_con_ruta, recibos_de_pasada_con_ruta,
    recibos_vivos_con_ruta, registrar_recibo, registrar_recibo_con_quitar, ruta_db,
    show_deliveries, show_queue, Error,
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
    // R2: the live write lands one transition at a time, so the fixture
    // walks pending -> lanzado -> delivered -> closed instead of seeding
    // the final state in one write. Intermediate steps carry the launch
    // identity (ticket/branch/base/session/intento) and no PR fields; the
    // final step is the caller's document verbatim (snapshots unchanged).
    let objetivo = carga
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let ruta = carga
        .get("_ruta")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_default();
    let pasos: Vec<Value> = if objetivo == "descartado" || objetivo == "encolado" {
        vec![carga.clone()]
    } else {
        let cadena: &[&str] = match objetivo.as_str() {
            "lanzado" => &["pending", "lanzado"],
            "closed" => &["pending", "lanzado", "delivered", "closed"],
            _ => &["pending", "lanzado", "delivered"],
        };
        let ultimo = cadena.len() - 1;
        cadena
            .iter()
            .enumerate()
            .map(|(k, paso)| {
                if k == ultimo {
                    carga.clone()
                } else {
                    let mut doc = carga.clone();
                    let mapa = opcion(doc.as_object_mut());
                    mapa.insert("status".to_string(), Value::String((*paso).to_string()));
                    mapa.insert("_ruta".to_string(), Value::String(ruta.clone()));
                    mapa.entry("ticket".to_string())
                        .or_insert_with(|| Value::String(id_texto.to_string()));
                    mapa.entry("branch".to_string())
                        .or_insert_with(|| Value::String(format!("dev/{id_texto}")));
                    mapa.entry("session".to_string())
                        .or_insert_with(|| Value::String("ses-test".to_string()));
                    mapa.entry("intento".to_string())
                        .or_insert_with(|| Value::String("I-1".to_string()));
                    let commit = mapa
                        .get("commit")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let base_cha = if commit.len() == 40 {
                        commit
                    } else {
                        "e".repeat(40)
                    };
                    mapa.entry("base".to_string())
                        .or_insert_with(|| Value::String(base_cha));
                    mapa.remove("pr");
                    mapa.remove("pr_head");
                    doc
                }
            })
            .collect()
    };
    for (k, paso) in pasos.iter().enumerate() {
        // The final step is the caller's document verbatim (Python parity):
        // the identity an intermediate step carried and the final document
        // does not name leaves through the explicit removal, the one way a
        // live write drops a key.
        let ultimo = k + 1 == pasos.len() && pasos.len() > 1;
        if ultimo {
            let previo = opcion(pasos[k - 1].as_object());
            let actual = opcion(paso.as_object());
            let quitar: Vec<&str> = previo
                .keys()
                .filter(|c| !actual.contains_key(*c) && !c.starts_with('_'))
                .map(String::as_str)
                .collect();
            valor(registrar_recibo_con_quitar(
                &mut base,
                &raiz,
                &id,
                paso,
                &quitar,
                "2026-12-03T00:00:00Z",
                "dev-test",
                &format!("{origen}#{k}"),
            ));
        } else {
            valor(registrar_recibo(
                &mut base,
                &raiz,
                &id,
                paso,
                "2026-12-03T00:00:00Z",
                "dev-test",
                &format!("{origen}#{k}"),
            ));
        }
    }
    (temporal, raiz, base)
}

/// Projected receipt read back from the table, sorted like the Python
/// fixture (`json.dumps(..., sort_keys=True)`). Since the FUENTE-UNICA-R4
/// write cut the projector writes no file, so the `recibos` row is the
/// projection the snapshots pin (same content, new source).
fn proyectado_ordenado(base: &rusqlite::Connection, raiz: &std::path::Path, id: &str) -> String {
    let pid = valor(PedidoId::nuevo(id));
    let escrito = opcion(valor(mostrar_recibo(base, raiz, &pid)));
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
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "paridad-py-1");
    let texto = proyectado_ordenado(&base, &raiz, ID);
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
    let (_temporal, raiz, base) = proyecto_datos(datos, ID_CIERRE, "paridad-cierre-py");
    let texto = proyectado_ordenado(&base, &raiz, ID_CIERRE);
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
    let (_temporal, raiz, base) = proyecto_datos(datos, ID_CIERRE, "paridad-descarte-py");
    let texto = proyectado_ordenado(&base, &raiz, ID_CIERRE);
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

/// The bridge `_ruta` still decides the stored suffix, but no file lands
/// there any more (FUENTE-UNICA-R4): the row keeps `.delivery` and the
/// table answers the receipt.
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
    valor(registrar_recibo(
        &mut base,
        &raiz,
        &id,
        &carga,
        "2026-12-03T00:00:00Z",
        "dev-test",
        "puente-ruta",
    ));
    assert!(!ruta.exists(), "the write cut writes no compat file");
    let sufijo: String = valor(base.query_row(
        "SELECT sufijo FROM recibos WHERE id = ?1",
        [ID],
        |fila| fila.get(0),
    ));
    assert_eq!(sufijo, ".delivery");
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("encolado"),
        "{recibo:?}"
    );
}

/// A manual close without PR still projects: the typed table does not block
/// the receipt row (and, since R4, no file is written for it either).
#[test]
fn cierra_sin_pr_no_bloquea_la_vista() {
    let (_temporal, raiz, base) = proyecto("closed", COMMIT, "cierre-manual");
    let ruta = raiz.join(".lanzar").join(format!("{ID}.delivery"));
    assert!(!ruta.exists(), "no compat file since the write cut");
    let id = valor(PedidoId::nuevo(ID));
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("closed"),
        "{recibo:?}"
    );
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

/// FUENTE-UNICA-R4: without a row there is no receipt, even when a legacy
/// live file sits there (the per-id file fallback died with the write cut;
/// the importer backfills legacy files into the table instead).
#[test]
fn mostrar_without_row_answers_none_even_with_a_live_file() {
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
    assert!(
        valor(mostrar_recibo(&base, &raiz, &id)).is_none(),
        "a live file without a row no longer answers"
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

/// FUENTE-UNICA-R4: the archived fallback died too: an archived legacy
/// file without a row answers `None` per-id (the enumerations inside
/// relay-log still surface it until the importer backfills it).
#[test]
fn mostrar_without_row_answers_none_even_with_an_archived_file() {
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
    assert!(
        valor(mostrar_recibo(&base, &raiz, &id)).is_none(),
        "an archived file without a row no longer answers per-id"
    );
}

/// FUENTE-UNICA-R1 (M-2537, supersedes the old file-wins rule): the table
/// row wins over the file. FUENTE-UNICA-R4: the file is not consulted at
/// all any more, so drift on disk cannot shadow the row either.
#[test]
fn mostrar_prefiere_la_tabla() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-show-2");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    valor(std::fs::write(
        raiz.join(".lanzar").join(format!("{ID}.delivery")),
        serde_json::to_string(&datos("encolado", "")).unwrap_or_default(),
    ));
    let id = valor(PedidoId::nuevo(ID));
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("delivered"),
        "{recibo:?}"
    );
}

/// PANEL-RECIBOS-LOTE: the batch answers the row first and fills file gaps
/// (live, then archived). FUENTE-UNICA-S2 item 4b (one semantic): the
/// batch is table-only like the singular read, so batch and singular
/// agree for every id; legacy files answer only after the importer has
/// backfilled them into the table (run once below).
#[test]
fn mostrar_recibos_batch_matches_singular_table_only() {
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
    // Row-backed id: batch and singular agree.
    let solo_id = valor(mostrar_recibo(&base, &raiz, &ids[0]));
    assert_eq!(lote.get(ID), Some(&solo_id));
    let proyectado = opcion(lote.get(ID).cloned().flatten());
    assert_eq!(
        proyectado.get("status").and_then(Value::as_str),
        Some("delivered")
    );
    // Gap ids: both reads answer `None` from the table alone (the file
    // fallback died with S2 item 4b); batch and singular agree.
    for nombre in ["T-AMBOS--PM-x--1", "T-ARCH--PM-x--1"] {
        assert_eq!(
            lote.get(nombre),
            Some(&None),
            "{nombre}: batch stays table-only"
        );
        let pid = valor(PedidoId::nuevo(nombre));
        assert!(
            valor(mostrar_recibo(&base, &raiz, &pid)).is_none(),
            "{nombre}: singular stays table-only"
        );
    }
    assert_eq!(lote.get("T-ROTO--PM-x--1"), Some(&None));
    assert_eq!(lote.get("T-NADA--PM-x--1"), Some(&None));
    // The importer run once backfills the legacy files into the table;
    // from then on the same batch answers them, still batch == singular.
    let mut base = base;
    valor(relay_log::importar(&mut base, &raiz));
    let lote = valor(mostrar_recibos(Some(&base), &raiz, &ids));
    let ambos = opcion(lote.get("T-AMBOS--PM-x--1").cloned().flatten());
    assert_eq!(
        ambos.get("status").and_then(Value::as_str),
        Some("delivered"),
        "live file wins after import"
    );
    let arch = opcion(lote.get("T-ARCH--PM-x--1").cloned().flatten());
    assert_eq!(arch.get("status").and_then(Value::as_str), Some("closed"));
    for nombre in nombres {
        let pid = valor(PedidoId::nuevo(nombre));
        assert_eq!(
            lote.get(nombre).cloned().flatten(),
            valor(mostrar_recibo(&base, &raiz, &pid)),
            "{nombre}: batch == singular after import"
        );
    }
}

/// FUENTE-UNICA-R1: `mostrar_todos` answers every id from the table first
/// and fills the gaps (never-imported files) from the walk, like the old
/// batch readers did.
#[test]
fn mostrar_todos_table_first_with_file_gaps() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-todos");
    let lanzar = raiz.join(".lanzar");
    let archivo = lanzar.join("archivo");
    valor(std::fs::create_dir_all(&archivo));
    let escribir = |ruta: std::path::PathBuf, texto: &str| {
        valor(std::fs::write(ruta, texto));
    };
    escribir(
        archivo.join("T-ARCH--PM-x--1.delivery"),
        &json!({"id": "T-ARCH--PM-x--1", "status": "closed"}).to_string(),
    );
    escribir(
        lanzar.join("T-LIVE--PM-x--1.delivery"),
        &json!({"id": "T-LIVE--PM-x--1", "status": "en_gate"}).to_string(),
    );
    escribir(
        archivo.join("T-AMBOS--PM-x--1.delivery"),
        &json!({"id": "T-AMBOS--PM-x--1", "status": "closed"}).to_string(),
    );
    escribir(
        lanzar.join("T-AMBOS--PM-x--1.delivery"),
        &json!({"id": "T-AMBOS--PM-x--1", "status": "delivered"}).to_string(),
    );
    valor(std::fs::write(lanzar.join("T-ROTO--PM-x--1.delivery"), "{"));
    let todos = valor(mostrar_todos(Some(&base), &raiz));
    let estado = |id: &str| {
        todos
            .get(id)
            .and_then(|v| v.get("status"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(estado(ID), "delivered", "the row answers");
    assert_eq!(estado("T-ARCH--PM-x--1"), "closed", "archived gap answers");
    assert_eq!(estado("T-LIVE--PM-x--1"), "en_gate", "live gap answers");
    assert_eq!(
        estado("T-AMBOS--PM-x--1"),
        "closed",
        "gap ids keep the old last-wins walk"
    );
    assert!(!todos.contains_key("T-ROTO--PM-x--1"), "unreadable out");
    assert!(!todos.contains_key("T-NADA--PM-x--1"), "unknown out");
}

/// FUENTE-UNICA-R1: without a base only the files answer (fresh inboxes and
/// file-only fixtures keep the old set).
#[test]
fn mostrar_todos_without_base_answers_files() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    let archivo = lanzar.join("archivo");
    valor(std::fs::create_dir_all(&archivo));
    valor(std::fs::write(
        lanzar.join("T-LIVE--PM-x--1.delivery"),
        json!({"id": "T-LIVE--PM-x--1", "status": "en_gate"}).to_string(),
    ));
    valor(std::fs::write(
        archivo.join("T-OLD--PM-x--1.delivery"),
        json!({"id": "T-OLD--PM-x--1", "status": "closed"}).to_string(),
    ));
    let todos = valor(mostrar_todos(None, &raiz));
    assert_eq!(todos.len(), 2, "{todos:?}");
    assert_eq!(
        todos
            .get("T-LIVE--PM-x--1")
            .and_then(|v| v.get("status"))
            .and_then(Value::as_str),
        Some("en_gate")
    );
    assert_eq!(
        todos
            .get("T-OLD--PM-x--1")
            .and_then(|v| v.get("status"))
            .and_then(Value::as_str),
        Some("closed")
    );
}

/// `1e999` passes the generated columns; `serde_json` rejects it.
fn insertar_recibo_roto(base: &rusqlite::Connection) {
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('C-3', '{\"id\":\"C-3\",\"status\":1e999}', 'h', '.delivery', '2026-12-05T00:00:00Z')",
        [],
    ));
}

/// The table row answers; a non-JSON row stays `Error::Json`.
#[test]
fn mostrar_todos_invalid_json_row_is_json_error() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-roto");
    assert!(valor(mostrar_todos(Some(&base), &raiz)).contains_key(ID));
    insertar_recibo_roto(&base);
    assert!(
        matches!(mostrar_todos(Some(&base), &raiz), Err(Error::Json { .. })),
        "invalid JSON row must stay Error::Json"
    );
}

/// Valid rows answer sorted by path; a non-JSON row stays `Error::Json`.
#[test]
fn recibos_con_ruta_invalid_json_row_is_json_error() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-rutas");
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('A-0', '{\"id\":\"A-0\",\"status\":\"closed\"}', 'h', '.delivery', '2026-12-05T00:00:00Z')",
        [],
    ));
    let filas = valor(recibos_con_ruta(Some(&base), &raiz));
    assert_eq!(
        filas
            .iter()
            .map(|(id, _, _)| id.as_str())
            .collect::<Vec<_>>(),
        vec!["A-0", ID]
    );
    insertar_recibo_roto(&base);
    assert!(
        matches!(
            recibos_con_ruta(Some(&base), &raiz),
            Err(Error::Json { .. })
        ),
        "invalid JSON row must stay Error::Json"
    );
}

/// FUENTE-UNICA-R1: the queue-side walk behind `recursos projects` lists the
/// `project` of every top-level `.lanzar/*.json`, sorted and deduplicated.
/// Queue stages (`.json.claim`), deliveries and unreadable files never count.
#[test]
fn proyectos_cola_lists_queue_projects_sorted() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let escribir = |nombre: &str, texto: &str| {
        valor(std::fs::write(lanzar.join(nombre), texto));
    };
    escribir("b.json", &json!({"id": "b", "project": "/p/b"}).to_string());
    escribir("a.json", &json!({"id": "a", "project": "/p/a"}).to_string());
    escribir(
        "otro.json",
        &json!({"id": "otro", "project": "/p/b"}).to_string(),
    );
    escribir(
        "c.json.claim",
        &json!({"id": "c", "project": "/p/c"}).to_string(),
    );
    escribir(
        "d.delivery",
        &json!({"id": "d", "project": "/p/d"}).to_string(),
    );
    escribir("roto.json", "{");
    escribir("sin.json", &json!({"id": "sin"}).to_string());
    assert_eq!(proyectos_cola(&raiz), vec!["/p/a", "/p/b"]);
    assert!(proyectos_cola(&temporal.path().join("nada")).is_empty());
}

/// FUENTE-UNICA-R3: `show_queue` unions table queue rows with live queue
/// files by id. A row tracking the same file supplies the document; a
/// suffix-lagged row keeps the file's stage and document; a row without a
/// file answers at its canonical path; `.delivery` rows and files never
/// enter. Without a base only the files answer.
#[test]
fn show_queue_unions_rows_and_files_by_id() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let base = valor(conectar(&ruta_db(&raiz)));
    let insertar = |id: &str, sufijo: &str, sesion: &str| {
        valor(base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', ?3, '2026-12-05T00:00:00Z')",
            rusqlite::params![
                id,
                json!({"id": id, "session": sesion}).to_string(),
                sufijo
            ],
        ));
    };
    // Same file as its row: the row document wins over the drifted file.
    insertar("Q1", ".json.claim", "ses_base");
    valor(std::fs::write(
        lanzar.join("Q1.json.claim"),
        json!({"id": "Q1", "session": "ses_file"}).to_string(),
    ));
    // Row suffix lagged behind the rename: the live file is the stage.
    insertar("Q2", ".json", "ses_stale_row");
    valor(std::fs::write(
        lanzar.join("Q2.json.claim"),
        json!({"id": "Q2", "session": "ses_live_file"}).to_string(),
    ));
    // Row without a file.
    insertar("Q3", ".json.blocked", "ses_row_only");
    // Delivery rows and files never enter the queue.
    insertar("D1", ".delivery", "ses_delivery");
    valor(std::fs::write(
        lanzar.join("D2.delivery"),
        json!({"id": "D2"}).to_string(),
    ));
    // File without a row.
    valor(std::fs::write(
        lanzar.join("Q4.json"),
        json!({"id": "Q4", "session": "ses_gap"}).to_string(),
    ));
    // The launcher's retry state is no request, with or without the row an
    // older binary wrote for it.
    insertar("reintento", ".json", "ses_state");
    valor(std::fs::write(
        lanzar.join(relay_log::proyectar_recibo::RETRY_STATE),
        json!({"espera_s": 600.0}).to_string(),
    ));

    let cola = show_queue(Some(&base), &raiz);
    let nombres: Vec<&str> = cola.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        nombres,
        vec![
            "Q1.json.claim",
            "Q2.json.claim",
            "Q3.json.blocked",
            "Q4.json"
        ]
    );
    let sesion = |nombre: &str| {
        cola.iter()
            .find(|e| e.name == nombre)
            .and_then(|e| e.data.get("session"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    assert_eq!(sesion("Q1.json.claim").as_deref(), Some("ses_base"));
    assert_eq!(sesion("Q2.json.claim").as_deref(), Some("ses_live_file"));
    assert_eq!(sesion("Q3.json.blocked").as_deref(), Some("ses_row_only"));
    assert_eq!(sesion("Q4.json").as_deref(), Some("ses_gap"));
    let por_nombre = |nombre: &str| cola.iter().find(|e| e.name == nombre);
    assert_eq!(
        opcion(por_nombre("Q3.json.blocked")).ts,
        "2026-12-05T00:00:00Z"
    );
    assert!(opcion(por_nombre("Q1.json.claim")).path.is_file());

    // Without a base only the files answer (fresh inbox / file fixtures).
    let sin_base = show_queue(None, &raiz);
    let nombres: Vec<&str> = sin_base.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(nombres, vec!["Q1.json.claim", "Q2.json.claim", "Q4.json"]);
}

/// FUENTE-UNICA-R3: `show_deliveries` answers every `.delivery` id once:
/// the table row first, then the live file, then the archived one (the
/// per-id answer of `mostrar_recibo`), with duplicates collapsed.
#[test]
fn show_deliveries_deduplicates_table_first() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    let archivo = lanzar.join("archivo").join("2026");
    valor(std::fs::create_dir_all(&archivo));
    let base = valor(conectar(&ruta_db(&raiz)));
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('D-ROW', ?1, 'h', '.delivery', '2026-12-05T00:00:00Z')",
        [json!({"id": "D-ROW", "status": "closed", "origen": "tabla"}).to_string()],
    ));
    valor(std::fs::write(
        lanzar.join("D-ROW.delivery"),
        json!({"id": "D-ROW", "status": "delivered", "origen": "archivo_vivo"}).to_string(),
    ));
    valor(std::fs::write(
        lanzar.join("D-BOTH.delivery"),
        json!({"id": "D-BOTH", "origen": "vivo"}).to_string(),
    ));
    valor(std::fs::write(
        archivo.join("D-BOTH.delivery"),
        json!({"id": "D-BOTH", "origen": "archivado"}).to_string(),
    ));
    valor(std::fs::write(
        archivo.join("D-OLD.delivery"),
        json!({"id": "D-OLD", "origen": "archivado"}).to_string(),
    ));

    let entregas = show_deliveries(Some(&base), &raiz);
    let ids: Vec<&str> = entregas.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, vec!["D-BOTH", "D-OLD", "D-ROW"], "each id once");
    let origen = |id: &str| {
        entregas
            .iter()
            .find(|(i, _)| i == id)
            .and_then(|(_, d)| d.get("origen"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    assert_eq!(origen("D-ROW").as_deref(), Some("tabla"), "row wins drift");
    assert_eq!(
        origen("D-BOTH").as_deref(),
        Some("vivo"),
        "live wins archived"
    );
    assert_eq!(origen("D-OLD").as_deref(), Some("archivado"));

    // Without a base the drifted live file answers for D-ROW.
    let sin_base = show_deliveries(None, &raiz);
    assert_eq!(sin_base.len(), 3, "{sin_base:?}");
    let origen_vivo = sin_base
        .iter()
        .find(|(i, _)| i == "D-ROW")
        .and_then(|(_, d)| d.get("origen"))
        .and_then(Value::as_str);
    assert_eq!(origen_vivo, Some("archivo_vivo"));
}

/// FUENTE-UNICA-R3: `queue_sustains` ORs the row suffix with live-file
/// existence; a discarded stage sustains nothing in either source.
#[test]
fn queue_sustains_reads_suffix_and_existence() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let base = valor(conectar(&ruta_db(&raiz)));
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('R1', '{}', 'h', '.json.claim', '2026-12-05T00:00:00Z')",
        [],
    ));
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('R2', '{}', 'h', '.delivery', '2026-12-05T00:00:00Z')",
        [],
    ));
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('R3', '{}', 'h', '.json.discarded', '2026-12-05T00:00:00Z')",
        [],
    ));
    valor(std::fs::write(
        lanzar.join("F1.json.blocked"),
        json!({"id": "F1"}).to_string(),
    ));
    valor(std::fs::write(lanzar.join("F2.json"), "{roto"));
    valor(std::fs::write(
        lanzar.join("F3.json.discarded"),
        json!({"id": "F3"}).to_string(),
    ));

    assert!(
        queue_sustains(Some(&base), &raiz, "R1"),
        "row at claim stage"
    );
    assert!(!queue_sustains(Some(&base), &raiz, "R2"), "row delivered");
    assert!(!queue_sustains(Some(&base), &raiz, "R3"), "row discarded");
    assert!(
        queue_sustains(Some(&base), &raiz, "F1"),
        "live blocked file"
    );
    assert!(
        queue_sustains(Some(&base), &raiz, "F2"),
        "unreadable file still sustains"
    );
    assert!(!queue_sustains(Some(&base), &raiz, "F3"), "discarded file");
    assert!(!queue_sustains(Some(&base), &raiz, "none"));
    assert!(!queue_sustains(None, &raiz, "R1"), "no base, no file");
    assert!(queue_sustains(None, &raiz, "F1"), "no base, live file");
}

/// FUENTE-UNICA-R4 write cut + CONS-MAQUINA, pinned directly: projecting
/// creates no file under `.lanzar` at all, while the typed domain events
/// and the `recibos` row land and answer the read — and no historical
/// `recibo.escrito` row is emitted any more. Reintroducing either the
/// compat write or the mirror event breaks this test.
#[test]
fn projected_receipt_writes_no_file() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "r4-corte");
    assert!(!raiz.join(".lanzar").exists(), "no .lanzar tree created");
    let id = valor(PedidoId::nuevo(ID));
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("delivered"),
        "{recibo:?}"
    );
    let tipos: Vec<String> = {
        let mut consulta =
            valor(base.prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id"));
        let filas = valor(consulta.query_map([ID], |fila| fila.get::<_, String>(0)));
        filas.map(valor).collect()
    };
    assert_eq!(tipos, ["Lanzado", "Arrancado", "Entregado"]);
    let espejo: i64 = valor(base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND tipo = 'recibo.escrito'",
        [ID],
        |fila| fila.get(0),
    ));
    assert_eq!(espejo, 0, "recibo.escrito is no longer emitted");
}

/// VIGIA-SIN-FALSO-CAIDO: a delivery landing on a Caido receipt with the
/// pedido's commit projects Entregado through its own event — no work lost,
/// no relaunch. The green gate of an attempt the sweep already buried still
/// records its delivery.
#[test]
fn a_delivery_over_a_caido_receipt_with_the_pedido_commit_lands_entregado() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let mut base = valor(conectar(&ruta_db(&raiz)));
    let id_txt = "VIGIA-CAIDO--PM-test--001";
    let id = valor(PedidoId::nuevo(id_txt));
    let base_sha = "e".repeat(40);
    let commit = "f".repeat(40);
    let write = |base: &mut rusqlite::Connection, status: &str, n: i64| {
        let datos = serde_json::json!({
            "id": id_txt, "ticket": "VIGIA-CAIDO", "branch": format!("dev/{id_txt}"),
            "base": base_sha, "intento": "I-1", "session": "ses-1",
            "commit": commit, "por": "dev-test", "status": status,
            "motivo": "atascado: lanzado sin dev 600s",
        });
        registrar_recibo(
            base,
            &raiz,
            &id,
            &datos,
            "2026-12-15T00:00:00Z",
            "dev-test",
            &format!("vigia-caido#{n}"),
        )
    };
    valor(write(&mut base, "pending", 0));
    valor(write(&mut base, "lanzado", 1));
    valor(write(&mut base, "sin_entrega", 2));
    // The delivery lands with the pedido's commit: Caido -> Entregado.
    let entrega = serde_json::json!({
        "id": id_txt, "ticket": "VIGIA-CAIDO", "branch": format!("dev/{id_txt}"),
        "base": base_sha, "intento": "I-1", "session": "ses-1",
        "commit": commit, "por": "gate-cola", "status": "delivered",
    });
    valor(registrar_recibo(
        &mut base,
        &raiz,
        &id,
        &entrega,
        "2026-12-15T01:00:00Z",
        "gate-cola",
        "vigia-caido#3",
    ));
    let tipos: Vec<String> = {
        let mut consulta =
            valor(base.prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id"));
        let filas = valor(consulta.query_map([id_txt], |fila| fila.get::<_, String>(0)));
        filas.map(valor).collect()
    };
    assert_eq!(tipos, ["Lanzado", "Arrancado", "Caido", "Entregado"]);
    let vigente = opcion(valor(relay_log::proyeccion::leer(&base, &id)));
    assert_eq!(vigente.estado().nombre(), "Entregado");
    let recibo = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(
        recibo.get("status").and_then(Value::as_str),
        Some("delivered"),
        "{recibo:?}"
    );
}

/// LANZAMIENTO-SIN-DEV: the adapter's cause rides the receipt as data and
/// lands in the `Caido` event; a legacy receipt without it keeps `None`.
#[test]
fn the_caido_event_carries_the_adapter_cause_as_data() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let mut base = valor(conectar(&ruta_db(&raiz)));
    let id_txt = "SIN-DEV--PM-test--001";
    let id = valor(PedidoId::nuevo(id_txt));
    for (n, (estado, causa)) in [
        ("pending", None),
        ("lanzado", None),
        ("sin_entrega", Some("servicio_caido")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut doc = json!({
            "id": id_txt, "ticket": "SIN-DEV", "branch": format!("dev/{id_txt}"),
            "base": COMMIT, "intento": "I-1", "session": "ses-1", "status": estado,
            "motivo": "sin sesion", "por": "test",
        });
        if let Some(causa) = causa {
            doc["causa"] = json!(causa);
        }
        valor(registrar_recibo(
            &mut base,
            &raiz,
            &id,
            &doc,
            "2026-12-19T00:00:00Z",
            "test",
            &format!("sin-dev#{n}"),
        ));
    }
    let datos: String = valor(base.query_row(
        "SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = 'Caido'",
        [id_txt],
        |fila| fila.get(0),
    ));
    let evento: Value = valor(serde_json::from_str(&datos));
    assert_eq!(evento["Caido"]["causa"], "servicio_caido", "{evento}");
}

/// A typed `Descartado` (`relay request transition`) reexpresses the row:
/// before, the event landed and the row kept `sin_entrega`, so the
/// reconciler re-decided the receipt every pass (2026-12-16, mcview).
#[test]
fn descartado_tipado_reexpresa_el_recibo() {
    const CAIDO: &str = "RUST22-CAIDO--PM-test--001";
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let mut base = valor(conectar(&ruta_db(&raiz)));
    let id = valor(PedidoId::nuevo(CAIDO));
    let ruta = raiz.join(".lanzar").join(format!("{CAIDO}.delivery"));
    for (n, estado) in ["pending", "lanzado", "sin_entrega"]
        .into_iter()
        .enumerate()
    {
        let doc = json!({
            "id": CAIDO, "ticket": "RUST22-CAIDO", "branch": format!("dev/{CAIDO}"),
            "base": COMMIT, "intento": "I-1", "session": "ses-1", "status": estado, "motivo": "atascado",
            "por": "test", "_ruta": ruta.to_string_lossy(),
        });
        valor(registrar_recibo(
            &mut base,
            &raiz,
            &id,
            &doc,
            "2026-12-16T00:00:00Z",
            "test",
            &format!("c-{n}"),
        ));
    }
    let evento = relay_core::evento::Evento::Descartado {
        pedido: id.clone(),
        motivo: "superseded por otro pedido".to_string(),
        actor: valor(relay_core::evento::Actor::nuevo("PM-test")),
        en: valor(relay_core::evento::Instante::nuevo("2026-12-16T00:01:00Z")),
    };
    valor(relay_log::registrar(
        &mut base,
        &evento,
        "relay-cli-test",
        None,
    ));
    let fila = opcion(valor(mostrar_recibo(&base, &raiz, &id)));
    assert_eq!(fila["status"], json!("descartado"), "{fila}");
}

/// KERNEL-PASADA-ACOTADA point 1: the live pass keeps a pedido that only
/// exists as a file (written after the last import) and drops a terminal
/// one, reading the file-only ids one by one.
#[test]
fn recibos_vivos_con_ruta_keeps_file_only_live_receipt() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-vivos");
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let fila = json!({"id": "C-1", "status": "closed"}).to_string();
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', ?3, '2026-12-05T00:00:00Z')",
        rusqlite::params!["C-1", fila, ".delivery"],
    ));
    // The row is terminal: its leftover file must not resurrect it.
    valor(std::fs::write(
        lanzar.join("C-1.delivery"),
        "{\"id\":\"C-1\",\"status\":\"delivered\"}",
    ));
    valor(std::fs::write(
        lanzar.join("E-1.delivery"),
        "{\"id\":\"E-1\",\"status\":\"delivered\"}",
    ));
    valor(std::fs::write(
        lanzar.join("F-1.delivery"),
        "{\"id\":\"F-1\",\"status\":\"closed\"}",
    ));
    let vivas: Vec<String> = valor(recibos_vivos_con_ruta(Some(&base), &raiz))
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    assert!(
        vivas.contains(&"E-1".to_string()),
        "file-only live receipt is kept: {vivas:?}"
    );
    assert!(
        !vivas.contains(&"F-1".to_string()),
        "file-only terminal stays out"
    );
    assert!(
        !vivas.contains(&"C-1".to_string()),
        "terminal row stays out"
    );
}

/// The pass groups by ticket: a receipt without one gets it from the id
/// prefix, like every root-based enumeration.
#[test]
fn recibos_vivos_con_ruta_grafts_the_ticket() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-graft");
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let suelto = "OTRO-TICKET--PM-test--002";
    valor(std::fs::write(
        lanzar.join(format!("{suelto}.delivery")),
        json!({"id": suelto, "status": "delivered"}).to_string(),
    ));
    let vivas = valor(recibos_vivos_con_ruta(Some(&base), &raiz));
    let fila = opcion(vivas.iter().find(|(id, _, _)| id == ID));
    assert_eq!(fila.2["ticket"], "RUST22-PARIDAD");
    let otra = opcion(vivas.iter().find(|(id, _, _)| id == suelto));
    assert_eq!(otra.2["ticket"], "OTRO-TICKET");
}

/// The sweep reads the closed receipts the pass leaves out, row or file.
#[test]
fn recibos_cerrados_con_ruta_answers_the_closed_rows() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-cerrados");
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let fila = json!({"id": "C-2", "status": "closed", "pr": 4}).to_string();
    valor(base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', ?3, '2026-12-05T00:00:00Z')",
        rusqlite::params!["C-2", fila, ".delivery"],
    ));
    valor(std::fs::write(
        lanzar.join("C-3.delivery"),
        json!({"id": "C-3", "status": "cerrado", "pr": 5}).to_string(),
    ));
    let cerrados: Vec<String> = valor(recibos_cerrados_con_ruta(Some(&base), &raiz))
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    assert_eq!(cerrados, vec!["C-2".to_string(), "C-3".to_string()]);
}

/// The pass keeps a superseded receipt that still carries its pointer (the
/// single closer needs it) and still drops a final one without it.
#[test]
fn recibos_de_pasada_con_ruta_keeps_superseded_with_pointer() {
    let (_temporal, raiz, base) = proyecto("delivered", COMMIT, "origen-pasada");
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    for (id, fila) in [
        (
            "S-1",
            json!({"id": "S-1", "status": "superseded", "superseded_by": "S-2", "pr": 4}),
        ),
        ("S-2", json!({"id": "S-2", "status": "delivered"})),
        ("C-1", json!({"id": "C-1", "status": "closed", "pr": 5})),
    ] {
        valor(base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', ?3, '2026-12-05T00:00:00Z')",
            rusqlite::params![id, fila.to_string(), ".delivery"],
        ));
    }
    let ids: Vec<String> = valor(recibos_de_pasada_con_ruta(Some(&base), &raiz))
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    assert!(
        ids.contains(&"S-1".to_string()),
        "superseded with pointer stays: {ids:?}"
    );
    assert!(ids.contains(&"S-2".to_string()), "delivered stays: {ids:?}");
    assert!(
        !ids.contains(&"C-1".to_string()),
        "closed without pointer stays out: {ids:?}"
    );
}

fn escribir(ruta: &std::path::Path, bytes: &[u8]) {
    valor(std::fs::write(ruta, bytes));
}

fn cola_marcada(n: usize) -> Vec<u8> {
    let mut v = vec![b'a'; n - 8];
    v.extend_from_slice(b"FINALTAG");
    v
}

/// The writer's own names (`relay-harness::arrancar`, `lanzador::real`),
/// never a literal: `<id>.out` and its stderr `<id>.err`.
fn logs(lanzar: &std::path::Path, id: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let out = relay_core::logs_dev::ruta_out(lanzar, id);
    let err = relay_core::logs_dev::ruta_err(&out);
    (out, err)
}

/// A discarded request keeps the tail of the stderr log the writer really
/// creates. Reading `<id>.out.err` as the error log would truncate an empty
/// file and delete the real `<id>.err`, so this fails as an assertion.
#[test]
fn discarded_keeps_the_err_tail_of_the_name_the_writer_uses() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let (out, err) = logs(&lanzar, "C-7");
    escribir(&out, b"out");
    escribir(&err, &cola_marcada(200 * 1024));
    relay_log::retencion::retener_logs(&raiz, "C-7", "discarded");
    assert!(!out.exists(), ".out must be gone");
    assert!(err.exists(), "the err tail must survive a discard");
    let cola = std::fs::read(&err).unwrap_or_default();
    assert_eq!(cola.len(), relay_log::retencion::COLA_ERR_MAX as usize);
    assert!(cola.ends_with(b"FINALTAG"), "the tail is the last bytes");
}

#[test]
fn terminal_receipt_drops_dev_logs_and_keeps_err_tail_on_error() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let mut base = valor(conectar(&ruta_db(&raiz)));
    // Discarded with a crashed session: `.out` goes, `.err` shrinks to 64 KB.
    let (out, err) = logs(&lanzar, ID);
    escribir(&out, &[b'o'; 4096]);
    escribir(&err, &cola_marcada(200 * 1024));
    let id = valor(PedidoId::nuevo(ID));
    let ruta = lanzar.join(format!("{ID}.json.discarded"));
    let carga = json!({"id": ID, "status": "descartado", "por": "dev-test",
        "_ruta": ruta.to_string_lossy()});
    valor(registrar_recibo(
        &mut base,
        &raiz,
        &id,
        &carga,
        "2026-12-16T00:00:00Z",
        "dev-test",
        "origen-retencion",
    ));
    assert!(!out.exists(), ".out must be gone");
    assert!(err.exists(), "the err tail must survive a discard");
    let cola = std::fs::read(&err).unwrap_or_default();
    assert_eq!(cola.len(), relay_log::retencion::COLA_ERR_MAX as usize);
    assert!(cola.ends_with(b"FINALTAG"), "the tail is the last bytes");

    // Closed (clean end): nothing of the logs stays.
    let (out, err) = logs(&lanzar, "B-9");
    escribir(&out, b"x");
    escribir(&err, b"y");
    relay_log::retencion::retener_logs(&raiz, "B-9", "closed");
    assert!(!out.exists());
    assert!(!err.exists());

    // A live request keeps its logs.
    let (out, err) = logs(&lanzar, "V-1");
    escribir(&out, b"x");
    escribir(&err, b"y");
    relay_log::retencion::retener_logs(&raiz, "V-1", "lanzado");
    assert!(out.exists());
    assert!(err.exists());
}

#[test]
fn schema_migration_applies_retention_once_to_existing_terminals() {
    let temporal = valor(tempdir());
    let raiz = temporal.path().to_path_buf();
    let lanzar = raiz.join(".lanzar");
    valor(std::fs::create_dir_all(&lanzar));
    let base = valor(conectar(&ruta_db(&raiz)));
    for (id, estado) in [("T-1", "closed"), ("T-2", "discarded"), ("L-1", "lanzado")] {
        valor(base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.json', '2026-12-05T00:00:00Z')",
            rusqlite::params![id, json!({"id": id, "status": estado}).to_string()],
        ));
        let (out, err) = logs(&lanzar, id);
        escribir(&out, b"salida");
        escribir(&err, &cola_marcada(100 * 1024));
    }
    valor(base.pragma_update(None, "user_version", 8));
    drop(base);
    let otra = valor(conectar(&ruta_db(&raiz)));
    let (t1_out, t1_err) = logs(&lanzar, "T-1");
    let (t2_out, t2_err) = logs(&lanzar, "T-2");
    let (l1_out, _) = logs(&lanzar, "L-1");
    assert!(!t1_out.exists());
    assert!(!t1_err.exists());
    assert!(!t2_out.exists());
    assert_eq!(
        valor(std::fs::metadata(&t2_err)).len(),
        relay_log::retencion::COLA_ERR_MAX
    );
    assert!(l1_out.exists(), "live request untouched");
    // Second connection: version is current, the migration does not run again.
    escribir(&t1_out, b"nuevo");
    drop(otra);
    let _tercera = valor(conectar(&ruta_db(&raiz)));
    assert!(t1_out.exists(), "migration runs only once");
}

/// A queue note reaches an order still waiting, and never one that moved
/// on: `relay inbox lanzar` publishes the order before it marks it, so
/// another process may stop it in between. Rewriting the receipt read
/// before that rolled the order back to `Encolado`.
#[test]
fn a_queue_note_never_rolls_back_an_order_that_moved_on() {
    let temporal = valor(tempdir());
    let raiz = temporal.path();
    let mut base = valor(conectar(&ruta_db(raiz)));
    let id = valor(PedidoId::nuevo("T-1--20261231130909-1"));
    let queued = json!({"id": id.as_str(), "ticket": "T-1", "status": "encolado",
        "branch": "dev/T-1", "base": COMMIT, "intento": "I-1"});
    let write = |base: &mut rusqlite::Connection, doc: &Value, n: u32| {
        valor(registrar_recibo(
            base,
            raiz,
            &id,
            doc,
            "2026-12-31T13:09:09Z",
            "test",
            &format!("test/{n}"),
        ))
    };
    write(&mut base, &queued, 1);

    assert!(valor(annotate_queued(
        &mut base,
        &id,
        "nota",
        &json!("sin motor")
    )));
    let marked = opcion(valor(mostrar_recibo(&base, raiz, &id)));
    assert_eq!(marked["nota"], "sin motor");
    assert_eq!(marked["status"], "encolado");
    assert_eq!(marked["ticket"], "T-1", "the other keys stay");

    write(
        &mut base,
        &json!({"status": "descartado", "motivo": "otro proceso"}),
        2,
    );
    let row = |base: &rusqlite::Connection| -> (String, String, String) {
        valor(base.query_row(
            "SELECT datos, huella, sufijo FROM recibos WHERE id = ?1",
            [id.as_str()],
            |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)),
        ))
    };
    let state = |base: &rusqlite::Connection| {
        opcion(valor(relay_log::proyeccion::leer(base, &id)))
            .estado()
            .nombre()
            .to_string()
    };
    let (before, state_before) = (row(&base), state(&base));
    assert!(!valor(annotate_queued(
        &mut base,
        &id,
        "nota",
        &json!("tarde")
    )));
    assert_eq!(row(&base), before, "the receipt is left as it was");
    assert_eq!(state(&base), state_before);
    assert_eq!(state_before, "Descartado");

    let missing = valor(PedidoId::nuevo("T-9--20261231130909-1"));
    assert!(!valor(annotate_queued(
        &mut base,
        &missing,
        "nota",
        &json!("x")
    )));
}
