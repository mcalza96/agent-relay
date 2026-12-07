//! Daily bug hunt as a motor job (RUST-56): delta of the day plus a cap.
//!
//! The hunt reads only what is new since the check mark, opens one ephemeral
//! session per pass and files one `[bloqueo]` per finding. The day mark is
//! the check's own: day ids and offsets live in a single `.sesiones/` file.
//! Decisions live here over gathered rows; the driver (sweep, later the
//! tick) gathers file tails and launches the session.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Daily hunt tag in the report line.
pub const CAZA: &str = "caza";

/// Day file under `<gestion>/.sesiones/`.
pub const ARCHIVO_DIA: &str = "caza-{dia}.json";

/// Where the model writes its verdict.
pub const SALIDA: &str = ".caza";

/// Red words of a gate row (same tuple as the Python it replaces).
pub const ROJOS: &[&str] = &[
    "rojo",
    "error",
    "interrumpido",
    "interrumpida",
    "failed",
    "fallo",
];

/// Required fields of every finding (fail-closed without them).
pub const CAMPOS: &[&str] = &[
    "clave",
    "sintoma",
    "evidencia_literal",
    "causa_probable",
    "nuevo_o_repetido",
];

/// Day ids and per-file offsets of the day state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dia {
    /// Session ids opened today.
    pub sesiones: Vec<String>,
    /// Bytes already consumed per file.
    pub offsets: HashMap<String, u64>,
}

/// Civil date of `epoch` shifted by `desfase_s` (local calendar day).
#[must_use]
pub fn dia_de(epoch: f64, desfase_s: i64) -> String {
    let dias = (epoch as i64 + desfase_s).div_euclid(86400);
    let z = dias + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

/// Day-file path for `epoch` under `<gestion>/.sesiones/`.
#[must_use]
pub fn ruta_dia(gestion: &Path, epoch: f64, desfase_s: i64) -> PathBuf {
    gestion
        .join(".sesiones")
        .join(ARCHIVO_DIA.replace("{dia}", &dia_de(epoch, desfase_s)))
}

/// Parses the day file; absent or malformed reads as empty (fail-closed).
#[must_use]
pub fn estado_dia(texto: Option<&str>) -> Dia {
    let mut dia = Dia::default();
    let Some(texto) = texto else { return dia };
    let Ok(valor) = serde_json::from_str::<Value>(texto) else {
        return dia;
    };
    if let Some(sesiones) = valor.get("sesiones").and_then(Value::as_array) {
        dia.sesiones = sesiones
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    }
    if let Some(offsets) = valor.get("offsets").and_then(Value::as_object) {
        dia.offsets = offsets
            .iter()
            .filter_map(|(k, v)| v.as_u64().map(|n| (k.clone(), n)))
            .collect();
    }
    dia
}

/// Serializes the day state (sorted keys, like the Python it replaces).
#[must_use]
pub fn texto_dia(dia: &Dia) -> String {
    let mut offsets: Vec<(&String, &u64)> = dia.offsets.iter().collect();
    offsets.sort();
    let mut out = String::from("{\"offsets\":{");
    for (i, (k, v)) in offsets.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(k).unwrap_or_default());
        out.push(':');
        out.push_str(&v.to_string());
    }
    out.push_str("},\"sesiones\":[");
    for (i, s) in dia.sesiones.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(s).unwrap_or_default());
    }
    out.push_str("]}");
    out
}

/// Whether a gate row reads as red over its status fields.
#[must_use]
pub fn es_rojo(campos: &[&str]) -> bool {
    let texto: String = campos.join(" ").to_lowercase();
    ROJOS.iter().any(|p| texto.contains(p))
}

/// Evidence of a red gate row at or after `desde`, if any.
#[must_use]
pub fn evidencia_gate(
    id: &str,
    fila: &Value,
    campos: &[&str],
    sello: f64,
    desde: f64,
) -> Option<String> {
    if !es_rojo(campos) || sello < desde {
        return None;
    }
    Some(format!("gate-cola {id}: {fila}"))
}

