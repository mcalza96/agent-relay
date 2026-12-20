//! The next action of a commitment, from facts (COMPROMISO C4).
//!
//! One pure function, [`siguiente`], replaces the per-producer texts and
//! closing rules of `trabados`, `terminados`, `pr_quieta` and the merge
//! alarms: each producer only ensures the object's commitment and merges
//! its fact into [`Hechos`]; the commitments pass (and `turn_end`) renders
//! the action [`siguiente`] derives. Rows carry the merged facts as JSON in
//! `compromiso.hechos`, so the pass needs no producer state.
//!
//! Priority is fixed: a dev-idle push first (the dev rung sets it), then an
//! alarm's own text, then the stuck facts a PM can act on, then a finished
//! dev with no delivery, then a quiet PR, then a launchable ticket, and
//! finally the generic debt of the object (a ticket still owed, a PR still
//! open, or a plain question).

use relay_log::compromiso::Encargo;

use crate::ruteo::es_sistema;

/// Facts about one commitment's object, as producers observe them.
///
/// Stored as JSON on the row and merged by [`crate::compromiso::asegurar_compromiso`]
/// whenever another producer ensures the same commitment.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Hechos {
    /// The ticket is stuck in a way its holder can act on.
    pub stuck: Option<Stuck>,
    /// A dev session ended without delivering its ticket.
    pub finished_dev: Option<FinishedDev>,
    /// An open PR has been quiet past its window with this next step.
    pub quiet_pr: Option<QuietPr>,
    /// A merge alarm already worded its notice; the action is that text.
    pub alarm: Option<String>,
    /// Set only by the pass for the dev rung (push `done` of `of`); never
    /// stored by producers.
    pub dev_idle_push: Option<DevIdlePush>,
    /// The ticket's live pedido carries `retenido` with this motive: the
    /// explicit wait the drain pass syncs from the receipts projection
    /// (COMPROMISO-RETENIDO). While present the commitment neither reminds
    /// nor escalates; setting or clearing it is progress.
    #[serde(default)]
    pub retenido: Option<String>,
    /// The object waits on the PO (EMPUJE-ESPERA-PO): its pedido stands
    /// `PrAbierta` with no signature on the current head, no open PO
    /// `[encargo]` on the ticket or PR, and no other live pedido of the
    /// ticket — or the holder sent the PO an open `[bloqueo]` on it. The
    /// drain pass syncs it from [`espera_po_vivo`]; while present the
    /// commitment stays open in `compromiso mios` but pushes nothing to
    /// its holder.
    #[serde(default)]
    pub waiting_po: Option<String>,
    /// The ticket's delivered pedido waits in the gate queue (`G-NNNN`):
    /// the entrega row for the pedido's current head stands `encolado`,
    /// `corriendo` or `espera`. The drain pass syncs it from the existing
    /// gate queue; while present the commitment neither reminds nor
    /// escalates; setting or clearing it is progress.
    #[serde(default)]
    pub espera_gate: Option<String>,
}

/// How a ticket is stuck, and who can unstick it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Stuck {
    /// No PM owns the lane: the technical role assigns one.
    NoPmOwner,
    /// Launchable and nobody launched it.
    Launchable,
    /// The last launch was blocked; detail is `"{request} ({error})"`.
    BlockedLaunch(String),
    /// An open dependency (`Y`, as `lanzables` words it) blocks the
    /// ticket: the holder cannot act until it enters main
    /// (COMPROMISO-C2 criterion 5).
    WaitingDependency(String),
}

impl Stuck {
    /// Short kind used in delivery keys and origin tags.
    #[must_use]
    pub fn clave(&self) -> &'static str {
        match self {
            Stuck::NoPmOwner => "sin-pm",
            Stuck::Launchable => "lanzable",
            Stuck::BlockedLaunch(_) => "bloqueado",
            Stuck::WaitingDependency(_) => "espera-dep",
        }
    }
}

/// A dev that ended without delivering: the evidence the launcher read,
/// already classified (the sentence is assembled here, in one place).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FinishedDev {
    /// Ticket (or request) name the notice opens with.
    pub name: String,
    /// «terminó sin entregar», «terminó con trabajo sin `entregar`», …
    pub phrase: String,
    /// «sin commits (causa)» or «commits abc1234 …».
    pub evidence: String,
    /// Harness session id.
    pub session: String,
    /// A reported board row exists for the ticket.
    pub reported: bool,
    /// Last session message, as read by the evidence reader.
    pub last_message: String,
    /// Hanging-job note (« Job … sin cierre …»), empty when none.
    pub hanging_note: String,
}

