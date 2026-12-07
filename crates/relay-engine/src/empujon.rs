//! REGISTRO-TRAS-MERGE D: el motor empuja al PM inactivo con trabajo.
//!
//! Un PM sin mensajes sin leer, inactivo más de [`UMBRAL_S`] y con trabajo
//! lanzable o en curso en su línea recibe un empujón del motor (evento, no
//! ronda), con tope de [`TOPE`] reintentos contados en el índice de hechos.
//! La decisión es pura ([`decidir`], op `empujon.decidir`); el efecto
//! (avisar + anotar el hecho) lo aplica [`pasar_inactivos`] desde el tick.

#![forbid(unsafe_code)]

use std::path::Path;

use serde_json::{json, Value};

use crate::avanzar::Efectos;

/// Inactividad que dispara el empujón (N min del ticket).
pub const UMBRAL_S: f64 = 30.0 * 60.0;
/// Tope de empujones por buzón (reintentos del ticket).
pub const TOPE: usize = 3;
/// Clase del hecho que cuenta los reintentos.
pub const CLASE: &str = "empujon";

/// Lo que el tick sabe de un buzón.
pub struct Estado {
    pub buzon: String,
    pub sin_leer: bool,
    pub inactivo_s: f64,
    pub lanzables: usize,
    pub en_curso: usize,
    pub intentos: usize,
}

/// Un empujón decidido: a quién y por qué.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Empujon {
    pub buzon: String,
    pub motivo: String,
}

/// Puro: ¿este buzón recibe el empujón?
pub fn decidir(e: &Estado, umbral_s: f64, tope: usize) -> Option<Empujon> {
    if e.sin_leer {
        return None;
    }
    if e.inactivo_s < umbral_s {
        return None;
    }
    if e.lanzables + e.en_curso == 0 {
        return None;
    }
    if e.intentos >= tope {
        return None;
    }
    Some(Empujon {
        buzon: e.buzon.clone(),
        motivo: format!(
            "inactivo {}min con {} lanzable(s) y {} en curso (intento {}/{})",
            (e.inactivo_s / 60.0).round() as i64,
            e.lanzables,
            e.en_curso,
            e.intentos + 1,
            tope,
        ),
    })
}

fn texto(valor: &Value, clave: &str) -> Option<String> {
    valor.get(clave).and_then(Value::as_str).map(str::to_string)
}

