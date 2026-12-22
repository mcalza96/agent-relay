#![forbid(unsafe_code)]

//! Pulse derivation tests (RUST-81): pins behavior of the deleted Python suites.

use relay_observe::pulso::{
    abierta, carga, causa_devolucion, enriquece, es_corrida_gate, es_entrega, es_rojo_real, foto,
    relojes, rojo_sin_fix_estado, roles, sellos, tarifa, tokens,
};
use serde_json::{json, Value};

fn base(ahora: f64, hoy: f64) -> Value {
    json!({
        "ahora_ts": ahora, "hoy_ts": hoy, "un_hora_ts": ahora - 3600.0,
        "tz_offset_s": 0.0, "ventana_infra_s": 1800.0,
        "gates": [], "abiertas": [], "pedidos": [], "por_lanzar": [],
        "lanzamientos": {}, "aprobaciones": [], "wakes": [], "ticks": [],
        "costo": [], "metricas_dev": [], "tokens": [],
        "precios": {},
        "inicio_mes_ts": hoy, "inicio_anterior_ts": hoy - 86400.0 * 30.0,
        "tokens_ausente": true, "tokens_desde": Value::Null,
        "cobertura_fuentes": {}, "buzones_edad": {}, "lineas_edad": {},
        "devs_vivos": 0, "gates_ciego": false, "carga_ultima": Value::Null,
        "relojes": {"claves": [], "tareas": {}, "periodos": {}, "tope_fraccion": 0.1},
        "muestra": {"ciego": true},
        "atasco_min": 15.0, "quiet_min": 30.0, "tope_s": 900.0,
    })
}

fn fila_tokens(
    rol: &str,
    buzon: Option<&str>,
    modelo: Option<&str>,
    entrada: i64,
    cache: i64,
    salida: i64,
) -> Value {
    json!({"rol": rol, "buzon": buzon, "harness": "h-x",
           "sesion": "s1", "modelo": modelo,
           "entrada": entrada, "cache": cache, "salida": salida})
}

fn row(etapa: &str, resultado: &str) -> Value {
    json!({"etapa": etapa, "resultado": resultado})
}

#[test]
fn real_red_only_for_actual_failures() {
    assert!(es_rojo_real(&row("incremental", "rojo")));
    assert!(es_rojo_real(&row("incremental", "error")));
    for ev in [
        row("incremental", "ok"),
        row("incremental", "cache"),
        row("incremental", "ok-incremental"),
        row("rojo-sin-fix", "rojo"),
        json!({"etapa": "incremental"}),
    ] {
        assert!(!es_rojo_real(&ev), "{ev}");
    }
}

#[test]
fn gate_runs_are_merged_or_missing_only() {
    assert!(es_corrida_gate(&json!({})));
    assert!(es_corrida_gate(&json!({"etapa": "fusionado"})));
    assert!(!es_corrida_gate(&json!({"etapa": "entrega"})));
    assert!(!es_corrida_gate(&json!({"etapa": "mergear-total"})));
}

#[test]
fn rojo_sin_fix_states() {
    let r = |s: &str| json!({"etapa": "rojo-sin-fix", "resultado": s});
    assert_eq!(rojo_sin_fix_estado(&r("rojo")), Some("detecta"));
    assert_eq!(rojo_sin_fix_estado(&r("ok")), Some("no-detecta"));
    assert_eq!(rojo_sin_fix_estado(&r("tope")), Some("tope"));
    assert_eq!(rojo_sin_fix_estado(&row("fusionado", "rojo")), None);
    let cached = json!({"etapa": "rojo-sin-fix", "resultado": "rojo", "cache": true});
    assert_eq!(rojo_sin_fix_estado(&cached), None);
}