/// One quiet-PR step: which PR, on which head, waiting on whom.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct QuietPr {
    pub pr: u64,
    pub head: String,
    /// Ticket of the request that registered the PR.
    pub ticket: String,
    /// Request id that registered the PR.
    pub request_id: String,
    /// Step key (`gate-rojo`, `firma-pedida`, `lista-para-merge`, …).
    pub step: String,
    /// Configured quiet window in minutes.
    pub quiet_minutes: f64,
}

/// The dev rung asking for push number `done` of `of` (pass-computed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DevIdlePush {
    pub done: i64,
    pub of: u64,
}

impl Hechos {
    /// Whether no producer fact is present.
    #[must_use]
    pub fn vacio(&self) -> bool {
        self.stuck.is_none()
            && self.finished_dev.is_none()
            && self.quiet_pr.is_none()
            && self.alarm.is_none()
            && self.dev_idle_push.is_none()
            && self.retenido.is_none()
            && self.waiting_po.is_none()
            && self.espera_gate.is_none()
    }

    /// Merge another producer's facts: each present field wins.
    /// `dev_idle_push` is pass state and is never merged into storage.
    pub fn merge(&mut self, other: &Hechos) {
        if other.stuck.is_some() {
            self.stuck.clone_from(&other.stuck);
        }
        if other.finished_dev.is_some() {
            self.finished_dev.clone_from(&other.finished_dev);
        }
        if other.quiet_pr.is_some() {
            self.quiet_pr.clone_from(&other.quiet_pr);
        }
        if other.alarm.is_some() {
            self.alarm.clone_from(&other.alarm);
        }
        if other.retenido.is_some() {
            self.retenido.clone_from(&other.retenido);
        }
        if other.waiting_po.is_some() {
            self.waiting_po.clone_from(&other.waiting_po);
        }
        if other.espera_gate.is_some() {
            self.espera_gate.clone_from(&other.espera_gate);
        }
    }
}

/// Facts stored on a row, or the empty set for rows no producer ensured.
#[must_use]
pub fn hechos_de(e: &Encargo) -> Hechos {
    e.hechos
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default()
}

/// The `retenido` motive of `ticket`'s live pedido, if any
/// (COMPROMISO-RETENIDO): the receipts projection row of one of the
/// ticket's requests still stands out of the final states and carries a
/// non-empty `retenido`. Fail-open (`None`): an unreadable store keeps
/// today's ladder instead of silencing it.
#[must_use]
pub fn retenido_vivo(base: &rusqlite::Connection, ticket: &str) -> Option<String> {
    let mut consulta = base
        .prepare(
            "SELECT datos FROM recibos
              WHERE substr(id, 1, length(?1) + 2) = ?1 || '--'
              ORDER BY id",
        )
        .ok()?;
    let filas = consulta
        .query_map([ticket], |fila| fila.get::<_, String>(0))
        .ok()?;
    for fila in filas {
        let datos: serde_json::Value = fila.ok().and_then(|t| serde_json::from_str(&t).ok())?;
        let estado = datos.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if relay_log::consultas::es_final(estado) {
            continue;
        }
        let motivo = datos.get("retenido").and_then(|v| v.as_str()).unwrap_or("");
        if !motivo.is_empty() {
            return Some(motivo.to_string());
        }
    }
    None
}

/// Why `objeto` (a `ticket:`) waits on the PO from `titular`'s side, if it
/// does (EMPUJE-ESPERA-PO, ESPERA-PO-REAL): the holder already sent the PO
/// an open `[bloqueo]` on this object (a compromiso row owed by `po`,
/// asked by `titular`, still without its `--re` answer), or the ticket's
/// first `PrAbierta` pedido — a registered PR with no technical signature
/// on the current head — stands with no open PO `[encargo]` on the ticket
/// or PR and no other live pedido of the ticket. A signed head (`Approved`,
/// merge queued in `EnColaMerge`) waits on the gate; an open PO encargo or
/// another live pedido waits on the PM: neither ever pages the PO.
/// Fail-open (`None`): an unreadable store keeps today's pushing instead of
/// silencing it. The PO itself never waits on itself through another
/// holder's wait only: a row owed by `po` reports the wait of any other
/// open holder of the object.
#[must_use]
pub fn espera_po_vivo(
    base: &rusqlite::Connection,
    titular: &str,
    objeto: &str,
    po: &str,
) -> Option<String> {
    if titular == po {
        let abiertas = relay_log::compromiso::abiertas_objeto(base, objeto).ok()?;
        for fila in &abiertas {
            if fila.para != po {
                if let Some(detalle) = espera_po_vivo(base, &fila.para, objeto, po) {
                    return Some(detalle);
                }
            }
        }
        return None;
    }
    let ticket = objeto.strip_prefix("ticket:")?;
    if ticket.is_empty() {
        return None;
    }
    if let Ok(abiertas) = relay_log::compromiso::abiertas_objeto(base, objeto) {
        if abiertas.iter().any(|f| f.para == po && f.de == titular) {
            return Some("bloqueo al PO abierto".to_string());
        }
    }
    pr_viva_del_ticket(base, titular, objeto, ticket, po)
}

