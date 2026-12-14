//! PANEL-DATOS-VIVOS: la vista global no muestra CIEGO donde hay datos.
//!
//! Regression tests over the existing `panel::roles` module: the PO detail
//! never names the `<synthetic>` sampler mark, a row without tariff never
//! blinds the USD sum, and the TOTAL line explains blind tokens as
//! `sin tarifa`. On main (without the fix) each one fails on its final
//! assertion, never on a missing import.
#![forbid(unsafe_code)]

use relay_observe::panel::roles::block_roles;
use relay_observe::style::Mode;
use serde_json::{json, Value};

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
fn total_explica_los_tokens_sin_tarifa() {
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("pm", "PM-a", "m-x", json!(5.0), json!(50.0)),
    ]}]});
    let mut foto = foto;
    foto["roles"][0]["filas"][0]["mes"]["ciego_tokens"] = json!(1500);
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(texto.contains("1500 tokens sin tarifa"), "{texto}");
    assert!(!texto.contains("tokens ciegos"), "{texto}");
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
    let foto = json!({"roles": [{"nombre": "proy-h", "filas": [
        fila_rol("pm", "PM-uno", "sonnet", 100, 200),
        {"rol": "po", "buzon": null, "harness": "otro", "modelo": "m-z",
         "n": 1, "ciego": true, "razon": "harness otro sin lector",
         "1h": {"tokens": null, "cache_pct": null, "costo_usd": null},
         "hoy": {"tokens": null, "cache_pct": null, "costo_usd": null},
         "mes": {"tokens": null, "cache_pct": null, "costo_usd": null, "ciego_tokens": 0},
         "anterior": {"tokens": null, "costo_usd": null, "ciego_tokens": 0}},
    ]}]});
    assert_eq!(
        foto["roles"][0]["filas"][1]["razon"],
        json!("harness otro sin lector")
    );
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(!texto.contains("no token data"), "{texto}");
    let po = texto.lines().find(|l| l.contains("PO+"));
    assert!(po.is_some(), "{texto}");
    assert!(po.unwrap().contains("ciego"), "{texto}");
}
