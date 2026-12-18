#![forbid(unsafe_code)]

//! Paridad de `observar` contra Python (RUST-84C).
//!
//! Las fixtures bajo `tests/fixtures/observar/` salen del Python actual
//! (scripts de captura en `/tmp/captura_*.py`): el mismo drenado alimenta al
//! nativo y la salida debe coincidir byte por byte. Cada test falla con una
//! aserción sobre el valor esperado, no con un error de carga.

use relay_observe::observar::indicadores;
use relay_observe::observar::tokens::{
    pasada, Contexto, Ficha, Puerto, Sesion, Totales, MUESTRA_CADA_S,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("observar")
}

fn lee(nombre: &str) -> String {
    std::fs::read_to_string(fixtures().join(nombre)).expect("fixture")
}

fn contexto() -> Value {
    serde_json::from_str(&lee("contexto.json")).expect("contexto")
}

#[test]
fn gates_resumen_top_y_mixtos() {
    let ctx = contexto();
    let filas = ctx["gates_ev"].as_array().expect("gates_ev").clone();
    let r = indicadores::gates_resumen(&filas);
    assert_eq!(r["rojos"], Value::from(7));
    assert_eq!(r["sin_fallos"], Value::from(4));
    assert_eq!(
        r["top_fallos"][0],
        serde_json::json!({"test": "FAIL: test_x", "n": 2})
    );
    assert_eq!(r["arboles_mixtos"], Value::from(0));
    assert_eq!(r["arboles"], Value::from(4));
}

// Muestreo nativo de tokens (TOKENS-MUESTREO-NATIVO), fundido desde
// `tokens_muestreo.rs` (TOKENS-MUESTREO-DEUDA): un test por criterio.
//
// 1. Dos muestras con totales crecientes → una fila con la diferencia
//    (la primera solo es línea base).
// 2. Sesión sin dato → fila ciega una vez, no repetida.
// 3. Caché sobre el tope → relevo una vez por el puerto.
// 5. Neto Python < 0: el muestreador Python y su entrada en el layout
//    están borrados, sin puente.
//
// El criterio 4 (una pasada de `relay despertar` deja filas nuevas) vive
// en `relay-cli/src/cmd/despertar_tokens.rs`: necesita el binario y la tienda.

/// Doble del puerto: totales fijos y conteo de relevos pedidos.
#[derive(Default)]
struct Falso {
    totales: BTreeMap<String, Totales>,
    relevos: Vec<(String, String, i64)>,
}

impl Puerto for Falso {
    fn totales(&self, sid: &str) -> Option<Totales> {
        self.totales.get(sid).copied()
    }

    fn relevar(&mut self, buzon: &str, sid: &str, cache: i64) -> bool {
        self.relevos
            .push((buzon.to_string(), sid.to_string(), cache));
        true
    }
}

fn sesion(buzon: &str, sid: &str) -> Sesion {
    Sesion {
        buzon: buzon.to_string(),
        sid: sid.to_string(),
        harness: "opencode".to_string(),
        modelo: None,
    }
}

fn ctx(ts: f64) -> Contexto {
    Contexto {
        ts,
        ahora_iso: "2026-11-30T11:10:00-03:00".to_string(),
        intervalo: MUESTRA_CADA_S,
        tope: 150_000_000.0,
        po: "PO".to_string(),
    }
}

fn fichas_pm(buzon: &str) -> BTreeMap<String, Ficha> {
    BTreeMap::from([(
        buzon.to_string(),
        Ficha {
            gestionada: true,
            es_pm: true,
        },
    )])
}

#[test]
fn dos_muestras_crecientes_dejan_una_fila_con_la_diferencia() {
    let sesiones = [sesion("PM-a", "ses_1")];
    let fichas = fichas_pm("PM-a");
    let mut estado = serde_json::Map::new();
    let mut puerto = Falso::default();
    puerto.totales.insert(
        "ses_1".to_string(),
        Totales {
            entrada: 1,
            cache: 2,
            salida: 3,
        },
    );
    let (filas, toco) = pasada(
        &sesiones,
        &fichas,
        &mut estado,
        &ctx(1_700_000_000.0),
        &mut puerto,
    );
    assert!(filas.is_empty());
    assert!(toco);
    puerto.totales.insert(
        "ses_1".to_string(),
        Totales {
            entrada: 4,
            cache: 6,
            salida: 9,
        },
    );
    let (filas, _) = pasada(
        &sesiones,
        &fichas,
        &mut estado,
        &ctx(1_700_000_610.0),
        &mut puerto,
    );
    assert_eq!(filas.len(), 1);
    let fila = &filas[0];
    assert_eq!(fila["sesion"], json!("ses_1"));
    assert_eq!(fila["buzon"], json!("PM-a"));
    assert_eq!(fila["rol"], json!("pm"));
    assert_eq!(fila["harness"], json!("opencode"));
    assert_eq!(
        fila["tokens"],
        json!({"entrada": 3, "cache": 4, "salida": 6})
    );
    assert_eq!(
        fila["totales"],
        json!({"entrada": 4, "cache": 6, "salida": 9})
    );
    assert!(puerto.relevos.is_empty());
}