/// The live gate row (`G-NNNN`) holding `ticket`'s delivery, if any
/// (ALARMA-ESPERA-GATE, ALARMA-TABLERO-VE-GATE): a ticket whose pedido still
/// stands in the gate queue (`encolado`, `corriendo` or `espera`) is a quiet
/// wait, like a dependency — never a `TicketOwed` escalation. The delivery
/// lane enqueues the gate without writing a receipt, so the store may still
/// show the attempt as launched with no `Entregado` event: then the live row
/// itself names the pedido (request id) or, when no pedido is projected, the
/// ticket. A finished row (green or red) frees the quiet clock again; a red
/// follows its own path. Reads the pedidos from the projection, their heads
/// from `eventos`, and the live rows from the existing queue file (the same
/// `gate-cola.jsonl` `vida_lecturas::en_gate` reads) — no new source.
/// Fail-open (`None`): an unreadable store or queue keeps today's ladder
/// instead of silencing it.
#[must_use]
pub fn gate_en_espera_vivo(
    base: &rusqlite::Connection,
    raiz: &std::path::Path,
    ticket: &str,
) -> Option<String> {
    if ticket.is_empty() {
        return None;
    }
    let mut consulta = base
        .prepare(
            "SELECT id FROM pedidos
              WHERE substr(id, 1, length(?1) + 2) = ?1 || '--'
                 OR json_extract(datos, '$.ticket') = ?1
              ORDER BY id",
        )
        .ok()?;
    let filas = consulta
        .query_map([ticket], |fila| fila.get::<_, String>(0))
        .ok()?;
    let mut pedidos: Vec<String> = Vec::new();
    let mut cabezas: Vec<(String, String)> = Vec::new();
    for fila in filas {
        let Ok(texto) = fila else { continue };
        let Ok(id) = relay_core::ids::PedidoId::nuevo(texto) else {
            continue;
        };
        pedidos.push(id.as_str().to_string());
        let Ok(Some(pedido)) = relay_log::proyeccion::leer(base, &id) else {
            continue;
        };
        if !matches!(pedido.estado(), relay_core::estado::Estado::Entregado) {
            continue;
        }
        let Some(head) = ultimo_head_entregado(base, id.as_str()) else {
            continue;
        };
        cabezas.push((id.as_str().to_string(), head));
    }
    let filas_gate = filas_gate(raiz)?;
    let id_de = |fila: &serde_json::Value| {
        fila.get("id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    for (pedido, head) in &cabezas {
        for fila in &filas_gate {
            if fila_es_del_pedido(fila, pedido, ticket, head) {
                return id_de(fila);
            }
        }
    }
    // No `Entregado` event for the attempt: match the live row against the
    // pedidos without a known head, or the ticket when none is projected.
    for fila in &filas_gate {
        if !fila_viva_entrega(fila) {
            continue;
        }
        let req = request_id_de(fila);
        let por_pedido = req.is_some_and(|r| {
            pedidos.iter().any(|p| p == r) && !cabezas.iter().any(|(c, _)| c == r)
        });
        let por_ticket = cabezas.is_empty()
            && fila.get("ticket").and_then(serde_json::Value::as_str) == Some(ticket);
        if por_pedido || por_ticket {
            return id_de(fila);
        }
    }
    None
}

/// Head of the last `Entregado` event of `pedido`, if any: the delivery the
/// gate queue holds while the pedido stands `Entregado`. Fail-open (`None`).
fn ultimo_head_entregado(base: &rusqlite::Connection, pedido: &str) -> Option<String> {
    let mut consulta = base
        .prepare(
            "SELECT datos FROM eventos
              WHERE pedido = ?1 AND tipo = 'Entregado' ORDER BY id DESC LIMIT 1",
        )
        .ok()?;
    let texto: String = consulta
        .query_map([pedido], |fila| fila.get(0))
        .ok()?
        .filter_map(|r| r.ok())
        .next()?;
    let datos: serde_json::Value = serde_json::from_str(&texto).ok()?;
    datos
        .get("Entregado")?
        .get("head")?
        .as_str()
        .map(str::to_string)
}

/// Queue file under one gestion dir, through the shared layout primitives:
/// [`relay_config::rutas::sesiones_de`] owns the `.sesiones` dir and
/// [`relay_gate::cola_io::COLA`] owns the file name, so this reader names
/// neither literal itself (arch_s9). A dir `sesiones_de` refuses (missing
/// or flag-shaped) simply contributes no queue file.
fn ruta_cola(gestion: &std::path::Path) -> Option<std::path::PathBuf> {
    relay_config::rutas::sesiones_de(gestion)
        .ok()
        .map(|dir| dir.join(relay_gate::cola_io::COLA))
}

/// Live rows of the existing gate queue, oldest first. The queue file lives
/// under the gestion: the inbox root's parent, or the root itself in tests
/// and single-dir inboxes. Missing files read as empty; an existing file
/// that cannot be read or parsed fails open (`None`).
fn filas_gate(raiz: &std::path::Path) -> Option<Vec<serde_json::Value>> {
    let mut candidatos: Vec<std::path::PathBuf> = Vec::new();
    if let Some(ruta) = ruta_cola(raiz) {
        candidatos.push(ruta);
    }
    if let Some(padre) = raiz.parent() {
        if let Some(ruta) = ruta_cola(padre) {
            if !candidatos.contains(&ruta) {
                candidatos.push(ruta);
            }
        }
    }
    let mut filas = Vec::new();
    for ruta in candidatos {
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(texto) => texto,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        for linea in texto.lines().filter(|l| !l.trim().is_empty()) {
            filas.push(serde_json::from_str::<serde_json::Value>(linea).ok()?);
        }
    }
    Some(filas)
}

/// Whether a gate row is a live delivery (`encolado`, `corriendo`, `espera`):
/// the states in which the gate still holds an attempt.
fn fila_viva_entrega(fila: &serde_json::Value) -> bool {
    let estado = fila
        .get("estado")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    matches!(estado, "encolado" | "corriendo" | "espera" | "esperando")
        && !fila
            .get("tipo")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|t| t != "entrega")
}

