//! PANEL-DATOS-VIVOS: the global view never shows CIEGO where data exists.
//!
//! Regression tests over the existing `panel::roles` module plus the token
//! reader: the PO detail never names the `<synthetic>` sampler mark, a row
//! without tariff never blinds the USD sum, and models without tariff are
//! named (`sin tarifa: <model>`) instead of an anonymous blind figure.
#![forbid(unsafe_code)]

use relay_observe::panel::roles::block_roles;
use relay_observe::pulso::tokens::seccion_tokens;
use relay_observe::style::Mode;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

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
        "mes": {"tokens": 1000, "cache_pct": 90, "costo_usd": mes_usd},
        "anterior": {"tokens": null, "costo_usd": null},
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
fn usd_names_the_model_without_tariff() {
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("pm", "PM-a", "sin-tarifa", Value::Null, Value::Null),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    // No anonymous blind figure and no CIEGO where usage exists: the model
    // without tariff is named.
    let pm = texto.lines().find(|l| l.contains("PM+")).expect("PM+");
    assert!(
        pm.contains("sin tarifa: sin-tarifa") && !pm.contains("CIEGO"),
        "{texto}"
    );
    let total = texto.lines().find(|l| l.contains("TOTAL")).expect("TOTAL");
    assert!(total.contains("sin tarifa: sin-tarifa"), "{texto}");
    assert!(!texto.contains("tokens sin tarifa"), "{texto}");
}

#[test]
fn empty_group_stays_blind() {
    // A project with only DEV rows: the PM group has no rows at all, so its
    // USD cells stay CIEGO (no data, not a missing tariff).
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("dev", "dev-a", "m-x", json!(5.0), json!(50.0)),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    let pm = texto.lines().find(|l| l.contains("PM+")).expect("PM+");
    assert!(pm.contains("CIEGO"), "{texto}");
}

#[test]
fn total_names_models_without_tariff() {
    let mut fila = fila_usd("pm", "PM-a", "m-x", json!(5.0), Value::Null);
    fila["mes"]["tokens"] = json!(1500);
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [fila]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(texto.contains("sin tarifa: m-x"), "{texto}");
    assert!(!texto.contains("tokens sin tarifa"), "{texto}");
}

/// TARIFAS-COMPLETAS: with the example stores, every seen model has a tariff
/// or appears named under `sin tarifa`.
///
/// The drained payload mirrors what the example stores record: opencode dev
/// rows with bare model ids, sampler rows with registry-card models
/// (`provider/id`), the claude rows, and the `<synthetic>` sampler mark
/// (which the reader drops). Tariffs come from the workspace
/// `.agent-relay/proyecto.toml`, so adding a tariff (like
/// `claude-sonnet-5-5`) moves its model from the named set to the costed
/// set without touching this test.
#[test]
fn every_seen_model_has_a_tariff_or_is_named() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../");
    let config = relay_config::proyecto::leer(&root).expect("workspace proyecto.toml");
    let precios: Value = serde_json::to_value(&config.precios).expect("precios");
    let (ahora, hoy) = (1_007_200.0, 1_000_000.0);
    // One row per store model; the synthetic mark drops, while the dev row
    // without a model still counts as model None.
    let modelos = [
        "muse-spark-1.3-contributor",
        "opencode-go/muse-spark-1.3-contributor",
        "muse-ember-1.1-free",
        "opencode-go/muse-ember-1.1-free",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
    ];
    let devs: Vec<Value> = modelos
        .iter()
        .map(|m| {
            json!([1_006_000.0, {
                "gen_ai.request.model": m,
                "gen_ai.usage.input_tokens": 100,
                "gen_ai.usage.cache_read.input_tokens": 10,
                "gen_ai.usage.output_tokens": 5,
                "buzon": "PM-a", "harness": "opencode",
            }])
        })
        .chain([
            json!([1_006_000.0, {
                "gen_ai.request.model": "<synthetic>",
                "gen_ai.usage.input_tokens": 7,
                "gen_ai.usage.cache_read.input_tokens": 0,
                "gen_ai.usage.output_tokens": 0,
                "buzon": "PM-a", "harness": "opencode",
            }]),
            json!([1_006_000.0, {
                "gen_ai.usage.input_tokens": 7,
                "gen_ai.usage.cache_read.input_tokens": 0,
                "gen_ai.usage.output_tokens": 0,
                "buzon": "PM-a", "harness": "opencode",
            }]),
        ])
        .collect();
    let muestras: Vec<Value> = modelos
        .iter()
        .map(|m| {
            json!([1_006_000.0, {
                "rol": "pm", "modelo": m, "buzon": "PM-a",
                "harness": "opencode", "sesion": "s1",
                "tokens": {"entrada": 50, "cache": 5, "salida": 5},
            }])
        })
        .chain([json!([1_006_000.0, {
            "rol": "pm", "modelo": "<synthetic>", "buzon": "PM-a",
            "harness": "opencode", "sesion": "s9",
            "tokens": {"entrada": 50, "cache": 5, "salida": 5},
        }])])
        .collect();
    let payload = json!({
        "ahora_ts": ahora, "hoy_ts": hoy, "un_hora_ts": ahora - 3600.0,
        "tz_offset_s": 0.0, "precios": precios,
        "metricas_dev": devs, "tokens": muestras, "tokens_mes": muestras,
        "pm_modelos": {}, "tokens_ausente": false, "tokens_desde": hoy,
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
