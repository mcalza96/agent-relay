//! REQUEST-STATES-CLEAN C7: `relay request reconcile --dry-run` lists every
//! request whose `recibos` row and event projection disagree (recycled
//! table-only in FUENTE-UNICA-R4); without the flag a live receipt behind
//! its projection converges to the event state, while a final receipt
//! over a live projection closes the projection with one `CierreHistorico`
//! (never `Reintentado`). Additive only.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn inbox() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    (tmp, root)
}

fn reconcile(root: &Path, extra: &[&str]) -> (Option<i32>, String, String) {
    let mut args = vec![
        "request".to_string(),
        "reconcile".to_string(),
        "--inbox".to_string(),
        root.to_string_lossy().to_string(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    let salida = Command::new(binario()).args(&args).output().unwrap();
    (
        salida.status.code(),
        String::from_utf8_lossy(&salida.stdout).trim().to_string(),
        String::from_utf8_lossy(&salida.stderr).trim().to_string(),
    )
}

#[test]
fn seco_sin_fuentes_no_lista_nada() {
    let (_tmp, root) = inbox();
    let (rc, out, _) = reconcile(&root, &["--dry-run"]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("0 desacuerdos"), "{out}");
}

/// Stages one request whose `recibos` row (`lanzado`) and event projection
/// (`Descartado` → `discarded`) disagree, entirely in the table.
fn desacuerdo_tabla_evento(root: &Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('X1--PM-t--001', ?1, 'h', '.delivery', '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X1--PM-t--001", "status": "lanzado"}).to_string()],
    )
    .unwrap();
    base.execute(
        "INSERT INTO pedidos(id, datos, ts) VALUES ('X1--PM-t--001', ?1, '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X1--PM-t--001", "ticket": "X1", "rama": "dev/x", "pr": null, "intentos": [], "estado": "Descartado"}).to_string()],
    )
    .unwrap();
}

#[test]
fn seco_lista_la_tabla_contra_el_evento() {
    let (_tmp, root) = inbox();
    desacuerdo_tabla_evento(&root);
    let (rc, out, _) = reconcile(&root, &["--dry-run"]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("X1--PM-t--001"), "{out}");
    assert!(out.contains("tabla=lanzado"), "{out}");
    assert!(out.contains("evento=discarded"), "{out}");
    assert!(out.contains("1 desacuerdos"), "{out}");
}

#[test]
fn sin_seco_proyecta_el_evento_en_la_tabla() {
    let (_tmp, root) = inbox();
    desacuerdo_tabla_evento(&root);
    let (rc, out, _) = reconcile(&root, &[]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("1 aplicados"), "{out}");
    // The row now carries the event state; no compat file is written (R4).
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("X1--PM-t--001").unwrap();
    let recibo = relay_log::mostrar_recibo(&base, &root, &pid)
        .unwrap()
        .expect("projected row");
    assert_eq!(recibo["status"], "discarded");
    assert!(!root.join(".lanzar/X1--PM-t--001.delivery").exists());
}

/// Stages a stranded historic receipt: the row is final (`superseded`)
/// while the event projection is still live (`Encolado`), the shape the
/// pre-primitive row-only supersedes left behind. Seeded straight in the
/// tables, exactly like that history did it: no live primitive can build
/// this pair on purpose.
fn varado_final_sobre_proyeccion_viva(root: &Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('X2--PM-t--002', ?1, 'h', '.delivery', '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X2--PM-t--002", "status": "superseded", "causa": "reemplazado"}).to_string()],
    )
    .unwrap();
    base.execute(
        "INSERT INTO pedidos(id, datos, ts) VALUES ('X2--PM-t--002', ?1, '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X2--PM-t--002", "ticket": "X2", "rama": "dev/x", "pr": null, "intentos": [{"id": "I-1", "base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "sesion": null}], "estado": "Encolado"}).to_string()],
    )
    .unwrap();
}

#[test]
fn recibo_final_con_proyeccion_viva_cierra_final_en_ambas() {
    let (_tmp, root) = inbox();
    varado_final_sobre_proyeccion_viva(&root);
    let (rc, out, _) = reconcile(&root, &["--dry-run"]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("tabla=superseded"), "{out}");
    assert!(out.contains("evento=encolado"), "{out}");
    let (rc, out, _) = reconcile(&root, &[]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("1 aplicados"), "{out}");
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("X2--PM-t--002").unwrap();
    // The receipt stays final and the projection converges to it.
    let recibo = relay_log::mostrar_recibo(&base, &root, &pid)
        .unwrap()
        .expect("receipt row");
    assert_eq!(recibo["status"], "superseded");
    let pedido = relay_log::leer(&base, &pid)
        .expect("projection")
        .expect("known order");
    assert_eq!(pedido.estado().nombre(), "Devuelto");
    // One historic close, never a retry: the order stays dead.
    let reintentados: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = 'X2--PM-t--002' AND tipo = 'Reintentado'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(reintentados, 0);
    let cierres: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = 'X2--PM-t--002' AND tipo = 'CierreHistorico'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(cierres, 1);
}

/// Stages a live receipt behind its projection: the row still says
/// `encolado` while the events already moved to `Trabajando` (the
/// `Arrancado` went through the event primitive, which never touches the
/// row). Reconcile converges it the way it always did.
fn vivo_atrasado(root: &Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('X3--PM-t--003', ?1, 'h', '.delivery', '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X3--PM-t--003", "status": "encolado"}).to_string()],
    )
    .unwrap();
    base.execute(
        "INSERT INTO pedidos(id, datos, ts) VALUES ('X3--PM-t--003', ?1, '2026-12-01T00:00:00Z')",
        [serde_json::json!({"id": "X3--PM-t--003", "ticket": "X3", "rama": "dev/x", "pr": null, "intentos": [{"id": "I-1", "base": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "sesion": "ses_1"}], "estado": "Trabajando"}).to_string()],
    )
    .unwrap();
}

#[test]
fn recibo_vivo_atrasado_converge_como_hoy() {
    let (_tmp, root) = inbox();
    vivo_atrasado(&root);
    let (rc, out, _) = reconcile(&root, &[]);
    assert_eq!(rc, Some(0), "{out}");
    assert!(out.contains("1 aplicados"), "{out}");
    let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("X3--PM-t--003").unwrap();
    let recibo = relay_log::mostrar_recibo(&base, &root, &pid)
        .unwrap()
        .expect("receipt row");
    assert_eq!(recibo["status"], "lanzado");
    let pedido = relay_log::leer(&base, &pid)
        .expect("projection")
        .expect("known order");
    assert_eq!(pedido.estado().nombre(), "Trabajando");
    // No event was invented to converge it: the row only restated the state.
    let total: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = 'X3--PM-t--003'",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(total, 0);
}
