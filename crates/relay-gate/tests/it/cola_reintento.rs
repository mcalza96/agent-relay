//! Requeue rules (`cola_reintento`) over a temporary gestion. Replaces the
//! Python tests of `approvals.reencolar_espera`, `reencolar_rojo_de_base`,
//! `reintentar` and `sin_resultados`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::cola::Nuevo;
use relay_gate::cola_estado;
use relay_gate::cola_io;
use relay_gate::cola_reintento::{
    reencolar_espera, reencolar_rojo_de_base, reintentar, sin_resultados,
};
use serde_json::{json, Map, Value};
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
fn a_pr_mergeada_row_is_not_retried() {
    // GATE-CANCELA-MERGEADA: the gate aborted because its PR is gone;
    // an interrupted row carrying that motive gets no retry row.
    let d = tempfile::tempdir().unwrap();
    let id = merge(d.path(), 9, "abc");
    cambiar(d.path(), &id, |p| {
        p.estado = "interrumpido".into();
        p.resto.insert(
            "detalle".into(),
            "pr-mergeada: PR #9 ya no está abierta".into(),
        );
        p.resto.insert("gate_base".into(), "m1".into());
    });
    let original = fila(d.path(), &id);
    assert!(reintentar(d.path(), &original, 9.0, "t9")
        .unwrap()
        .is_none());
    assert_eq!(cola_io::leer(d.path()).unwrap().len(), 1);
}

#[test]
fn no_results_is_read_from_motive_detail_or_cause() {
    assert!(sin_resultados(None, "sin resultados: junit vacío"));
    assert!(!sin_resultados(None, "rojo con 3 fallos"));
}

fn interrumpida(
    id: &str,
    seq: u64,
    sha: &str,
    encolado: &str,
    detalle: &str,
) -> relay_gate::cola::Entrada {
    serde_json::from_value(json!({"id": id, "seq": seq, "tipo": "entrega",
        "estado": "interrumpido", "sha": sha,
        "encolado": encolado, "detalle": detalle}))
    .unwrap()
}

fn fila_ok_libro(sha: &str, inicio: &str, corridos: usize) -> Value {
    json!({"sha": sha, "sha_dev": sha, "inicio": inicio,
        "resultado": "ok-incremental", "modo": "incremental",
        "tests": {"corridos": corridos, "fallidos": 0, "errores": 0, "saltados": 0},
        "fallos": []})
}

#[test]
fn an_interrupted_row_harvests_the_registered_ok_for_its_exact_tree() {
    // Criterio 1 (G-3007): el veredicto ok-incremental del libro levanta el
    // interrumpido con detalle viejo; el veredicto manda sobre el detalle.
    let sha = "eeb8953ebbd35830797db57bde33b612e4312152";
    let mut filas = vec![interrumpida(
        "G-3007",
        3007,
        sha,
        "2026-12-08T19:37:09-03:00",
        "sin-resultados: gate incremental sin resultados: JUnit declarado ausente",
    )];
    let libro = vec![fila_ok_libro(sha, "2026-12-08T23:02:38+00:00", 573)];
    assert_eq!(
        cola_estado::cosechar(&mut filas, &libro),
        vec![("G-3007".to_string(), "ok".to_string())]
    );
    assert_eq!(filas[0].estado, "ok");
    assert!(!filas[0]
        .resto
        .get("detalle")
        .and_then(Value::as_str)
        .unwrap_or("")
        .contains("sin-resultados"));
}

#[test]
fn a_spent_retry_key_still_harvests_the_registered_ok() {
    // Criterio 2 (G-3006/G-3011): original y reintento muertos, clave agotada;
    // el reintento no tapa el ok del tree: la cosecha igual lo levanta.
    let d = tempfile::tempdir().unwrap();
    let sha = "2ea428e9bb5d33ccd2db9b4d86f1745cc6b52fc0";
    let mut original = interrumpida(
        "G-3006",
        3006,
        sha,
        "2026-12-08T19:30:34-03:00",
        "sin-resultados: gate incremental sin resultados",
    );
    original.pr = Some(99);
    original
        .resto
        .insert("gate_base".to_string(), Value::from("m1"));
    let mut reintento = interrumpida(
        "G-3011",
        3011,
        sha,
        "2026-12-08T19:41:42-03:00",
        "sin-resultados: gate incremental sin resultados",
    );
    reintento.pr = Some(99);
    reintento
        .resto
        .insert("main_sha".to_string(), Value::from("m1"));
    reintento
        .resto
        .insert("reencolado".to_string(), Value::Bool(true));
    cola_io::escribir(d.path(), &[original.clone(), reintento.clone()]).unwrap();
    assert!(reintentar(d.path(), &original, 9.0, "t9")
        .unwrap()
        .is_none());
    assert!(reintentar(d.path(), &reintento, 9.0, "t9")
        .unwrap()
        .is_none());
    relay_log::gate::record_at(
        d.path(),
        &fila_ok_libro(sha, "2026-12-08T23:01:35+00:00", 380),
    )
    .unwrap();
    assert_eq!(
        cola_io::cosechar(d.path()).unwrap(),
        vec![
            ("G-3006".to_string(), "ok".to_string()),
            ("G-3011".to_string(), "ok".to_string()),
        ]
    );
    let filas = cola_io::leer(d.path()).unwrap();
    assert!(filas.iter().all(|p| p.estado == "ok"));
    for p in [&original, &reintento] {
        let vigente = filas.iter().find(|f| f.id == p.id).unwrap();
        assert!(reintentar(d.path(), vigente, 10.0, "t10")
            .unwrap()
            .is_none());
    }
}

