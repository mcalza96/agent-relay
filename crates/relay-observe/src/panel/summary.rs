//! Machine summaries over frozen photos (RUST-80 R3).
//!
//! Ports the `panel.py` aggregations the machine view needs: one project
//! summary per photo (`resumen`), its compact role entry (`rol`), the merge
//! of every per-project gate queue into the machine row (`puertas`), and the
//! live-load merge the single view paints (`ahora_vivo`). Gathering stays
//! in Python (`pulso` builds the photos until RUST-81); these functions only
//! reshape photo JSON and keep no state. The one file read is the project
//! registry `foto_maquina` consults once per photo for paused gestiones.
#![forbid(unsafe_code)]

use serde_json::{json, Value};

/// Empty role sessions, mirroring `pulse_roles.VACIO` (blind by default).
fn sesiones_vacias() -> Value {
    json!({
        "po": {"buzon": "", "estado": "sin sesión", "linea": "", "min": null},
        "pms": [],
        "activos": 0,
        "registrados": 0,
        "po_vivo": false,
        "lanzables": false,
        "ciego": true,
        "alerta": false,
    })
}

fn numero(valor: &Value) -> Option<f64> {
    match valor {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn entero(valor: &Value) -> u64 {
    match valor {
        Value::Number(n) => n.as_u64().unwrap_or(0),
        _ => 0,
    }
}

/// One project summary, mirroring `panel._resumen`.
///
/// `prs` is the count the Python side reads (`_prs_en_espera` keeps that
/// file IO); `tope` is the effective gate concurrency. `sesiones` falls
/// back to the blind default when the photo carries none.
pub fn resumen(detalle: &Value, tope: &Value, prs: u64) -> Value {
    let foto = detalle.get("foto").unwrap_or(&Value::Null);
    let carga = &foto["ahora"]["carga"];
    let puertas = carga.get("gates").unwrap_or(&Value::Null);
    let atascos = foto["ahora"]
        .get("atascos")
        .and_then(Value::as_object)
        .map(|m| {
            m.values()
                .filter_map(Value::as_array)
                .map(Vec::len)
                .sum::<usize>()
        })
        .unwrap_or(0);
    let suites = if carga.get("suites_cola").is_some() {
        carga.get("suites_cola").unwrap_or(&Value::Null).clone()
    } else {
        carga.get("suites").unwrap_or(&Value::Null).clone()
    };
    let vivos = puertas
        .get("vivos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let sesiones = match detalle.get("sesiones") {
        // Mirrors `detalle.get("sesiones") or VACIO`: any falsy value
        // (null, an empty object, ...) falls back to the blind default.
        Some(Value::Object(mapa)) if !mapa.is_empty() => Value::Object(mapa.clone()),
        _ => sesiones_vacias(),
    };
    json!({
        "nombre": detalle.get("nombre").unwrap_or(&Value::Null),
        "gestion": detalle.get("gestion").unwrap_or(&Value::Null),
        "pausado": detalle
            .get("pausado")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "devs": carga.get("devs").unwrap_or(&Value::Null),
        "suites": suites,
        "atascos": atascos,
        "prs_espera": prs,
        "merges_hoy": foto["ventanas"]["hoy"]["flujo"].get("merges").unwrap_or(&Value::Null),
        "gates": puertas,
        "tope": tope,
        "vivos": vivos,
        "sesiones": sesiones,
    })
}

/// Compact role entry of one photo, mirroring `panel._roles`.
pub fn rol(detalle: &Value) -> Value {
    let foto = detalle.get("foto").unwrap_or(&Value::Null);
    let tokens = detalle.get("tokens").unwrap_or(&Value::Null);
    let uno = &foto["ventanas"]["1h"]["devs"];
    let hoy = &foto["ventanas"]["hoy"]["devs"];
    let mut modelos: Vec<String> = uno
        .get("modelos")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let mut hoy_modelos: Vec<String> = hoy
        .get("modelos")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    modelos.append(&mut hoy_modelos);
    modelos.sort();
    modelos.dedup();
    let filas: Vec<Value> = modelos
        .iter()
        .map(|m| {
            let en_uno = uno
                .get("modelos")
                .and_then(|x| x.get(m))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let en_hoy = hoy
                .get("modelos")
                .and_then(|x| x.get(m))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            json!({"modelo": m, "1h": en_uno, "hoy": en_hoy})
        })
        .collect();
    json!({
        "nombre": detalle.get("nombre").unwrap_or(&Value::Null),
        "sesiones": {
            "1h": uno.get("sesiones").unwrap_or(&Value::Null),
            "hoy": hoy.get("sesiones").unwrap_or(&Value::Null),
        },
        "modelos": filas,
        "filas": tokens.get("roles").unwrap_or(&Value::Null),
        "mes": tokens.get("mes").unwrap_or(&Value::Null),
    })
}

/// Merged machine gate row over every per-project queue, mirroring the
/// `PanelMaquina.refresco` merge: running and queued add up once per
/// project, the oldest wait wins, any blind project blinds the row. A queue
/// marked `"pausado": true` is frozen: none of its counts enter the machine
/// row and they only add up under `"en_pausados"`.
pub fn puertas(puertas: &[Value], tope: &Value) -> Value {
    let tope_n = numero(tope).unwrap_or(0.0);
    let mut corriendo = 0_u64;
    let mut huerfanos = 0_u64;
    let mut en_pausados = 0_u64;
    let mut encolados = 0_u64;
    let mut antigua: Option<f64> = None;
    let mut ciego = puertas.is_empty();
    for g in puertas {
        if g.get("pausado").and_then(Value::as_bool).unwrap_or(false) {
            en_pausados += entero(g.get("corriendo").unwrap_or(&Value::Null))
                + entero(g.get("huérfanos").unwrap_or(&Value::Null))
                + entero(g.get("encolados").unwrap_or(&Value::Null));
            continue;
        }
        corriendo += entero(g.get("corriendo").unwrap_or(&Value::Null));
        huerfanos += entero(g.get("huérfanos").unwrap_or(&Value::Null));
        encolados += entero(g.get("encolados").unwrap_or(&Value::Null));
        if let Some(min) = numero(g.get("antiguo_min").unwrap_or(&Value::Null)) {
            antigua = Some(antigua.map_or(min, |a: f64| a.max(min)));
        }
        if g.get("ciego").and_then(Value::as_bool).unwrap_or(false) {
            ciego = true;
        }
    }
    let alerta = encolados > 0 && (corriendo as f64) < tope_n;
    json!({
        "corriendo": corriendo,
        "huérfanos": huerfanos,
        "tope": tope,
        "encolados": encolados,
        "en_pausados": en_pausados,
        "mas_antiguo_min": antigua.map_or(Value::Null, Value::from),
        "alerta": alerta,
        "ciego": ciego,
    })
}

/// The machine project registry (`proyectos.toml`), read once per photo so
/// a paused gestion (`Registro::pausada`) can keep its frozen queues out of
/// the machine row. No file (or no machine dir) reads as an empty registry:
/// nothing paused, fail open like the rest of the panel's blind defaults.
fn registro_actual() -> relay_config::Registro {
    relay_core::entorno::agent_relay_dir()
        .map(|dir| relay_config::leer_registro(&dir.join("proyectos.toml")).unwrap_or_default())
        .unwrap_or_default()
}

/// Whole machine photo from per-project photos, mirroring the
/// `PanelMaquina.refresco` assembly minus the cost accounting (the Python
/// side keeps that measurement): summaries, role entries, the merged gate
/// row, the month flags and the concatenated today lines.
pub fn foto_maquina(detalles: &[Value], tope: &Value) -> Value {
    let registro = registro_actual();
    let pausada_de = |d: &Value| {
        d.get("pausado").and_then(Value::as_bool).unwrap_or(false)
            || registro.pausada(d.get("gestion").and_then(Value::as_str).unwrap_or(""))
    };
    let proyectos: Vec<Value> = detalles
        .iter()
        .map(|d| {
            let prs = d.get("prs").and_then(Value::as_u64).unwrap_or(0);
            if pausada_de(d) {
                let mut con_pausa = d.clone();
                con_pausa["pausado"] = json!(true);
                resumen(&con_pausa, tope, prs)
            } else {
                resumen(d, tope, prs)
            }
        })
        .collect();
    let roles: Vec<Value> = detalles.iter().map(rol).collect();
    let filas: Vec<Value> = detalles
        .iter()
        .map(|d| {
            let mut fila = d["foto"]["ahora"]["carga"]
                .get("gates")
                .unwrap_or(&Value::Null)
                .clone();
            if pausada_de(d) {
                if let Some(mapa) = fila.as_object_mut() {
                    mapa.insert("pausado".to_string(), json!(true));
                }
            }
            fila
        })
        .collect();
    let meses: Vec<Value> = detalles
        .iter()
        .map(|d| {
            d.get("tokens")
                .and_then(|t| t.get("mes"))
                .unwrap_or(&Value::Null)
                .clone()
        })
        .collect();
    let parcial = meses
        .iter()
        .any(|m| m.get("parcial").and_then(Value::as_bool).unwrap_or(false));
    let anterior = meses.iter().any(|m| {
        m.get("anterior")
            .and_then(|a| a.get("parcial"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    let mut lineas_hoy = Vec::new();
    for d in detalles {
        if let Some(filas) = d
            .get("lineas")
            .and_then(|l| l.get("hoy"))
            .and_then(Value::as_array)
        {
            lineas_hoy.extend(filas.iter().cloned());
        }
    }
    // Per-project PR efficiency blocks (PANEL-EFICIENCIA-PR): the bridge
    // computes them, the machine photo only carries them through.
    let prs: Vec<Value> = detalles
        .iter()
        .map(|d| {
            json!({
                "nombre": d.get("nombre").unwrap_or(&Value::Null),
                "bloque": d.get("prs_bloque").unwrap_or(&Value::Null),
            })
        })
        .collect();
    json!({
        "proyectos": proyectos,
        "roles": roles,
        "gates": puertas(&filas, tope),
        "mes": {"parcial": parcial, "anterior": {"parcial": anterior}},
        "lineas": {"hoy": lineas_hoy},
        "prs": prs,
    })
}

/// Live-load merge, mirroring `panel._ahora_en_vivo`: the measured machine
/// replaces the recorded load (and drops its history mark), live dev and
/// suite counts replace the recorded ones. The Python side measures;
/// this function only merges.
pub fn ahora_vivo(carga: &Value, medido: &Value, vivos: Option<f64>, suites: Option<f64>) -> Value {
    let mut actual = carga.clone();
    if let Some(una) = medido
        .get("carga_1m")
        .and_then(|v| if v.is_null() { None } else { numero(v) })
    {
        if let Some(mapa) = actual.as_object_mut() {
            mapa.insert("carga_1m".to_string(), Value::from(una));
            mapa.remove("hora");
        }
    }
    if let (Some(v), Some(mapa)) = (vivos, actual.as_object_mut()) {
        mapa.insert("devs".to_string(), Value::from(v));
    }
    if let (Some(s), Some(mapa)) = (suites, actual.as_object_mut()) {
        mapa.insert("suites".to_string(), Value::from(s));
    }
    actual
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn detalle() -> Value {
        json!({
            "nombre": "app",
            "gestion": "/g/app-gestion",
            "foto": {
                "ahora": {
                    "carga": {
                        "devs": 4, "suites": 2, "suites_cola": 3,
                        "gates": {"corriendo": 1, "encolados": 2, "vivos": [{"id": "a"}]},
                    },
                    "atascos": {"buzones": [{"minutos": 5}], "lineas_quietas": "nada"},
                },
                "ventanas": {
                    "1h": {"devs": {"sesiones": 1, "modelos": {"sonnet": 2}}},
                    "hoy": {"devs": {"sesiones": 3, "modelos": {"sonnet": 5, "opus": 1}},
                            "flujo": {"merges": 7}},
                },
            },
            "tokens": {"roles": [{"rol": "pm"}], "mes": {"parcial": true}},
            "lineas": {"hoy": [{"pm": "PM-uno"}]},
            "sesiones": null,
        })
    }

    #[test]
    fn resumen_prefiere_la_cola_y_cuenta_atascos() {
        let proyecto = resumen(&detalle(), &json!(3), 2);
        assert_eq!(proyecto["suites"], json!(3));
        assert_eq!(proyecto["atascos"], json!(1));
        assert_eq!(proyecto["prs_espera"], json!(2));
        assert_eq!(proyecto["merges_hoy"], json!(7));
        assert_eq!(proyecto["sesiones"]["ciego"], json!(true));
        assert_eq!(proyecto["gates"]["corriendo"], json!(1));
    }

    #[test]
    fn resumen_sin_cola_usa_el_evento_de_carga() {
        let mut d = detalle();
        d["foto"]["ahora"]["carga"]
            .as_object_mut()
            .expect("carga")
            .remove("suites_cola");
        let proyecto = resumen(&d, &json!(3), 0);
        assert_eq!(proyecto["suites"], json!(2));
    }

    #[test]
    fn rol_une_los_modelos_de_1h_y_hoy() {
        let entrada = rol(&detalle());
        assert_eq!(entrada["nombre"], json!("app"));
        assert_eq!(
            entrada["modelos"],
            json!([
                {"modelo": "opus", "1h": 0, "hoy": 1},
                {"modelo": "sonnet", "1h": 2, "hoy": 5},
            ])
        );
        assert_eq!(entrada["sesiones"], json!({"1h": 1, "hoy": 3}));
    }

    #[test]
    fn puertas_suman_una_vez_y_el_mas_antiguo_gana() {
        let g = puertas(
            &[
                json!({"corriendo": 1, "encolados": 2, "antiguo_min": 12.0, "ciego": false}),
                json!({"corriendo": 0, "encolados": 1, "antiguo_min": 8.0, "ciego": false}),
            ],
            &json!(3),
        );
        assert_eq!(
            g,
            json!({"corriendo": 1, "huérfanos": 0, "tope": 3, "encolados": 3,
                   "en_pausados": 0,
                   "mas_antiguo_min": 12.0, "alerta": true, "ciego": false})
        );
    }

    #[test]
    fn puertas_ciegas_o_vacias_ciegan_la_fila() {
        let g = puertas(&[json!({"ciego": true})], &json!(3));
        assert_eq!(g["ciego"], json!(true));
        assert_eq!(puertas(&[], &json!(3))["ciego"], json!(true));
    }

    #[test]
    fn foto_maquina_une_proyectos_roles_puertas_mes_y_lineas() {
        let foto = foto_maquina(&[detalle()], &json!(3));
        assert_eq!(foto["proyectos"][0]["nombre"], json!("app"));
        assert_eq!(foto["roles"][0]["nombre"], json!("app"));
        assert_eq!(foto["gates"]["encolados"], json!(2));
        assert_eq!(
            foto["mes"],
            json!({"parcial": true, "anterior": {"parcial": false}})
        );
        assert_eq!(foto["lineas"], json!({"hoy": [{"pm": "PM-uno"}]}));
    }

    #[test]
    fn ahora_vivo_mide_al_pintar_y_no_inventa_ceros() {
        let carga = json!({"devs": 0, "suites": 1, "carga_1m": 1.0, "hora": "x"});
        let actual = ahora_vivo(&carga, &json!({"carga_1m": 5.5}), Some(2.0), Some(0.0));
        assert_eq!(actual["devs"], json!(2.0));
        assert_eq!(actual["suites"], json!(0.0));
        assert_eq!(actual["carga_1m"], json!(5.5));
        assert!(actual.get("hora").is_none());
        let intacta = ahora_vivo(&carga, &json!({}), None, None);
        assert_eq!(intacta, carga);
    }
}
