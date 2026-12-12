//! Indicadores, devs y muestreo nativo de tokens (TOKENS-MUESTREO-NATIVO).
//!
//! La tabla `INDICADORES` es la única declaración por indicador: número,
//! clave, nombre, registro y fuente. El muestreo vive en [`tokens`]: una
//! pasada por sesión del registro, totales por el puerto del harness y
//! relevo sobre el tope por el mismo puerto.

pub(crate) mod devs;
pub(crate) mod formato;
pub(crate) mod indicadores;
pub mod tokens;

use serde_json::{json, Map, Value};

/// Una fila de la tabla única de indicadores.
pub struct Ind {
    pub num: Option<u8>,
    pub clave: &'static str,
    pub nombre: &'static str,
    pub registro: Option<&'static str>,
    pub fuente: Option<&'static str>,
}

/// La tabla: número, clave del snapshot, nombre visible, registro del
/// catálogo que la alimenta y fuente real cuando no es la del catálogo.
pub const INDICADORES: &[Ind] = &[
    Ind {
        num: Some(1),
        clave: "bloqueos_segundo_plano",
        nombre: "segundo-plano",
        registro: Some("bloqueos"),
        fuente: None,
    },
    Ind {
        num: Some(2),
        clave: "guard_otras_reglas",
        nombre: "guard-otras-reglas",
        registro: Some("bloqueos"),
        fuente: None,
    },
    Ind {
        num: Some(3),
        clave: "gate_total",
        nombre: "gate",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(6),
        clave: "vigilante_destrabes",
        nombre: "vigilante",
        registro: Some("vigilante"),
        fuente: None,
    },
    Ind {
        num: Some(7),
        clave: "reap_sweep",
        nombre: "reap-sweep",
        registro: Some("reap"),
        fuente: None,
    },
    Ind {
        num: Some(8),
        clave: "zombis",
        nombre: "zombis",
        registro: Some("zombis"),
        fuente: None,
    },
    Ind {
        num: Some(9),
        clave: "wake_total",
        nombre: "wake",
        registro: Some("wakes"),
        fuente: None,
    },
    Ind {
        num: Some(11),
        clave: "merge_cola",
        nombre: "merge-cola",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(12),
        clave: "politica_tests",
        nombre: "politica-tests",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(13),
        clave: "sin_question",
        nombre: "sin-question",
        registro: Some("bloqueos"),
        fuente: None,
    },
    Ind {
        num: Some(14),
        clave: "candados_neto",
        nombre: "candados-neto",
        registro: Some("aprobaciones"),
        fuente: Some("gates"),
    },
    Ind {
        num: Some(15),
        clave: "rojo_sin_fix",
        nombre: "rojo-sin-fix",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(16),
        clave: "cola_rojos",
        nombre: "cola-rojos",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(17),
        clave: "gate_rapido",
        nombre: "gate-rapido",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(18),
        clave: "suite_mediana_s",
        nombre: "suite",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(22),
        clave: "merge_al_dia",
        nombre: "merge-al-dia",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(23),
        clave: "conflictos_merge",
        nombre: "conflictos",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(24),
        clave: "head_exacto",
        nombre: "head-exacto",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(25),
        clave: "cola_en_curso",
        nombre: "cola-en-curso",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(26),
        clave: "tope_merge",
        nombre: "tope-merge",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: Some(27),
        clave: "cierre",
        nombre: "cierre",
        registro: None,
        fuente: None,
    },
    Ind {
        num: None,
        clave: "tasa_devoluciones",
        nombre: "tasa-devoluciones",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: None,
        clave: "lead_time_pending_merged",
        nombre: "lead-time-pending-merged",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: None,
        clave: "gate_rojos",
        nombre: "gate-rojos",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: None,
        clave: "gate_mediana_s",
        nombre: "gate-mediana-s",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: None,
        clave: "gate_max_s",
        nombre: "gate-max-s",
        registro: Some("gates"),
        fuente: None,
    },
    Ind {
        num: None,
        clave: "ack_mediana_s",
        nombre: "ack-mediana-s",
        registro: Some("wakes"),
        fuente: None,
    },
    Ind {
        num: None,
        clave: "wake_bloqueados",
        nombre: "wake-bloqueados",
        registro: Some("wake-bloqueos"),
        fuente: None,
    },
    Ind {
        num: None,
        clave: "espera_decision_dueno",
        nombre: "espera-decision-dueno",
        registro: None,
        fuente: None,
    },
    Ind {
        num: None,
        clave: "lanzamientos_bloqueados",
        nombre: "lanzamientos-bloqueados",
        registro: None,
        fuente: None,
    },
];