/// `request_id` a gate row links, at top level or under `origen`.
fn request_id_de(fila: &serde_json::Value) -> Option<&str> {
    fila.get("request_id")
        .and_then(serde_json::Value::as_str)
        .or_else(|| fila.get("origen")?.get("request_id")?.as_str())
}

/// Whether a gate queue row holds `pedido`'s delivery at `head`: a live
/// entrega row whose queued sha is the pedido's current head and whose
/// ticket or request linkage names it. A row of another head or ticket
/// never matches.
fn fila_es_del_pedido(fila: &serde_json::Value, pedido: &str, ticket: &str, head: &str) -> bool {
    if !fila_viva_entrega(fila) {
        return false;
    }
    if fila.get("sha").and_then(serde_json::Value::as_str) != Some(head) {
        return false;
    }
    if fila.get("ticket").and_then(serde_json::Value::as_str) == Some(ticket) {
        return true;
    }
    request_id_de(fila) == Some(pedido)
}

/// Whether an open red-merge notice already stands owed by `titular` on
/// `objeto`: the merge alarm fact (`[bloqueo] #N merge rojo …`) or the
/// quiet-PR `gate-rojo` step a producer merged into its row. A red merge
/// is the holder's rework, never a wait on the PO, even while the pedido
/// projection still stands in a PO state.
fn merge_rojo_al_titular(base: &rusqlite::Connection, titular: &str, objeto: &str) -> bool {
    relay_log::compromiso::abiertas_objeto(base, objeto)
        .map(|abiertas| {
            abiertas.iter().filter(|f| f.para == titular).any(|f| {
                let hechos = hechos_de(f);
                hechos
                    .alarm
                    .as_deref()
                    .is_some_and(|a| a.contains("merge rojo"))
                    || hechos
                        .quiet_pr
                        .as_ref()
                        .is_some_and(|q| q.step == "gate-rojo")
            })
        })
        .unwrap_or(false)
}

/// Whether the candidate pedido came back from a red merge gate on its
/// current head (ESPERA-PO-TRAS-ROJO): the last `GateTerminado` of the
/// pedido is red and its head still matches the `PrAbierta` head. The PR
/// return is the PM's rework, never a page to the PO. A newer-head
/// `PrAbierta` (`head` differs from the red verdict) is new work awaiting
/// signature and still pages the PO. Unknown heads fail open (`false`):
/// without both heads there is no proof of a same-head return.
fn red_merge_sin_cabeza_nueva(
    base: &rusqlite::Connection,
    pedido: &str,
    head: Option<&str>,
) -> bool {
    let Some(actual) = head else {
        return false;
    };
    match relay_log::consultas::ultimo_gate_terminado(base, pedido) {
        Ok(Some((gate_head, false))) => gate_head == actual,
        _ => false,
    }
}