#[test]
fn delivery_and_return_cause_priority() {
    assert!(es_entrega(&json!({"etapa": "entrega"})));
    assert!(es_entrega(&json!({"etapa": "incremental"})));
    assert!(!es_entrega(&json!({"etapa": "fusionado"})));
    let others = vec![(5.0, "T2".to_string(), vec!["a".to_string()])];
    let causa = |ev: &Value, ids: &[String], t: f64| causa_devolucion(ev, ids, &others, t, 1800.0);
    let mut sup = row("incremental", "rojo");
    sup["id"] = json!("g1");
    sup["superseded"] = json!(true);
    assert_eq!(causa(&sup, &[], 0.0), Some("reemplazada"));
    let mut by_id = row("incremental", "rojo");
    by_id["id"] = json!("g2");
    assert_eq!(causa(&by_id, &["g2".to_string()], 0.0), Some("reemplazada"));
    let mut red = row("incremental", "rojo");
    red["ticket"] = json!("T1");
    red["fallos"] = json!(["FAIL: a"]);
    assert_eq!(causa(&red, &[], 10.0), Some("rojo-infra"));
    assert_eq!(causa(&red, &[], 100_000.0), Some("rojo-dev"));
    assert_eq!(causa(&row("fusionado", "rojo"), &[], 0.0), None);
}

#[test]
fn foto_schema_and_returns_deduped() {
    let hoy = 1_000_000.0;
    let mut p = base(1_007_200.0, hoy);
    let mut red = row("incremental", "rojo");
    red["ticket"] = json!("T1");
    red["fallos"] = json!(["FAIL: a"]);
    p["gates"] = json!([[hoy + 100.0, red.clone()], [hoy + 110.0, red]]);
    // A retired-ledger row and its coverage entry change nothing.
    p["costo"] = json!([[hoy + 50.0, {"tarea": "skill", "cpu_ms": 10.0}]]);
    p["cobertura_fuentes"] = json!({"costo-fondo": {"ausente": false, "desde": hoy}});
    let f = foto::foto(&p);
    assert_eq!(f["esquema"], 1);
    assert!(f["ventanas"]["1h"].is_object() && f["ventanas"]["hoy"].is_object());
    let d = &f["ventanas"]["hoy"]["flujo"]["devoluciones"];
    assert_eq!(d["total"], 1);
    let fondo = &f["ventanas"]["hoy"]["fondo"];
    assert!(fondo.get("cpu").is_none(), "{fondo:?}");
    assert!(fondo.get("despertares").is_some() && fondo.get("ticks_omitidos").is_some());
}

#[test]
fn first_pass_counts_first_row_per_ticket() {
    let hoy = 1_000_000.0;
    let mut p = base(1_007_200.0, hoy);
    let mut ok = row("incremental", "ok");
    ok["ticket"] = json!("T1");
    let mut bad = row("incremental", "rojo");
    bad["ticket"] = json!("T1");
    bad["fallos"] = json!(["FAIL: a"]);
    p["gates"] = json!([[hoy + 100.0, ok], [hoy + 200.0, bad]]);
    let f = foto::foto(&p);
    let fp = &f["ventanas"]["hoy"]["flujo"]["primera_pasada"];
    assert_eq!(fp["n"], 1);
    assert_eq!(fp["ok"], 1);
}

#[test]
fn infra_red_skips_first_pass_but_gate_reds_count() {
    let hoy = 1_000_000.0;
    let mut p = base(1_007_200.0, hoy);
    let mut infra = row("incremental", "rojo");
    infra["ticket"] = json!("T9");
    let mut ok = row("incremental", "ok");
    ok["ticket"] = json!("T9");
    p["gates"] = json!([
        [hoy + 100.0, infra],
        [hoy + 200.0, ok],
        [hoy + 300.0, row("fusionado", "rojo")]
    ]);
    let f = foto::foto(&p);
    let fp = &f["ventanas"]["hoy"]["flujo"]["primera_pasada"];
    assert_eq!((fp["n"].clone(), fp["ok"].clone()), (json!(1), json!(1)));
    assert_eq!(f["ventanas"]["hoy"]["gate"]["rojos"], 1);
}