/// Ruta del catálogo por registro (`core/records.py::REGISTROS`).
pub fn ruta_registro(nombre: &str) -> &'static str {
    match nombre {
        "gates" => "eventos.db (gate.finished)",
        "reap" => ".sesiones/reap.jsonl",
        "aprobaciones" => ".sesiones/aprobaciones.jsonl",
        "wakes" => "inbox/.wakes.log",
        "bloqueos" => "inbox/.bloqueos.log",
        "wake-bloqueos" => "inbox/.wake-bloqueos.log",
        "zombis" => "inbox/.zombis-pty.log",
        "vigilante" => "inbox/.vigilante-turnos.log",
        _ => "sin registro",
    }
}

fn presente(c: &Value, nombre: &str) -> bool {
    c.get("presentes")
        .and_then(|p| p.get(nombre))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// ¿Faltan todas las fuentes del indicador? (`registro` y su `fuente` real).
fn sin_fuente(c: &Value, ind: &Ind) -> bool {
    let mut fuentes: Vec<&str> = vec![];
    if let Some(r) = ind.registro {
        fuentes.push(r);
    }
    if let Some(f) = ind.fuente {
        fuentes.push(f);
    }
    !fuentes.is_empty() && fuentes.iter().all(|f| !presente(c, f))
}

/// Texto CIEGO generado desde el catálogo, nunca escrito a mano.
fn texto_ciego(ind: &Ind, sin_datos: bool) -> String {
    let nombre_registro = if sin_datos {
        ind.fuente.or(ind.registro)
    } else {
        ind.registro
    };
    let ruta = nombre_registro.map(ruta_registro).unwrap_or("sin registro");
    let nombre = match ind.num {
        Some(n) => format!("{n} {}", ind.nombre),
        None => ind.nombre.to_string(),
    };
    format!(
        "{nombre}: CIEGO ({} {ruta})",
        if sin_datos { "sin datos en" } else { "falta" }
    )
}

fn calcular(c: &Value, clave: &str) -> (Value, Value, String) {
    let nulo = || (Value::Null, Value::from(0), String::new());
    match clave {
        "bloqueos_segundo_plano" => indicadores::c_segundo_plano(c),
        "guard_otras_reglas" => indicadores::c_guard_otras(c),
        "gate_total" => indicadores::c_gate(c),
        "vigilante_destrabes" => indicadores::c_vigilante(c),
        "reap_sweep" => indicadores::c_reap(c),
        "zombis" => indicadores::c_zombis(c),
        "wake_total" => indicadores::c_wake(c),
        "merge_cola" => indicadores::c_merge_cola(c),
        "politica_tests" => indicadores::c_politica(c),
        "sin_question" => indicadores::c_sin_question(c),
        "candados_neto" => indicadores::c_candados(c),
        "rojo_sin_fix" => indicadores::c_rojo_sin_fix(c),
        "cola_rojos" => indicadores::c_cola_rojos(c),
        "gate_rapido" => indicadores::c_gate_rapido(c),
        "suite_mediana_s" => indicadores::c_suite(c),
        "merge_al_dia" => indicadores::c_merge_al_dia(c),
        "conflictos_merge" => indicadores::c_motivo(&["conflicto", "solapamiento"], c),
        "head_exacto" => indicadores::c_motivo(&["head", "sin-gate"], c),
        "cola_en_curso" => indicadores::c_motivo(&["cola"], c),
        "tope_merge" => indicadores::c_motivo(&["tope"], c),
        "cierre" => indicadores::c_cierre(c),
        "tasa_devoluciones" => indicadores::c_tasa_devoluciones(c),
        "lead_time_pending_merged" => indicadores::c_lead_time(c),
        "gate_rojos" => indicadores::c_campo("rojos", c),
        "gate_mediana_s" => indicadores::c_campo("mediana_s", c),
        "gate_max_s" => indicadores::c_campo("max_s", c),
        "ack_mediana_s" => indicadores::c_ack(c),
        "wake_bloqueados" => indicadores::c_wbloq(c),
        "espera_decision_dueno" => indicadores::c_espera(c),
        "lanzamientos_bloqueados" => indicadores::c_lanzamientos_bloqueados(c),
        _ => nulo(),
    }
}

fn con_gates(c: &Value) -> Value {
    let filas: Vec<Value> = c["gates_ev"].as_array().cloned().unwrap_or_default();
    let mut g = indicadores::observa_gates(&filas);
    if let Value::Object(ref mut m) = g {
        m.remove("_texto_mediana");
        m.remove("_texto_max");
        m.remove("_texto_cola_med");
    }
    let mut fuera = (*c).clone();
    if let Value::Object(ref mut m) = fuera {
        m.insert("gates".to_string(), g);
    }
    fuera
}

/// Tabla de mecanismos + snapshot estructurado sobre el drenado.
pub fn indicadores(contexto: &Value) -> Value {
    let c = con_gates(contexto);
    let mut lineas: Vec<Value> = vec![];
    let mut snap = Map::new();
    for ind in INDICADORES {
        if sin_fuente(&c, ind) {
            snap.insert(
                ind.clave.to_string(),
                json!({"valor": Value::Null, "n": 0, "ciego": true}),
            );
            if ind.num.is_some() {
                lineas.push(Value::from(texto_ciego(ind, false)));
            }
            continue;
        }
        let (valor, n, texto) = calcular(&c, ind.clave);
        if valor.is_null() {
            snap.insert(
                ind.clave.to_string(),
                json!({"valor": Value::Null, "n": 0, "ciego": true}),
            );
            if let Some(num) = ind.num {
                lineas.push(Value::from(format!(
                    "{num} {}: CIEGO (sin datos en {})",
                    ind.nombre,
                    ruta_registro(ind.fuente.or(ind.registro).unwrap_or(""))
                )));
            }
            continue;
        }
        snap.insert(
            ind.clave.to_string(),
            json!({"valor": valor, "n": n, "ciego": false}),
        );
        if let Some(num) = ind.num {
            lineas.push(Value::from(format!("{num} {}: {texto}", ind.nombre)));
        }
    }
    json!({"lineas": lineas, "snapshot": snap})
}

/// Una fila calculada sin el encabezado numerado.
pub fn fila_indicador(contexto: &Value, clave: &str) -> Value {
    let c = con_gates(contexto);
    let ind = match INDICADORES.iter().find(|i| i.clave == clave) {
        Some(i) => i,
        None => return json!({"valor": Value::Null, "n": 0, "ciego": true}),
    };
    if sin_fuente(&c, ind) {
        return json!({"valor": Value::Null, "n": 0, "ciego": true});
    }
    let (valor, n, _) = calcular(&c, clave);
    json!({"valor": valor, "n": n, "ciego": valor.is_null()})
}

/// Dispatch of the `relay observar` derivation (its CLI bridge entry died in PY-RESIDUO-PUENTE; the panel uses this library directly).
pub fn ejecutar_op(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "observar: falta \"op\"".to_string())?;
    match op {
        "indicadores" => Ok(indicadores(payload.get("contexto").unwrap_or(&Value::Null))),
        "fila" => Ok(fila_indicador(
            payload.get("contexto").unwrap_or(&Value::Null),
            payload.get("clave").and_then(Value::as_str).unwrap_or(""),
        )),
        "gates-resumen" => {
            let filas: Vec<Value> = payload
                .get("filas")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(indicadores::gates_resumen(&filas))
        }
        "dev-filas" => {
            let pedidos: Vec<Value> = payload
                .get("pedidos")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(json!({"filas": devs::filas(&pedidos)}))
        }
        "dev-tabla" => Ok(json!({"texto": devs::tabla(
            payload.get("filas").and_then(Value::as_array).cloned().unwrap_or_default(),
            payload.get("gestion").and_then(Value::as_str).unwrap_or(""),
            payload.get("detalle").and_then(Value::as_str).unwrap_or(""),
            payload.get("desde").and_then(Value::as_str),
        )})),
        "tokens-dif" => Ok(tokens::diferencia(payload)),
        otro => Err(format!("observar: op desconocido {otro:?}")),
    }
}
