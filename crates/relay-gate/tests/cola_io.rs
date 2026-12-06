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