#[test]
fn cycle_segment_medians_and_hourly_merges() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["lanzamientos"] = json!({"L1": {"ts": 900_000.0, "ticket": "T1"}});
    p["lanzamientos"]["L2"] = json!({"ts": 900_000.0, "ticket": "T2"});
    p["pedidos"] = json!([
        {"tipo": "entrega", "estado": "ok", "fin": 950_000.0, "pr": 1, "ticket": "T1"},
        {"tipo": "entrega", "estado": "ok", "fin": 960_000.0, "pr": 2, "ticket": "T2"},
    ]);
    p["aprobaciones"] = json!([[970_000.0, {"pr": 1}], [980_000.0, {"pr": 2}]]);
    let mg = |pr: i64, ticket: &str, inicio: f64| json!({"etapa": "mergear-total", "resultado": "ok", "pr": pr, "ticket": ticket, "inicio": inicio});
    p["gates"] = json!([
        [1_001_000.0, mg(1, "T1", 990_000.0)],
        [1_002_000.0, mg(2, "T2", 995_000.0)],
    ]);
    let c = enriquece::ciclo(&p);
    assert_eq!(c["hoy"]["n"], 2);
    assert_eq!(c["hoy"]["lanzar_entrega"]["p50"], 55_000);
    assert_eq!(c["hoy"]["total"]["p50"], 92_500);
    assert_eq!(c["merges_por_hora"].as_array().unwrap().len(), 3);
}

#[test]
fn yesterday_window_counts() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    let ev = |e: &str, r: &str, w: i64| json!({"etapa": e, "resultado": r, "espera_s": w});
    let mut m = ev("mergear-total", "ok", 10);
    m["ticket"] = json!("T");
    m["pr"] = json!(9);
    m["inicio"] = json!(919_000.0);
    p["gates"] = json!([
        [920_000.0, m],
        [920_100.0, ev("incremental", "ok", 20)],
        [920_200.0, ev("incremental", "rojo", 30)]
    ]);
    let a = enriquece::ayer(&p);
    assert_eq!(a["desde"], 913_600.0);
    assert_eq!(a["hasta"], 920_800.0);
    assert_eq!(a["merges"], 1);
    assert_eq!(a["entregas"], 2);
    assert_eq!(a["rojos"], 1);
    assert_eq!(a["espera"]["p50"], 20);
    assert_eq!(a["espera"]["p90"], 30);
}

#[test]
fn lines_aggregate_launches_and_tokens() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["lanzamientos"] = json!({"L1": {"ts": 1_000_100.0, "pm": "PM-a", "ticket": "T1"}});
    p["tokens"] = json!([[
        1_000_200.0,
        fila_tokens("dev", Some("PM-a"), Some("m-x"), 100, 900, 0)
    ]]);
    let filas = enriquece::lineas(&p)["hoy"].clone();
    let arr = filas.as_array().unwrap();
    let pm = arr.iter().find(|f| f["pm"] == "PM-a").unwrap();
    assert_eq!(pm["lanz"], 1);
    assert_eq!(pm["merges"], 0);
    assert_eq!(pm["tok_devs"], 1000);
}

#[test]
fn token_summary_counts_and_cache_share() {
    let r = tokens::resumen_tokens(&[
        vec![json!(100), json!(900), json!(0)],
        vec![json!(0), json!(0), json!(100)],
    ]);
    assert_eq!(r["n"], 2);
    assert_eq!(r["total"], 1100);
    assert_eq!(r["tok_p50"], 550);
    assert_eq!(r["cache_pct"], 90);
    assert_eq!(r["entrada"], 100);
    assert_eq!(r["cache"], 900);
    assert_eq!(r["salida"], 100);
    let empty = tokens::resumen_tokens(&[]);
    assert_eq!(empty["n"], 0);
    assert_eq!(empty["total"], Value::Null);
}

#[test]
fn incomplete_rows_without_a_trio_never_count() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["tokens"] = json!([
        [
            1_000_100.0,
            fila_tokens("pm", Some("PM-a"), Some("m-x"), 10, 0, 0)
        ],
        [
            1_000_200.0,
            json!({"rol": "pm", "buzon": "PM-a", "sesion": "s1"})
        ],
    ]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 1, "{filas:?}");
    assert_eq!(filas[0]["hoy"]["tokens"], 10);
}

