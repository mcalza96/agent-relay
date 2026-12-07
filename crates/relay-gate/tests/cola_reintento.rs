//! Requeue rules (`cola_reintento`) over a temporary gestion. Replaces the
//! Python tests of `approvals.reencolar_espera`, `reencolar_rojo_de_base`,
//! `reintentar` and `sin_resultados`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::cola::Nuevo;
use relay_gate::cola_io;
use relay_gate::cola_reintento::{
    reencolar_espera, reencolar_rojo_de_base, reintentar, sin_resultados,
};
use serde_json::{Map, Value};
use std::path::Path;

fn merge(g: &Path, pr: u64, head: &str) -> String {
    let n = Nuevo {
        proyecto: "/p/app".to_string(),
        nombre: "app".to_string(),
        sha: Some(head.to_string()),
        tipo: "merge".to_string(),
        head: Some(head.to_string()),
        pr: Some(pr),
        ticket: Some(format!("T-{pr}")),
        clase: Some("mejora".to_string()),
        quien: Some("PM-x".to_string()),
        etapa: Some("merge".to_string()),
        extra: Map::new(),
        ahora_ts: 1.0,
        ahora_iso: "t0".to_string(),
    };
    cola_io::enqueue(g, n, "t0").unwrap().fila.id
}

fn fila(g: &Path, id: &str) -> relay_gate::cola::Entrada {
    cola_io::leer(g)
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap()
}

fn cambiar(g: &Path, id: &str, f: impl Fn(&mut relay_gate::cola::Entrada)) {
    let mut filas = cola_io::leer(g).unwrap();
    for p in &mut filas {
        if p.id == id {
            f(p);
        }
    }
    cola_io::escribir(g, &filas).unwrap();
}

#[test]
fn a_base_red_goes_back_once_per_main_sha() {
    let d = tempfile::tempdir().unwrap();
    let id = merge(d.path(), 7, "abc");
    cambiar(d.path(), &id, |p| p.estado = "rojo".into());
    assert_eq!(
        reencolar_rojo_de_base(d.path(), &id, "m2", 5.0, "t5").unwrap(),
        vec![id.clone()]
    );
    let p = fila(d.path(), &id);
    assert_eq!(p.estado, "encolado");
    assert_eq!(p.resto["reencolado_main_sha"], "m2");
    assert_eq!(p.resto["fin"], Value::Null);
    assert!(reencolar_rojo_de_base(d.path(), &id, "m2", 6.0, "t6")
        .unwrap()
        .is_empty());
}

#[test]
fn a_wait_returns_when_main_moves_and_no_longer_fails_its_tests() {
    let d = tempfile::tempdir().unwrap();
    let id = merge(d.path(), 7, "abc");
    cola_io::wait(d.path(), &id, "m1", vec!["t::a".into()], "t1").unwrap();
    let main = |_: &str| Some("m1".to_string());
    let nada = |_: &str| Vec::new();
    assert!(reencolar_espera(d.path(), &main, &nada, 2.0, "t2")
        .unwrap()
        .is_empty());
    let nuevo = |_: &str| Some("m2".to_string());
    let rojo = |_: &str| vec!["t::a".to_string()];
    assert!(reencolar_espera(d.path(), &nuevo, &rojo, 3.0, "t3")
        .unwrap()
        .is_empty());
    assert_eq!(
        reencolar_espera(d.path(), &nuevo, &nada, 4.0, "t4").unwrap(),
        vec![id.clone()]
    );
    let p = fila(d.path(), &id);
    assert_eq!(p.estado, "encolado");
    assert!(p.espera_main_sha.is_none() && p.espera_tests.is_empty());
}

#[test]
fn an_interrupted_row_is_retried_once_as_a_new_row() {
    let d = tempfile::tempdir().unwrap();
    let id = merge(d.path(), 7, "abc");
    cambiar(d.path(), &id, |p| {
        p.estado = "interrumpido".into();
        p.resto.insert("detalle".into(), "sin-resultados".into());
        p.resto.insert("gate_base".into(), "m1".into());
    });
    let original = fila(d.path(), &id);
    let nuevo = reintentar(d.path(), &original, 9.0, "t9").unwrap().unwrap();
    assert_ne!(nuevo.id, id);
    assert_eq!(nuevo.estado, "encolado");
    assert_eq!(nuevo.reintentos, 1);
    assert_eq!(nuevo.resto["main_sha"], "m1");
    assert!(nuevo.resto.get("detalle").is_none());
    assert!(reintentar(d.path(), &original, 10.0, "t10")
        .unwrap()
        .is_none());
    assert!(reintentar(d.path(), &nuevo, 11.0, "t11").unwrap().is_none());
    assert_eq!(cola_io::leer(d.path()).unwrap().len(), 2);
}

#[test]
fn no_results_is_read_from_motive_detail_or_cause() {
    assert!(sin_resultados(None, "sin resultados: junit vacío"));
    assert!(!sin_resultados(None, "rojo con 3 fallos"));
}