/// Whether the PO already holds an open thread on this wait
/// (ESPERA-PO-REAL): an `[encargo]` the PO sent (`de`) still open on the
/// ticket, or on the same PR number. The PO already returned it — the
/// rework is the PM's, never a new page to the PO. Fail-open (`false`):
/// an unreadable store keeps today's paging instead of silencing it.
fn encargo_po_abierto(
    base: &rusqlite::Connection,
    po: &str,
    ticket: &str,
    pr: Option<u64>,
) -> bool {
    let ticket_objeto = format!("ticket:{ticket}");
    let mut consulta =
        match base.prepare("SELECT objeto FROM compromiso WHERE de = ?1 AND cerrada_ts IS NULL") {
            Ok(consulta) => consulta,
            Err(_) => return false,
        };
    let filas = match consulta.query_map([po], |fila| fila.get::<_, Option<String>>(0)) {
        Ok(filas) => filas,
        Err(_) => return false,
    };
    for fila in filas {
        let Ok(Some(objeto)) = fila else { continue };
        if objeto == ticket_objeto {
            return true;
        }
        if let Some(n) = pr {
            if relay_log::compromiso::pr_de_objeto(&objeto).is_some_and(|(_, num, _)| num == n) {
                return true;
            }
        }
    }
    false
}

/// The ticket's pedido waiting on the PO, worded as the wait detail
/// (ESPERA-PO-REAL): the first pedido standing in `PrAbierta` — a
/// registered PR with no technical signature on the current head (M-4870:
/// the machine state, read through the pedidos projection the motor
/// writes — never the receipt's legacy `status`, whose `delivered` also
/// covers `Entregado` and orders already returned by a red merge gate).
/// A signed head (`Approved`, or merge queued in `EnColaMerge`) waits on
/// the gate; an open PO `[encargo]` on the ticket or PR, or another live
/// pedido of the ticket, waits on the PM: none of them ever pages the PO.
/// A merge-gate red that returned the pedido (`GateTerminado` red on the
/// current head, ESPERA-PO-TRAS-ROJO) is the PM's rework even after the PR
/// is back in `PrAbierta` on that same head: only a newer-head `PrAbierta`
/// pages the PO again.
/// Only pedidos that still work or wait count as live (`Encolado`,
/// `Trabajando`, `Entregado`, `EnRevision`, `Approved`, `EnColaMerge`):
/// dead attempts (`Devuelto`, `Caido`, `Detenido`) and `Alta` never
/// silence a real PO wait (M-5613) — and neither does a counting state
/// with an open red merge to the holder.
fn pr_viva_del_ticket(
    base: &rusqlite::Connection,
    titular: &str,
    objeto: &str,
    ticket: &str,
    po: &str,
) -> Option<String> {
    if merge_rojo_al_titular(base, titular, objeto) {
        return None;
    }
    let mut consulta = base
        .prepare(
            "SELECT id FROM pedidos
              WHERE substr(id, 1, length(?1) + 2) = ?1 || '--'
                 OR json_extract(datos, '$.ticket') = ?1
              ORDER BY id",
        )
        .ok()?;
    let filas = consulta
        .query_map([ticket], |fila| fila.get::<_, String>(0))
        .ok()?;
    use relay_core::estado::{Estado, Fase};
    let mut candidato: Option<(String, String, Option<u64>, Option<String>)> = None;
    let mut otro_vivo = false;
    for fila in filas {
        let Ok(texto) = fila else { continue };
        let Ok(id) = relay_core::ids::PedidoId::nuevo(texto) else {
            continue;
        };
        let Ok(Some(pedido)) = relay_log::proyeccion::leer(base, &id) else {
            continue;
        };
        let fase = pedido.estado().fase();
        if matches!(fase, Fase::PrAbierta) {
            if candidato.is_none() {
                let head = match pedido.estado() {
                    Estado::PrAbierta { head, .. } => head.as_ref().map(|h| h.as_str().to_string()),
                    _ => None,
                };
                candidato = Some((
                    id.as_str().to_string(),
                    pedido.estado().nombre().to_string(),
                    pedido.pr().map(|n| n.get()),
                    head,
                ));
            }
        } else if matches!(
            fase,
            Fase::Encolado
                | Fase::Trabajando
                | Fase::Entregado
                | Fase::EnRevision
                | Fase::Approved
                | Fase::EnColaMerge
        ) {
            otro_vivo = true;
        }
    }
    let (pedido_candidato, estado, pr, head) = candidato?;
    if otro_vivo {
        return None;
    }
    if red_merge_sin_cabeza_nueva(base, &pedido_candidato, head.as_deref()) {
        return None;
    }
    if encargo_po_abierto(base, po, ticket, pr) {
        return None;
    }
    Some(match pr {
        Some(n) => format!("PR #{n} en {estado} esperando firma o merge"),
        None => format!("pedido en {estado} esperando firma o merge"),
    })
}

