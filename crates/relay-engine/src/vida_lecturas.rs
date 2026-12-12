//! The sources [`crate::vida`] decides over, read from an inbox
//! (RUST-91A-LANZADOR L2c): ports `store._en_cola`, `_en_gate`, `_firmado`
//! and `launch_queue.devs_procesados`. The receipt comes from `relay-log`.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use crate::lanzador::tick::qdir;
use crate::vida::Estado;

/// Queue suffixes in the Python order (`store._SUFIJOS_COLA`).
const SUFIJOS_COLA: [&str; 4] = [".json", ".json.claim", ".json.blocked", ".json.discarded"];

/// The sources of [`crate::vida`] read once, for a caller that judges many
/// requests in one pass (the machine quota walks the whole launch log).
/// Before, every entry re-read the queue directory, the gate queue and the
/// approvals: with ~500 entries a launcher tick parsed `gate-cola.jsonl`
/// about a thousand times and held a core for a minute (2026-12-09).
pub struct Lecturas {
    cola: Vec<(String, Value)>,
    gate: Vec<relay_gate::cola::Entrada>,
    firmas: Vec<Value>,
}

impl Lecturas {
    /// Reads the queue of `root` and the gate queue and approvals of its gestion.
    #[must_use]
    pub fn leer(root: &Path) -> Self {
        let gestion = root.parent().unwrap_or(root);
        Self {
            cola: cola_leida(root),
            gate: relay_gate::cola_io::leer(gestion).unwrap_or_default(),
            firmas: firmas(gestion),
        }
    }

    /// [`en_cola`] over this read.
    #[must_use]
    pub fn en_cola(&self, pid: Option<&str>, ticket: Option<&str>) -> Option<Estado> {
        en_cola_de(&self.cola, pid, ticket)
    }

    /// [`en_gate`] over this read.
    #[must_use]
    pub fn en_gate(&self, pid: Option<&str>, ticket: Option<&str>) -> bool {
        en_gate_de(&self.gate, pid, ticket)
    }

    /// [`firmado`] over this read.
    #[must_use]
    pub fn firmado(&self, pr: &Value) -> bool {
        firmado_de(&self.firmas, pr)
    }
}

/// The queue files of `root` with a queue suffix, by name, parsed.
fn cola_leida(root: &Path) -> Vec<(String, Value)> {
    let Ok(dir) = std::fs::read_dir(qdir(root)) else {
        return Vec::new();
    };
    let mut nombres: Vec<String> = dir
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| SUFIJOS_COLA.iter().any(|s| n.ends_with(s)))
        .collect();
    nombres.sort();
    nombres
        .into_iter()
        .filter_map(|n| {
            let datos = std::fs::read_to_string(qdir(root).join(&n))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .filter(Value::is_object)?;
            Some((n, datos))
        })
        .collect()
}

fn en_cola_de(cola: &[(String, Value)], pid: Option<&str>, ticket: Option<&str>) -> Option<Estado> {
    for sufijo in SUFIJOS_COLA {
        let estado = match sufijo {
            ".json.discarded" => Estado::Descartado,
            ".json.blocked" => Estado::Bloqueado,
            _ => Estado::Encolado,
        };
        for (nombre, datos) in cola.iter().filter(|(n, _)| n.ends_with(sufijo)) {
            let base = nombre.split(".json").next().unwrap_or("");
            let campo = |k: &str| datos.get(k).and_then(Value::as_str);
            let es = match pid {
                Some(p) => campo("id") == Some(p) || base == p,
                None => ticket.is_some() && campo("ticket") == ticket,
            };
            if es {
                return Some(estado);
            }
        }
    }
    None
}

/// The queue suffix state of `pid` (or of `ticket` without an id).
#[must_use]
pub fn en_cola(root: &Path, pid: Option<&str>, ticket: Option<&str>) -> Option<Estado> {
    en_cola_de(&cola_leida(root), pid, ticket)
}

fn en_gate_de(
    filas: &[relay_gate::cola::Entrada],
    pid: Option<&str>,
    ticket: Option<&str>,
) -> bool {
    if pid.is_none() && ticket.is_none() {
        return false;
    }
    filas.iter().any(|f| {
        let pedido = f.resto.get("request_id").and_then(Value::as_str);
        f.tipo == "entrega"
            && relay_gate::cola::VIVOS.contains(&f.estado.as_str())
            && match pid {
                Some(p) => pedido == Some(p),
                None => f.ticket.as_deref() == ticket,
            }
    })
}

/// A live `entrega` of `pid` (or `ticket`) waits in the gate queue of `gestion`.
#[must_use]
pub fn en_gate(gestion: &Path, pid: Option<&str>, ticket: Option<&str>) -> bool {
    if pid.is_none() && ticket.is_none() {
        return false;
    }
    relay_gate::cola_io::leer(gestion).is_ok_and(|filas| en_gate_de(&filas, pid, ticket))
}

