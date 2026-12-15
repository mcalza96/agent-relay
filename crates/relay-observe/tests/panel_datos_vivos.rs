//! PANEL-DATOS-VIVOS: la vista global no muestra CIEGO donde hay datos.
//!
//! Regression tests over the existing `panel::roles` module: the PO detail
//! never names the `<synthetic>` sampler mark, a row without tariff never
//! blinds the USD sum, and the TOTAL line explains blind tokens as
//! `sin tarifa`. On main (without the fix) each one fails on its final
//! assertion, never on a missing import.
#![forbid(unsafe_code)]

use relay_harness::totales_disco::{SesionRef, Tienda};
use relay_observe::panel::roles::block_roles;
use relay_observe::pulso::tokens::seccion_tokens;
use relay_observe::style::Mode;
use serde_json::{json, Value};
use std::path::Path;

fn plain() -> Option<Mode> {
    Some(Mode::plain())
}

fn fila_rol(rol: &str, buzon: &str, modelo: &str, uno: u64, hoy: u64) -> Value {
    json!({
        "rol": rol, "buzon": buzon, "harness": "claude", "modelo": modelo,
        "n": 1, "1h": {"tokens": uno, "cache_pct": 90},
        "hoy": {"tokens": hoy, "cache_pct": 90}, "ciego": false,
    })
}

fn fila_usd(rol: &str, buzon: &str, modelo: &str, hoy_usd: Value, mes_usd: Value) -> Value {
    json!({
        "rol": rol, "buzon": buzon, "harness": "opencode", "modelo": modelo,
        "n": 1, "ciego": false,
        "1h": {"tokens": 10, "cache_pct": 90, "costo_usd": null},
        "hoy": {"tokens": 100, "cache_pct": 90, "costo_usd": hoy_usd},
        "mes": {"tokens": 1000, "cache_pct": 90, "costo_usd": mes_usd, "ciego_tokens": 0},
        "anterior": {"tokens": null, "costo_usd": null, "ciego_tokens": 0},
    })
}

#[test]
fn detalle_po_excluye_el_modelo_sintetico() {
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_rol("po", "claude", "<synthetic>", 1, 2),
        fila_rol("po", "claude", "claude-opus-5-5", 100, 200),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(!texto.contains("<synthetic>"), "{texto}");
    assert!(texto.contains("claude-opus-5-5"), "{texto}");
}

#[test]
fn usd_suma_lo_conocido_solo_ciego_sin_dato() {
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("pm", "PM-a", "m-x", json!(5.0), json!(50.0)),
        fila_usd("pm", "PM-b", "sin-tarifa", Value::Null, Value::Null),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    // Una fila sin tarifa no ciega la suma: el total es lo conocido.
    let pm = texto.lines().find(|l| l.contains("PM+")).expect("PM+");
    assert!(
        pm.contains("$5") && pm.contains("$50") && !pm.contains("CIEGO"),
        "{texto}"
    );
    let total = texto.lines().find(|l| l.contains("TOTAL")).expect("TOTAL");
    assert!(total.contains("$5") && total.contains("$50"), "{texto}");
}

#[test]
fn usd_sin_tarifa_cuando_hay_tokens_sin_precio() {
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("pm", "PM-a", "sin-tarifa", Value::Null, Value::Null),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    // Hay tokens sin precio: la celda lo dice, no ciego (la fuente se leyó).
    assert!(texto.contains("sin tarifa"), "{texto}");
    assert!(!texto.contains("CIEGO"), "{texto}");
    assert!(!texto.contains("no token data"), "{texto}");
}

#[test]
fn total_nombra_los_modelos_sin_tarifa() {
    // TARIFAS-COMPLETAS: no anonymous blind figure. The TOTAL detail names
    // the models without tariff so their tariff can be added.
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("pm", "PM-a", "m-x", Value::Null, Value::Null),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(texto.contains("sin tarifa: m-x"), "{texto}");
    assert!(!texto.contains("tokens sin tarifa"), "{texto}");
}

