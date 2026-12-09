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
fn usd_sigue_ciego_cuando_nada_tiene_costo() {
    let foto = json!({"roles": [{"nombre": "proy-a", "filas": [
        fila_usd("pm", "PM-a", "sin-tarifa", Value::Null, Value::Null),
    ]}]});
    let texto = block_roles(&foto, 120, plain()).join("\n");
    assert!(texto.contains("CIEGO"), "{texto}");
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