/// Sessions the reap already processed (`.lanzar/.aviso-dev`).
#[must_use]
pub fn procesados(root: &Path) -> BTreeSet<String> {
    std::fs::read_to_string(qdir(root).join(".aviso-dev"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn firmas(gestion: &Path) -> Vec<Value> {
    std::fs::read_to_string(gestion.join(".sesiones/aprobaciones.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect()
}

fn firmado_de(firmas: &[Value], pr: &Value) -> bool {
    firmas.iter().any(|f| {
        f.get("pr") == Some(pr)
            && matches!(f.get("por").and_then(Value::as_str), Some("po" | "tecnica"))
    })
}

/// The PR carries the role signature in `gestion/.sesiones/aprobaciones.jsonl`.
#[must_use]
pub fn firmado(gestion: &Path, pr: &Value) -> bool {
    firmado_de(&firmas(gestion), pr)
}

/// Bridge `vida.estado` (owner 2026-12-08, c2): the state of one request
/// read from the inbox. Only the harness stays with the caller: when the
/// decision reaches it the answer is `{"estado":"lanzado","harness":true}`
/// and the caller asks its port (`activas`, `nacio_muerta`).
///
/// # Errors
/// Without `root` or `entry`.
pub fn atender_estado(payload: &Value) -> Result<Value, String> {
    let root = payload
        .get("root")
        .and_then(Value::as_str)
        .ok_or("vida.estado: payload needs root")?;
    let entry = payload
        .get("entry")
        .filter(|e| e.is_object())
        .ok_or("vida.estado: payload needs entry")?;
    let root = Path::new(root);
    let gestion = root.parent().unwrap_or(root).to_path_buf();
    let campo = |k: &str| {
        entry
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let (pid, ticket) = (campo("id"), campo("ticket"));
    // The caller may hand the receipt it already read (legacy ids, ticket-only).
    let dado = payload
        .get("recibo")
        .map(|r| Some(r.clone()).filter(Value::is_object));
    let recibo = dado.unwrap_or_else(|| {
        pid.and_then(|p| {
            let id = relay_core::ids::PedidoId::nuevo(p).ok()?;
            let base = relay_log::conectar(&relay_log::ruta_db(root)).ok()?;
            relay_log::mostrar_recibo(&base, root, &id).ok().flatten()
        })
    });
    let pedidos = payload.get("pedidos").and_then(Value::as_array);
    let gate_vivo = || match pedidos {
        Some(filas) => filas.iter().any(|f| {
            let s = |k: &str| f.get(k).and_then(Value::as_str);
            s("tipo") == Some("entrega")
                && s("estado").is_some_and(|e| relay_gate::cola::VIVOS.contains(&e))
                && match pid {
                    Some(p) => s("request_id") == Some(p),
                    None => ticket.is_some() && s("ticket") == ticket,
                }
        }),
        None => en_gate(&gestion, pid, ticket),
    };
    let lanzado = || {
        super::lanzador::cuota::registros(root)
            .iter()
            .any(|e| e.get("id").and_then(Value::as_str) == pid)
    };
    let preguntado = std::cell::Cell::new(false);
    let hechos = procesados(root);
    let o = crate::vida::Observado {
        recibo: recibo.as_ref(),
        en_cola: &|| en_cola(root, pid, ticket),
        lanzado: &lanzado,
        en_gate: &gate_vivo,
        procesado: &|s| hechos.contains(s),
        firmado: &|pr| firmado(&gestion, pr),
        corriendo: &|| {
            preguntado.set(true);
            None
        },
        nacio_muerta: &|| false,
    };
    let (estado, visto) = crate::vida::estado(entry, &o);
    Ok(serde_json::json!({
        "estado": estado.nombre(),
        "harness": preguntado.get(),
        "desconocido": !visto && !preguntado.get(),
    }))
}

/// Python truthiness of a JSON value (`None`/false/0/""/[]/{} are false),
/// the `or`-chain semantics the retired `nacio_muerta` decided with.
fn python_truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Whether the value counts as Python `0` for the message count: absent or
/// null counts 0, a number counts itself, anything else never counts.
fn counts_as_zero(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x == 0.0),
        _ => false,
    }
}

/// The stamp as text, like Python `str(texto)` before `fromisoformat`.
fn stamp_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// An ISO stamp accepting the shapes Python `fromisoformat` accepted:
/// `T` or space separator, date-only as midnight.
fn normalize_stamp(texto: &str) -> String {
    let texto = texto.trim();
    if texto.contains('T') {
        texto.to_string()
    } else if let Some((fecha, hora)) = texto.split_once(' ') {
        format!("{fecha}T{hora}")
    } else if texto.is_empty() {
        texto.to_string()
    } else {
        format!("{texto}T00:00:00")
    }
}

/// The UTC offset a stamp names (`Z` or `±HH:MM` after the time);
/// `None` when the stamp is naive.
fn stamp_offset(normalized: &str) -> Option<f64> {
    let (_, resto) = normalized.split_once('T')?;
    if resto.ends_with('Z') {
        return Some(0.0);
    }
    let idx = resto.rfind(['+', '-'])?;
    let signo = if resto.as_bytes()[idx] == b'-' {
        -1.0
    } else {
        1.0
    };
    let cuerpo = &resto[idx + 1..];
    let (oh, om) = match cuerpo.split_once(':') {
        Some((h, m)) => (h.parse::<f64>().ok()?, m.parse::<f64>().ok()?),
        None if cuerpo.len() == 4 => (
            cuerpo[..2].parse::<f64>().ok()?,
            cuerpo[2..].parse::<f64>().ok()?,
        ),
        None => (cuerpo.parse::<f64>().ok()?, 0.0),
    };
    Some(signo * (oh * 3600.0 + om * 60.0))
}

/// Epoch seconds of a stamp; a naive one is read in `naive_offset_s`
/// (Python attached `now`'s zone to a naive stamp before subtracting).
fn stamp_epoch(texto: &str, naive_offset_s: f64) -> Option<f64> {
    let normalized = normalize_stamp(texto);
    let bruto = crate::launch_check::epoch_segundos(&normalized)?;
    if stamp_offset(&normalized).is_some() {
        Some(bruto)
    } else {
        Some(bruto - naive_offset_s)
    }
}

/// Born-dead decision (`vida.born_dead`): the pure half of the retired
/// Python `worktree.state.nacio_muerta`, over one harness observation.
/// `visto` is the port's `estado(sid)`; `turno` is its `ultimo_turno(sid)`,
/// present only when `visto` carried no `wait`. Every unobservable or
/// malformed shape answers `false` (fail-closed: the session keeps
/// blocking), exactly like the Python `try` around the whole check.
#[must_use]
pub fn born_dead(visto: &Value, turno: Option<&Value>, umbral_s: f64, ahora_iso: &str) -> bool {
    let Value::Object(_) = visto else {
        return false;
    };
    let mut texto = ["actividad", "desde"]
        .iter()
        .find_map(|k| visto.get(*k).filter(|v| python_truthy(Some(v))))
        .and_then(stamp_text);
    let zero_messages = match visto.get("wait") {
        None | Some(Value::Null) => {
            let Some(turno) = turno.filter(|t| t.is_object()) else {
                return false;
            };
            if python_truthy(turno.get("outcome"))
                || python_truthy(turno.get("herramientas"))
                || python_truthy(turno.get("shell"))
            {
                return false;
            }
            if python_truthy(turno.get("cuando")) {
                texto = turno.get("cuando").and_then(stamp_text);
            }
            counts_as_zero(turno.get("mensajes"))
        }
        Some(wait) => {
            // A bool is not a number here (JSON types already tell them apart).
            let Some(w) = wait.as_f64() else { return false };
            if w < 400.0 {
                return false;
            }
            counts_as_zero(visto.get("mensajes"))
        }
    };
    if !zero_messages {
        return false;
    }
    let Some(texto) = texto.filter(|t| !t.is_empty()) else {
        return false;
    };
    let ahora_norm = normalize_stamp(ahora_iso);
    let Some(ahora) = stamp_epoch(&ahora_norm, 0.0) else {
        return false;
    };
    let naive_offset = stamp_offset(&ahora_norm).unwrap_or(0.0);
    let Some(cuando) = stamp_epoch(&texto, naive_offset) else {
        return false;
    };
    ahora - cuando >= umbral_s
}

/// Bridge `vida.born_dead`: the busy-freshness threshold comes from
/// `worktree.topes` over `root` (900 s default; `0` also falls back, like
/// the Python `or`), the decision is [`born_dead`]. Total: a malformed
/// payload answers `{"born_dead":false}`, never an error.
#[must_use]
pub fn atender_born_dead(payload: &Value) -> Value {
    let root = payload.get("root").and_then(Value::as_str).unwrap_or("");
    let topes = crate::ops_worktree::topes_op(&serde_json::json!({"base": root}));
    let umbral = topes
        .pointer("/topes/ocupada_frescura_s")
        .and_then(Value::as_f64)
        .filter(|x| *x != 0.0)
        .unwrap_or(900.0);
    let visto = payload.get("visto").cloned().unwrap_or(Value::Null);
    let turno = payload.get("turno").cloned().unwrap_or(Value::Null);
    let ahora = payload
        .get("ahora_iso")
        .and_then(Value::as_str)
        .unwrap_or("");
    let muerto = born_dead(&visto, Some(&turno), umbral, ahora);
    serde_json::json!({"born_dead": muerto})
}
