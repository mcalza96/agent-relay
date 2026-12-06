//! Queue file I/O (`cola_io`): lock, read, atomic rewrite and enqueue over a
//! temporary gestion.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::cola::{Nuevo, REEMPLAZADO};
use relay_gate::cola_io::{self, COLA};
use serde_json::{Map, Value};
use std::fs;

fn nuevo(sha: &str, tipo: &str, ticket: Option<&str>) -> Nuevo {
    Nuevo {
        proyecto: "/p/app".to_string(),
        nombre: "app".to_string(),
        sha: Some(sha.to_string()),
        tipo: tipo.to_string(),
        head: None,
        pr: None,
        ticket: ticket.map(str::to_string),
        clase: Some("mejora".to_string()),
        quien: Some("PM-x".to_string()),
        etapa: Some(tipo.to_string()),
        extra: Map::new(),
        ahora_ts: 1_700_000_000.0,
        ahora_iso: "2024-01-01T00:00:00+00:00".to_string(),
    }
}

#[test]
fn a_missing_queue_reads_empty_and_the_first_enqueue_creates_it() {
    let dir = tempfile::tempdir().unwrap();
    assert!(cola_io::leer(dir.path()).unwrap().is_empty());
    let hecha = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t1").unwrap();
    assert_eq!(hecha.fila.sha.as_deref(), Some("aaa"));
    assert_eq!(hecha.dueno_reemplazado, None);
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].id, hecha.fila.id);
}

#[test]
fn the_same_live_request_is_not_queued_twice() {
    let dir = tempfile::tempdir().unwrap();
    let una = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t1").unwrap();
    let otra = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t2").unwrap();
    assert_eq!(una.fila.id, otra.fila.id);
    assert_eq!(cola_io::leer(dir.path()).unwrap().len(), 1);
}

#[test]
fn a_newer_delivery_displaces_the_live_one_and_hands_back_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let vieja = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t1").unwrap();
    // The drainer took the old row: it now has a running owner.
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0].estado = "corriendo".to_string();
    filas[0].resto.insert("dueno".into(), Value::from(4242));
    cola_io::escribir(dir.path(), &filas).unwrap();

    let nueva = cola_io::enqueue(dir.path(), nuevo("bbb", "entrega", Some("T-1")), "t2").unwrap();
    assert_ne!(nueva.fila.id, vieja.fila.id);
    assert_eq!(nueva.dueno_reemplazado, Some(4242));
    let filas = cola_io::leer(dir.path()).unwrap();
    let desplazada = filas.iter().find(|p| p.id == vieja.fila.id).unwrap();
    assert_eq!(desplazada.estado, REEMPLAZADO);
    assert_eq!(desplazada.resto.get("fin"), Some(&Value::from("t2")));
}

#[test]
fn blank_and_non_object_lines_are_skipped_and_the_rewrite_drops_them() {
    let dir = tempfile::tempdir().unwrap();
    let ses = cola_io::sesiones(dir.path()).unwrap();
    fs::write(ses.join(COLA), "\n[1,2]\n\n").unwrap();
    assert!(cola_io::leer(dir.path()).unwrap().is_empty());
    cola_io::enqueue(dir.path(), nuevo("aaa", "merge", None), "t1").unwrap();
    let texto = fs::read_to_string(ses.join(COLA)).unwrap();
    assert_eq!(texto.lines().count(), 1);
    assert!(!ses.read_dir().unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains(".tmp-")));
}

#[test]
fn an_unknown_type_is_refused_and_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(cola_io::enqueue(dir.path(), nuevo("aaa", "otro", None), "t1").is_err());
    assert!(!dir.path().join(".sesiones").join(COLA).exists());
}

fn con_pedido(sha: &str, ticket: &str, root: &str) -> Nuevo {
    let mut n = nuevo(sha, "entrega", Some(ticket));
    n.extra.insert("root".into(), Value::from(root));
    n.extra.insert("request_id".into(), Value::from(ticket));
    n
}

