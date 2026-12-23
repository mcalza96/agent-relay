//! The sources [`crate::vida`] decides over, read from an inbox
//! (RUST-91A-LANZADOR L2c): ports `store._en_cola`, `_en_gate`, `_firmado`
//! and `launch_queue.devs_procesados`. The receipt comes from `relay-log`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
    cola: Vec<relay_log::QueueEntry>,
    /// Queue state by request id (the `id` field or the base name): the
    /// first suffix of [`SUFIJOS_COLA`] holding the key wins, exactly as
    /// the per-suffix scan answered.
    cola_por_id: HashMap<String, Estado>,
    /// Queue state by `ticket` field, same suffix priority.
    cola_por_ticket: HashMap<String, Estado>,
    gate: Vec<relay_gate::cola::Entrada>,
    /// Live `entrega` rows by `request_id` ([`en_gate`] with an id).
    gate_por_request: HashSet<String>,
    /// Live `entrega` rows by ticket ([`en_gate`] without an id).
    gate_por_ticket: HashSet<String>,
    firmas: Vec<Value>,
    /// Every receipt by id (`receipts_at`): only [`Lecturas::leer_con_recibos`]
    /// fills it; the plain [`Lecturas::leer`] leaves it empty so the
    /// launcher tick never pays the enumeration.
    recibos: BTreeMap<String, Value>,
    con_recibos: bool,
}

impl Lecturas {
    /// Reads the queue of `root` and the gate queue and approvals of its gestion.
    #[must_use]
    pub fn leer(root: &Path) -> Self {
        Self::construir(root, BTreeMap::new(), false)
    }

    /// [`Lecturas::leer`] plus the one receipts enumeration of `root`:
    /// a read-only pass that answers for many requests (`relay estado`)
    /// reads receipts here once and hands the map to its sections
    /// instead of enumerating them per section.
    #[must_use]
    pub fn leer_con_recibos(root: &Path) -> Self {
        let gestion = root.parent().unwrap_or(root);
        crate::proyeccion::conteo::anotar("recibos", gestion);
        let recibos = relay_log::receipts_at(root);
        Self::construir(root, recibos, true)
    }

    fn construir(root: &Path, recibos: BTreeMap<String, Value>, con_recibos: bool) -> Self {
        let gestion = root.parent().unwrap_or(root);
        crate::proyeccion::conteo::anotar("gate", gestion);
        let cola = cola_leida(root);
        let (cola_por_id, cola_por_ticket) = indice_cola(&cola);
        let gate = relay_gate::cola_io::leer(gestion).unwrap_or_default();
        let (gate_por_request, gate_por_ticket) = indice_gate(&gate);
        Self {
            cola,
            cola_por_id,
            cola_por_ticket,
            gate,
            gate_por_request,
            gate_por_ticket,
            firmas: firmas(gestion),
            recibos,
            con_recibos,
        }
    }

    /// The queue entries read, in `show_queue` order.
    #[must_use]
    pub fn cola_entradas(&self) -> &[relay_log::QueueEntry] {
        &self.cola
    }

    /// The gate queue rows read.
    #[must_use]
    pub fn gate_filas(&self) -> &[relay_gate::cola::Entrada] {
        &self.gate
    }

    /// Every receipt by id, when read with [`Lecturas::leer_con_recibos`]
    /// (empty otherwise).
    #[must_use]
    pub fn recibos_por_id(&self) -> &BTreeMap<String, Value> {
        &self.recibos
    }

    /// Whether this read carries the receipts enumeration.
    #[must_use]
    pub fn tiene_recibos(&self) -> bool {
        self.con_recibos
    }

    /// The receipt of `pid` in this read, when it carries receipts.
    #[must_use]
    pub fn recibo_de(&self, pid: &str) -> Option<&Value> {
        self.recibos.get(pid)
    }

    /// [`en_cola`] over this read: an index lookup, never a scan (with
    /// thousands of queue files and thousands of requests the scan cost
    /// grew with requests × rows).
    #[must_use]
    pub fn en_cola(&self, pid: Option<&str>, ticket: Option<&str>) -> Option<Estado> {
        en_cola_en(&self.cola_por_id, &self.cola_por_ticket, pid, ticket)
    }