// TARIFAS-UNA-FUENTE: `detalle` is the last column, so the numeric columns
// line up the same across projects with different model lists.
#[test]
fn detalle_va_al_final_y_los_numeros_quedan_alineados() {
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("pm", "PM-a", "m-detalle-largo", json!(5.0), json!(50.0)),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    let cab = texto
        .lines()
        .find(|l| l.contains("detalle") && l.contains("USD mes"))
        .expect("cabecera");
    let (i_usd, i_det) = (cab.find("USD mes"), cab.find("detalle"));
    assert!(
        i_usd < i_det,
        "detalle renders after the USD columns: {texto}"
    );
    let pm = texto.lines().find(|l| l.contains("PM+")).expect("PM+");
    let (i_num, i_det) = (pm.find('$'), pm.find("m-detalle"));
    assert!(
        i_num < i_det,
        "detail renders after the numeric cells: {texto}"
    );
}

/// TARIFAS-UNA-FUENTE: with the example stores, every seen model has a
/// tariff or appears named under `sin tarifa`.
///
/// The drained payload mirrors what the example stores record: opencode dev
/// rows with bare model ids, sampler rows with registry-card models
/// (`provider/id`), the claude rows, and the `<synthetic>` sampler mark
/// (which the reader drops). Tariffs come from the effective table (the
/// machine table with the project overriding per entry), so adding a
/// tariff (like `claude-sonnet-5-5`) moves its model from the named set to
/// the costed set without touching this test.
#[test]
fn every_seen_model_has_a_tariff_or_is_named() {
    use relay_observe::pulso::tokens::seccion_tokens;
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../");
    let maquina = tempfile::tempdir().expect("machine dir");
    std::fs::write(
        maquina.path().join("config.toml"),
        "[precios.\"muse-spark-1.3-contributor\"]\nentrada = 0.10\ncache = 0.002\nsalida = 0.20\n\
         [precios.\"muse-ember-1.1-free\"]\nentrada = 0.0\ncache = 0.0\nsalida = 0.0\n\
         [precios.claude-opus-5-5]\nentrada = 4.0\ncache = 0.20\nsalida = 20.0\n\
         [precios.claude-sonnet-5-5]\nentrada = 2.0\ncache = 0.10\nsalida = 10.0\n",
    )
    .expect("machine tariffs");
    let tabla = relay_config::precios_efectivos_en(&root, maquina.path());
    let precios: Value = serde_json::to_value(&tabla).expect("precios");
    let (ahora, hoy) = (1_007_200.0, 1_000_000.0);
    // One row per store model; the synthetic mark drops, while the row
    // without a model still counts as model None.
    let modelos = [
        "muse-spark-1.3-contributor",
        "opencode-go/muse-spark-1.3-contributor",
        "muse-ember-1.1-free",
        "opencode-go/muse-ember-1.1-free",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
    ];
    let mut pares: Vec<Value> = modelos
        .iter()
        .map(|m| {
            json!([1_006_000.0, {
                "rol": "pm", "modelo": m, "buzon": "PM-a",
                "harness": "opencode", "sesion": "s1",
                "entrada": 50, "cache": 5, "salida": 5,
            }])
        })
        .collect();
    pares.push(json!([1_006_000.0, {
        "rol": "pm", "modelo": "<synthetic>", "buzon": "PM-a",
        "harness": "opencode", "sesion": "s9",
        "entrada": 50, "cache": 5, "salida": 5,
    }]));
    pares.push(json!([1_006_000.0, {
        "rol": "pm", "modelo": Value::Null, "buzon": "PM-a",
        "harness": "opencode", "sesion": "s2",
        "entrada": 7, "cache": 0, "salida": 0,
    }]));
    let payload = json!({
        "ahora_ts": ahora, "hoy_ts": hoy, "un_hora_ts": ahora - 3600.0,
        "tz_offset_s": 0.0, "precios": precios,
        "tokens": pares,
        "tokens_ausente": false, "tokens_desde": hoy,
        "inicio_mes_ts": hoy, "inicio_anterior_ts": hoy - 86400.0 * 30.0,
    });
    let partes = seccion_tokens(&payload);
    let foto = json!({
        "roles": [{"nombre": "proy-a", "filas": partes["roles"]}],
        "mes": partes["mes"],
    });
    let texto = block_roles(&foto, 200, plain()).join("\n");
    // The sampler mark never reaches any count or any name.
    assert!(!texto.contains("<synthetic>"), "{texto}");
    assert!(!texto.contains("tokens sin tarifa"), "{texto}");
    let mut nombrados = BTreeSet::new();
    for linea in texto.lines() {
        if let Some(resto) = linea.split("sin tarifa:").nth(1) {
            // Model names carry no spaces; the last name shares its segment
            // with the trailing table cells.
            nombrados.extend(
                resto
                    .split(',')
                    .filter_map(|m| m.split_whitespace().next().map(str::to_string)),
            );
        }
    }
    let filas = partes["roles"].as_array().expect("filas");
    assert!(!filas.is_empty(), "{texto}");
    for fila in filas {
        // Rows without a model count as None: no USD, never named under
        // `sin tarifa`.
        let Some(modelo) = fila.get("modelo").and_then(Value::as_str) else {
            assert!(fila.get("modelo").is_none_or(Value::is_null), "{texto}");
            assert!(
                !nombrados.contains("None"),
                "model-less rows never list: {texto}"
            );
            for v in ["1h", "hoy", "mes", "anterior"] {
                assert_eq!(fila[v]["costo_usd"], Value::Null, "{texto}");
            }
            assert!(
                fila["hoy"]["tokens"].as_i64().is_some_and(|t| t > 0)
                    || fila["mes"]["tokens"].as_i64().is_some_and(|t| t > 0),
                "model-less rows still count tokens: {texto}"
            );
            continue;
        };
        assert!(!modelo.is_empty() && modelo != "<synthetic>", "{texto}");
        let con_tarifa = relay_observe::pulso::tarifa(&precios, Some(modelo)).is_some();
        let con_costo = ["1h", "hoy", "mes", "anterior"].iter().any(|v| {
            fila.get(v)
                .and_then(|w| w.get("costo_usd"))
                .and_then(Value::as_f64)
                .is_some()
        });
        if con_tarifa {
            assert!(con_costo, "{modelo} has a tariff but no cost: {texto}");
        } else {
            assert!(
                nombrados.contains(modelo),
                "{modelo} without tariff is not named: {texto}"
            );
        }
    }
    // The ticket adds the claude-sonnet-5-5 tariff: it must cost, not list.
    for modelo in [
        "claude-sonnet-5-5",
        "claude-opus-5-5",
        "muse-spark-1.3-contributor",
        "muse-ember-1.1-free",
    ] {
        assert!(
            !nombrados.contains(modelo),
            "{modelo} must have a tariff: {texto}"
        );
    }
}

