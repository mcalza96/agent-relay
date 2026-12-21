//! The sources [`crate::vida`] decides over, read from an inbox
//! (RUST-91A-LANZADOR L2c): ports `store._en_cola`, `_en_gate`, `_firmado`
//! and `launch_queue.devs_procesados`. The receipt comes from `relay-log`.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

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

/// The queue entries of `root` with a queue suffix, by name, parsed.
///
/// FUENTE-UNICA-R3 item 11: the single queue enumeration
/// (`relay_log::show_queue`) supplies table queue rows and live queue
/// files alike — `consultas::vivos` alone cannot answer a ticket-only
/// queue lookup, because a queued request has no `.delivery` row yet.
/// `en_cola_de` keeps its suffix priority and matching untouched.
fn cola_leida(root: &Path) -> Vec<(String, Value)> {
    let base = crate::receipt_base::base(root);
    relay_log::show_queue(base.as_ref(), root)
        .into_iter()
        .map(|entry| (entry.name, entry.data))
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

/// Sessions the reap already processed (FUENTE-UNICA-S7: the `aviso_dev`
/// table in `eventos.db`; the retired `.aviso-dev` file moves in once).
#[must_use]
pub fn procesados(root: &Path) -> BTreeSet<String> {
    relay_log::notice::devs_notified(root)
}

fn firmas(gestion: &Path) -> Vec<Value> {
    // FUENTE-UNICA-S6: the signature `Approved` events (and legacy `Firmada`) plus the frozen file rows,
    // deduped ([`relay_log::firmas_todas`]).
    relay_log::firmas_todas(
        relay_log::connect_if_present(&relay_log::ruta_db(&gestion.join("inbox"))).as_ref(),
        gestion,
    )
}

fn firmado_de(firmas: &[Value], pr: &Value) -> bool {
    firmas.iter().any(|f| {
        f.get("pr") == Some(pr)
            && matches!(f.get("por").and_then(Value::as_str), Some("po" | "tecnica"))
    })
}

/// The PR carries the role signature: the signature `Approved` events first, the
/// legacy `gestion/.sesiones/aprobaciones.jsonl` rows as fallback.
#[must_use]
pub fn firmado(gestion: &Path, pr: &Value) -> bool {
    firmado_de(&firmas(gestion), pr)
}

/// The state of one request read from the inbox (`vida.estado` as a
/// direct call): `estado` names the state, `harness` asks the caller to
/// resolve the harness branch, `desconocido` means unobserved everywhere.
pub struct EstadoPedido {
    pub estado: String,
    pub harness: bool,
    pub desconocido: bool,
}

/// The state of one request (`entry`) under `root`, with the receipt the
/// caller already read when it has one. Only the harness stays with the
/// caller: when the decision reaches it, `harness` is true and the
/// caller asks its port (`activas`, `nacio_muerta`).
///
/// # Errors
/// Without an object `entry`.
pub fn estado_pedido(
    root: &Path,
    entry: &Value,
    recibo_dado: Option<&Value>,
) -> Result<EstadoPedido, String> {
    if !entry.is_object() {
        return Err("vida.estado: entry needs an object".to_string());
    }
    let gestion = root.parent().unwrap_or(root).to_path_buf();
    let campo = |k: &str| {
        entry
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let (pid, ticket) = (campo("id"), campo("ticket"));
    // The caller may hand the receipt it already read (legacy ids, ticket-only).
    let recibo = match recibo_dado {
        Some(r) => Some(r.clone()).filter(Value::is_object),
        // FUENTE-UNICA-R4: shared reader (row first, legacy gaps inside relay-log).
        None => pid.and_then(|p| crate::receipt_base::show(root, p)),
    };
    let gate_vivo = || en_gate(&gestion, pid, ticket);
    let lanzado = || {
        relay_log::launches_at(root)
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
    Ok(EstadoPedido {
        estado: estado.nombre().to_string(),
        harness: preguntado.get(),
        desconocido: !visto && !preguntado.get(),
    })
}

/// Whether this PM still needs its session registered (`plan.sesion_pm`
/// as a direct call): the registry exists with at least one session and
/// this mailbox is not in it. A missing registry never demands; a broken
/// one is `Err`.
pub fn sesion_pm_exigida(root: &Path, pm: &str) -> Result<bool, String> {
    let texto = match std::fs::read_to_string(root.join(".pm-sessions.json")) {
        Ok(t) => t,
        Err(_) => return Ok(false),
    };
    let sesiones: Value =
        serde_json::from_str(&texto).map_err(|e| format!("sesion_pm: sesiones ({e})"))?;
    let registradas = sesiones.as_object().map(|m| m.len()).unwrap_or(0);
    let tiene = sesiones.as_object().is_some_and(|m| m.contains_key(pm));
    Ok(registradas > 0 && !tiene)
}