#[test]
fn blind_cost_without_tariff_never_zero() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    p["tokens"] = json!([[
        1_000_100.0,
        fila_tokens("pm", Some("PM-a"), Some("m-x"), 10, 0, 0)
    ]]);
    let s = tokens::seccion_tokens(&p);
    let fila = &s["roles"].as_array().unwrap()[0];
    assert_eq!(fila["1h"]["costo_usd"], Value::Null);
    assert_eq!(fila["mes"]["ciego_tokens"], 10);
}

#[test]
fn token_sections_skip_only_synthetic() {
    // The reader drops only the `<synthetic>` sampler mark before any
    // count: named rows and rows without a model still count (model None,
    // no USD, never named downstream). The panel never sees synthetic rows.
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["precios"] = json!({"m-x": {"entrada": 1.0, "cache": 1.0, "salida": 1.0}});
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    p["tokens"] = json!([
        [1_006_000.0, fila_tokens("dev", None, Some("m-x"), 10, 0, 0)],
        [
            1_006_000.0,
            fila_tokens("pm", Some("PM-a"), Some("<synthetic>"), 50, 5, 5)
        ],
        [1_006_000.0, fila_tokens("pm", Some("PM-a"), None, 9, 0, 0)],
        [
            1_006_000.0,
            fila_tokens("pm", Some("PM-a"), Some("m-y"), 50, 5, 5)
        ],
    ]);
    let s = tokens::seccion_tokens(&p);
    // The named models remain plus one model-less row; the synthetic row
    // adds no count anywhere.
    let filas = s["roles"].as_array().unwrap();
    let mut modelos: Vec<String> = filas
        .iter()
        .map(|f| match f.get("modelo") {
            None | Some(Value::Null) => "None".to_string(),
            Some(Value::String(m)) => m.clone(),
            Some(otro) => otro.to_string(),
        })
        .collect();
    modelos.sort();
    modelos.dedup();
    assert_eq!(modelos, vec!["None", "m-x", "m-y"], "{filas:?}");
    assert!(
        !filas
            .iter()
            .any(|f| f.get("modelo").and_then(Value::as_str) == Some("<synthetic>")),
        "{filas:?}"
    );
    // The tariffed row carries cost; the tariff-less named row and the
    // model-less one carry tokens without USD.
    let mx = filas
        .iter()
        .find(|f| f.get("modelo").and_then(Value::as_str) == Some("m-x"))
        .unwrap();
    assert!(mx["mes"]["costo_usd"].as_f64().is_some(), "{filas:?}");
    let my = filas
        .iter()
        .find(|f| f.get("modelo").and_then(Value::as_str) == Some("m-y"))
        .unwrap();
    assert_eq!(my["mes"]["tokens"], 60);
    assert_eq!(my["mes"]["costo_usd"], Value::Null);
    let sin: Vec<&Value> = filas
        .iter()
        .filter(|f| f.get("modelo").is_none_or(Value::is_null))
        .collect();
    assert_eq!(sin.len(), 1, "{filas:?}");
    assert_eq!(sin[0]["mes"]["tokens"], 9);
    assert_eq!(sin[0]["mes"]["costo_usd"], Value::Null);
    assert_eq!(s["devs"]["hoy"]["por_modelo"]["m-x"]["total"], 10);
}

#[test]
fn pm_row_without_model_still_counts_today_and_month() {
    // A PM row without a model but with tokens keeps adding to the today
    // and month totals (model None, no USD): dropping it undercounted the
    // month by billions in the live panel.
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    p["tokens"] = json!([[1_006_000.0, fila_tokens("pm", Some("PM-a"), None, 7, 0, 0),]]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 1, "{filas:?}");
    let fila = &filas[0];
    assert!(fila.get("modelo").is_none_or(Value::is_null), "{fila:?}");
    assert_eq!(fila["hoy"]["tokens"], 7);
    assert_eq!(fila["mes"]["tokens"], 7);
    assert_eq!(fila["hoy"]["costo_usd"], Value::Null);
    assert_eq!(fila["mes"]["costo_usd"], Value::Null);
}

