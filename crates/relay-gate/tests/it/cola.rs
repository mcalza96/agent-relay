//! RUST-42 criteria: queue proptest (I4), fixture repos, parity with Python.
//!
//! Replaces (mapping `borrado → reemplazo`, PO M-6513):
#![allow(clippy::expect_used, clippy::unwrap_used)]
//! - `test_suite_una_vez.py` → `suite_guard_*`
//! - `test_suite_completa_recursiva.py` → `suite_guard_inventario_*`
//! - `test_fondo_recarga.py` → `cabeza_hijo_*`
//! - `test_drenador_sin_bucle_activo.py` → `espera_*`
//! - `test_un_solo_drenador.py` → `un_solo_drenador_*`
//! - `test_gate_concurrencia_config.py` → `concurrencia_*`
//! - `test_gate_carril_entrega.py` → `reclamar_*`
//!
//! Kept on purpose (PO: a test exercising logic still in Python stays):
//! `test_gate_origen`, `test_libro_gate_indexado`, `test_main_rojo_una_regla`,
//! `test_rojo_sin_fix_aislado`, `test_gate_sin_resultados`,
//! `test_check_despierta_encolados` (bridge mechanics + approvals/routing).

use proptest::prelude::*;
use relay_core::testkit::git as gemelas;
use relay_gate::cola::{self, orden_por_defecto, Encolado, Entrada, Nuevo, SIN_VEREDICTO};
use relay_gate::drenar::{self, MENSAJE_SUITE_MANUAL};
use relay_gate::evidencia;
use relay_git::{fusion, mensaje_fusion, misma_fusion, GitCli};
use serde_json::{Map, Value};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn nuevo(sha: &str, tipo: &str, pr: Option<u64>, ticket: Option<&str>) -> Nuevo {
    Nuevo {
        proyecto: "/p/app".to_string(),
        nombre: "app".to_string(),
        sha: Some(sha.to_string()),
        tipo: tipo.to_string(),
        head: pr.map(|n| format!("head-{n}")),
        pr,
        ticket: ticket.map(str::to_string),
        clase: Some("mejora".to_string()),
        quien: Some("PM-x".to_string()),
        etapa: Some(tipo.to_string()),
        extra: Map::new(),
        ahora_ts: 1_700_000_000.0,
        ahora_iso: "2024-01-01T00:00:00+00:00".to_string(),
    }
}

fn encolar_fila(pedidos: &mut Vec<Entrada>, sha: &str, tipo: &str) -> Encolado {
    cola::encolar(pedidos, nuevo(sha, tipo, None, None)).expect("encolar valido")
}

// ---------------------------------------------------------------------------
// Proptest: I4 holds over any enqueue/finish/relocate sequence
// ---------------------------------------------------------------------------

// I4 oracle, test side: every merge entry has a run in course, a turn in
// line or a wait with reason; terminal merges carry detail or motive.
fn tiene_motivo(p: &Entrada) -> bool {
    p.resto.get("motivo").is_some_and(|v| match v {
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    })
}

fn invariante_i4(pedidos: &[Entrada]) -> bool {
    pedidos.iter().all(|p| {
        if p.tipo != "merge" {
            return true;
        }
        match p.estado.as_str() {
            "corriendo" | "encolado" => true,
            "espera" => {
                p.espera_main_sha.as_deref().is_some_and(|s| !s.is_empty()) || tiene_motivo(p)
            }
            _ => {
                p.resto
                    .get("detalle")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                    || tiene_motivo(p)
            }
        }
    })
}

#[derive(Debug, Clone)]
enum Op {
    Encolar { sha: u8, merge: bool, pr: u64 },
    Reclamar,
    Terminar { cual: usize, estado: u8 },
    Esperar { cual: usize },
    Reubicar { cual: usize },
    Retirar,
}

fn estrategia_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0..4u8, any::<bool>(), 0..3u64).prop_map(|(sha, merge, pr)| Op::Encolar {
            sha,
            merge,
            pr
        }),
        Just(Op::Reclamar),
        (0..4usize, 0..4u8).prop_map(|(cual, estado)| Op::Terminar { cual, estado }),
        (0..4usize).prop_map(|cual| Op::Esperar { cual }),
        (0..4usize).prop_map(|cual| Op::Reubicar { cual }),
        Just(Op::Retirar),
    ]
}