/// Escalate `e`'s wait to the PO exactly once (EMPUJE-ESPERA-PO): send the
/// `[encargo]` with `e`'s object to `po` and ensure the PO's own commitment
/// on that same object, which the engine closes only when the object
/// advances. A PO row already open on the object (the holder's `[bloqueo]`,
/// or this escalation from an earlier pass or turn-end) sends nothing.
/// Returns the new message id when one went out.
pub fn escalar_espera_po(
    base: &rusqlite::Connection,
    raiz: &std::path::Path,
    po: &str,
    e: &Encargo,
    cuando: &str,
    detalle: &str,
) -> Result<Option<String>, crate::Error> {
    let Some(objeto) = e.objeto.as_deref() else {
        return Ok(None);
    };
    if e.para == po || relay_log::compromiso::abierta_en(base, po, objeto)?.is_some() {
        return Ok(None);
    }
    let accion = Accion::WaitingPo {
        detalle: detalle.to_string(),
    };
    let texto = texto(&accion, e, &raiz.to_string_lossy(), po);
    let clave = format!("espera-po:{}:{}", e.para, e.id);
    let resultado = relay_notify::mailbox::Mailbox::new(raiz, po)?.send(
        &relay_notify::mailbox::SendRequest {
            sender: "motor",
            text: &crate::ruteo::marcado(&texto),
            when: cuando,
            ticket: "",
            event: Some(&clave),
        },
    )?;
    if resultado.duplicated {
        return Ok(None);
    }
    let facts = Hechos {
        waiting_po: Some(detalle.to_string()),
        ..Default::default()
    };
    crate::compromiso::asegurar_para_arriba(
        base,
        &crate::compromiso::EnsureRequest {
            holder: po,
            message_id: &resultado.id,
            sender: "motor",
            when: cuando,
            object: objeto,
            origin: "espera-po",
            facts: &facts,
        },
        po,
    )?;
    Ok(Some(resultado.id))
}

/// The next action a commitment owes its holder.
#[derive(Debug, Clone, PartialEq)]
pub enum Accion {
    /// The ticket waits on an explicit decision: its live pedido carries
    /// `retenido`. The commitment stays open but pushes nothing.
    Retenido { ticket: String, motivo: String },
    /// Dev rung: push the idle dev (its `done`-th of `of` pushes).
    DevIdlePush { ticket: String, done: i64, of: u64 },
    /// A merge alarm already worded the next step.
    Alarm(String),
    /// The object waits on the PO (signature, merge, or the holder's open
    /// `[bloqueo]` to the PO): the commitment stays in `compromiso mios`
    /// but pushes nothing to its holder.
    WaitingPo { detalle: String },
    /// A blocked launch: fix the cause and relaunch, or discard.
    BlockedLaunch { ticket: String, detail: String },
    /// Assign a PM owner to the lane.
    NoPmOwner { ticket: String },
    /// A dev ended without delivering: verify and close or send back.
    DevFinished { finished: FinishedDev },
    /// A quiet PR: register, sign or merge, per its step.
    QuietPr(QuietPr),
    /// An open dependency blocks the ticket: wait for `waiting_on`.
    WaitingDependency { ticket: String, waiting_on: String },
    /// The ticket's delivered pedido waits in the gate queue (`gate`):
    /// the commitment stays open but pushes nothing to its holder.
    WaitingGate { ticket: String, gate: String },
    /// Launchable and nobody launched it.
    Launchable { ticket: String },
    /// A ticket nobody is working on: launch, rescope or drop.
    TicketOwed { ticket: String },
    /// A PR object with no producer fact: its outcome closes it.
    PrOwed,
    /// A plain question: owed an answer.
    Question,
}

/// The ticket of a `ticket:` object, if any.
fn ticket_de(objeto: Option<&str>) -> String {
    objeto
        .and_then(|o| o.strip_prefix("ticket:"))
        .unwrap_or_default()
        .to_string()
}