#[test]
fn clock_delay_levels_and_empty_clock_listed() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    let nombres = ["lento", "tibio", "roto", "mudo"];
    let mut cfg = json!({"claves": [], "tareas": {}, "periodos": {}, "tope_fraccion": 0.1});
    for n in nombres {
        let clave = format!("{n}_intervalo_s");
        cfg["claves"].as_array_mut().unwrap().push(json!(clave));
        cfg["tareas"][clave.clone()] = json!(n);
        cfg["periodos"][clave] = json!(100.0);
    }
    p["relojes"] = cfg;
    p["costo"] = json!([
        [1_006_950.0, {"tarea": "lento", "duracion_ms": 5, "cpu_ms": 1}],
        [1_007_050.0, {"tarea": "tibio", "duracion_ms": 5, "cpu_ms": 1}],
        [1_003_700.0, {"tarea": "roto", "duracion_ms": 5, "cpu_ms": 1}],
    ]);
    let filas = relojes::relojes(&p, ahora, ahora - 3600.0, hoy);
    let nivel = |reloj: &str| filas.iter().find(|f| f["reloj"] == reloj).unwrap()["nivel"].clone();
    assert_eq!(nivel("lento"), "regular"); // atraso 150 / period 100
    assert_eq!(nivel("tibio"), "bueno"); // atraso 50 / period 100
    assert_eq!(nivel("roto"), "malo"); // atraso 3400, over two periods
    let mudo = filas.iter().find(|f| f["reloj"] == "mudo").unwrap();
    assert_eq!(mudo["corridas"], Value::Null); // listed, never hidden
    assert!(filas.iter().any(|f| f["reloj"] == "pulso"));
}

#[test]
fn pulse_clock_doubles_when_over_cap() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["costo"] = json!([
        [1_007_100.0, {"tarea": "pulso", "duracion_ms": 5, "cpu_ms": 50}],
        [1_007_100.0, {"tarea": "otro", "duracion_ms": 5, "cpu_ms": 10}],
    ]);
    let filas = relojes::relojes(&p, ahora, ahora - 3600.0, hoy);
    let pulso = filas.iter().find(|f| f["reloj"] == "pulso").unwrap();
    assert_eq!(pulso["excedido"], true);
    assert_eq!(pulso["nivel"], "malo");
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
fn open_queue_urgency_order_and_dash() {
    let ahora = 1_007_200.0;
    let mut p = base(ahora, 1_000_000.0);
    p["pedidos"] = json!([
        {"tipo": "registro", "estado": "error", "pr": 3, "ticket": "T-d",
         "fin": 1_007_000.0, "encolado_ts": 1_006_000.0, "detalle": "boom"},
        {"tipo": "gate", "estado": "encolado", "pr": 4, "ticket": "T-c",
         "quien": "PM-a", "encolado_ts": 1_007_000.0},
    ]);
    p["abiertas"] = json!([["g9", null, {"pr": 5}, "PM-b", "T-r"]]);
    p["lanzamientos"] = json!({"g9": {"ts": 1_007_000.0}});
    p["por_lanzar"] = json!([{"ticket": "T-p", "pm": "PM-c"}]);
    let filas = abierta::en_curso(&p);
    assert_eq!(filas[0]["etapa"], "devuelta");
    assert_eq!(filas[1]["etapa"], "gate cola");
    assert_eq!(filas[2]["etapa"], "revisión");
    let pendiente = filas
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["etapa"] == "por lanzar");
    assert_eq!(pendiente.unwrap()["minutos"], "—"); // no stamp, never zero
}

#[test]
fn reasons_null_without_queue_today_else_percentages() {
    let mut p = base(1_007_200.0, 1_000_000.0);
    let f = foto::foto(&p);
    assert_eq!(abierta::razones(&p, &f), Value::Null);
    p["pedidos"] = json!([{"fin": 1_000_100.0, "inicio_ts": 1_000_000.0, "ticket": "T1"}]);
    let f2 = foto::foto(&p);
    let r = abierta::razones(&p, &f2);
    assert!(r["1h"]["rojas"].is_array() && r["1h"]["cache"].is_array());
    assert!(r["larga"].is_array());
    assert!(r.get("cpu").is_none(), "{r:?}");
}