    /// [`en_gate`] over this read: an index lookup, never a scan.
    #[must_use]
    pub fn en_gate(&self, pid: Option<&str>, ticket: Option<&str>) -> bool {
        en_gate_en(&self.gate_por_request, &self.gate_por_ticket, pid, ticket)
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
fn cola_leida(root: &Path) -> Vec<relay_log::QueueEntry> {
    crate::proyeccion::conteo::anotar("cola", root.parent().unwrap_or(root));
    let base = crate::receipt_base::base(root);
    relay_log::show_queue(base.as_ref(), root)
}

/// Index of the queue by id field, by base name and by ticket field.
/// Suffixes are walked in [`SUFIJOS_COLA`] priority order and the first
/// suffix holding a key wins (`or_insert`), so a lookup answers exactly
/// what the old per-suffix scan did — the scan consulted the `id` field
/// or the base name for an id query and the `ticket` field for a
/// ticket-only query, in that priority.
fn indice_cola(
    cola: &[relay_log::QueueEntry],
) -> (HashMap<String, Estado>, HashMap<String, Estado>) {
    let mut por_id: HashMap<String, Estado> = HashMap::new();
    let mut por_ticket: HashMap<String, Estado> = HashMap::new();
    for sufijo in SUFIJOS_COLA {
        let estado = match sufijo {
            ".json.discarded" => Estado::Descartado,
            ".json.blocked" => Estado::Bloqueado,
            _ => Estado::Encolado,
        };
        for entrada in cola.iter().filter(|e| e.name.ends_with(sufijo)) {
            let base = entrada.name.split(".json").next().unwrap_or("");
            if let Some(id) = entrada.data.get("id").and_then(Value::as_str) {
                por_id.entry(id.to_string()).or_insert(estado);
            }
            por_id.entry(base.to_string()).or_insert(estado);
            if let Some(ticket) = entrada.data.get("ticket").and_then(Value::as_str) {
                por_ticket.entry(ticket.to_string()).or_insert(estado);
            }
        }
    }
    (por_id, por_ticket)
}

fn en_cola_en(
    por_id: &HashMap<String, Estado>,
    por_ticket: &HashMap<String, Estado>,
    pid: Option<&str>,
    ticket: Option<&str>,
) -> Option<Estado> {
    match pid {
        Some(p) => por_id.get(p).copied(),
        None => ticket.and_then(|t| por_ticket.get(t).copied()),
    }
}

/// The queue suffix state of `pid` (or of `ticket` without an id).
/// Reads the queue fresh on every call: callers that ask under a lock
/// (launch, delivery) must never be served a snapshot from before it.
#[must_use]
pub fn en_cola(root: &Path, pid: Option<&str>, ticket: Option<&str>) -> Option<Estado> {
    let cola = cola_leida(root);
    let (por_id, por_ticket) = indice_cola(&cola);
    en_cola_en(&por_id, &por_ticket, pid, ticket)
}

/// Live rows of the gate queue indexed by `request_id` and by ticket.
fn indice_gate(filas: &[relay_gate::cola::Entrada]) -> (HashSet<String>, HashSet<String>) {
    let mut por_request: HashSet<String> = HashSet::new();
    let mut por_ticket: HashSet<String> = HashSet::new();
    for f in filas
        .iter()
        .filter(|f| f.tipo == "entrega" && relay_gate::cola::VIVOS.contains(&f.estado.as_str()))
    {
        if let Some(pedido) = f.resto.get("request_id").and_then(Value::as_str) {
            por_request.insert(pedido.to_string());
        }
        if let Some(ticket) = f.ticket.as_deref() {
            por_ticket.insert(ticket.to_string());
        }
    }
    (por_request, por_ticket)
}

fn en_gate_en(
    por_request: &HashSet<String>,
    por_ticket: &HashSet<String>,
    pid: Option<&str>,
    ticket: Option<&str>,
) -> bool {
    match pid {
        Some(p) => por_request.contains(p),
        None => ticket.is_some_and(|t| por_ticket.contains(t)),
    }
}

/// A live `entrega` of `pid` (or `ticket`) waits in the gate queue of `gestion`.
/// Reads the gate queue fresh on every call (see [`en_cola`]).
#[must_use]
pub fn en_gate(gestion: &Path, pid: Option<&str>, ticket: Option<&str>) -> bool {
    if pid.is_none() && ticket.is_none() {
        return false;
    }
    crate::proyeccion::conteo::anotar("gate", gestion);
    relay_gate::cola_io::leer(gestion).is_ok_and(|filas| {
        let (por_request, por_ticket) = indice_gate(&filas);
        en_gate_en(&por_request, &por_ticket, pid, ticket)
    })
}

/// Sessions the reap already processed (FUENTE-UNICA-S7: the `aviso_dev`
/// table in `eventos.db`; the retired `.aviso-dev` file moves in once).
#[must_use]
pub fn procesados(root: &Path) -> BTreeSet<String> {
    crate::proyeccion::conteo::anotar("procesados", root.parent().unwrap_or(root));
    relay_log::notice::devs_notified(root)
}

fn firmas(gestion: &Path) -> Vec<Value> {
    crate::proyeccion::conteo::anotar("firmas", gestion);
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