/// Pure: the next action of `objeto` given the merged producer `hechos`.
#[must_use]
pub fn siguiente(objeto: Option<&str>, hechos: &Hechos) -> Accion {
    if let Some(motivo) = &hechos.retenido {
        return Accion::Retenido {
            ticket: ticket_de(objeto),
            motivo: motivo.clone(),
        };
    }
    if let Some(push) = &hechos.dev_idle_push {
        return Accion::DevIdlePush {
            ticket: ticket_de(objeto),
            done: push.done,
            of: push.of,
        };
    }
    if let Some(alarm) = &hechos.alarm {
        return Accion::Alarm(alarm.clone());
    }
    if let Some(detalle) = &hechos.waiting_po {
        return Accion::WaitingPo {
            detalle: detalle.clone(),
        };
    }
    if let Some(gate) = &hechos.espera_gate {
        return Accion::WaitingGate {
            ticket: ticket_de(objeto),
            gate: gate.clone(),
        };
    }
    match &hechos.stuck {
        Some(Stuck::BlockedLaunch(detail)) => {
            return Accion::BlockedLaunch {
                ticket: ticket_de(objeto),
                detail: detail.clone(),
            };
        }
        Some(Stuck::NoPmOwner) => {
            return Accion::NoPmOwner {
                ticket: ticket_de(objeto),
            };
        }
        Some(Stuck::WaitingDependency(espera)) => {
            return Accion::WaitingDependency {
                ticket: ticket_de(objeto),
                waiting_on: espera.clone(),
            };
        }
        Some(Stuck::Launchable) | None => {}
    }
    if let Some(finished) = &hechos.finished_dev {
        return Accion::DevFinished {
            finished: finished.clone(),
        };
    }
    if let Some(quiet) = &hechos.quiet_pr {
        return Accion::QuietPr(quiet.clone());
    }
    if matches!(hechos.stuck, Some(Stuck::Launchable)) {
        return Accion::Launchable {
            ticket: ticket_de(objeto),
        };
    }
    let ticket = ticket_de(objeto);
    if !ticket.is_empty() {
        return Accion::TicketOwed { ticket };
    }
    if objeto.is_some_and(|o| o.starts_with("pr:")) {
        return Accion::PrOwed;
    }
    Accion::Question
}

/// A row carrying only the fields producer texts read (holder, sender,
/// opening stamp, object): lets a producer render its action before the
/// commitment row exists.
#[must_use]
pub fn fila_sintetica(para: &str, de: &str, cuando: &str, objeto: Option<&str>) -> Encargo {
    Encargo {
        para: para.to_string(),
        id: String::new(),
        de: de.to_string(),
        abierta_ts: cuando.to_string(),
        objeto: objeto.map(str::to_string),
        desde: 0,
        head: None,
        progreso_ts: None,
        empujes: 0,
        hechos: None,
        huella: None,
        huella_n: 0,
        huella_ts: None,
        raiz: None,
    }
}

/// Fingerprint of one push: object + action + state (COMPROMISO C4).
/// `estado` is the caller's state snapshot (watermark + quiet origin), so
/// progress — which moves both — changes the fingerprint by construction.
#[must_use]
pub fn huella(objeto: Option<&str>, accion: &Accion, estado: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    objeto.hash(&mut h);
    format!("{accion:?}").hash(&mut h);
    estado.hash(&mut h);
    format!("{:x}", h.finish())
}

/// The step of a quiet PR, worded once (moved from `pr_quieta::Paso::texto`).
fn texto_paso(step: &str) -> &'static str {
    match step {
        "gate-rojo" => "gate en rojo: rework/relanzar",
        "firma-pedida" => "firma pedida sin firmar",
        "lista-para-merge" => "verde + firmada sin encolar: mergear",
        "cierre-vacio" => "diff vacío contra main con recibo closed: cerrar la PR en GitHub",
        _ => "esperando el próximo paso",
    }
}

