//! Gate status line (`cola_linea`). Replaces the Python tests of
//! `gate_status.linea_estado` and `_fila_resultado`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::reloj::SinReposo;
use relay_gate::cola::Entrada;
use relay_gate::cola_linea::{fila_resultado, linea_estado, una_linea, Contexto};
use serde_json::{json, Value};

fn fila(v: Value) -> Entrada {
    serde_json::from_value(v).unwrap()
}

fn ctx<'a>(cola: &'a [Entrada], libro: &'a [Value], motor: bool) -> Contexto<'a> {
    Contexto {
        cola,
        libro,
        ahora: 1000.0,
        reposo: &SinReposo,
        motor_integra: motor,
    }
}

#[test]
fn a_queued_row_says_its_place_and_wait() {
    let a = fila(
        json!({"id":"G-1","seq":1,"tipo":"entrega","estado":"encolado","encolado_ts":900.0,"quien":"PM-x","ticket":"T-1"}),
    );
    let b = fila(
        json!({"id":"G-2","seq":2,"tipo":"merge","pr":5,"estado":"encolado","encolado_ts":950.0}),
    );
    let cola = vec![a.clone(), b.clone()];
    let c = ctx(&cola, &[], false);
    assert_eq!(
        linea_estado(&a, &c),
        "G-1 entrega T-1 (PM-x): encolado, lugar 2 de 2, espera 100 s"
    );
    assert_eq!(
        linea_estado(&b, &c),
        "G-2 merge PR #5 (sin-dueno): encolado, lugar 1 de 2, espera 50 s"
    );
}

#[test]
fn a_running_row_says_how_long_ago_it_started() {
    let a = fila(
        json!({"id":"G-1","tipo":"merge","estado":"corriendo","encolado_ts":800.0,"inicio_ts":940.0}),
    );
    let cola = vec![a.clone()];
    assert_eq!(
        linea_estado(&a, &ctx(&cola, &[], false)),
        "G-1 merge (sin-dueno): corriendo hace 60 s (espera 140 s)"
    );
}

#[test]
fn a_finished_row_takes_tests_failures_and_log_from_the_book() {
    let p = fila(
        json!({"id":"G-3","tipo":"merge","pr":9,"estado":"rojo","sha":"abcdef0123456789","encolado":"2026-12-07T10:00"}),
    );
    let libro = vec![
        json!({"gate_id":"G-3","inicio":"2026-12-07T10:01","tests":{"corridos":40},"fallos":["a.B.t1","a.B.t2","c.D.t3"],"duracion_s":12.4,"espera_s":3.0,"sha":"abcdef0123456789","log":"/l/g3.log","motivo":"3 fallos"}),
    ];
    assert_eq!(
        linea_estado(&p, &ctx(&[], &libro, false)),
        "G-3 merge PR #9 (sin-dueno): rojo · 40 tests, 3 fallos: a.B.t1, a.B.t2 y 1 más · 12 s (espera 3 s) · abcdef012345 · log /l/g3.log · 3 fallos"
    );
}

#[test]
fn without_gate_id_the_book_row_is_matched_by_sha_after_enqueue() {
    let p = fila(json!({"id":"G-4","sha":"ABC","encolado":"2026-12-07T10:00"}));
    let libro = vec![
        json!({"sha_dev":"abc","inicio":"2026-12-07T09:00"}),
        json!({"sha_dev":"abc","inicio":"2026-12-07T10:05","n":2}),
    ];
    assert_eq!(fila_resultado(&libro, &p).unwrap()["n"], 2);
}

#[test]
fn the_tested_tree_of_a_merge_row_is_its_fusion_not_its_head() {
    let merge = fila(
        json!({"id":"G-6","tipo":"merge","sha":"cabeza0123456789","fusion":"fusion0123456789"}),
    );
    assert_eq!(merge.arbol_probado(), Some("fusion0123456789"));
    let sin_fusion = fila(json!({"id":"G-7","tipo":"merge","sha":"cabeza0123456789"}));
    assert_eq!(sin_fusion.arbol_probado(), None);
    let entrega = fila(json!({"id":"G-8","tipo":"entrega","sha":"entrega0123456789"}));
    assert_eq!(entrega.arbol_probado(), Some("entrega0123456789"));
}

#[test]
fn a_merge_row_finds_its_book_row_by_fusion() {
    let p = fila(
        json!({"id":"G-9","tipo":"merge","pr":11,"sha":"cabeza0123456789","fusion":"fusion0123456789","encolado":"2026-12-07T10:00"}),
    );
    let libro = vec![
        json!({"sha":"cabeza0123456789","inicio":"2026-12-07T10:05","n":1}),
        json!({"sha":"fusion0123456789","inicio":"2026-12-07T10:06","n":2}),
    ];
    assert_eq!(fila_resultado(&libro, &p).unwrap()["n"], 2);
}

#[test]
fn a_delivery_outside_the_queue_keeps_the_compact_form_and_the_engine_suffix() {
    let p = fila(json!({"id":"G-5","tipo":"entrega","estado":"ok","sha":"0123456789abcdef"}));
    assert_eq!(
        linea_estado(&p, &ctx(&[], &[], true)),
        "gate G-5 ok: entrega sobre 0123456789ab: verde; el motor integra"
    );
    assert_eq!(
        linea_estado(&p, &ctx(&[], &[], false)),
        "gate G-5 ok: entrega sobre 0123456789ab: integra y lanza el siguiente"
    );
}

#[test]
fn one_line_flattens_and_cuts() {
    assert_eq!(una_linea("a\n  b", 90), "a b");
    assert_eq!(una_linea("abcdef", 4), "abc…");
}

#[test]
fn a_batched_row_names_its_lote() {
    let p = fila(
        json!({"id":"G-1","tipo":"merge","pr":101,"estado":"corriendo","encolado_ts":800.0,"inicio_ts":940.0,"lote":[101,102]}),
    );
    let cola = vec![p.clone()];
    assert_eq!(
        linea_estado(&p, &ctx(&cola, &[], false)),
        "G-1 merge PR #101 en lote con #101, #102 (sin-dueno): corriendo hace 60 s (espera 140 s)"
    );
}

#[test]
fn a_row_without_lote_keeps_its_line() {
    let p = fila(
        json!({"id":"G-1","tipo":"merge","pr":101,"estado":"corriendo","encolado_ts":800.0,"inicio_ts":940.0}),
    );
    let cola = vec![p.clone()];
    assert_eq!(
        linea_estado(&p, &ctx(&cola, &[], false)),
        "G-1 merge PR #101 (sin-dueno): corriendo hace 60 s (espera 140 s)"
    );
}