#[test]
fn a_credentials_fetch_failure_is_infrastructure_and_never_retried() {
    // GATE-FETCH-ESPERA: `could not read Username` en stderr -> un solo
    // intento, motivo `fetch-sin-credenciales`, sin veredicto ni reintento.
    let d = tempfile::tempdir().unwrap();
    let id = merge(d.path(), 7, "abc");
    cambiar(d.path(), &id, |p| {
        p.estado = "interrumpido".into();
        p.resto.insert(
            "detalle".into(),
            "fetch-sin-credenciales: git fetch origin main: fatal: could not read Username \
             for 'https://github.com': terminal prompts disabled"
                .into(),
        );
        p.resto.insert("gate_base".into(), "m1".into());
    });
    let original = fila(d.path(), &id);
    assert!(reintentar(d.path(), &original, 9.0, "t9")
        .unwrap()
        .is_none());
    assert_eq!(cola_io::leer(d.path()).unwrap().len(), 1);
}

#[test]
fn a_transient_retry_waits_longer_with_every_failure() {
    // GATE-FETCH-ESPERA: el reintento que si procede espera con backoff
    // creciente entre intentos, en vez de encadenarlos sin pausa.
    fn interrumpida_transitoria(g: &Path, reintentos: u64) -> relay_gate::cola::Entrada {
        let id = merge(g, 7, "abc");
        cambiar(g, &id, |p| {
            p.estado = "interrumpido".into();
            p.reintentos = reintentos;
            p.resto.insert(
                "detalle".into(),
                "fetch transitorio, reintento con espera: git fetch origin main: \
                 fatal: unable to connect: Connection reset by peer"
                    .into(),
            );
            p.resto.insert("gate_base".into(), "m1".into());
        });
        fila(g, &id)
    }
    let d0 = tempfile::tempdir().unwrap();
    let d2 = tempfile::tempdir().unwrap();
    let f0 = interrumpida_transitoria(d0.path(), 0);
    let f2 = interrumpida_transitoria(d2.path(), 2);
    let n0 = reintentar(d0.path(), &f0, 100.0, "t").unwrap().unwrap();
    let n2 = reintentar(d2.path(), &f2, 100.0, "t").unwrap().unwrap();
    let gap = |n: &relay_gate::cola::Entrada| {
        n.resto
            .get("no_antes_de")
            .and_then(Value::as_f64)
            .map(|t| t - 100.0)
    };
    let g0 = gap(&n0);
    let g2 = gap(&n2);
    assert!(
        g0.is_some_and(|g| g > 0.0),
        "el primer reintento espera: {g0:?}"
    );
    assert!(
        g2.is_some_and(|g| g > g0.unwrap_or(0.0)),
        "el tercer intento espera mas que el primero: {g0:?} vs {g2:?}"
    );
}

#[test]
fn an_interrupted_merge_is_never_closed_ok_by_a_green_suite_on_its_head() {
    // G-4103 (#1939, 2026-12-17): the merge worker died overnight; the green
    // delivery gate of the dev commit matched the row by SHA and closed it
    // `ok` while F never reached main. A merge stays interrupted for the
    // retry: only the push makes it done.
    let sha = "d732f83cf97b2104ff62eaef177890b9636bf33b";
    let mut fila = interrumpida("G-4103", 4103, sha, "2026-12-16T20:54:07-03:00", "");
    fila.tipo = "merge".to_string();
    fila.pr = Some(1939);
    let mut filas = vec![fila];
    let libro = vec![fila_ok_libro(sha, "2026-12-17T00:10:00+00:00", 900)];
    assert!(cola_estado::cosechar(&mut filas, &libro).is_empty());
    assert_eq!(filas[0].estado, "interrumpido");
}