/// Replaces `test_gate_cola_reemplazo.py::DescartarTest::test_retirar_pedido_saca_encolado_y_corriendo`.
#[test]
fn withdraw_takes_out_queued_and_running_rows_and_hands_back_running_owners() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("inbox").display().to_string();
    let encolado = cola_io::enqueue(dir.path(), con_pedido("8888", "R-2", &root), "t1").unwrap();
    let corriendo = cola_io::enqueue(dir.path(), con_pedido("9999", "R-3", &root), "t1").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    for fila in filas.iter_mut().filter(|p| p.id == corriendo.fila.id) {
        fila.estado = "corriendo".to_string();
        fila.resto.insert("dueno".into(), Value::from(999));
    }
    cola_io::escribir(dir.path(), &filas).unwrap();
    let ids = |d: &std::path::Path| -> Vec<String> {
        cola_io::leer(d)
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect()
    };

    let hecho = cola_io::withdraw(dir.path(), Some(&root), "R-2").unwrap();
    assert_eq!(hecho.ids, vec![encolado.fila.id]);
    assert!(hecho.duenos.is_empty());
    assert_eq!(ids(dir.path()), vec![corriendo.fila.id.clone()]);

    let hecho = cola_io::withdraw(dir.path(), Some(&root), "R-3").unwrap();
    assert_eq!(hecho.ids, vec![corriendo.fila.id]);
    assert_eq!(hecho.duenos, vec![999]);
    assert!(ids(dir.path()).is_empty());
}

#[test]
fn wait_marks_the_row_with_its_hold_time_and_an_unknown_id_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let fila = cola_io::enqueue(dir.path(), nuevo("aaa", "merge", None), "t1").unwrap();
    assert!(!cola_io::wait(dir.path(), "G-404", "m", vec![], "t2").unwrap());
    assert!(cola_io::wait(
        dir.path(),
        &fila.fila.id,
        "main1",
        vec!["t::x".into()],
        "t3"
    )
    .unwrap());
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas[0].resto.get("fin"), Some(&Value::from("t3")));
    assert_ne!(filas[0].estado, "encolado");
}

fn merge_de_pr(sha: Option<&str>, head: Option<&str>) -> Nuevo {
    let mut n = nuevo("x", "merge", Some("T-9"));
    n.sha = sha.map(str::to_string);
    n.head = head.map(str::to_string);
    n.pr = Some(77);
    n
}

/// Replaces `test_retry_misma_pr.py::ColaIdempotenteTest::test_segundo_actor_recibe_el_gid_ya_encolado`.
#[test]
fn a_second_actor_merging_the_same_pr_gets_the_running_gate_id() {
    let dir = tempfile::tempdir().unwrap();
    let primera = cola_io::enqueue(dir.path(), merge_de_pr(Some("h0"), Some("h0")), "t1").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0].estado = "corriendo".to_string();
    cola_io::escribir(dir.path(), &filas).unwrap();
    let segunda = cola_io::enqueue(dir.path(), merge_de_pr(None, None), "t2").unwrap();
    assert_eq!(primera.fila.id, "G-1");
    assert_eq!(segunda.fila.id, primera.fila.id);
    assert_eq!(cola_io::leer(dir.path()).unwrap().len(), 1);
}

/// Replaces `test_retry_misma_pr.py::ColaIdempotenteTest::test_head_distinto_si_abre_otro_gate`.
#[test]
fn another_head_of_the_same_pr_opens_another_gate() {
    let dir = tempfile::tempdir().unwrap();
    let primera = cola_io::enqueue(dir.path(), merge_de_pr(Some("h0"), Some("h0")), "t1").unwrap();
    let otra = cola_io::enqueue(dir.path(), merge_de_pr(Some("h1"), Some("h1")), "t2").unwrap();
    assert_ne!(otra.fila.id, primera.fila.id);
    assert_eq!(otra.fila.id, "G-2");
}