/// Render one push of `accion` for the holder of row `e`.
///
/// `[bloqueo]` instructions name the resolved PO mailbox `po`; answers name
/// the original sender, which a system sender never takes.
#[must_use]
pub fn texto(accion: &Accion, e: &Encargo, inbox: &str, po: &str) -> String {
    let bloqueo = format!(
        "`relay inbox send {inbox} --to {po} --from {para} --re {id} \"[bloqueo] ...\"`",
        para = e.para,
        id = e.id,
    );
    match accion {
        Accion::Retenido { ticket, motivo } => {
            let motivo = if motivo.is_empty() {
                "retenido".to_string()
            } else {
                format!("retenido: {motivo}")
            };
            format!(
                "[encargo] {id}: el ticket {ticket} está {motivo} (desde {quieto}). \
                 El compromiso sigue abierto y no escala mientras dure la retención; \
                 al soltar, el plazo corre de nuevo.",
                id = e.id,
                quieto = e.quieto_desde(),
            )
        }
        Accion::DevIdlePush { ticket, done, of } => format!(
            "[encargo] Tu turno terminó sin entregar {ticket}. Si el trabajo está listo, \
             entrégalo ahora con `dev_worktree entregar` como dice tu prompt. Si algo \
             te traba, escríbelo en el reporte y entrega lo que tengas. \
             Reanudación {done} de {of}."
        ),
        Accion::Alarm(alarm) => alarm.clone(),
        Accion::WaitingPo { detalle } => format!(
            "[encargo] {objeto}: espera al PO ({detalle}); el compromiso sigue \
             abierto en {para} y no empuja mientras el PO actúa. Se cierra solo \
             cuando el objeto avanza. (--objeto {objeto})",
            objeto = e.objeto.as_deref().unwrap_or(&e.id),
            para = e.para,
        ),
        Accion::BlockedLaunch { ticket, detail } => format!(
            "[encargo] {ticket}: su lanzamiento {detail} quedó bloqueado: \
             corrige la causa y relánzalo, o descártalo con motivo."
        ),
        Accion::NoPmOwner { ticket } => format!(
            "[encargo] {ticket}: no tiene PM dueño de su lane: asígnalo con \
             `relay status reasignar`."
        ),
        Accion::DevFinished { finished } => format!(
            "[encargo] {name} {phrase}: {evidence} | session {session} | reported: {reported} \
             | último mensaje: {last}. Verifica y cierra o devuelve.{hanging}",
            name = finished.name,
            phrase = finished.phrase,
            evidence = finished.evidence,
            session = finished.session,
            reported = if finished.reported { "sí" } else { "no" },
            last = finished.last_message,
            hanging = finished.hanging_note,
        ),
        Accion::QuietPr(q) => {
            let corto = q.head.get(..12).unwrap_or(&q.head);
            format!(
                "[encargo] {ticket}: PR #{pr} quieta sin hecho nuevo en {mins:.0} min \
                 ({req} sobre {corto}); próximo paso: {step}. (--objeto pr:{pr})",
                ticket = q.ticket,
                pr = q.pr,
                mins = q.quiet_minutes,
                req = q.request_id,
                step = texto_paso(&q.step),
            )
        }
        Accion::WaitingDependency { ticket, waiting_on } => format!(
            "[encargo] {ticket}: espera {waiting_on}: dependencia abierta; \
             el compromiso queda quieto hasta que entre a main."
        ),
        Accion::WaitingGate { ticket, gate } => format!(
            "[encargo] {ticket}: espera el gate {gate}: entrega en cola; \
             el compromiso queda quieto hasta que el gate termine."
        ),
        Accion::Launchable { ticket } => format!(
            "[encargo] {ticket}: está lanzable y nadie lo lanzó: lánzalo, \
             o responde por qué espera."
        ),
        Accion::TicketOwed { ticket } => format!(
            "[encargo] {id}: el ticket {ticket} sigue sin integrarse y sin avance desde {quieto} \
             (lo debes desde {ts}). Lánzalo, recórtalo, o márcalo dropped con motivo \
             (`relay status marcar`); si ya tiene un dev lanzado, revisa antes si trabaja o \
             espera (gate, ranura). Se cierra solo cuando entre a main o quede dropped; \
             responder no lo cierra. Si te traba otro de verdad, avisa al PO: {bloqueo}.",
            id = e.id,
            ts = e.abierta_ts,
            quieto = e.quieto_desde(),
        ),
        Accion::PrOwed if es_sistema(&e.de) => format!(
            "[encargo] {id} de {de} sigue abierto desde {ts}. No se cierra respondiendo: \
             se cierra cuando la PR registre un head nuevo, se mergee o se cierre. \
             Si te traba, avisa al PO: {bloqueo}. El ack no lo cierra; escribirlo en tu turno \
             tampoco.",
            id = e.id,
            de = e.de,
            ts = e.abierta_ts,
        ),
        // A question from a system sender: `inbox send --to {de}` is
        // refused (system senders never receive), so the action never
        // names it. The commitment closes on the event its object names
        // (the green gate run for a `gate-test:` one); blockers go to the
        // PO as `[bloqueo]` citing the id.
        Accion::Question if es_sistema(&e.de) => {
            let evento = match e.objeto.as_deref() {
                Some(objeto) => format!("el gate registre su hecho (--objeto {objeto})"),
                None => "su hecho quede registrado".to_string(),
            };
            format!(
                "[encargo] {id} de {de} sigue abierto desde {ts}. No se cierra respondiendo: \
                 {de} es un remitente de sistema y no recibe mensajes. Se cierra solo cuando \
                 {evento}. Si te traba, avisa al PO: {bloqueo}. El ack no lo cierra; escribirlo \
                 en tu turno tampoco.",
                id = e.id,
                de = e.de,
                ts = e.abierta_ts,
            )
        }
        Accion::PrOwed | Accion::Question => format!(
            "[encargo] {id} de {de} sigue abierto desde {ts}. Hazlo y responde, o di qué te \
             traba: `relay inbox send {inbox} --to {de} --from {para} --re {id} \"[respuesta] ...\"` \
             (o \"[bloqueo] ...\"). El ack no lo cierra; escribirlo en tu turno tampoco.",
            id = e.id,
            de = e.de,
            ts = e.abierta_ts,
            para = e.para,
        ),
    }
}