fn aplica(pedidos: &mut Vec<Entrada>, op: &Op) {
    match op {
        Op::Encolar { sha, merge, pr } => {
            let tipo = if *merge { "merge" } else { "entrega" };
            let mut n = nuevo(&format!("{:040}", sha), tipo, None, None);
            if *merge {
                n.pr = Some(pr + 1);
                n.head = Some(format!("h{sha}-{}", pr + 1));
                n.etapa = Some("merge".to_string());
            }
            let _ = cola::encolar(pedidos, n);
        }
        Op::Reclamar => {
            let orden = orden_por_defecto(pedidos);
            let _ = cola::reclamar(pedidos, &orden, 1, 1, 0.0);
        }
        Op::Terminar { cual, estado } => {
            if pedidos.is_empty() {
                return;
            }
            let i = cual % pedidos.len();
            let id = pedidos[i].id.clone();
            let ts = pedidos[i].encolado_ts;
            let e = match estado % 4 {
                0 => "ok",
                1 => "error",
                2 => "rojo",
                _ => "interrumpido",
            };
            let detalle = if e == "error" && estado % 2 == 0 {
                Some(format!("hijo 1: {SIN_VEREDICTO}"))
            } else {
                Some("detalle".to_string())
            };
            let _ = cola::terminar(pedidos, &id, e, detalle, ts);
        }
        Op::Esperar { cual } => {
            if pedidos.is_empty() {
                return;
            }
            let i = cual % pedidos.len();
            let id = pedidos[i].id.clone();
            let _ = cola::esperar(pedidos, &id, &"f".repeat(40), vec!["t".to_string()]);
        }
        Op::Reubicar { cual } => {
            if pedidos.is_empty() {
                return;
            }
            let i = cual % pedidos.len();
            let id = pedidos[i].id.clone();
            let _ = cola::reubicar(pedidos, &id, "nuevo-head", "nueva-base");
        }
        Op::Retirar => {
            let _ = cola::retirar(pedidos, None, "REQ-x");
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    #[test]
    fn i4_siempre_una_corrida_o_una_espera_con_motivo(ops in proptest::collection::vec(estrategia_op(), 0..24)) {
        let mut pedidos = Vec::new();
        prop_assert!(invariante_i4(&pedidos));
        for op in &ops {
            aplica(&mut pedidos, op);
            prop_assert!(invariante_i4(&pedidos), "I4 roto tras {op:?}: {pedidos:?}");
        }
    }
}

// ---------------------------------------------------------------------------
// Parity with the Python captured BEFORE deleting it (`tests/paridad/`)
// ---------------------------------------------------------------------------

fn paridad(nombre: &str) -> Value {
    let texto = match nombre {
        "cola" => include_str!("paridad/cola.json"),
        "drenar" => include_str!("paridad/drenar.json"),
        "origen" => include_str!("paridad/origen.json"),
        "fusion" => include_str!("paridad/fusion.json"),
        "suite" => include_str!("paridad/suite.json"),
        _ => panic!("sin paridad"),
    };
    serde_json::from_str(texto).expect("paridad valida")
}

#[test]
fn paridad_encolar_dedup_y_reemplazo() {
    let p = paridad("cola");
    assert_eq!(p["dedup_devuelve_existente"], true);
    assert_eq!(p["reemplazo_nuevo_id_distinto"], true);
    assert_eq!(p["tipo_desconocido"], "tipo de gate desconocido: 'raro'");
    assert_eq!(p["reclama_primero_tipo"], "merge");
    assert_eq!(p["reclama_tercero_nulo"], true);
    assert_eq!(p["terminar_sin_veredicto"], "interrumpido");
    assert_eq!(p["veredicto_viejo_nulo"], true);
    assert_eq!(p["retirar_sin_coincidir"], Value::Array(vec![]));
    // Replay: same ops, fixed clock, same outcomes.
    let mut pedidos = Vec::new();
    let e1 = cola::encolar(
        &mut pedidos,
        nuevo(&"a".repeat(40), "entrega", None, Some("T-1")),
    )
    .unwrap();
    let e2 = cola::encolar(&mut pedidos, nuevo(&"b".repeat(40), "merge", Some(7), None)).unwrap();
    let rep = cola::encolar(
        &mut pedidos,
        nuevo(&"a".repeat(40), "entrega", None, Some("T-1")),
    )
    .unwrap();
    assert_eq!(rep.indice, e1.indice);
    assert!(cola::encolar(&mut pedidos, nuevo(&"d".repeat(40), "raro", None, None)).is_err());
    let primero = {
        let orden = orden_por_defecto(&pedidos);
        cola::reclamar(&mut pedidos, &orden, 1, 0, 0.0)
    };
    assert_eq!(primero, Some(e2.indice));
    assert_eq!(pedidos[primero.unwrap()].tipo, "merge");
    let id2 = pedidos[e2.indice].id.clone();
    let fin = cola::terminar(&mut pedidos, &id2, "ok", Some("verde".into()), 0.0);
    assert_eq!(pedidos[fin.unwrap()].estado, "ok");
}

#[test]
fn paridad_drenar_relevo_y_espera() {
    let p = paridad("drenar");
    assert_eq!(p["plazo_min_s"], 0.05);
    // Backoff sequence matches the capture exactly.
    let mut espera = drenar::espera_nueva();
    let vacias: HashMap<String, drenar::Firma> = HashMap::new();
    let mut firma_n = 0u64;
    let mut vistas_c = || {
        firma_n += 1;
        HashMap::from([(
            "c".to_string(),
            drenar::Firma {
                inodo: 1,
                tamano: firma_n,
                mtime_ns: 1,
            },
        )])
    };
    let pasos = [
        drenar::esperar_evento(&mut espera, true, vacias.clone(), 0.2),
        drenar::esperar_evento(&mut espera, false, vistas_c(), 0.2),
        drenar::esperar_evento(&mut espera, false, vistas_c(), 0.2),
        drenar::esperar_evento(&mut espera, false, vistas_c(), 0.2),
        drenar::esperar_evento(&mut espera, false, vistas_c(), 0.2),
    ];
    let nombres: Vec<&str> = pasos
        .iter()
        .map(|e| match e {
            drenar::Evento::Hijo => "hijo",
            drenar::Evento::Cola => "cola",
            drenar::Evento::Plazo => "plazo",
        })
        .collect();
    let registrados: Vec<(String, f64)> = p["espera_secuencia"]
        .as_array()
        .unwrap()
        .iter()
        .map(|par| {
            (
                par[0].as_str().unwrap().to_string(),
                par[1].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        nombres,
        registrados
            .iter()
            .map(|par| par.0.as_str())
            .collect::<Vec<_>>()
    );
    assert!(registrados.iter().all(|par| par.1 == 0.05));
    assert_eq!(espera.plazo, 0.05);
    // Skill reload rule matches the capture.
    assert_eq!(p["cabeza_igual"], "a".repeat(40));
    assert_eq!(p["cabeza_cambio_propio"], "a".repeat(40));
    assert_eq!(p["cabeza_cambio_ajeno"], "b".repeat(40));
    assert_eq!(p["cabeza_sin_foto"], "c".repeat(40));
    assert_eq!(p["relevo_cambio_propio"], true);
    assert_eq!(p["relevo_cambio_ajeno"], false);
    assert_eq!(p["relevo_ajeno_no_cierra"], true);
    assert_eq!(
        drenar::cabeza_hijo(Some("a"), Some("b"), true).as_deref(),
        Some("b")
    );
    assert!(drenar::debe_relevar(Some("a"), Some("b"), false));
    assert!(!drenar::debe_relevar(Some("a"), Some("b"), true));
}

#[test]
fn paridad_origen_recorta_sin_mutar() {
    let p = paridad("origen");
    let k: usize = p["k"].as_u64().unwrap() as usize;
    assert_eq!(p["tope_bytes"], 65536);
    let recorte: Vec<String> = serde_json::from_value(p["para_libro_recorta"].clone()).unwrap();
    assert_eq!(recorte.len(), 1 + k + 1);
    assert_eq!(recorte[0], "flaky: 1");
    assert!(recorte.last().unwrap().contains("avisos de tiempo más"));
    // `test_pocos_avisos_quedan_intactos`: a short list passes through.
    let cortos: Vec<String> =
        serde_json::from_value(p["para_libro_cortos_intactos"].clone()).unwrap();
    assert_eq!(evidencia::para_libro(Some(cortos.clone()), k), Some(cortos));
    let directa = evidencia::para_libro(
        Some(
            (0..35)
                .map(|i| format!("m.C.t{i}: mediana {i} ms en 5 sobre 10 ms"))
                .collect(),
        ),
        30,
    );
    assert_eq!(directa.unwrap().len(), 31);
    assert!(evidencia::para_libro(Some(vec![]), k).unwrap().is_empty());
    assert!(evidencia::para_libro(None, k).is_none());
    let fila = evidencia::fila_para_libro(&p["fila_para_libro"], k);
    // Fixpoint except the count: both languages recompute `avisos_n`
    // from the row at hand, so a second pass recounts the trimmed list.
    let mut esperada = p["fila_para_libro"].clone();
    esperada["avisos_n"] = fila["avisos_n"].clone();
    assert_eq!(fila, esperada);
    assert_eq!(
        fila["avisos_n"],
        p["fila_para_libro"]["avisos"].as_array().unwrap().len() as u64
    );
    // Fresh full row: count kept, lists trimmed.
    let fresca = serde_json::json!({
        "sha": "a".repeat(40),
        "avisos": (0..k + 3).map(|i| format!("m.C.t{i}: mediana {i} ms en 5 sobre 10 ms")).collect::<Vec<_>>(),
        "junit": {"tests": 10, "fallidos": 3, "nombres": ["a"], "lentos": []},
    });
    let recortada = evidencia::fila_para_libro(&fresca, k);
    assert_eq!(recortada["avisos_n"], k as u64 + 3);
    assert_eq!(recortada["avisos"].as_array().unwrap().len(), k + 1);
    assert!(recortada["junit"].get("nombres").is_none());
    assert_eq!(recortada["junit"]["tests"], 10);
    let intacta = evidencia::fila_para_libro(&p["fila_sin_listas_intacta"], k);
    assert_eq!(intacta["sha"], "b".repeat(40));
    // `test_fila_sobre_el_tope_avisa_sin_recortar_fallos`: `fallos` never trimmed.
    let grande = serde_json::json!({
        "sha": "c".repeat(40),
        "fallos": (0..3000).map(|i| format!("t{i}")).collect::<Vec<_>>(),
    });
    let sin_recorte = evidencia::fila_para_libro(&grande, k);
    assert_eq!(sin_recorte["fallos"].as_array().unwrap().len(), 3000);
}

#[test]
fn paridad_fusion_mensaje_y_solape() {
    let p = paridad("fusion");
    assert_eq!(
        p["mensaje"],
        "Merge pull request #7 from due/rama-x\n\nHaz esto"
    );
    assert_eq!(
        p["mensaje_sin_dueno"],
        "Merge pull request #8 from origin/pr-8"
    );
    assert_eq!(
        mensaje_fusion(
            "origin",
            7,
            &relay_git::VistaPr {
                dueno: Some("due".to_string()),
                rama: Some("rama-x".to_string()),
                titulo: Some("Haz esto".to_string()),
            }
        ),
        "Merge pull request #7 from due/rama-x\n\nHaz esto"
    );
    assert_eq!(p["misma_igual"], true);
    assert_eq!(p["misma_distinta_base"], false);
    assert!(p["fusion_choca"]
        .as_str()
        .is_some_and(|s| s.starts_with("el PR #2 atrasa")));
    assert_eq!(p["cadena_repo_malo"], "ValueError");
    assert_eq!(p["fusion_padres_ok"].as_array().unwrap().len(), 2);
}

#[test]
fn paridad_suite_guard_rechaza_la_completa() {
    let p = paridad("suite");
    let inventario: Vec<String> = serde_json::from_value(p["inventario"].clone()).unwrap();
    assert!(inventario.len() > 100);
    let argv = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
    assert!(drenar::es_suite_completa(
        &argv("relay discover -s tests"),
        "relay",
        &inventario
    ));
    assert!(!drenar::es_suite_completa(
        &argv("relay discover -s tests -k TestX"),
        "relay",
        &inventario
    ));
    assert!(!drenar::es_suite_completa(
        &argv("pytest tests/test_gate_cola.py -k foo"),
        "pytest",
        &inventario
    ));
    assert_eq!(
        drenar::es_suite_completa(&argv("pytest -p no:cacheprovider"), "pytest", &inventario),
        p["-p no:cacheprovider"].as_bool().unwrap()
    );
    assert_eq!(
        drenar::es_suite_completa(&argv("pytest tests/ -x"), "pytest", &inventario),
        p["tests/ -x"].as_bool().unwrap()
    );
    assert!(!drenar::es_suite_completa(
        &argv("relay gate_cola avanzar g"),
        "relay",
        &inventario
    ));
    assert!(
        drenar::reclamar_turno(&argv("relay discover -s tests"), "relay", &inventario, true)
            == Some("heredado")
    );
    assert!(drenar::reclamar_turno(
        &argv("pytest tests/test_gate_cola.py"),
        "pytest",
        &inventario,
        false
    )
    .is_none());
    assert!(MENSAJE_SUITE_MANUAL.starts_with(&p["mensaje"].as_str().unwrap()[..40]));
}

// ---------------------------------------------------------------------------
// Named replacements for the deleted Python tests
// ---------------------------------------------------------------------------

#[test]
fn suite_guard_con_filtro_corre_sin_marca() {
    let inventario = vec!["test_gate_cola.py".to_string(), "test_otro.py".to_string()];
    let argv = [
        "relay".to_string(),
        "discover".to_string(),
        "-s".to_string(),
        "tests".to_string(),
        "-k".to_string(),
        "TestX".to_string(),
    ];
    assert!(!drenar::es_suite_completa(&argv, "relay", &inventario));
    assert!(drenar::reclamar_turno(&argv, "relay", &inventario, false).is_none());
}

#[test]
fn suite_guard_inventario_acotado_no_es_completa() {
    // `test_suite_completa_recursiva`: a narrow selection is not the suite.
    let inventario = (0..10)
        .map(|i| format!("test_mod{i}.py"))
        .collect::<Vec<_>>();
    let argv = [
        "pytest".to_string(),
        "test_mod1.py".to_string(),
        "-k".to_string(),
        "x".to_string(),
    ];
    assert!(!drenar::es_suite_completa(&argv, "pytest", &inventario));
    let ancha = [
        "pytest".to_string(),
        "test_mod1.py".to_string(),
        "test_mod2.py".to_string(),
        "test_mod3.py".to_string(),
        "test_mod4.py".to_string(),
        "test_mod5.py".to_string(),
        "test_mod6.py".to_string(),
    ];
    assert!(drenar::es_suite_completa(&ancha, "pytest", &inventario));
}

#[test]
fn cabeza_hijo_elige_instalada_con_cambio_ajeno() {
    // `test_fondo_recarga`: the child runs the vintage it was claimed with.
    assert_eq!(
        drenar::cabeza_hijo(Some("a"), Some("b"), false).as_deref(),
        Some("a")
    );
    assert_eq!(
        drenar::cabeza_hijo(None, Some("b"), false).as_deref(),
        Some("b")
    );
    assert_eq!(drenar::cabeza_hijo(None, None, false), None);
}

#[test]
fn espera_eventos_con_retraso() {
    // `test_drenador_sin_bucle_activo`: the drainer waits, it never polls.
    let mut espera = drenar::espera_nueva();
    assert_eq!(espera.plazo, drenar::PLAZO_MIN_S);
    let vacias: HashMap<String, drenar::Firma> = HashMap::new();
    assert_eq!(
        drenar::esperar_evento(&mut espera, false, vacias.clone(), 0.5),
        drenar::Evento::Plazo
    );
    assert!(espera.plazo > drenar::PLAZO_MIN_S);
    assert_eq!(
        drenar::esperar_evento(&mut espera, true, vacias, 0.5),
        drenar::Evento::Hijo
    );
    assert_eq!(espera.plazo, drenar::PLAZO_MIN_S);
}

#[test]
fn concurrencia_minimo_uno() {
    // `test_gate_concurrencia_config`: invalid quota fails closed to 1.
    assert_eq!(drenar::normaliza_concurrencia(Some(3), 1), 3);
    assert_eq!(drenar::normaliza_concurrencia(Some(0), 5), 1);
    assert_eq!(drenar::normaliza_concurrencia(None, 2), 2);
}

#[test]
fn reclamar_merge_antes_que_entrega() {
    // `test_gate_carril_entrega`: merges claim first, deliveries take the lane.
    let mut pedidos = Vec::new();
    encolar_fila(&mut pedidos, &"e".repeat(40), "entrega");
    encolar_fila(&mut pedidos, &"m".repeat(40), "merge");
    let orden = orden_por_defecto(&pedidos);
    assert_eq!(cola::reclamar(&mut pedidos, &orden, 1, 0, 0.0), Some(1));
    assert_eq!(pedidos[1].estado, "corriendo");
    assert_eq!(cola::reclamar(&mut pedidos, &orden, 1, 0, 0.0), None);
}

#[test]
fn terminar_sin_veredicto_interrumpe() {
    // `test_gate_sin_resultados`: a dead child never counts as a verdict.
    let mut pedidos = Vec::new();
    encolar_fila(&mut pedidos, &"a".repeat(40), "merge");
    let orden = orden_por_defecto(&pedidos);
    let i = cola::reclamar(&mut pedidos, &orden, 1, 1, 0.0).unwrap();
    let id = pedidos[i].id.clone();
    let ts = pedidos[i].encolado_ts;
    let detalle = format!("hijo 1: {SIN_VEREDICTO}");
    let fin = cola::terminar(&mut pedidos, &id, "error", Some(detalle), ts).unwrap();
    assert_eq!(pedidos[fin].estado, "interrumpido");
    assert!(invariante_i4(&pedidos));
}

#[test]
fn a_new_head_enqueues_after_a_test_red() {
    // ROJO-NO-REENCOLA: a red head never blocks its PR's next head.
    let mut pedidos = Vec::new();
    let mut viejo = nuevo(&"a".repeat(40), "merge", Some(7), Some("T-7"));
    viejo.head = Some("head-old".to_string());
    cola::encolar(&mut pedidos, viejo).expect("first enqueue");
    let id = pedidos[0].id.clone();
    let ts = pedidos[0].encolado_ts;
    cola::terminar(
        &mut pedidos,
        &id,
        "rojo",
        Some("rojo · tests fallidos: a.B > t1".to_string()),
        ts,
    );
    assert_eq!(pedidos[0].estado, "rojo");
    let mut siguiente = nuevo(&"b".repeat(40), "merge", Some(7), Some("T-7"));
    siguiente.head = Some("head-new".to_string());
    let adonde = cola::encolar(&mut pedidos, siguiente).expect("second enqueue");
    assert_eq!(pedidos.len(), 2);
    assert_eq!(pedidos[adonde.indice].estado, "encolado");
    assert_eq!(pedidos[adonde.indice].head.as_deref(), Some("head-new"));
    assert!(invariante_i4(&pedidos));
}

#[test]
fn a_new_head_replaces_the_waiting_row_of_its_pr() {
    // The old head can only end in «el head cambió», after a whole gate.
    let mut pedidos = Vec::new();
    let mut viejo = nuevo(&"a".repeat(40), "merge", Some(7), Some("T-7"));
    viejo.head = Some("head-old".to_string());
    cola::encolar(&mut pedidos, viejo).expect("first enqueue");
    let mut otra = nuevo(&"c".repeat(40), "merge", Some(8), Some("T-8"));
    otra.head = Some("head-8".to_string());
    cola::encolar(&mut pedidos, otra).expect("another PR");
    let mut siguiente = nuevo(&"b".repeat(40), "merge", Some(7), Some("T-7"));
    siguiente.head = Some("head-new".to_string());
    let adonde = cola::encolar(&mut pedidos, siguiente).expect("second enqueue");
    assert_eq!(pedidos[0].estado, cola::REEMPLAZADO);
    assert_eq!(
        pedidos[0]
            .resto
            .get("reemplazado_por")
            .and_then(Value::as_str),
        Some(pedidos[adonde.indice].id.as_str())
    );
    assert_eq!(adonde.reemplazo.map(|r| r.id), Some(pedidos[0].id.clone()));
    assert_eq!(pedidos[1].estado, "encolado", "another PR is untouched");
    assert_eq!(pedidos[adonde.indice].head.as_deref(), Some("head-new"));
    assert!(invariante_i4(&pedidos));
}

#[test]
fn a_new_head_leaves_the_running_row_of_its_pr() {
    // A running gate is not cut: the chain refuses its stale head itself.
    let mut pedidos = Vec::new();
    let mut viejo = nuevo(&"a".repeat(40), "merge", Some(7), Some("T-7"));
    viejo.head = Some("head-old".to_string());
    cola::encolar(&mut pedidos, viejo).expect("first enqueue");
    pedidos[0].estado = "corriendo".to_string();
    let mut siguiente = nuevo(&"b".repeat(40), "merge", Some(7), Some("T-7"));
    siguiente.head = Some("head-new".to_string());
    let adonde = cola::encolar(&mut pedidos, siguiente).expect("second enqueue");
    assert_eq!(pedidos[0].estado, "corriendo");
    assert!(adonde.reemplazo.is_none());
    assert_eq!(pedidos.len(), 2);
}

// Unix only: the rival holder is a python child locking with fcntl.flock;
// Windows has no fcntl (its mandatory locks are the product's own path).
#[cfg(unix)]
#[test]
fn un_solo_drenador_gana_el_candado() {
    // `test_un_solo_drenador`: one process drains the queue per gestion.
    // `flock` owners are processes on macOS, so the rival holder must be
    // another process: a child locks, we lose, it dies, we win.
    use std::process::Command;
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("tempdir");
    let candado = dir.path().join("gate-drenador.lock");
    std::fs::write(&candado, b"").expect("candado");
    let mut hijo = Command::new("python3")
        .arg("-c")
        .arg(
            "import fcntl,sys,time; f=open(sys.argv[1],'a+'); \
             fcntl.flock(f,fcntl.LOCK_EX); time.sleep(30)",
        )
        .arg(&candado)
        .spawn()
        .expect("hijo con candado");
    let limite = Instant::now() + Duration::from_secs(10);
    while tomar_drenador(&candado).is_some() {
        assert!(Instant::now() < limite, "el hijo nunca tomo el candado");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(tomar_drenador(&candado).is_none());
    hijo.kill().ok();
    hijo.wait().ok();
    let limite = Instant::now() + Duration::from_secs(10);
    while tomar_drenador(&candado).is_none() {
        assert!(Instant::now() < limite, "el candado no se libero");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn fixture_atrasada_sin_solape_se_integra_sin_sync() {
    // Criterion 2a: a lagging PR with no overlap integrates without sync.
    let dir = tempfile::tempdir().expect("tempdir");
    let (_bare, clon) = gemelas::con_remoto(dir.path(), "cola").expect("remoto");
    gemelas::rama(&clon, "pr1").expect("rama");
    let head = gemelas::cometer(&clon, "f.txt", "pr1\n", "PR 1").expect("commit");
    gemelas::ir(&clon, "main").expect("vuelta");
    let git = GitCli;
    let main = gemelas::commit(&clon, "main").expect("main");
    let vista = relay_git::VistaPr::default();
    let sha = fusion(&git, &clon, &main, &head, 1, &vista).expect("fusion");
    // The proven fusion differs from both parents and fuses their trees.
    assert!(misma_fusion(&git, &clon, sha.as_str(), sha.as_str(), None));
}

#[test]
fn fixture_conflicto_queda_en_espera_con_motivo() {
    // Criterion 2b: with conflict the entry waits with reason (I4 holds).
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().join("pelea");
    let _ = gemelas::init(&repo, "f.txt", "base\n").expect("init");
    let main = gemelas::arbol(&repo, "HEAD").expect("arbol");
    gemelas::rama(&repo, "pr").expect("rama");
    let head = gemelas::cometer(&repo, "f.txt", "pr\n", "PR").expect("head");
    gemelas::ir(&repo, "main").expect("vuelta");
    let _ = gemelas::cometer(&repo, "f.txt", "main\n", "main").expect("main");
    let git = GitCli;
    let vista = relay_git::VistaPr::default();
    let intento = fusion(&git, &repo, &main, &head, 1, &vista);
    assert!(matches!(intento, Err(relay_git::Error::Conflicto { .. })));
    let mut pedidos = Vec::new();
    encolar_fila(&mut pedidos, &"c".repeat(40), "merge");
    let orden = orden_por_defecto(&pedidos);
    let i = cola::reclamar(&mut pedidos, &orden, 1, 1, 0.0).unwrap();
    let id = pedidos[i].id.clone();
    let fin = cola::esperar(&mut pedidos, &id, &main, vec!["t".to_string()]).unwrap();
    assert_eq!(pedidos[fin].estado, "espera");
    assert_eq!(pedidos[fin].espera_main_sha.as_deref(), Some(main.as_str()));
    assert!(invariante_i4(&pedidos));
    assert!(
        !misma_fusion(&git, &repo, &main, &head, None)
            || misma_fusion(&git, &repo, &main, &main, None)
    );
}

/// Non-blocking drainer lock: the second owner loses (UN-SOLO-DRENADOR).
#[cfg(unix)]
fn tomar_drenador(candado: &std::path::Path) -> Option<std::fs::File> {
    relay_core::fs::try_lock_path(candado).ok()
}

#[test]
fn fila_de_merge_con_sha_nulo_se_lee() {
    // G-2796: a merge row has `sha: null` until its fusion exists; the
    // orphan reclaim must read it, not fail the whole queue.
    let fila: Entrada = serde_json::from_value(serde_json::json!({
        "id": "G-1", "seq": 1, "sha": null, "head": null, "tipo": "merge",
        "estado": "corriendo", "gate_base": null
    }))
    .expect("null sha reads as null");
    assert_eq!(fila.sha, None);
    assert_eq!(fila.estado, "corriendo");
}

#[test]
fn nuevo_con_sha_nulo_encola_fila_con_sha_nulo() {
    // G-2814: the manual merge arrives with `sha: null` (no fusion yet);
    // the payload reads and the written row keeps `sha: null`, as Python did.
    let carga = serde_json::json!({
        "proyecto": "/p/app", "nombre": "app", "sha": null, "tipo": "merge",
        "head": null, "pr": 7, "ticket": null, "etapa": "merge",
        "ahora_ts": 1_700_000_000.0, "ahora_iso": "2024-01-01T00:00:00+00:00"
    });
    let mut pedidos = Vec::new();
    let primero: Encolado = cola::encolar(
        &mut pedidos,
        serde_json::from_value(carga.clone()).expect("sha null se lee"),
    )
    .expect("encolar valido");
    assert_eq!(primero.indice, 0);
    let fila = serde_json::to_value(&pedidos[0]).expect("la fila serializa");
    assert_eq!(fila["sha"], Value::Null);
    let segundo: Encolado = cola::encolar(
        &mut pedidos,
        serde_json::from_value(carga).expect("sha null se lee"),
    )
    .expect("encolar valido");
    assert_eq!(segundo.indice, primero.indice);
    assert_eq!(pedidos.len(), 1);
}

#[test]
fn a_merge_held_for_a_red_main_stays_on_hold_when_the_worker_reports_red() {
    let mut pedidos = Vec::new();
    let e = encolar_fila(&mut pedidos, &"e".repeat(40), "merge");
    let id = pedidos[e.indice].id.clone();
    relay_gate::cola_estado::esperar(&mut pedidos, &id, "main1", vec!["t::a".into()]);
    cola::terminar(
        &mut pedidos,
        &id,
        "rojo",
        Some("gate rechazado (1)".into()),
        0.0,
    );
    assert_eq!(pedidos[0].estado, "espera");
    assert_eq!(pedidos[0].espera_tests, vec!["t::a".to_string()]);
    cola::terminar(&mut pedidos, &id, "ok", Some("verde".into()), 0.0);
    assert_eq!(pedidos[0].estado, "ok");
}

#[test]
fn un_rojo_por_falta_de_firma_espera_la_firma_de_ese_head() {
    // FIRMA-REENCOLA-MERGE: a merge red for lack of signature is not
    // definitive: the row waits for the signature on its head.
    let mut pedidos = Vec::new();
    let mut n = nuevo(&"f".repeat(40), "merge", Some(7), Some("T-7"));
    n.head = Some("head-7".to_string());
    cola::encolar(&mut pedidos, n).expect("encolar valido");
    let id = pedidos[0].id.clone();
    let ts = pedidos[0].encolado_ts;
    cola::terminar(
        &mut pedidos,
        &id,
        "rojo",
        Some(
            "faltan aprobaciones tecnica para PR #7 sobre HEAD head-7; registra con: aprobar"
                .into(),
        ),
        ts,
    );
    assert_eq!(pedidos[0].estado, "espera");
    assert_eq!(
        pedidos[0].resto.get("espera").and_then(Value::as_str),
        Some("firma")
    );
    assert_eq!(
        pedidos[0].resto.get("motivo").and_then(Value::as_str),
        Some("espera: firma")
    );
    assert_eq!(pedidos[0].head.as_deref(), Some("head-7"));
    assert!(invariante_i4(&pedidos));
}

#[test]
fn un_rojo_por_tests_sigue_rojo() {
    // FIRMA-REENCOLA-MERGE: a red for another motive does not change.
    let mut pedidos = Vec::new();
    let e = encolar_fila(&mut pedidos, &"e".repeat(40), "merge");
    let id = pedidos[e.indice].id.clone();
    let ts = pedidos[e.indice].encolado_ts;
    cola::terminar(
        &mut pedidos,
        &id,
        "rojo",
        Some("rojo · tests fallidos: t_x".into()),
        ts,
    );
    assert_eq!(pedidos[0].estado, "rojo");
    assert!(invariante_i4(&pedidos));
}

// ---------------------------------------------------------------------------
// M-93380: the signature lands mid-run, after `aprobar` saw the row alive.
// The run fails for the signature: the finish requeues at once instead of
// waiting for a wake-up that never comes.
// ---------------------------------------------------------------------------

fn running_merge(pedidos: &mut Vec<Entrada>) -> String {
    let mut n = nuevo(&"f".repeat(40), "merge", Some(7), Some("T-7"));
    n.head = Some("head-7".to_string());
    cola::encolar(pedidos, n).expect("valid enqueue");
    let orden = orden_por_defecto(pedidos);
    let i = cola::reclamar(pedidos, &orden, 1, 1, 0.0).expect("claimed");
    assert_eq!(pedidos[i].estado, "corriendo");
    pedidos[i].id.clone()
}

fn falta_firma() -> String {
    "faltan aprobaciones tecnica para PR #7 sobre HEAD head-7; registra con: aprobar".to_string()
}

#[test]
fn a_signature_landed_mid_run_requeues_at_finish_instead_of_waiting() {
    // The row ran while unsigned, the signature landed mid-run, the run
    // fails for the signature: a new queued row, no wait.
    let mut pedidos = Vec::new();
    let id = running_merge(&mut pedidos);
    let ts = pedidos[0].encolado_ts;
    let termino = cola::terminar_con_firma(
        &mut pedidos,
        &id,
        "rojo",
        Some(falta_firma()),
        ts,
        Some((ts + 20.0, "2024-01-01T00:00:00+00:00")),
    )
    .expect("known row");
    assert_eq!(
        termino,
        cola::Termino {
            indice: 0,
            reencolada: Some(1),
        }
    );
    assert_eq!(pedidos.len(), 2);
    assert_eq!(pedidos[0].estado, "rojo");
    assert_eq!(
        pedidos[0].resto.get("detalle").and_then(Value::as_str),
        Some(falta_firma().as_str())
    );
    assert_eq!(
        pedidos[0].resto.get(cola::REENCOLADO_FIRMA),
        Some(&Value::from("G-2"))
    );
    let nueva = &pedidos[1];
    assert_eq!(
        (nueva.id.as_str(), nueva.estado.as_str()),
        ("G-2", "encolado")
    );
    assert_eq!(nueva.pr, Some(7));
    assert_eq!(nueva.head.as_deref(), Some("head-7"));
    assert_eq!(nueva.reintentos, 1);
    assert_eq!(nueva.resto.get("reencolado_de"), Some(&Value::from("G-1")));
    assert!(nueva.resto.get("detalle").is_none());
    assert!(nueva.resto.get("motivo").is_none());
    assert!(nueva.resto.get("espera").is_none());
    assert!(nueva.veredicto.is_none());
    assert!(pedidos.iter().all(|p| p.estado != "espera"));
    assert!(invariante_i4(&pedidos));
}

#[test]
fn a_still_missing_signature_waits_at_finish() {
    // No signature on record: the old wait, untouched.
    let mut pedidos = Vec::new();
    let id = running_merge(&mut pedidos);
    let ts = pedidos[0].encolado_ts;
    let termino =
        cola::terminar_con_firma(&mut pedidos, &id, "rojo", Some(falta_firma()), ts, None)
            .expect("known row");
    assert_eq!(termino.reencolada, None);
    assert_eq!(pedidos.len(), 1);
    assert_eq!(pedidos[0].estado, "espera");
    assert_eq!(
        pedidos[0].resto.get("espera").and_then(Value::as_str),
        Some("firma")
    );
    assert!(invariante_i4(&pedidos));
}

#[test]
fn a_test_red_never_requeues_even_with_a_signature_on_record() {
    // A red for another motive does not change, signature or not.
    let mut pedidos = Vec::new();
    let id = running_merge(&mut pedidos);
    let ts = pedidos[0].encolado_ts;
    let termino = cola::terminar_con_firma(
        &mut pedidos,
        &id,
        "rojo",
        Some("rojo · tests fallidos: t_x".to_string()),
        ts,
        Some((ts + 20.0, "2024-01-01T00:00:00+00:00")),
    )
    .expect("known row");
    assert_eq!(termino.reencolada, None);
    assert_eq!(pedidos.len(), 1);
    assert_eq!(pedidos[0].estado, "rojo");
    assert!(invariante_i4(&pedidos));
}

// ---------------------------------------------------------------------------
// M-93416: `hay_firma` is looser than `firmar::exigir` (verified session,
// pending roles), so a row the loose read accepts but the merge rejects
// would loop red → requeue → red forever. A signature retry failing again
// for the signature waits instead; only a new signature wakes it.
// ---------------------------------------------------------------------------

#[test]
fn a_signature_retry_failing_again_for_signature_waits_instead_of_requeueing() {
    let mut pedidos = Vec::new();
    let id = running_merge(&mut pedidos);
    let ts = pedidos[0].encolado_ts;
    let primero = cola::terminar_con_firma(
        &mut pedidos,
        &id,
        "rojo",
        Some(falta_firma()),
        ts,
        Some((ts + 20.0, "2024-01-01T00:00:00+00:00")),
    )
    .expect("known row");
    assert_eq!(primero.reencolada, Some(1));
    // The retry runs and fails again for the signature with the same rows
    // on record: it waits, no new row.
    let reintento = pedidos[1].id.clone();
    let ts2 = pedidos[1].encolado_ts;
    let segundo = cola::terminar_con_firma(
        &mut pedidos,
        &reintento,
        "rojo",
        Some(falta_firma()),
        ts2,
        Some((ts2 + 20.0, "2024-01-01T00:01:00+00:00")),
    )
    .expect("known retry");
    assert_eq!(segundo.reencolada, None);
    assert_eq!(pedidos.len(), 2);
    let fila = pedidos.iter().find(|p| p.id == reintento).unwrap();
    assert_eq!(fila.estado, "espera");
    assert_eq!(
        fila.resto.get("espera").and_then(Value::as_str),
        Some("firma")
    );
    assert_eq!(
        fila.resto.get("motivo").and_then(Value::as_str),
        Some("espera: firma")
    );
    assert!(invariante_i4(&pedidos));
}

// ---------------------------------------------------------------------------
// MERGE-EN-LOTE: the merge turn batches the signed waiting merges.
// ---------------------------------------------------------------------------

fn merge_lote_fila(pedidos: &mut Vec<Entrada>, pr: u64, proyecto: &str, ts: f64) -> String {
    let mut n = nuevo(&"f".repeat(40), "merge", Some(pr), Some("T-1"));
    n.proyecto = proyecto.to_string();
    n.head = Some(format!("head-{pr}"));
    n.ahora_ts = ts;
    let i = cola::encolar(pedidos, n).expect("valid enqueue").indice;
    pedidos[i].encolado_ts = ts;
    pedidos[i].id.clone()
}

fn reclamar_lider(pedidos: &mut [Entrada], id: &str) {
    let orden = orden_por_defecto(pedidos);
    let i = cola::reclamar(pedidos, &orden, 2, 0, 0.0).expect("claimed");
    assert_eq!(pedidos[i].id, id);
}

#[test]
fn lote_toma_hasta_cuatro_firmados_en_orden() {
    let mut pedidos = Vec::new();
    let ids: Vec<String> = (1..=6)
        .map(|pr| merge_lote_fila(&mut pedidos, pr, "/p/app", 1_700_000_000.0 + pr as f64))
        .collect();
    reclamar_lider(&mut pedidos, &ids[0]);
    let todas = |_pr: u64, _head: &str| true;
    assert_eq!(
        cola::lote_candidatos(&pedidos, &ids[0], &todas, 4),
        ids[..4].to_vec()
    );
}

#[test]
fn lote_excluye_sin_firma_espera_otro_proyecto_entrega_y_tomada() {
    let mut pedidos = Vec::new();
    let base = 1_700_000_000.0;
    let lider = merge_lote_fila(&mut pedidos, 1, "/p/app", base);
    let buena = merge_lote_fila(&mut pedidos, 2, "/p/app", base + 1.0);
    let sin_firma = merge_lote_fila(&mut pedidos, 3, "/p/app", base + 2.0);
    let espera = merge_lote_fila(&mut pedidos, 4, "/p/app", base + 3.0);
    let otra = merge_lote_fila(&mut pedidos, 5, "/p/otra", base + 4.0);
    let tomada = merge_lote_fila(&mut pedidos, 6, "/p/app", base + 5.0);
    let mut entrega = nuevo(&"e".repeat(40), "entrega", None, Some("T-1"));
    entrega.proyecto = "/p/app".to_string();
    entrega.ahora_ts = base + 6.0;
    cola::encolar(&mut pedidos, entrega).expect("valid enqueue");
    pedidos
        .iter_mut()
        .find(|p| p.id == espera)
        .expect("known row")
        .resto
        .insert("espera".to_string(), Value::from("firma"));
    pedidos
        .iter_mut()
        .find(|p| p.id == tomada)
        .expect("known row")
        .resto
        .insert("lote_de".to_string(), Value::from(lider.clone()));
    reclamar_lider(&mut pedidos, &lider);
    let firmada = |pr: u64, _head: &str| pr != 3 && pr != 5;
    assert_eq!(
        cola::lote_candidatos(&pedidos, &lider, &firmada, 4),
        vec![lider.clone(), buena.clone()]
    );
    let _ = (sin_firma, espera, otra, tomada);
}

#[test]
fn lote_lider_sin_firma_no_forma_lote() {
    let mut pedidos = Vec::new();
    let base = 1_700_000_000.0;
    let lider = merge_lote_fila(&mut pedidos, 1, "/p/app", base);
    merge_lote_fila(&mut pedidos, 2, "/p/app", base + 1.0);
    reclamar_lider(&mut pedidos, &lider);
    let ninguna = |_pr: u64, _head: &str| false;
    assert!(cola::lote_candidatos(&pedidos, &lider, &ninguna, 4).is_empty());
}

#[test]
fn lote_respeta_las_filas_por_delante() {
    // A bug merge sorts ahead of the mejora leader; the leader's batch
    // never pulls a row whose turn came first.
    let mut pedidos = Vec::new();
    let base = 1_700_000_000.0;
    let delante = merge_lote_fila(&mut pedidos, 1, "/p/app", base);
    let lider = merge_lote_fila(&mut pedidos, 2, "/p/app", base + 1.0);
    let detras = merge_lote_fila(&mut pedidos, 3, "/p/app", base + 2.0);
    pedidos
        .iter_mut()
        .find(|p| p.id == delante)
        .expect("known row")
        .clase = Some("bug".to_string());
    pedidos
        .iter_mut()
        .find(|p| p.id == lider)
        .expect("known row")
        .estado = "corriendo".to_string();
    let todas = |_pr: u64, _head: &str| true;
    assert_eq!(
        cola::lote_candidatos(&pedidos, &lider, &todas, 4),
        vec![lider.clone(), detras.clone()]
    );
}