/// Evidence of a `[bloqueo]` mailbox line at or after `desde`, if any.
#[must_use]
pub fn evidencia_buzon(linea: &str, sello: f64, desde: f64) -> Option<String> {
    if !linea.to_lowercase().contains("[bloqueo]") || sello < desde {
        return None;
    }
    Some(linea.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Incoherence evidence of a receipt, if any.
#[must_use]
pub fn evidencia_recibo(
    pid: &str,
    estado: &str,
    con_pr: bool,
    con_rojo: bool,
    sin_sesion: bool,
    ya_visto: bool,
) -> Option<String> {
    if ya_visto {
        return None;
    }
    if estado == "delivered" && !con_pr && !con_rojo {
        return Some(format!("recibo {pid}: delivered y verde sin pr"));
    }
    if estado == "lanzado" && sin_sesion {
        return Some(format!("recibo {pid}: lanzado sin dev ni commit"));
    }
    None
}

/// Quiet open PR without movement: evidence once, then recorded as seen.
#[must_use]
pub fn evidencia_pr_quieta(
    pid: &str,
    pr: &str,
    sello: f64,
    desde: f64,
    final_: bool,
    ya_visto: bool,
) -> Option<String> {
    if ya_visto || final_ || sello > desde {
        return None;
    }
    Some(format!(
        "recibo {pid}: PR #{pr} abierta sin movimiento desde {sello:.0}"
    ))
}

/// Trims the delta to the newest `tope` rows, declaring the cut.
pub fn recortar(mut ev: Vec<String>, tope: usize) -> (Vec<String>, String) {
    if ev.len() <= tope {
        return (ev, String::new());
    }
    let n = ev.len();
    ev = ev[n - tope..].to_vec();
    (
        ev,
        format!("Delta recortado a las {tope} filas más recientes de {n}."),
    )
}

/// Whether the day cap lets a new session open.
#[must_use]
pub fn con_cupo(sesiones: usize, tope: usize) -> bool {
    sesiones < tope
}

/// Fail-closed verdict list: absent or malformed means no notices.
pub fn leer_veredicto(texto: &str) -> (bool, Vec<Value>, String) {
    let Ok(valor) = serde_json::from_str::<Value>(texto) else {
        return (false, vec![], "veredicto ausente o inválido".to_string());
    };
    let Some(lista) = valor.as_array() else {
        return (false, vec![], "el veredicto debe ser una lista".to_string());
    };
    for hallazgo in lista {
        let incompleto = !hallazgo.is_object() || CAMPOS.iter().any(|c| hallazgo.get(c).is_none());
        if incompleto {
            return (false, vec![], "hallazgo incompleto".to_string());
        }
    }
    (true, lista.clone(), String::new())
}

/// Stable head of the fact: the hash of the literal evidence, not the text.
#[must_use]
pub fn hash_evidencia(literal: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut head = String::with_capacity(64);
    for b in Sha256::digest(literal.as_bytes()) {
        head.push_str(&format!("{b:02x}"));
    }
    head
}

/// Whether an open notice or ticket file already covers the finding.
#[must_use]
pub fn suprimido(texto_hallazgo: &str, tickets: &[String]) -> bool {
    tickets.iter().any(|t| texto_hallazgo.contains(t))
}

/// Notice line of a finding.
#[must_use]
pub fn texto_bloqueo(clave: &str, sintoma: &str, causa: &str) -> String {
    format!("[bloqueo] caza {clave}: {sintoma} ({causa})")
}

/// Reads a string field from a bridge payload.
fn texto_de(carga: &Value, clave: &str) -> String {
    carga
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Serves one `caza.*` bridge call; `Err` is a usage error for the log.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "caza: la carga trae {\"op\": …}".to_string())?;
    match op {
        "caza.rojo" => {
            let campos: Vec<String> = payload
                .get("campos")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let refs: Vec<&str> = campos.iter().map(String::as_str).collect();
            Ok(json!({"rojo": es_rojo(&refs)}))
        }
        "caza.hash" => Ok(json!({"head": hash_evidencia(&texto_de(payload, "literal"))})),
        "caza.veredicto" => {
            let (valido, hallazgos, detalle) = leer_veredicto(&texto_de(payload, "texto"));
            Ok(json!({"valido": valido, "hallazgos": hallazgos, "detalle": detalle}))
        }
        "caza.suprimido" => {
            let tickets: Vec<String> = payload
                .get("tickets")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"suprimido": suprimido(&texto_de(payload, "texto"), &tickets)}))
        }
        "caza.texto" => Ok(json!({"texto": texto_bloqueo(
            &texto_de(payload, "clave"),
            &texto_de(payload, "sintoma"),
            &texto_de(payload, "causa"),
        )})),
        "caza.recortar" => {
            let ev: Vec<String> = payload
                .get("evidencias")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let tope = payload.get("tope").and_then(Value::as_u64).unwrap_or(0) as usize;
            let (ev, recorte) = recortar(ev, tope);
            Ok(json!({"evidencias": ev, "recorte": recorte}))
        }
        _ => Err(format!("caza: op desconocida ({op})")),
    }
}