fn mismo_repo(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// `empujon.decidir`: la decisión del tick como op del puente.
pub fn op_empujon(payload: &Value) -> Result<Value, String> {
    let buzon = payload
        .get("buzon")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let estado = Estado {
        sin_leer: payload
            .get("sin_leer")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        inactivo_s: payload
            .get("inactivo_s")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        lanzables: payload
            .get("lanzables")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        en_curso: payload.get("en_curso").and_then(Value::as_u64).unwrap_or(0) as usize,
        intentos: payload.get("intentos").and_then(Value::as_u64).unwrap_or(0) as usize,
        buzon: buzon.clone(),
    };
    let umbral_s = payload
        .get("umbral_s")
        .and_then(Value::as_f64)
        .unwrap_or(UMBRAL_S);
    let tope = payload
        .get("tope")
        .and_then(Value::as_u64)
        .unwrap_or(TOPE as u64) as usize;
    match decidir(&estado, umbral_s, tope) {
        Some(e) => Ok(json!({"empujar": true, "buzon": e.buzon, "motivo": e.motivo})),
        None => Ok(json!({"empujar": false, "buzon": buzon})),
    }
}

/// Lee el registro de sesiones del buzón (`inbox/.pm-sessions.json`).
fn registro(inbox: &Path) -> Value {
    std::fs::read_to_string(inbox.join(".pm-sessions.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

/// Segundos desde la última actividad del buzón (mtime de su archivo).
/// Sin archivo no hay actividad medible: inactividad infinita.
fn inactivo_s(inbox: &Path, buzon: &str, ahora: f64) -> f64 {
    let ruta = match relay_notify::mailbox::Mailbox::new(inbox, buzon) {
        Ok(m) => m.path(),
        Err(_) => return f64::INFINITY,
    };
    let mtime = std::fs::metadata(&ruta)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    (ahora - mtime).max(0.0)
}

fn sin_leer(inbox: &Path, buzon: &str) -> bool {
    relay_notify::mailbox::Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .map(|ms| ms.iter().any(|m| m.unread()))
        .unwrap_or(false)
}

/// Ticket de referencia del empujón: el primer trabajo en curso o lanzable.
fn ticket_de(lanzables: &[(String, Value)], en_curso: &[(String, Value)]) -> String {
    en_curso
        .iter()
        .chain(lanzables.iter())
        .filter_map(|(_, d)| texto(d, "ticket"))
        .next()
        .unwrap_or_default()
}

/// El paso del tick: empuja a los inactivos con trabajo y anota el hecho.
/// Devuelve una línea de log por efecto.
pub fn pasar_inactivos(
    inbox: &Path,
    repo: &str,
    ahora: f64,
    efectos: &mut dyn Efectos,
) -> Vec<String> {
    let tabla = registro(inbox);
    let buzones: Vec<String> = tabla
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    if buzones.is_empty() {
        return Vec::new();
    }
    let pendientes: Vec<(String, Value)> = crate::proyeccion::recibos::leer_cola(inbox)
        .into_iter()
        .filter(|(nombre, _, _)| nombre.ends_with(".json"))
        .filter(|(_, _, d)| texto(d, "project").is_some_and(|p| mismo_repo(&p, repo)))
        .map(|(_, _, d)| (texto(&d, "id").unwrap_or_default(), d))
        .collect();
    let curso: Vec<(String, Value)> = crate::proyeccion::recibos::leer_registro(inbox)
        .into_iter()
        .filter(|d| texto(d, "project").is_some_and(|p| mismo_repo(&p, repo)))
        .filter(|d| texto(d, "status").as_deref() == Some("lanzado"))
        .map(|d| (texto(&d, "id").unwrap_or_default(), d))
        .collect();
    if pendientes.is_empty() && curso.is_empty() {
        return Vec::new();
    }
    let hechos = relay_avisos::envio::leer_hechos(inbox);
    let mut salidas = Vec::new();
    for buzon in &buzones {
        let propios_pend: Vec<(String, Value)> = pendientes
            .iter()
            .filter(|(_, d)| texto(d, "pm").as_deref() == Some(buzon.as_str()))
            .cloned()
            .collect();
        let propios_curso: Vec<(String, Value)> = curso
            .iter()
            .filter(|(_, d)| texto(d, "pm").as_deref() == Some(buzon.as_str()))
            .cloned()
            .collect();
        if propios_pend.is_empty() && propios_curso.is_empty() {
            continue;
        }
        let intentos = hechos
            .iter()
            .filter(|f| {
                f.get("clase").and_then(Value::as_str) == Some(CLASE)
                    && f.get("objeto").and_then(Value::as_str) == Some(buzon.as_str())
            })
            .count();
        let estado = Estado {
            buzon: buzon.clone(),
            sin_leer: sin_leer(inbox, buzon),
            inactivo_s: inactivo_s(inbox, buzon, ahora),
            lanzables: propios_pend.len(),
            en_curso: propios_curso.len(),
            intentos,
        };
        let Some(empujon) = decidir(&estado, UMBRAL_S, TOPE) else {
            continue;
        };
        let ticket = ticket_de(&propios_pend, &propios_curso);
        efectos.avisar(
            buzon,
            &ticket,
            None,
            &format!("[empujon] {}: {}", buzon, empujon.motivo),
        );
        let hecho = {
            let mut m = serde_json::Map::new();
            m.insert("clase".to_string(), json!(CLASE));
            m.insert("objeto".to_string(), json!(buzon));
            m
        };
        let _ = relay_avisos::envio::escribir_hechos(inbox, |mut fs| {
            fs.push(hecho.clone());
            fs
        });
        salidas.push(format!("motor: empujon a {buzon} ({})", empujon.motivo));
    }
    salidas
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn estado() -> Estado {
        Estado {
            buzon: "PM-x".to_string(),
            sin_leer: false,
            inactivo_s: UMBRAL_S + 1.0,
            lanzables: 1,
            en_curso: 0,
            intentos: 0,
        }
    }

    #[test]
    fn inactivo_con_lanzable_recibe_un_empujon() {
        let e = decidir(&estado(), UMBRAL_S, TOPE).expect("empuja");
        assert_eq!(e.buzon, "PM-x");
    }

    #[test]
    fn con_sin_leer_no_hay_empujon() {
        let mut e = estado();
        e.sin_leer = true;
        assert!(decidir(&e, UMBRAL_S, TOPE).is_none());
    }

    #[test]
    fn con_tope_alcanzado_no_hay_empujon() {
        let mut e = estado();
        e.intentos = TOPE;
        assert!(decidir(&e, UMBRAL_S, TOPE).is_none());
    }

    #[test]
    fn sin_trabajo_no_hay_empujon() {
        let mut e = estado();
        e.lanzables = 0;
        e.en_curso = 0;
        assert!(decidir(&e, UMBRAL_S, TOPE).is_none());
    }
}