#[test]
fn stuck_thresholds_and_load_snapshot() {
    let mut p = base(1_007_200.0, 1_000_000.0);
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

// TOKENS-FUENTE-UNICA: every window filters the same store rows.

// One PM with today messages renders a single row with its model and USD
// (never a `null` model row plus a blind twin).
#[test]
fn pm_with_today_messages_is_a_single_row_with_model_and_usd() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["precios"] = json!({"m-x": {"entrada": 1.0, "cache": 0.5, "salida": 2.0}});
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    p["tokens"] = json!([
        [
            1_007_000.0,
            fila_tokens("pm", Some("PM-eje"), Some("m-x"), 100, 900, 0)
        ],
        [
            1_007_100.0,
            fila_tokens("pm", Some("PM-eje"), Some("m-x"), 0, 0, 100)
        ],
    ]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 1, "{filas:?}");
    let fila = &filas[0];
    assert_eq!(fila["rol"], "pm");
    assert_eq!(fila["buzon"], "PM-eje");
    assert_eq!(fila["modelo"], "m-x");
    assert_eq!(fila["hoy"]["tokens"], 1100);
    assert_eq!(fila["1h"]["tokens"], 1100);
    assert_eq!(fila["mes"]["tokens"], 1100);
    // (100*1 + 900*0.5 + 100*2) / 1e6.
    assert_eq!(fila["hoy"]["costo_usd"], 0.00075);
    assert_eq!(fila["mes"]["costo_usd"], 0.00075);
    assert_eq!(fila["ciego"], false);
}

// TARIFAS-UNA-FUENTE: the stores register `<proveedor>/<id>` but the
// tariff keys are bare ids. The lookup tries the full id first and then
// the bare one; the panel keeps showing the full id.
#[test]
fn tarifa_con_prefijo_de_proveedor_usa_la_tarifa_base() {
    let precios = json!({"m-x": {"entrada": 1.0, "cache": 0.5, "salida": 2.0}});
    assert_eq!(
        tarifa(&precios, Some("prov/m-x")),
        tarifa(&precios, Some("m-x"))
    );
    assert!(
        tarifa(&precios, Some("prov/m-x")).is_some(),
        "prefixed id values at its bare tariff"
    );
    assert!(
        tarifa(&precios, Some("prov/m-sin-tarifa")).is_none(),
        "no tariff anywhere stays untariffed"
    );
    // The full id wins when both exist.
    let ambos = json!({
        "m-x": {"entrada": 1.0, "cache": 0.5, "salida": 2.0},
        "prov/m-x": {"entrada": 10.0, "cache": 5.0, "salida": 20.0},
    });
    assert_eq!(tarifa(&ambos, Some("prov/m-x")), Some([10.0, 5.0, 20.0]));
}

// A dev and the PO with today messages both show 1h and today.
#[test]
fn dev_and_po_with_today_messages_have_1h_and_today() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["precios"] = json!({
        "m-x": {"entrada": 1.0, "cache": 0.5, "salida": 2.0},
        "m-y": {"entrada": 1.0, "cache": 0.5, "salida": 2.0},
    });
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    p["tokens"] = json!([
        [1_007_000.0, fila_tokens("dev", None, Some("m-x"), 10, 0, 0)],
        [
            1_007_050.0,
            fila_tokens("po", Some("PO"), Some("m-y"), 5, 0, 5)
        ],
    ]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 2, "{filas:?}");
    let dev = filas.iter().find(|f| f["rol"] == "dev").expect("dev");
    assert_eq!(dev["buzon"], Value::Null);
    assert_eq!(dev["1h"]["tokens"], 10);
    assert_eq!(dev["hoy"]["tokens"], 10);
    let po = filas.iter().find(|f| f["rol"] == "po").expect("po");
    assert_eq!(po["buzon"], "PO");
    assert_eq!(po["1h"]["tokens"], 10);
    assert_eq!(po["hoy"]["tokens"], 10);
}

