//! Bridge ops for the wake nucleus (`despertar.*`).
//!
//! One entry point mapping payloads to answers. All decisions delegate to
//! [`crate::despertar`], [`crate::despertar_ancla`] and
//! [`crate::despertar_cuota`]; effects (locks, writes, sends) stay in Python.

#![forbid(unsafe_code)]

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

use crate::despertar::{decidir_ronda, etiqueta_de, Directiva, NoLeido, Ronda, AGRUPABLES};
use crate::despertar_ancla::{
    anotar_ancla, debe_traer_ancla, diferencia, filas_ancla, huella, motivo_ancla,
};
use crate::despertar_cuota::{
    bloqueo_nuevos, cuota_atender, cuota_hasta, cuota_reencolados, procesos_candidatos,
};
use crate::despertar_log::{
    cola_log, ids_anunciados, no_despertable_anunciado, registrar, ruta_log, ultimo_despertar,
};

fn cadena(payload: &Value, clave: &str) -> String {
    payload
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn real(payload: &Value, clave: &str) -> f64 {
    payload.get(clave).and_then(Value::as_f64).unwrap_or(0.0)
}

fn conjunto_de(payload: &Value, clave: &str) -> HashSet<String> {
    payload
        .get(clave)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn mensajes_de(payload: &Value) -> Vec<NoLeido> {
    payload
        .get("mensajes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|m| NoLeido {
                    id: m
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    texto: m
                        .get("texto")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Serves one `despertar.*` bridge call.
pub fn atender(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "despertar.ronda" => {
            let root = cadena(payload, "root");
            let pm = cadena(payload, "pm");
            let contenido =
                std::fs::read_to_string(ruta_log(std::path::Path::new(&root))).unwrap_or_default();
            let sid = payload
                .get("sid")
                .and_then(Value::as_str)
                .map(str::to_string);
            let no_ya = sid
                .as_ref()
                .is_some_and(|s| no_despertable_anunciado(&contenido, &pm, s));
            let ultimo = {
                let crudo = contenido.as_bytes().to_vec();
                ultimo_despertar(cola_log(&crudo), &pm)
            };
            let ronda = Ronda {
                mensajes: mensajes_de(payload),
                anunciados: conjunto_de(payload, "anunciados"),
                sid,
                despertable: payload
                    .get("despertable")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                no_despertable_ya: no_ya,
                ultimo,
                ahora: real(payload, "ahora"),
                ventana_s: real(payload, "ventana_s"),
                ocupada: payload
                    .get("ocupada")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            let directiva = decidir_ronda(&ronda);
            let nombre = match &directiva {
                Directiva::NadaNuevo => "NadaNuevo",
                Directiva::SinSesion => "SinSesion",
                Directiva::NoDespertable => "NoDespertable",
                Directiva::NoDespertableYa => "NoDespertableYa",
                Directiva::Agrupado { .. } => "Agrupado",
                Directiva::Ocupada => "Ocupada",
                Directiva::Entregar => "Entregar",
            };
            let nuevos: Vec<String> = ronda
                .mensajes
                .iter()
                .filter(|m| !ronda.anunciados.contains(&m.id))
                .map(|m| m.id.clone())
                .collect();
            Ok(json!({"directiva": nombre, "nuevos": nuevos}))
        }
        "despertar.etiqueta" => Ok(json!({"etiqueta": etiqueta_de(&cadena(payload, "texto"))})),
        "despertar.agrupables" => Ok(json!({"agrupables": AGRUPABLES})),
        "despertar.registrar" => {
            let root =
                std::path::Path::new(payload.get("root").and_then(Value::as_str).unwrap_or(""));
            registrar(
                root,
                &cadena(payload, "pm"),
                &cadena(payload, "que"),
                real(payload, "ahora"),
                payload
                    .get("desplazamiento")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            )
            .map_err(|e| format!("despertar: no registra ({e})"))?;
            Ok(json!({"ok": true}))
        }
        "despertar.anunciados" => {
            let root = cadena(payload, "root");
            let pm = cadena(payload, "pm");
            let sid = cadena(payload, "sid");
            let contenido =
                std::fs::read_to_string(ruta_log(std::path::Path::new(&root))).unwrap_or_default();
            let ids: Vec<String> = ids_anunciados(&contenido, &pm, &sid).into_iter().collect();
            Ok(json!({
                "ids": ids,
                "no_despertable": no_despertable_anunciado(
                    &contenido, &pm, &sid
                ),
            }))
        }
        "despertar.ultimo" => {
            let root = cadena(payload, "root");
            let crudo = std::fs::read(ruta_log(std::path::Path::new(&root))).unwrap_or_default();
            let cola = cola_log(&crudo);
            Ok(json!({"ts": ultimo_despertar(cola, &cadena(payload, "pm"))}))
        }
        "despertar.ancla" => {
            let registro: crate::despertar_ancla::RegistroAncla = payload
                .get("registro")
                .and_then(|r| serde_json::from_value(r.clone()).ok())
                .unwrap_or_default();
            let buzon = cadena(payload, "buzon");
            let sid = cadena(payload, "sid");
            let texto = cadena(payload, "texto");
            let h = huella(&texto);
            let compacto = payload.get("compacto").and_then(Value::as_bool);
            let motivo = motivo_ancla(&registro, &buzon, &sid, &h, compacto);
            let debe = debe_traer_ancla(&registro, &buzon, &sid, &h, compacto);
            let filas = filas_ancla(&texto);
            let previas = registro
                .get(&buzon)
                .and_then(|p| p.get(&sid))
                .map(|f| &f.filas);
            Ok(json!({
                "motivo": motivo.map(|m| format!("{m:?}")),
                "debe": debe,
                "huella": h,
                "filas": filas,
                "entrega": diferencia(&texto, previas),
            }))
        }
        "despertar.ancla_anotar" => {
            let root =
                std::path::Path::new(payload.get("root").and_then(Value::as_str).unwrap_or(""));
            let filas: std::collections::BTreeMap<String, String> = payload
                .get("filas")
                .and_then(|f| serde_json::from_value(f.clone()).ok())
                .unwrap_or_default();
            anotar_ancla(
                root,
                &cadena(payload, "buzon"),
                &cadena(payload, "sid"),
                &cadena(payload, "huella"),
                real(payload, "ts"),
                &filas,
            );
            Ok(json!({"ok": true}))
        }
        "despertar.cuota_hasta" => Ok(json!({
            "hasta": cuota_hasta(payload.get("marca"), real(payload, "ahora")),
        })),
        "despertar.cuota_atender" => {
            let sesiones: Vec<String> = payload
                .get("sesiones")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Ok(cuota_atender(
                payload.get("marca"),
                &cadena(payload, "harness"),
                &cadena(payload, "reanudar"),
                &sesiones,
            ))
        }
        "despertar.cuota_reanudar" => {
            let registros: Vec<Value> = payload
                .get("registros")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let marca = payload.get("marca").cloned().unwrap_or(Value::Null);
            Ok(json!({"reencolados": cuota_reencolados(&marca, &registros)}))
        }
        "despertar.bloqueo" => {
            let mensajes: Vec<Value> = payload
                .get("mensajes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let enviados: HashSet<String> = payload
                .get("enviados")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"nuevos": bloqueo_nuevos(&mensajes, &enviados, &cadena(payload, "buzon"))}))
        }
        "despertar.procesos" => {
            let vistos: HashMap<i64, String> = payload
                .get("vistos")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            let scripts: HashMap<i64, Vec<String>> = payload
                .get("scripts")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| {
                            Some((
                                k.parse().ok()?,
                                v.as_array()?
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(
                json!({"candidatos": procesos_candidatos(&vistos, &scripts, &cadena(payload, "top"))}),
            )
        }
        "despertar.wakeup_roles" => {
            let base = payload.get("base").and_then(Value::as_str);
            let buzon = cadena(payload, "buzon");
            crate::wakeup_config::ficha_json(base.map(std::path::Path::new), &buzon)
                .map_err(|e| format!("wakeup.roles: sin config válida ({e})"))
        }
        "despertar.wakeup_topes" => {
            let base = payload.get("base").and_then(Value::as_str);
            Ok(crate::wakeup_config::topes_respuesta(
                base.map(std::path::Path::new),
            ))
        }
        _ => Err(format!("motor: op desconocida ({op})")),
    }
}
