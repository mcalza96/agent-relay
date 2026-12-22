#![forbid(unsafe_code)]

//! Pulse derivation tests (RUST-81): pins behavior of the deleted Python suites.

use relay_observe::pulso::{carga, foto, roles, sellos};
use serde_json::{json, Value};

#[test]
fn photo_counts_todays_merges_from_git_or_the_gate_rows() {
    let hoy = 1_000_000.0;
    let merge = |pr: i64, resultado: &str| json!({"etapa": "mergear-total", "resultado": resultado, "pr": pr, "ticket": "T"});
    let mut p = json!({
        "ahora_ts": hoy + 7_200.0, "hoy_ts": hoy, "devs_vivos": 2,
        "gates": [
            [hoy - 100.0, merge(1, "ok")],
            [hoy + 100.0, merge(2, "ok")],
            [hoy + 200.0, merge(2, "ok")],
            [hoy + 300.0, merge(3, "rojo")],
            [hoy + 400.0, {"etapa": "entrega", "resultado": "ok", "pr": 4}],
        ],
    });
    let f = foto::foto(&p);
    assert_eq!(f["merges_hoy"], 1);
    assert_eq!(f["ahora"]["carga"]["devs"], 2);
    // The log wins over the gate rows, even when it shows no merge.
    p["git_log"] = json!([
        "999000\tMerge pull request #5 from a",
        "1000100\tMerge pull request #6 from b",
        "1000200\tfeat: algo (#7)",
    ]);
    assert_eq!(foto::foto(&p)["merges_hoy"], 2);
    p["git_log"] = json!([]);
    assert_eq!(foto::foto(&p)["merges_hoy"], 0);
}

#[test]
fn sessions_blind_malformed_and_live_counts() {
    let vacio = roles::vacio();
    assert_eq!(roles::sesiones(&Value::Null), vacio);
    assert_eq!(roles::sesiones(&json!({"ciego": true})), vacio);
    assert_eq!(roles::sesiones(&json!({"po": {"buzon": "PO-x"}})), vacio);
    let viva = json!({"ciego": false,
        "po": {"buzon": "PO-x", "estado": "trabajando", "min": 1},
        "pms": [{"buzon": "PM-a", "estado": "trabajando", "min": 1},
                {"buzon": "PM-b", "estado": "ocioso", "min": 2}],
        "lanzables": true});
    let s = roles::sesiones(&viva);
    assert_eq!(s["activos"], 1);
    assert_eq!(s["registrados"], 2);
    assert_eq!(s["alerta"], false);
    let muerta = json!({"ciego": false,
        "po": {"buzon": "PO-x", "estado": "sin sesión", "min": null},
        "pms": [], "lanzables": false});
    assert_eq!(roles::sesiones(&muerta)["alerta"], json!(true));
}

#[test]
fn merge_subjects_dedupe_and_filter_window() {
    assert_eq!(
        sellos::pr_de_merge("Merge pull request #41 from rama"),
        Some(41)
    );
    assert_eq!(sellos::pr_de_merge("feat: algo (#7)"), Some(7));
    assert_eq!(sellos::pr_de_merge("plain commit"), None);
    let lineas = [
        "100.0\tMerge pull request #5 from a",
        "110.0\tMerge pull request #5 from a",
        "50.0\tMerge pull request #6 from b",
        "120.0\tplain commit",
    ];
    assert_eq!(
        sellos::merges_de_lineas(&lineas, 90.0, 130.0),
        vec![(5, 100.0)]
    );
}

#[test]
fn stuck_thresholds_and_load_snapshot() {
    let mut p = json!({"atasco_min": 15.0, "quiet_min": 30.0, "tope_s": 900.0});
    p["buzones_edad"] = json!({"PM-a": {"antigua_min": 20.0, "sin_leer": 3}});
    p["buzones_edad"]["PM-b"] = json!({"antigua_min": 5.0, "sin_leer": 1});
    p["lineas_edad"] = json!({"l1": 45.0, "l2": 5.0});
    let a = carga::atascos(&p, 1_007_200.0);
    assert_eq!(a["buzones"].as_array().unwrap().len(), 1);
    assert_eq!(a["buzones"][0]["buzon"], "PM-a");
    assert_eq!(a["lineas_quietas"].as_array().unwrap().len(), 1);
    p["devs_vivos"] = json!(3);
    p["pedidos"] = json!([{"estado": "corriendo", "id": "g1", "tipo": "gate"}]);
    p["pedidos"][0]["ticket"] = json!("T");
    p["pedidos"][0]["pr"] = json!(1);
    p["pedidos"][0]["inicio_ts"] = json!(1_007_000.0);
    p["carga_ultima"] = json!({"suites": 4, "carga_1m": 2.5, "t": 1_007_100.0});
    let c = carga::carga(&p, 1_007_200.0, 0.0);
    assert_eq!(c["devs"], 3);
    assert_eq!(c["suites"], 4);
    assert_eq!(c["cubierto"], true);
    // NR-FILA-SIN-DUENO-UNICA: a `corriendo` row with no recorded pid is no
    // longer shown as running; it keeps its row with its own label.
    assert_eq!(c["gates"]["corriendo"], 0);
    assert_eq!(c["gates"]["vivos"][0]["estado"], "sin dueño registrado");
    p["carga_ultima"] = Value::Null;
    let ciega = carga::carga(&p, 1_007_200.0, 0.0);
    assert_eq!(ciega["cubierto"], false);
    assert_eq!(ciega["suites"], Value::Null);
    assert_eq!(ciega["registro"], "carga");
}