// The previous month window is computed from the same rows.
#[test]
fn previous_month_is_computed() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["precios"] = json!({"m-x": {"entrada": 1.0, "cache": 0.5, "salida": 2.0}});
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy - 86400.0 * 30.0);
    p["tokens"] = json!([[
        hoy - 1000.0,
        fila_tokens("pm", Some("PM-a"), Some("m-x"), 100, 0, 0)
    ],]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 1, "{filas:?}");
    let fila = &filas[0];
    assert_eq!(fila["1h"]["tokens"], Value::Null);
    assert_eq!(fila["hoy"]["tokens"], Value::Null);
    assert_eq!(fila["mes"]["tokens"], Value::Null);
    assert_eq!(fila["anterior"]["tokens"], 100);
    assert_eq!(fila["anterior"]["costo_usd"], 0.0001);
}

// Two models on one mailbox keep a stable order: rows sort by role, then
// mailbox, then model, so the panel never flips them between refreshes.
#[test]
fn two_models_on_one_mailbox_sort_by_model() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["precios"] = json!({
        "m-uno": {"entrada": 1.0, "cache": 0.5, "salida": 2.0},
        "m-dos": {"entrada": 1.0, "cache": 0.5, "salida": 2.0},
    });
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    // Inserted out of order on purpose: the later row names the model that
    // sorts first.
    p["tokens"] = json!([
        [
            1_007_000.0,
            fila_tokens("pm", Some("PM-a"), Some("m-uno"), 10, 0, 0)
        ],
        [
            1_007_100.0,
            fila_tokens("pm", Some("PM-a"), Some("m-dos"), 20, 0, 0)
        ],
    ]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 2, "{filas:?}");
    let modelos: Vec<&str> = filas
        .iter()
        .map(|f| f["modelo"].as_str().expect("model names the row"))
        .collect();
    assert_eq!(modelos, vec!["m-dos", "m-uno"], "{filas:?}");
}

// One session on two models yields two rows with their model, never one
// with `null`.
#[test]
fn session_with_two_models_yields_two_rows() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["precios"] = json!({
        "m-uno": {"entrada": 1.0, "cache": 0.5, "salida": 2.0},
        "m-dos": {"entrada": 1.0, "cache": 0.5, "salida": 2.0},
    });
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    p["tokens"] = json!([
        [
            1_007_000.0,
            fila_tokens("pm", Some("PM-a"), Some("m-uno"), 10, 0, 0)
        ],
        [
            1_007_100.0,
            fila_tokens("pm", Some("PM-a"), Some("m-dos"), 20, 0, 0)
        ],
    ]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 2, "{filas:?}");
    let modelos: Vec<&str> = filas
        .iter()
        .map(|f| f["modelo"].as_str().expect("model names the row"))
        .collect();
    assert!(
        modelos.contains(&"m-uno") && modelos.contains(&"m-dos"),
        "{filas:?}"
    );
    let uno = filas.iter().find(|f| f["modelo"] == "m-uno").unwrap();
    assert_eq!(uno["hoy"]["tokens"], 10);
    let dos = filas.iter().find(|f| f["modelo"] == "m-dos").unwrap();
    assert_eq!(dos["hoy"]["tokens"], 20);
}

// PANEL-SIN-DATO-HONESTO: every emitted row carries its blind reason —
// explicit null when the store was read. The panel only renders `ciego`
// for rows whose reason says the source never delivered.
#[test]
fn filas_emitidas_llevan_razon_nula_cuando_la_fuente_se_leyo() {
    let (hoy, ahora) = (1_000_000.0, 1_007_200.0);
    let mut p = base(ahora, hoy);
    p["precios"] = json!({"m-x": {"entrada": 1.0, "cache": 0.5, "salida": 2.0}});
    p["tokens_ausente"] = json!(false);
    p["tokens_desde"] = json!(hoy);
    p["tokens"] = json!([[
        1_007_000.0,
        fila_tokens("pm", Some("PM-a"), Some("m-x"), 10, 0, 0)
    ],]);
    let s = tokens::seccion_tokens(&p);
    let filas = s["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 1, "{filas:?}");
    for f in filas {
        assert_eq!(f.get("razon"), Some(&Value::Null), "{f:?}");
        assert_eq!(f["ciego"], false, "{f:?}");
    }
}