#[test]
fn sesion_sin_dato_deja_fila_ciega_una_sola_vez() {
    let sesiones = [sesion("PM-a", "ses_1")];
    let fichas = fichas_pm("PM-a");
    let mut estado = serde_json::Map::new();
    let mut puerto = Falso::default();
    let (primeras, _) = pasada(
        &sesiones,
        &fichas,
        &mut estado,
        &ctx(1_700_000_000.0),
        &mut puerto,
    );
    assert_eq!(primeras.len(), 1);
    assert!(primeras[0]["tokens"].is_null());
    assert!(primeras[0]["totales"].is_null());
    let (segundas, _) = pasada(
        &sesiones,
        &fichas,
        &mut estado,
        &ctx(1_700_000_610.0),
        &mut puerto,
    );
    assert!(segundas.is_empty());
}

#[test]
fn cache_sobre_el_tope_pide_el_relevo_una_vez_por_el_puerto() {
    let sesiones = [sesion("PM-a", "ses_1"), sesion("PO", "ses_po")];
    let fichas = BTreeMap::from([
        (
            "PM-a".to_string(),
            Ficha {
                gestionada: true,
                es_pm: true,
            },
        ),
        (
            "PO".to_string(),
            Ficha {
                gestionada: true,
                es_pm: false,
            },
        ),
    ]);
    let mut estado = serde_json::Map::new();
    let mut puerto = Falso {
        totales: BTreeMap::from([
            (
                "ses_1".to_string(),
                Totales {
                    entrada: 1,
                    cache: 200_000_000,
                    salida: 1,
                },
            ),
            (
                "ses_po".to_string(),
                Totales {
                    entrada: 1,
                    cache: 200_000_000,
                    salida: 1,
                },
            ),
        ]),
        relevos: Vec::new(),
    };
    // La primera muestra es línea base también sobre el tope.
    let (base, _) = pasada(
        &sesiones,
        &fichas,
        &mut estado,
        &ctx(1_700_000_000.0),
        &mut puerto,
    );
    assert!(base.is_empty());
    assert!(puerto.relevos.is_empty());
    let (filas, _) = pasada(
        &sesiones,
        &fichas,
        &mut estado,
        &ctx(1_700_000_610.0),
        &mut puerto,
    );
    assert_eq!(filas.len(), 2);
    let pm = filas
        .iter()
        .find(|f| f["buzon"] == json!("PM-a"))
        .expect("fila PM");
    assert_eq!(pm["rotar"], Value::Bool(true));
    let po = filas
        .iter()
        .find(|f| f["buzon"] == json!("PO"))
        .expect("fila PO");
    assert!(po.get("rotar").is_none());
    assert_eq!(
        puerto.relevos,
        vec![("PM-a".to_string(), "ses_1".to_string(), 200_000_000)]
    );
    // La muestra siguiente cae en el intervalo: ni fila ni otro relevo.
    let (terceras, _) = pasada(
        &sesiones,
        &fichas,
        &mut estado,
        &ctx(1_700_000_620.0),
        &mut puerto,
    );
    assert!(terceras.is_empty());
    assert_eq!(puerto.relevos.len(), 1);
}

#[test]
fn python_del_muestreo_fuera_sin_puente() {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    assert!(
        !raiz.join("scripts/wakeup/token_samples.py").exists(),
        "el muestreador Python sigue vivo"
    );
    // RUST-94-CORTE-FINAL deletes scripts/core/layout.py, so there is no
    // table left to read: the missing file already pins that no sampling
    // entry or module is still declared.
    assert!(
        !raiz.join("scripts/core/layout.py").exists(),
        "el layout Python sigue vivo"
    );
}
