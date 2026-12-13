#![forbid(unsafe_code)]

//! Characterization of the `c_*` indicators: fixed input contexts and the
//! expected `(value, n, text)` tuple of each one. Written before the
//! table-and-primitive refactor; every assertion must pass unchanged
//! after it.

use relay_observe::observar::indicadores::*;
use serde_json::{json, Value};

// rustfmt would expand every assertion around its long expected text
// (117 -> ~300 lines) and break the net-negative budget (D-332).
#[rustfmt::skip]
fn contexto() -> Value {
    json!({
        "bloq": {
            "segundo_plano": 3, "solo_lectura": 1, "inbox_read": 2, "no_parsean": 5,
            "por_dia": {"2026-12-02": {"segundo_plano": 1}, "2026-12-01": {"segundo_plano": 2}},
            "por_regla": {"segundo-plano": 9, "question": 7, "aaa": 4}
        },
        "vig": {"destrabes": 2, "interrupciones": 1,
                "por_dia": {"2026-12-02": 1, "2026-12-01": 5}},
        "zombis": {"total": 4, "reinicios": 2,
                   "max_dia": {"2026-12-02": 3, "2026-12-01": 8}},
        "wakes": {"wakes": 6, "lineas": 10,
                  "por_dia": {"2026-12-02": 4, "2026-12-01": 2},
                  "por_buzon": {"b-box": 3, "a-box": 1},
                  "otras": {"x/y": 2}},
        "wbloq": {"total": 7},
        "ack": {"b-box": {"mediana_s": 90.0}, "a-box": {"mediana_s": 30.0}},
        "gates": {"n": 14, "mediana_s": 25.0, "max_s": 50, "rojos": 7, "sin_fallos": 4,
                  "top_fallos": [{"test": "FAIL: test_x", "n": 2}, {"test": "FAIL: test_y", "n": 1}],
                  "cola_n": 3, "cola_mediana_s": 44, "cola_rojos": 2, "sin_reporte": 5,
                  "arboles": 4, "arboles_mixtos": 2},
        "gates_ev": [
            {"resultado": "cache"},
            {"resultado": "ok-incremental"},
            {"pr": 11},
            {"pr": 11, "etapa": "fusionado"},
            {"pr": 12, "etapa": "fusionado"},
            {"etapa": "rojo-sin-fix", "resultado": "rojo"},
            {"etapa": "rojo-sin-fix", "resultado": "ok"},
            {"etapa": "rojo-sin-fix", "resultado": "error"},
            {"etapa": "main-post-merge", "sha": "abc"},
            {"etapa": "main-post-merge", "sha": ""},
            {"etapa": "mergear", "resultado": "rechazo", "motivo": "candados y conflicto"},
            {"etapa": "mergear-total", "resultado": "error", "motivo": "tope alcanzado"},
            {"etapa": "mergear", "resultado": "rechazo", "motivo": "cola en curso"},
            {"etapa": "entrega", "resultado": "rojo", "fallos": ["FAIL: test_x"]},
            {"etapa": "entrega", "resultado": "ok"},
            {"ticket": "T-1", "etapa": "entrega", "inicio": 1000.0},
            {"ticket": "T-1", "etapa": "main-post-merge", "inicio": 8200.0}
        ],
        "reap_ev": [{"duracion_s": 3.0}, {"duracion_s": 7.0}],
        "espera_edades": [2.0, 4.0, 9.0],
        "bloqueo_edades": [1.5, 8.0],
        "entregas": {"total": 3, "con_pr": 2,
                     "por_status": [["delivered", 2], ["superseded", 1]],
                     "por_despliegue": [["ok", 1], ["None", 2]]}
    })
}