// PANEL-SIN-DATO-HONESTO: un proyecto pausado (o quieto hoy) con mes se
// muestra con sus filas; «no token data» queda para el proyecto sin filas
// en ninguna ventana. La fila trae el `ciego` corto de la fuente anterior
// (sin 1h ni hoy) para que el test falle en main por el resultado.
fn fila_mes(rol: &str, buzon: &str, modelo: &str, mes: u64) -> Value {
    json!({
        "rol": rol, "buzon": buzon, "harness": "claude", "modelo": modelo,
        "n": 1, "ciego": true, "razon": Value::Null,
        "1h": {"tokens": Value::Null, "cache_pct": Value::Null, "costo_usd": Value::Null},
        "hoy": {"tokens": Value::Null, "cache_pct": Value::Null, "costo_usd": Value::Null},
        "mes": {"tokens": mes, "cache_pct": 90, "costo_usd": Value::Null, "ciego_tokens": mes},
        "anterior": {"tokens": Value::Null, "costo_usd": Value::Null, "ciego_tokens": 0},
    })
}

#[test]
fn proyecto_pausado_con_mes_y_sin_hoy_se_muestra() {
    let foto = json!({"roles": [{"nombre": "proy-p", "filas": [
        fila_mes("pm", "PM-uno", "sonnet", 1_500_000),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(!texto.contains("no token data"), "{texto}");
    assert!(texto.contains("TOTAL"), "{texto}");
}

#[test]
fn celda_sin_actividad_da_cero_no_ciego() {
    let foto = json!({"roles": [{"nombre": "proy-p", "filas": [
        fila_mes("pm", "PM-uno", "sonnet", 1_500_000),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    let pm = texto.lines().find(|l| l.contains("PM+"));
    assert!(pm.is_some(), "{texto}");
    let pm = pm.unwrap();
    // Sin actividad en 1h/hoy: `0`, nunca `ciego`; el mes sin tarifa se nombra.
    assert!(!pm.contains("ciego"), "{pm}");
    assert!(pm.contains('0'), "{pm}");
    assert!(pm.contains("sin tarifa"), "{pm}");
}

#[test]
fn harness_sin_lector_da_ciego_con_razon() {
    // Production path (Tienda -> pares -> seccion_tokens): no hand-built
    // row. A registered harness with no reader ("otro") yields one blind
    // row carrying its reason, while the readable session keeps its data
    // row — and the month-only session still reads `0`, never blind, in
    // the quiet windows.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    seed_opencode(&db, "ses-pm", &[(ts_ms(MONTH_ROW_TS), 10, 90, 5)]);
    let claude_root = dir.path().join("projects");
    let sesiones = vec![
        sesion_ref("ses-pm", "pm", Some("PM-uno"), "opencode"),
        sesion_ref("ses-po", "po", None, "otro"),
    ];
    let mut tienda = Tienda::abrir(dir.path().join("totales.json"));
    tienda.refrescar(&db, &claude_root, &sesiones, TODAY, 0.0);
    let section = seccion_tokens(&photo_payload(&db, &claude_root, &tienda));
    let filas = section["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 2, "{filas:?}");
    let ciega = filas
        .iter()
        .find(|f| f["harness"] == json!("otro"))
        .expect("the reader-less harness leaves a blind row");
    assert_eq!(ciega["ciego"], json!(true));
    assert_eq!(ciega["razon"], json!("harness otro sin lector"));
    let texto = block_roles(&roles_photo(filas), 120, plain()).join("\n");
    assert!(!texto.contains("no token data"), "{texto}");
    let po = texto.lines().find(|l| l.contains("PO+")).expect("{texto}");
    assert!(po.contains("ciego"), "{texto}");
    // The month-only data row idles in 1h/hoy: `0`, never blind.
    let pm = texto.lines().find(|l| l.contains("PM+")).expect("{texto}");
    assert!(pm.contains('0'), "{texto}");
    assert!(!pm.contains("ciego"), "{texto}");
}

#[test]
fn almacen_ilegible_da_ciego_con_razon() {
    // Production path with a corrupt opencode store: the registered
    // opencode session yields one blind row naming the unreadable store,
    // while the healthy claude session keeps the project on screen.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    std::fs::write(&db, b"not a sqlite store").unwrap();
    let claude_root = dir.path().join("projects");
    seed_claude(&claude_root, "ses-dev", "2024-10-02T10:00:00.000Z", "m-c");
    let sesiones = vec![
        sesion_ref("ses-pm", "pm", Some("PM-uno"), "opencode"),
        sesion_ref("ses-dev", "dev", None, "claude"),
    ];
    let mut tienda = Tienda::abrir(dir.path().join("totales.json"));
    tienda.refrescar(&db, &claude_root, &sesiones, TODAY, 0.0);
    let section = seccion_tokens(&photo_payload(&db, &claude_root, &tienda));
    let filas = section["roles"].as_array().unwrap();
    assert_eq!(filas.len(), 2, "{filas:?}");
    let ciega = filas
        .iter()
        .find(|f| f["harness"] == json!("opencode"))
        .expect("the unreadable store leaves a blind row");
    assert_eq!(ciega["ciego"], json!(true));
    let razon = ciega["razon"].as_str().expect("a string reason");
    assert!(
        razon.starts_with("almacén ilegible: "),
        "reason names the store, got {razon:?}"
    );
    let texto = block_roles(&roles_photo(filas), 120, plain()).join("\n");
    assert!(!texto.contains("no token data"), "{texto}");
    let pm = texto.lines().find(|l| l.contains("PM+")).expect("{texto}");
    assert!(pm.contains("ciego"), "{texto}");
}

// Production-path fixtures: a fixed October 2024 clock (`tz = 0` keeps
// day math exact) with one month-only row, so the quiet windows idle.

/// A UTC midnight; the tests refresh against it with `tz = 0`.
const TODAY: f64 = 1_728_000_000.0;
const DAY_S: f64 = 86_400.0;
/// October 2nd at 10:00 UTC: inside the month window, outside today and
/// outside the previous month, so the quiet windows idle on it.
const MONTH_ROW_TS: f64 = TODAY - 2.0 * DAY_S + 10.0 * 3_600.0;
/// 2024-10-01 and 2024-09-01 at midnight UTC.
const MONTH_START: f64 = 1_727_740_800.0;
const PREV_START: f64 = 1_725_148_800.0;

fn ts_ms(ts_s: f64) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    let ms = (ts_s * 1000.0) as i64;
    ms
}

fn sesion_ref(sesion: &str, rol: &str, buzon: Option<&str>, harness: &str) -> SesionRef {
    SesionRef {
        sesion: sesion.to_string(),
        rol: rol.to_string(),
        buzon: buzon.map(str::to_string),
        harness: harness.to_string(),
    }
}

/// One-message opencode store in the legacy `session_message` family:
/// `(time_created_ms, input, cache_read, output)` per assistant row.
fn seed_opencode(db: &Path, sid: &str, filas: &[(i64, i64, i64, i64)]) {
    let base = rusqlite::Connection::open(db).unwrap();
    base.execute_batch(
        "CREATE TABLE session_message (id INTEGER PRIMARY KEY, session_id TEXT, type TEXT, \
          time_created INTEGER, time_updated INTEGER, data TEXT);",
    )
    .unwrap();
    for (i, (ms, entrada, cache, salida)) in filas.iter().enumerate() {
        base.execute(
            "INSERT INTO session_message (id, session_id, type, time_created, time_updated, data) \
              VALUES (?1, ?2, 'assistant', ?3, ?3, ?4)",
            rusqlite::params![
                i as i64 + 1,
                sid,
                ms,
                format!(
                    "{{\"model\":{{\"providerID\":\"op\",\"id\":\"m-x\"}},\
                      \"tokens\":{{\"input\":{entrada},\"output\":{salida},\
                      \"reasoning\":0,\"cache\":{{\"read\":{cache},\"write\":0}}}}}}"
                ),
            ],
        )
        .unwrap();
    }
}

/// One-message claude project file for `sid`.
fn seed_claude(raiz: &Path, sid: &str, ts: &str, modelo: &str) {
    let dir = raiz.join("proj");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("sesion.jsonl"),
        format!(
            "{{\"type\":\"assistant\",\"uuid\":\"u1\",\"sessionId\":\"{sid}\",\
              \"timestamp\":\"{ts}\",\"message\":{{\"model\":\"{modelo}\",\
              \"usage\":{{\"input_tokens\":4,\"cache_read_input_tokens\":1,\
              \"output_tokens\":2}}}}}}\n"
        ),
    )
    .unwrap();
}

/// The token half of the panel payload over this store's pairs, the way the
/// live bridge builds it: same windows, same coverage flags.
fn photo_payload(db: &Path, claude_root: &Path, tienda: &Tienda) -> Value {
    json!({
        "ahora_ts": TODAY + 3_600.0, "hoy_ts": TODAY, "un_hora_ts": TODAY,
        "inicio_mes_ts": MONTH_START, "inicio_anterior_ts": PREV_START,
        "precios": {},
        "tokens": tienda.pares(),
        "tokens_ausente": !(db.is_file() || claude_root.is_dir()),
        "tokens_desde": tienda.desde_min().map_or(Value::Null, Value::from),
    })
}

fn roles_photo(filas: &[Value]) -> Value {
    json!({"roles": [{"nombre": "proy-h", "filas": filas}]})
}