#[test]
#[rustfmt::skip]
fn indicator_outputs_match_characterization() {
    let c = contexto();
    assert_eq!(c_segundo_plano(&c), (json!(3), json!(3),
        "bloqueos=3 (2026-12-01: 2, 2026-12-02: 1); solo-lectura=1 inbox=2 (candidatos a falso positivo)".to_string()));
    assert_eq!(c_guard_otras(&c), (json!(11), json!(5), "aaa=4, question=7; no-parsean=5".to_string()));
    assert_eq!(c_gate(&c), (json!(14), json!(1),
        "gates=14 mediana_s=25.0 max_s=50 rojos=7 (sin_fallos=4 top=FAIL: test_x=2, FAIL: test_y=1); cache=1".to_string()));
    assert_eq!(c_campo("rojos", &c), (json!(7), json!(14), "rojos=7".to_string()));
    assert_eq!(c_vigilante(&c), (json!(2), json!(3),
        "destrabes=2 interrupciones=1 (2026-12-01: 5, 2026-12-02: 1)".to_string()));
    assert_eq!(c_reap(&c), (json!(2), json!(2), "reaps=2 mediana_s=5.0".to_string()));
    assert_eq!(c_zombis(&c), (json!(4), json!(2),
        "max=2026-12-01: 8, 2026-12-02: 3 reinicios=2".to_string()));
    assert_eq!(c_wake(&c), (json!(6), json!(6),
        "wakes=6 lineas=10 (2026-12-01: 2, 2026-12-02: 4); por-buzon: a-box=1, b-box=3; otras: x/y=2; bloqueados=7; ack-mediana-s: a-box=30s, b-box=90s".to_string()));
    assert_eq!(c_merge_cola(&c), (json!(2), json!(2),
        "colas(pr nulo)=3 mediana_s=44; suites-por-PR: 2 PRs, 5 suites".to_string()));
    assert_eq!(c_politica(&c), (json!(5), json!(14), "gates-sin-reporte=5 de 14".to_string()));
    assert_eq!(c_sin_question(&c), (json!(7), json!(2), "question=7 en 2 días".to_string()));
    assert_eq!(c_candados(&c), (json!(1), json!(1), "candados=1 de 3 rechazos de mergear".to_string()));
    assert_eq!(c_motivo(&["conflicto", "solapamiento"], &c), (json!(1), json!(1),
        "conflicto+solapamiento=1 de 3 rechazos de mergear".to_string()));
    assert_eq!(c_rojo_sin_fix(&c), (json!(1), json!(3), "detecta=1 no-detecta=1 de 3".to_string()));
    assert_eq!(c_cola_rojos(&c), (json!(2), json!(3), "rojos-cola=2 de 3 colas (pr nulo)".to_string()));
    assert_eq!(c_gate_rapido(&c), (json!(1), json!(17), "incremental=1 de 17 corridas".to_string()));
    assert_eq!(c_suite(&c), (json!(25.0), json!(14),
        "mediana_s=25.0 max_s=50; flaky: 2 árboles con rojo y verde de 4".to_string()));
    assert_eq!(c_merge_al_dia(&c), (json!(1), json!(1), "merges=1".to_string()));
    assert_eq!(c_cierre(&c), (json!(3), json!(3),
        "recibos=3 status={'delivered': 2, 'superseded': 1} despliegue={'ok': 1, 'None': 2} con-pr=2".to_string()));
    assert_eq!(c_tasa_devoluciones(&c), (json!(0.667), json!(3),
        "tasa=0.667 devoluciones=2 de 3 entregas".to_string()));
    assert_eq!(c_lead_time(&c), (json!(7200.0), json!(1), "mediana_s=7200.0 de 1 pedidos".to_string()));
    assert_eq!(c_ack(&c), (json!(60.0), json!(2), "mediana_s=60.0".to_string()));
    assert_eq!(c_wbloq(&c), (json!(7), json!(7), "bloqueados=7".to_string()));
    assert_eq!(c_espera(&c), (json!(4.0), json!(3), "p50=4.0h max=9.0h de 3 pendientes".to_string()));
    assert_eq!(c_lanzamientos_bloqueados(&c), (json!(2), json!(2), "bloqueados=2 mas-viejo=8.0h".to_string()));

    // Empty branches: absent sources read as zero / null, never panic.
    let e = json!({});
    assert_eq!(c_segundo_plano(&e), (json!(0), json!(0),
        "bloqueos=0 (); solo-lectura=0 inbox=0 (candidatos a falso positivo)".to_string()));
    assert_eq!(c_guard_otras(&e), (json!(0), json!(0), "-; no-parsean=0".to_string()));
    assert_eq!(c_gate_rapido(&e), (Value::Null, json!(0), "incremental=0 de 0 corridas".to_string()));
    assert_eq!(c_motivo(&["x"], &e), (Value::Null, json!(0), "x=0 de 0 rechazos de mergear".to_string()));
    assert_eq!(c_wake(&e), (json!(0), json!(0),
        "wakes=0 lineas=0 (); por-buzon: ; otras: ; bloqueados=0; ack-mediana-s: s/d".to_string()));
    assert_eq!(c_zombis(&e), (json!(0), json!(0), "max= reinicios=0".to_string()));
    assert_eq!(c_vigilante(&e), (json!(0), json!(0), "destrabes=0 interrupciones=0 ()".to_string()));
    assert_eq!(c_reap(&e), (json!(0), json!(0), "reaps=0 mediana_s=None".to_string()));
    assert_eq!(c_cierre(&e), (json!(0), json!(0), "recibos=0 status=- despliegue=- con-pr=0".to_string()));
    assert_eq!(c_suite(&e), (Value::Null, Value::Null,
        "mediana_s=None max_s=None; flaky: CIEGO (las filas no traen el SHA del árbol)".to_string()));
    assert_eq!(c_espera(&e), (json!(0.0), json!(0), "p50=0.0h max=0.0h de 0 pendientes".to_string()));
    assert_eq!(c_ack(&e), (Value::Null, json!(0), "mediana_s=None".to_string()));
    assert_eq!(c_wbloq(&e), (Value::Null, json!(0), "bloqueados=None".to_string()));
}
