//! One pass over the notice outbox and the open commitments.
//!
//! `pasar` delivers every pending notice row to its mailbox, then runs
//! `pasar_compromisos`: expired commitments (`vence_ts` reached) are looked
//! at: those whose outcome happened close, the rest
//! record progress, and the quiet ones climb the ladder (holder, technical
//! role, owner), once per quiet stretch. Writes go through `relay-notify`,
//! whose idempotency keys turn a resend into a no-op: running the pass N
//! times still leaves exactly one message per key. Delivered notices land on
//! their outbox row (`entregado_ts`); the pass writes the store only through
//! the connections and helpers its caller hands it.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;

use relay_core::estado::{Fase, Pedido};
use relay_notify::mailbox::{Mailbox, SendRequest};

use crate::Error;

/// What one pass did, for the sweep log.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reporte {
    /// Notice rows delivered (resends excluded).
    pub entregados: usize,
    /// Commitment reminders and escalations (resends excluded).
    pub escalados: usize,
    /// Rows skipped (unknown term or unreadable projection).
    pub omitidas: usize,
    /// Human lines, one per delivery plus a summary.
    pub lineas: Vec<String>,
    /// Mailboxes that got a new message this pass: each is woken once at
    /// the end, so a reminder reaches a PM that was busy at the original.
    pub despertar: std::collections::BTreeSet<String>,
}

/// Sender of board-opened commitments (COMPROMISO-C2): the STATUS board
/// itself asked, so a later board pass can tell its own rows apart when a
/// row is reassigned, dropped, closed or deferred.
pub const BOARD_SENDER: &str = "tablero";

/// One STATUS board row, as the commitments pass reads it (COMPROMISO-C2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardRow {
    /// Ticket id of the row.
    pub ticket: String,
    /// PM mailbox in the row's lane cell, if it names one.
    pub holder: Option<String>,
    /// Written state, normalized (`pending`, `dropped`, …); empty when the
    /// cell writes none of the known states.
    pub state: String,
    /// The ticket waits on something its lane PM cannot move (dependency,
    /// earlier part, `espera:`, freeze, «NO lanzar»): the board owes no
    /// commitment on it until the wait ends.
    pub waiting: bool,
    /// The launch motive of the row (`None` = launchable), as
    /// `relay lanzables` words it: what the escalation of a motive nobody
    /// moves reads ([`crate::motivo_vencido`]).
    pub motivo: Option<String>,
}

impl BoardRow {
    /// Whether the written state ends the board's claim on the ticket:
    /// `dropped`, `closed` or `deferred`.
    #[must_use]
    pub fn ended(&self) -> bool {
        matches!(self.state.as_str(), "dropped" | "closed" | "deferred")
    }
}

/// One undelivered `outbox` row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Aviso {
    pedido: String,
    clave: String,
    destinatario: String,
    tipo: String,
    cuerpo: serde_json::Value,
}

/// The effects a mailbox cannot run: role mailboxes from the registry and the
/// GitHub commit status. The engine implements it.
pub trait Ejecutor {
    /// Mailbox that holds `rol` today, from the project registry.
    fn buzon_de_rol(&self, rol: &str) -> Option<String>;
    /// Whether `buzon` is the mailbox of a declared role: the name of a
    /// mailbox decides nothing. Default: false, for doubles that own no
    /// project registry.
    fn es_buzon_de_rol(&self, _buzon: &str) -> bool {
        false
    }
    /// Publishes the `agent-relay/gate` status of `head` for `pedido`.
    fn publicar_estado(&self, pedido: &str, head: &str, verde: bool) -> Result<(), String>;
    /// Stops the harness session of a closed, dropped or discarded attempt.
    /// Idempotent: a session with no live process is a success. The default
    /// does nothing, for executors that own no harness.
    fn detener_sesion(&self, _pedido: &str, _sesion: &str) -> Result<(), String> {
        Ok(())
    }
    /// Retires the worktree, its build output and the local branch of a
    /// closed, dropped or discarded request. Returns the notice for its PM
    /// when nothing was removed (path and commits outside every remote), so
    /// the drainer can deliver it; `None` when it retired or had nothing to
    /// do. Idempotent: a second run completes a retire already done. The
    /// default does nothing, for executors that own no worktrees.
    fn retirar_worktree(&self, _pedido: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// Stops the live reviewers of a merged, closed or discarded `pedido`
    /// and retires its pending rounds (REVISOR-MUERE-CON-PEDIDO). An error
    /// keeps the outbox row pending, so the next pass retries. The default
    /// does nothing, for executors that own no reviewers.
    fn detener_revisores(&self, _pedido: &str) -> Result<(), String> {
        Ok(())
    }
    /// Closes the open PR of a terminal `pedido` on the forge, when it still
    /// owns it (CAUSAS-Y-DESCARTE: one discard policy for both entry
    /// points). Idempotent: a PR already merged or closed is a success. An
    /// error keeps the outbox row pending for the next pass. The default
    /// does nothing, for executors that own no forge.
    fn cerrar_pr(&self, _pedido: &str) -> Result<(), String> {
        Ok(())
    }
    /// Enqueues the reviewer round for `head` of `pedido` (RONDA-POR-HEAD).
    /// The default does nothing, for executors that own no reviewers.
    fn lanzar_revisores(&self, _pedido: &str, _head: &str) -> Result<(), String> {
        Ok(())
    }
    /// Wakes the session of `buzon` after a new message lands there. A
    /// message written without a wake waits for the next one: a PM that was
    /// busy when the original arrived never sees its reminder.
    fn despertar(&self, buzon: &str);
    /// Free GB where `raiz` lives. Behind the trait so a test pass never
    /// reads the machine's disk (a full laptop turned unrelated tests red).
    fn libre_gb(&self, raiz: &Path) -> f64;
    /// Extra dirs the low-disk notice sizes besides its own candidates
    /// (the engine's build caches). Default: none, so test doubles pass
    /// without one.
    fn top_extras(&self) -> Vec<std::path::PathBuf> {
        Vec::new()
    }
    /// Dirs the low-disk notice sizes. Behind the trait for the same reason
    /// as [`Ejecutor::libre_gb`]: a test pass sizes its own dirs, not the
    /// machine's temp root.
    fn candidatos_disco(&self) -> Vec<std::path::PathBuf> {
        crate::disco::top_candidates(&self.top_extras())
    }
    /// Where `ticket` stands (board, receipts, main), for the commitments
    /// owed on it. Without a reader nothing is done or in flight: the
    /// holder's quiet clock runs.
    fn situacion_ticket(&self, ticket: &str) -> crate::compromiso::Situacion {
        let _ = ticket;
        crate::compromiso::Situacion::Espera
    }
    /// Ladder terms of the project (`[compromiso]`, COMPROMISO C3).
    /// Default: today's values (30 min, 2 idle dev terms).
    fn compromiso(&self) -> crate::compromiso::Compromiso {
        crate::compromiso::Compromiso::default()
    }
    /// Whether the holder `buzon` can still be reached (COMPROMISO C3).
    /// Default: every holder exists, so legacy doubles keep the ladder.
    fn titular(&self, _buzon: &str) -> crate::compromiso::Titular {
        crate::compromiso::Titular::Existe
    }
    /// PM that owns the board row of `ticket`, if any (COMPROMISO C3):
    /// when a holder is gone, the ticket's debt moves to this PM instead
    /// of being lost.
    fn pm_del_ticket(&self, _ticket: &str) -> Option<String> {
        None
    }
    /// The owner's mailbox, where `[al-dueño]` notices land with a wake.
    /// Default: none, so an executor without an owner keeps the notice on
    /// the holder's mailbox.
    fn dueno(&self) -> Option<String> {
        None
    }
    /// The supervisor's terms and life (epic-supervisor-unico). Default:
    /// the historical owner term and an unverifiable life; an unverifiable
    /// supervisor waits the term like a live one (only a proven-dead one is
    /// not waited for).
    fn supervisor(&self) -> crate::compromiso::Supervisor {
        crate::compromiso::Supervisor::default()
    }
    /// Every STATUS board row (COMPROMISO-C2): each pass ensures one
    /// `ticket:` commitment per row that names a PM and has not ended.
    /// Default: no board, so legacy doubles pass without one.
    fn board_rows(&self) -> Vec<BoardRow> {
        Vec::new()
    }
    /// Whether the user channel (`relay canal`) is configured for
    /// `raiz` (ALARMA-SALE-POR-CANAL). Default: the machine channel
    /// config, so the real executors need no wiring; without a channel
    /// the pass stores and launches nothing.
    fn canal_activa_para(&self, raiz: &Path) -> bool {
        let _ = self;
        crate::alarma::canal_activa_para(raiz)
    }
    /// Releases the detached drain of pending channel alarms for
    /// `raiz` (ALARMA-SALE-POR-CANAL): the pass never waits for the
    /// send. Default: the detached `relay canal enviar-pendientes`.
    fn lanzar_canal(&self, raiz: &Path) {
        let _ = self;
        crate::alarma::lanzar_envio_canal(raiz);
    }
}

/// Mailbox for a recipient role. A legacy outbox row addressed to `pm`
/// resolves to the supervisor (`po`): no PM mailbox is ever derived from
/// a branch or a role name again.
fn mailbox_for(role: &str, _branch: &str, po: &str) -> String {
    match role {
        "po" | "pm" => po.to_string(),
        other => other.to_string(),
    }
}

/// Mailbox of a recipient role, by registry. An unresolved role yields
/// no mailbox (empty), never a hard-coded role mailbox: the real
/// resolver always answers for `po`, and a double that does not is
/// saying there is no supervisor mailbox to write to.
fn buzon_de(destinatario: &str, rama: &str, ejecutor: &dyn Ejecutor) -> String {
    let po = ejecutor.buzon_de_rol("po").unwrap_or_default();
    ejecutor
        .buzon_de_rol(destinatario)
        .unwrap_or_else(|| mailbox_for(destinatario, rama, &po))
}

/// Publish one commit status once; a failure leaves it for the next pass.
/// Delivery lands on the outbox row itself (`entregado_ts`), so the next
/// pass no longer selects it: no sidecar ledger beside the database.
fn publicar(
    base: &Connection,
    cuando: &str,
    aviso: &Aviso,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) {
    let head = aviso
        .cuerpo
        .get("head")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let verde = aviso
        .cuerpo
        .get("verde")
        .and_then(serde_json::Value::as_bool);
    let (Some(verde), false) = (verde, head.is_empty()) else {
        return;
    };
    let hecho = ejecutor
        .publicar_estado(&aviso.pedido, head, verde)
        .and_then(|()| marcar_entregado(base, cuando, aviso));
    let linea = match hecho {
        Ok(()) => {
            reporte.entregados += 1;
            format!("github: {} {head}", aviso.pedido)
        }
        Err(e) => {
            reporte.omitidas += 1;
            format!("github: {} sin publicar ({e})", aviso.pedido)
        }
    };
    reporte.lineas.push(linea);
}

/// Lands delivery on the outbox row itself.
fn marcar_entregado(base: &Connection, cuando: &str, aviso: &Aviso) -> Result<(), String> {
    base.execute(
        "UPDATE outbox SET entregado_ts = ?1 WHERE clave = ?2",
        rusqlite::params![cuando, aviso.clave],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Retire one request's worktree and branch; when kept, the keep stands
/// as a drain-report line (a fact), never a mailbox row. The row lands
/// delivered either way: a kept worktree is not a failure to repeat
/// every pass (the periodic sweep retries later).
fn retirar_worktree(
    base: &Connection,
    cuando: &str,
    aviso: &Aviso,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) {
    let hecho = match ejecutor.retirar_worktree(&aviso.pedido) {
        Ok(hecho) => hecho,
        Err(e) => {
            reporte.omitidas += 1;
            reporte
                .lineas
                .push(format!("retirar: {} sin retirar ({e})", aviso.pedido));
            return;
        }
    };
    if let Some(texto) = hecho {
        // AVISOS-SOLO-ACCION: a kept worktree is a recorded fact in the
        // drain report, never a PO mailbox row.
        reporte
            .lineas
            .push(format!("retirar: {} conservado: {texto}", aviso.pedido));
    }
    match marcar_entregado(base, cuando, aviso) {
        Ok(()) => {
            reporte.entregados += 1;
            reporte.lineas.push(format!("retirar: {}", aviso.pedido));
        }
        Err(e) => {
            reporte.omitidas += 1;
            reporte
                .lineas
                .push(format!("retirar: {} sin marcar ({e})", aviso.pedido));
        }
    }
}

/// Enqueue one reviewer round. The row lands delivered either way: a round
/// that cannot be enqueued never blocks the order and is said in the pass
/// lines, not retried every pass (a round is never a delivery). It is not a
/// notice, so it does not count as one delivered. When the round cannot be
/// enqueued and the supervisor notice cannot be sent either, the row stays
/// pending for the next pass, as in `escalar`.
fn lanzar_revisores(
    raiz: &Path,
    base: &Connection,
    cuando: &str,
    aviso: &Aviso,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) {
    let head = aviso
        .cuerpo
        .get("head")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let resultado = ejecutor.lanzar_revisores(&aviso.pedido, head);
    let linea = match &resultado {
        Ok(()) => format!("revisores: {} {head}", aviso.pedido),
        Err(e) => format!("revisores: {} sin encolar ({e})", aviso.pedido),
    };
    reporte.lineas.push(linea);
    // A round that could not be enqueued (its worktree could not be
    // created, in an own request) is not left alone in the pass lines:
    // the supervisor (`po`) gets one notice with the motive per head.
    // The mailbox event key carries the head, so a repeated pass — or a
    // requeued row for the same head — resends nothing.
    if let Err(e) = &resultado {
        let Some(po) = ejecutor.buzon_de_rol("po").filter(|b| !b.is_empty()) else {
            reporte.omitidas += 1;
            reporte.lineas.push(format!(
                "revisores: {} sin avisar (sin buzón para el rol po (configura [roles] po))",
                aviso.pedido
            ));
            return;
        };
        let texto = format!(
            "[aviso] revisores: no se encoló la ronda de {} en el head {head}: {e}",
            aviso.pedido
        );
        let clave_mensaje = format!("{}:revisores-sin-encolar:{head}", aviso.pedido);
        // As in `escalar`: a failed send is not ignored and the row is not
        // marked delivered; it stays pending for the next pass.
        if let Err(e) = enviar(
            raiz,
            &po,
            &texto,
            cuando,
            &aviso.pedido,
            &clave_mensaje,
            reporte,
        ) {
            reporte.omitidas += 1;
            reporte
                .lineas
                .push(format!("revisores: {} sin avisar ({e})", aviso.pedido));
            return;
        }
    }
    if let Err(e) = marcar_entregado(base, cuando, aviso) {
        reporte.omitidas += 1;
        reporte
            .lineas
            .push(format!("revisores: {} sin marcar ({e})", aviso.pedido));
    }
}

/// Stop the reviewers of a terminal request; a failure stays pending and
/// is retried on the next pass.
fn detener_revisores(
    base: &Connection,
    cuando: &str,
    aviso: &Aviso,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) {
    let hecho = ejecutor
        .detener_revisores(&aviso.pedido)
        .and_then(|()| marcar_entregado(base, cuando, aviso));
    let linea = match hecho {
        Ok(()) => {
            reporte.entregados += 1;
            format!("revisores detenidos: {}", aviso.pedido)
        }
        Err(e) => {
            reporte.omitidas += 1;
            format!("revisores: {} sin detener ({e})", aviso.pedido)
        }
    };
    reporte.lineas.push(linea);
}

/// Close the PR of a terminal request; a failure stays pending and is
/// retried on the next pass (CAUSAS-Y-DESCARTE).
fn cerrar_pr(
    base: &Connection,
    cuando: &str,
    aviso: &Aviso,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) {
    let hecho = ejecutor
        .cerrar_pr(&aviso.pedido)
        .and_then(|()| marcar_entregado(base, cuando, aviso));
    let linea = match hecho {
        Ok(()) => {
            reporte.entregados += 1;
            format!("cerrar-pr: {}", aviso.pedido)
        }
        Err(e) => {
            reporte.omitidas += 1;
            format!("cerrar-pr: {} sin cerrar ({e})", aviso.pedido)
        }
    };
    reporte.lineas.push(linea);
}

/// Ask the harness to stop one attempt's session; a failure stays pending
/// and tells the caller the stop is still unproven.
fn detener_sesion(
    base: &Connection,
    cuando: &str,
    aviso: &Aviso,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) -> bool {
    let Some(sesion) = aviso.cuerpo.get("sesion").and_then(|v| v.as_str()) else {
        return true;
    };
    let hecho = ejecutor
        .detener_sesion(&aviso.pedido, sesion)
        .and_then(|()| marcar_entregado(base, cuando, aviso));
    let exito = hecho.is_ok();
    let linea = match hecho {
        Ok(()) => {
            reporte.entregados += 1;
            format!("detener: {} {sesion}", aviso.pedido)
        }
        Err(e) => {
            reporte.omitidas += 1;
            format!("detener: {} sin detener ({e})", aviso.pedido)
        }
    };
    reporte.lineas.push(linea);
    exito
}

/// Current phase and branch of every order in the projection.
fn fases(base: &Connection) -> Result<HashMap<String, (Fase, String)>, Error> {
    let mut stmt = base.prepare("SELECT id, datos FROM pedidos")?;
    let filas = stmt.query_map([], |fila| {
        let id: String = fila.get(0)?;
        let datos: String = fila.get(1)?;
        Ok((id, datos))
    })?;
    let mut mapa = HashMap::new();
    for fila in filas {
        let (id, datos) = fila?;
        let pedido: Pedido =
            serde_json::from_str(&datos).map_err(|e| Error::Drenaje(e.to_string()))?;
        mapa.insert(id, (pedido.estado().fase(), pedido.rama().to_string()));
    }
    Ok(mapa)
}

/// Undelivered outbox rows, oldest first.
fn avisos_pendientes(base: &Connection) -> Result<Vec<Aviso>, Error> {
    let mut stmt = base.prepare(
        "SELECT clave, destinatario, cuerpo FROM outbox
         WHERE entregado_ts IS NULL ORDER BY rowid",
    )?;
    let filas = stmt.query_map([], |fila| {
        let clave: String = fila.get(0)?;
        let destinatario: String = fila.get(1)?;
        let cuerpo: String = fila.get(2)?;
        Ok((clave, destinatario, cuerpo))
    })?;
    let mut avisos = Vec::new();
    for fila in filas {
        let (clave, destinatario, cuerpo) = fila?;
        let tipo: String = serde_json::from_str::<serde_json::Value>(&cuerpo)
            .ok()
            .and_then(|v| v.get("tipo")?.as_str().map(str::to_string))
            .unwrap_or_default();
        let valor = serde_json::from_str::<serde_json::Value>(&cuerpo).unwrap_or_default();
        let pedido: String = valor
            .get("pedido")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        avisos.push(Aviso {
            pedido,
            clave,
            destinatario,
            tipo,
            cuerpo: valor,
        });
    }
    Ok(avisos)
}

/// Sender of pass messages: a system sender never escalates and gets no reply.
const REMITENTE: &str = "motor";

/// Stores the supervisor alarm for an owner escalation before the
/// mailbox notice is written (ALARMA-SALE-POR-CANAL point 6), when
/// the channel is configured for this project. The send itself is
/// released at the end of the pass, never awaited here.
#[allow(clippy::too_many_arguments)]
fn asegurar_alarma_supervisor(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    e: &relay_log::compromiso::Encargo,
    plazo: i64,
    sin_proceso: bool,
    ejecutor: &dyn Ejecutor,
) -> Result<(), Error> {
    if ejecutor.canal_activa_para(raiz) {
        crate::alarma::asegurar_supervisor(
            base,
            raiz,
            ahora,
            cuando,
            &e.para,
            e,
            plazo,
            sin_proceso,
        )?;
    }
    Ok(())
}

/// Releases the detached channel drain when the channel is configured
/// and alarms are pending (new or retried from an earlier pass).
fn lanzar_envio_si_pendiente(raiz: &Path, ahora: i64, ejecutor: &dyn Ejecutor) {
    if ejecutor.canal_activa_para(raiz) && crate::alarma::hay_pendientes_vigentes(raiz, ahora) {
        ejecutor.lanzar_canal(raiz);
    }
}

/// Destination of the owner rung for a holder that already is the top
/// role (the technical role, or the PO itself): the owner's mailbox when
/// the executor names one distinct from the holder, else the technical
/// mailbox as before. Escalating the PO to itself would tell nobody.
fn destino_dueno(ejecutor: &dyn Ejecutor, para: &str, tecnica: &str) -> String {
    ejecutor
        .dueno()
        .filter(|d| !d.is_empty() && d != para)
        .unwrap_or_else(|| tecnica.to_string())
}

/// Deliver one message through the mailbox, counting only new rows.
fn enviar(
    raiz: &Path,
    buzon: &str,
    texto: &str,
    cuando: &str,
    pedido: &str,
    clave: &str,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    let destino = Mailbox::new(raiz, buzon)?;
    let texto = crate::ruteo::marcado(texto);
    let resultado = destino.send(&SendRequest {
        sender: REMITENTE,
        text: &texto,
        when: cuando,
        ticket: pedido,
        event: Some(clave),
    })?;
    if resultado.duplicated {
        return Ok(());
    }
    reporte.lineas.push(format!("{buzon}: {}", resultado.id));
    reporte.despertar.insert(buzon.to_string());
    Ok(())
}

/// ESTADO-ESCALADO: opens the single commitment that owes this order's
/// judgment to the `po` role and sends it the decision request. Without a
/// configured `po` role it fails naming the config and leaves the row for
/// the next pass: no mailbox is invented.
fn escalar(
    base: &Connection,
    raiz: &Path,
    cuando: &str,
    aviso: &Aviso,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    use crate::compromiso::VidaSupervisor;
    let Some(po) = ejecutor.buzon_de_rol("po") else {
        reporte.omitidas += 1;
        reporte.lineas.push(format!(
            "escalar: {} sin buzón para el rol po (configura [roles] po)",
            aviso.pedido
        ));
        return Ok(());
    };
    // VIGIA-SUPERVISOR: the row is born with its due instant from the
    // supervisor's life: the owner term when it may still answer, now when
    // its process is proven dead (so the owner is told on this pass).
    let sup = ejecutor.supervisor();
    let terminada = sup.vida == VidaSupervisor::Terminada;
    let plazo = if terminada { 0 } else { sup.dueno_secs.max(1) };
    let objeto = format!("pedido:{}", aviso.pedido);
    let facts = crate::siguiente::Hechos::default();
    crate::compromiso::asegurar_con_plazo(
        base,
        &crate::compromiso::EnsureRequest {
            holder: &po,
            message_id: &aviso.clave,
            sender: REMITENTE,
            when: cuando,
            object: &objeto,
            origin: "escalado",
            facts: &facts,
        },
        plazo,
    )?;
    // The mailbox is a durable file a new PO session reads: the decision is
    // written even when the supervisor's process is proven dead. `Terminada`
    // only makes the commitment due now (plazo 0), so the owner hears on
    // this pass; it never drops the decision.
    let clase = aviso
        .cuerpo
        .get("clase")
        .and_then(|v| v.as_str())
        .unwrap_or("unclassified_failure");
    let texto = format!(
        "[decisión] pedido {} escalado ({clase}): resuélvelo con \
         `relay resolve <inbox> {} approve|return|discard`",
        aviso.pedido, aviso.pedido
    );
    let clave_mensaje = format!("{}:mensaje", aviso.clave);
    enviar(
        raiz,
        &po,
        &texto,
        cuando,
        &aviso.pedido,
        &clave_mensaje,
        reporte,
    )?;
    marcar_entregado(base, cuando, aviso).map_err(Error::Drenaje)?;
    reporte.entregados += 1;
    Ok(())
}

/// Drain the outbox, run the commitments ladder and the disk notice (see
/// the module docs), with the engine's [`Ejecutor`] for registry roles and
/// GitHub statuses. `terminado` tells whether a `dev-`
/// requester is gone (nobody can answer it): the caller owns that predicate
/// (`relay-avisos` must not depend on the engine that owns the launch log),
/// so a question from a finished dev closes instead of reminding forever.
pub fn pasar(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    ejecutor: &dyn Ejecutor,
    terminado: &dyn Fn(&str) -> bool,
) -> Result<Reporte, Error> {
    let mut reporte = entregar_avisos(base, raiz, ahora, ejecutor)?;
    let cuando = relay_core::fmt_cuando(ahora);
    // SPOOL: an agent report kept on disk while the store was down lands
    // before anything reads estado_agente this pass.
    let _ = relay_log::estado_agente::drenar_spool(raiz, base);
    // CORREO-REBOTE: unread mail of a finished dev returns to its sender
    // before the commitment ladder can expire it.
    for linea in crate::rebote::pasar(base, raiz, &cuando, terminado)? {
        reporte.lineas.push(linea);
    }
    pasar_compromisos(
        base,
        raiz,
        ahora,
        &cuando,
        ejecutor,
        terminado,
        None,
        &mut reporte,
    )?;
    let dia = cuando.get(..10).unwrap_or(&cuando);
    let libre = ejecutor.libre_gb(raiz);
    // ALARMA-SALE-POR-CANAL: stored before the mailbox notice below, and
    // looked at on every pass: its term is 24 h per machine, not the
    // notice's calendar day, which would skip every other day.
    if libre < crate::disco::minimo() && ejecutor.canal_activa_para(raiz) {
        crate::alarma::asegurar_disco(
            base,
            raiz,
            ahora,
            &cuando,
            dia,
            libre,
            crate::disco::minimo(),
        )?;
    }
    // The measuring (`du` over the home, worktrees, caches and temp) runs
    // at most once per notice: a reserved `disco-bajo:<dia>` key means the
    // notice already went out today, so the pass skips straight to the
    // summary instead of re-sizing the disk every tick while it stays low.
    if libre < crate::disco::minimo() && !crate::disco::ya_avisado(raiz, dia) {
        if let Some((texto, clave)) = crate::disco::aviso(
            libre,
            crate::disco::minimo(),
            dia,
            &ejecutor.candidatos_disco(),
        ) {
            let buzon = buzon_de("tecnica", "", ejecutor);
            enviar(raiz, &buzon, &texto, &cuando, "", &clave, &mut reporte)?;
        }
    }
    lanzar_envio_si_pendiente(raiz, ahora, ejecutor);
    reporte.lineas.push(format!(
        "avisos: {} entregados, {} escalados, {} omitidos",
        reporte.entregados, reporte.escalados, reporte.omitidas
    ));
    for buzon in &reporte.despertar {
        ejecutor.despertar(buzon);
    }
    Ok(reporte)
}

/// Scoped commitments ladder (VENCIMIENTO-ACOTADO): the commitments of
/// `tickets` only — due rows at `ahora` through the same ladder as
/// [`pasar`], plus a wait sync of their open rows so the expected event
/// lands here. No board sweep, motives or disk: those stay
/// with the periodic full pass.
pub fn pasar_acotado(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    ejecutor: &dyn Ejecutor,
    terminado: &dyn Fn(&str) -> bool,
    tickets: &std::collections::BTreeSet<String>,
) -> Result<Reporte, Error> {
    let mut reporte = Reporte::default();
    let cuando = relay_core::fmt_cuando(ahora);
    pasar_compromisos(
        base,
        raiz,
        ahora,
        &cuando,
        ejecutor,
        terminado,
        Some(tickets),
        &mut reporte,
    )?;
    lanzar_envio_si_pendiente(raiz, ahora, ejecutor);
    for buzon in &reporte.despertar {
        ejecutor.despertar(buzon);
    }
    Ok(reporte)
}

/// Only the outbox delivery of [`pasar`] (MOTOR-SIN-PASADA T1): the
/// event-scoped pass hands out the notices a transition just queued and
/// leaves the time-driven ladder (commitments, disk) to
/// the periodic pass. Wakes nobody: the caller does, once per pass.
pub fn entregar_avisos(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    ejecutor: &dyn Ejecutor,
) -> Result<Reporte, Error> {
    let mut reporte = Reporte::default();
    let cuando = relay_core::fmt_cuando(ahora);
    let mapa = fases(base)?;
    let avisos = avisos_pendientes(base)?;
    // DETENER-CON-PRUEBA: a worktree is never retired while the stop of the
    // same request is unproven. The `Detener` row is queued before the
    // `RetirarWorktree` one; if it failed and stays pending, the retire waits
    // (and shows up in the pass lines) instead of releasing the slot silently.
    let mut detener_pendiente: std::collections::HashSet<String> = avisos
        .iter()
        .filter(|a| a.destinatario == relay_core::efecto::DESTINO_DETENER)
        .map(|a| a.pedido.clone())
        .collect();
    for aviso in avisos {
        let Some((_, rama)) = mapa.get(&aviso.pedido).cloned() else {
            reporte.omitidas += 1;
            continue;
        };
        if aviso.destinatario == relay_core::efecto::DESTINO_GITHUB {
            publicar(base, &cuando, &aviso, ejecutor, &mut reporte);
            continue;
        }
        if aviso.destinatario == relay_core::efecto::DESTINO_DETENER {
            if detener_sesion(base, &cuando, &aviso, ejecutor, &mut reporte) {
                detener_pendiente.remove(&aviso.pedido);
            }
            continue;
        }
        if aviso.destinatario == relay_core::efecto::DESTINO_REVISORES {
            lanzar_revisores(raiz, base, &cuando, &aviso, ejecutor, &mut reporte);
            continue;
        }
        if aviso.destinatario == relay_core::efecto::DESTINO_DETENER_REVISORES {
            detener_revisores(base, &cuando, &aviso, ejecutor, &mut reporte);
            continue;
        }
        if aviso.destinatario == relay_core::efecto::DESTINO_CERRAR_PR {
            cerrar_pr(base, &cuando, &aviso, ejecutor, &mut reporte);
            continue;
        }
        if aviso.destinatario == relay_core::efecto::DESTINO_RETIRAR {
            if detener_pendiente.contains(&aviso.pedido) {
                reporte.omitidas += 1;
                reporte.lineas.push(format!(
                    "retirar: {} en espera de detención probada",
                    aviso.pedido
                ));
                continue;
            }
            retirar_worktree(base, &cuando, &aviso, ejecutor, &mut reporte);
            continue;
        }
        if aviso.tipo == "Escalated" {
            escalar(base, raiz, &cuando, &aviso, ejecutor, &mut reporte)?;
            continue;
        }
        let buzon = buzon_de(&aviso.destinatario, &rama, ejecutor);
        // DETENER-ABORTA-SESION: a request with a proven stop takes no new
        // prompt at its dev mailbox until a relaunch (a new request id)
        // replaces it; the notice is consumed here, not delivered.
        if (buzon.starts_with("dev-") || aviso.destinatario == "dev")
            && relay_log::detenido_at(raiz, &aviso.pedido)
        {
            marcar_entregado(base, &cuando, &aviso).map_err(Error::Drenaje)?;
            reporte.omitidas += 1;
            reporte
                .lineas
                .push(format!("detenido: {} sin avisar al dev", aviso.pedido));
            continue;
        }
        let texto = format!(
            "[aviso] pedido {}: {} para {}",
            aviso.pedido, aviso.tipo, aviso.destinatario
        );
        let antes = reporte.lineas.len();
        enviar(
            raiz,
            &buzon,
            &texto,
            &cuando,
            &aviso.pedido,
            &aviso.clave,
            &mut reporte,
        )?;
        marcar_entregado(base, &cuando, &aviso).map_err(Error::Drenaje)?;
        if reporte.lineas.len() > antes {
            reporte.entregados += 1;
        }
    }
    Ok(reporte)
}

/// COMPROMISO-C2 board pass: for every STATUS row, ensure the lane PM
/// owes `ticket:<ID>` (sender [`BOARD_SENDER`]). An ended row
/// (`dropped`/`closed`/`deferred`) closes the board's row on the ticket;
/// a row whose lane changed closes the previous holder's board row as
/// reassigned and opens the new holder's. Rows another producer opened
/// (a dev's own commitment, an inbox `[encargo]`) are never closed here:
/// the board only moves what the board opened.
///
/// The same rows feed [`crate::motivo_vencido`]: a motive nobody moves
/// past the term parks its order as `Escalated`, once.
fn asegurar_tablero(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    plazo: i64,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    let filas = ejecutor.board_rows();
    for row in &filas {
        let object = format!("ticket:{}", row.ticket);
        if !relay_log::compromiso::objeto_valido(&object) {
            continue;
        }
        let abiertas = relay_log::compromiso::abiertas_objeto(base, &object)?;
        let integrado =
            !row.ended() && relay_log::compromiso::ticket_integrado(base, &row.ticket)?.is_some();
        // A ticket waiting on others owes nothing to anyone (12-12: PM-rust's
        // [bloqueo] «S7 waits on S6» kept the PO owing S7); a row waiting on
        // the PO stays.
        let en_espera = |e: &relay_log::compromiso::Encargo| {
            crate::siguiente::hechos_de(e).waiting_po.is_none()
        };
        let board_open: Vec<_> = abiertas
            .into_iter()
            .filter(|e| {
                // An ended row (closed, dropped, deferred) leaves nothing
                // owed on its ticket by anyone: every open row on the
                // object closes, not only the board's own (a dependency
                // wait or a question on a deferred ticket stayed open).
                e.de == BOARD_SENDER || row.ended() || (row.waiting && !integrado && en_espera(e))
            })
            .collect();
        let board_open = board_open.into_iter();
        if row.ended() || row.waiting || integrado {
            let cierre = if row.ended() {
                row.state.as_str()
            } else if integrado {
                "closed"
            } else {
                "en espera"
            };
            for e in board_open {
                relay_log::compromiso::cerrar(base, &e.para, &e.id, cierre, cuando)?;
                reporte.lineas.push(format!(
                    "compromiso {} de {}: tablero {}",
                    e.id, e.para, cierre
                ));
            }
            continue;
        }
        let Some(holder) = row.holder.as_deref().filter(|h| !h.is_empty()) else {
            continue;
        };
        for e in board_open.filter(|e| e.para != holder) {
            relay_log::compromiso::cerrar(base, &e.para, &e.id, "reasignado", cuando)?;
            reporte
                .lineas
                .push(format!("compromiso {} de {}: reasignado", e.id, e.para));
        }
        // The message id carries the pass stamp so a row the board closed
        // (deferred, then reactivated) can open again under a fresh key;
        // while it stays open the ensure dedups on (holder, object).
        let message_id = format!("tablero:{}@{cuando}", row.ticket);
        let facts = crate::siguiente::Hechos::default();
        let asegurado = crate::compromiso::asegurar_compromiso(
            base,
            &crate::compromiso::EnsureRequest {
                holder,
                message_id: &message_id,
                sender: BOARD_SENDER,
                when: cuando,
                object: &object,
                origin: "tablero",
                facts: &facts,
            },
        )?;
        if asegurado.is_new {
            reporte.lineas.push(format!(
                "compromiso {} de {}: tablero {}",
                asegurado.encargo.id, asegurado.encargo.para, row.ticket
            ));
        }
    }
    // ESTADO-ESCALADO: a motive nobody moves past the term parks the
    // ticket's order, once.
    reporte.lineas.extend(crate::motivo_vencido::pasar(
        base, raiz, &filas, ahora, plazo,
    ));
    Ok(())
}

/// COMPROMISO C1: close the commitments whose outcome happened, record the
/// progress of the rest, and push the quiet ones up the ladder (holder,
/// technical role, owner), once per quiet stretch.
/// The one effective term: the project's configured `plazo_secs`, else the
/// default. Every `vence_ts` the pass writes is computed from it.
fn plazo_efectivo(ejecutor: &dyn Ejecutor) -> i64 {
    let plazo = ejecutor.compromiso().plazo_secs;
    if plazo > 0 {
        plazo
    } else {
        crate::compromiso::PLAZO_SECS
    }
}

/// A fact a commitment waits on, outside its holder's reach.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Espera {
    /// COMPROMISO-RETENIDO: the ticket's live pedido carries `retenido`;
    /// no instant while it stands (`soltar` re-arms it).
    Retenido,
    /// EMPUJE-ESPERA-PO: the object waits on the PO, which owes it once
    /// as its own commitment on the same object.
    Po,
    /// ALARMA-ESPERA-GATE: the delivered pedido waits in the gate queue.
    Gate,
}

impl Espera {
    const TODAS: [Self; 3] = [Self::Retenido, Self::Po, Self::Gate];

    /// Label of the progress line.
    fn etiqueta(self) -> &'static str {
        match self {
            Self::Retenido => "retenido",
            Self::Po => "espera-po",
            Self::Gate => "espera-gate",
        }
    }

    /// The fact as its source says it now; `None` when it does not apply
    /// to the row (no ticket, or no object).
    fn vivo(
        self,
        base: &Connection,
        raiz: &Path,
        e: &relay_log::compromiso::Encargo,
        po: &str,
    ) -> Option<Option<String>> {
        let ticket = crate::compromiso::ticket_de(e);
        match self {
            Self::Retenido => ticket.map(|t| crate::siguiente::retenido_vivo(base, t)),
            Self::Po => e
                .objeto
                .as_deref()
                .map(|o| crate::siguiente::espera_po_vivo(base, &e.para, o, po)),
            Self::Gate => ticket.map(|t| crate::siguiente::gate_en_espera_vivo(base, raiz, t)),
        }
    }

    /// The fact's field among the commitment's facts.
    fn campo(self, hechos: &mut crate::siguiente::Hechos) -> &mut Option<String> {
        match self {
            Self::Retenido => &mut hechos.retenido,
            Self::Po => &mut hechos.waiting_po,
            Self::Gate => &mut hechos.espera_gate,
        }
    }
}

/// Syncs the waits of `e` (see [`Espera`]); true when one moved or stands,
/// so the pass is done with the row.
#[allow(clippy::too_many_arguments)]
fn pasar_esperas(
    base: &Connection,
    raiz: &Path,
    cuando: &str,
    po: &str,
    e: &relay_log::compromiso::Encargo,
    plazo: i64,
    reporte: &mut Reporte,
    escalar_po: bool,
) -> Result<bool, Error> {
    for espera in Espera::TODAS {
        let Some(vivo) = espera.vivo(base, raiz, e, po) else {
            continue;
        };
        let mut hechos = crate::siguiente::hechos_de(e);
        let cambio = *espera.campo(&mut hechos) != vivo;
        if cambio {
            *espera.campo(&mut hechos) = vivo.clone();
            let json = serde_json::to_string(&hechos).map_err(|x| Error::Drenaje(x.to_string()))?;
            relay_log::compromiso::fijar_hechos(base, e, &json)?;
            let maximo: i64 =
                base.query_row("SELECT COALESCE(MAX(id), 0) FROM eventos", [], |f| f.get(0))?;
            relay_log::compromiso::avanzar(base, e, maximo, cuando, plazo)?;
            reporte.lineas.push(format!(
                "compromiso {} de {}: avance, {} {}",
                e.id,
                e.para,
                espera.etiqueta(),
                vivo.as_deref().unwrap_or("soltado")
            ));
        }
        let Some(detalle) = &vivo else {
            if cambio {
                return Ok(true);
            }
            continue;
        };
        if espera == Espera::Po && escalar_po {
            if let Some(id) =
                crate::siguiente::escalar_espera_po(base, raiz, po, e, cuando, detalle)?
            {
                reporte.lineas.push(format!("{po}: {id}"));
                reporte.despertar.insert(po.to_string());
                reporte.escalados += 1;
            }
        }
        // VENCIMIENTO-ACOTADO: a standing wait keeps the commitment's
        // normal term clock (the due pass re-arms it a term out, a change
        // restarts it through `avanzar`); no short polling re-arm. The
        // wait ends when its fact moves, seen on the pedido's event-scoped
        // pass or at the term expiry. Only a retained row has no instant.
        if espera == Espera::Retenido {
            relay_log::compromiso::fijar_vence(base, e, None)?;
        }
        return Ok(true);
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
fn pasar_compromisos(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
    terminado: &dyn Fn(&str) -> bool,
    solo: Option<&std::collections::BTreeSet<String>>,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    use crate::compromiso::{
        clave, escalamiento, escalamiento_al_dueno, paso, ticket_de, Paso, Situacion, Titular,
    };
    use relay_log::compromiso::Movimiento;
    let inbox = raiz.to_string_lossy();
    let cfg = ejecutor.compromiso();
    let plazo = plazo_efectivo(ejecutor);
    // The PO mailbox is the one the project declares for the `po`
    // role (same resolver as `inbox send` and `al-dueño`).
    let po = buzon_de("po", "", ejecutor);
    // COMPROMISO-C2: the board opens the pass. Every live STATUS row with
    // a PM ensures its `ticket:` commitment; an ended row closes the
    // board's row and a reassigned lane moves it.
    // VENCIMIENTO-ACOTADO: the board sweep (and the motive parking it
    // feeds) stays with the periodic full pass; a scoped pass only walks
    // the tickets its event or expiry names.
    if solo.is_none() {
        asegurar_tablero(base, raiz, ahora, plazo, cuando, ejecutor, reporte)?;
    }
    // COMPROMISO-VENCE: time is data. Only the commitments whose `vence_ts`
    // has passed (`CompromisoVencido`) are looked at; there is no walk over
    // every open row on each pass.
    for v in relay_log::compromiso::vencidos(base, ahora)? {
        let Some(e) = relay_log::compromiso::obtener(base, &v.para, &v.id)? else {
            continue;
        };
        // Scoped pass: a due row outside the scope is not even re-armed;
        // its own project's expiry or the periodic pass will take it. The
        // scope is compared against the row's own object (`ticket:<T>` —
        // what the expiry named), not `ticket_de`: that is `por_resultado`
        // and answers None for a dev-asked row (`de` a dev, `para` not),
        // which this pass must still look at and re-arm.
        if let Some(tickets) = solo {
            let en_alcance = e
                .objeto
                .as_deref()
                .and_then(|o| o.strip_prefix("ticket:"))
                .is_some_and(|t| tickets.contains(t));
            if !en_alcance {
                continue;
            }
        }
        // No row leaves the pass with `vence_ts` in the past: by default a
        // looked-at row is looked at again a term from now; the branches
        // below that know a better instant (the moment its quiet clock
        // really runs out, or none while retained) overwrite it.
        relay_log::compromiso::fijar_vence(base, &e, Some(ahora.saturating_add(plazo)))?;
        match relay_log::compromiso::movimiento(base, &e)? {
            Movimiento::Hecho(cierre) => {
                relay_log::compromiso::cerrar(base, &e.para, &e.id, &cierre, cuando)?;
                reporte
                    .lineas
                    .push(format!("compromiso {} de {}: {cierre}", e.id, e.para));
                // A gate-test notice is one per object: the green verdict ends
                // every row left open on it (duplicates opened by old
                // re-sends), not only the one that was due.
                if let Some(objeto) = e.objeto.as_deref().filter(|o| o.starts_with("gate-test:")) {
                    for otra in relay_log::compromiso::abiertas_objeto(base, objeto)? {
                        if otra.para == e.para && otra.id == e.id {
                            continue;
                        }
                        if relay_log::compromiso::cerrar(
                            base, &otra.para, &otra.id, &cierre, cuando,
                        )? {
                            reporte
                                .lineas
                                .push(format!("compromiso {} de {}: {cierre}", otra.id, otra.para));
                        }
                    }
                }
                continue;
            }
            Movimiento::Avance(evento, nota) => {
                relay_log::compromiso::avanzar(base, &e, evento, cuando, plazo)?;
                reporte
                    .lineas
                    .push(format!("compromiso {} de {}: avance, {nota}", e.id, e.para));
                continue;
            }
            Movimiento::Quieto => {}
        }
        // The three waits (COMPROMISO-RETENIDO, EMPUJE-ESPERA-PO,
        // ALARMA-ESPERA-GATE) are one rule over data: each is a fact of the
        // commitment synced from its source; setting or clearing it is
        // progress (the quiet clock restarts), and while it stands the row
        // neither reminds its holder nor climbs the ladder.
        if pasar_esperas(base, raiz, cuando, &po, &e, plazo, reporte, true)? {
            continue;
        }
        // A row waiting on the PO or on the gate queue neither pushes nor
        // escalates.
        {
            let hechos = crate::siguiente::hechos_de(&e);
            if matches!(
                crate::siguiente::siguiente(e.objeto.as_deref(), &hechos),
                crate::siguiente::Accion::WaitingPo { .. }
                    | crate::siguiente::Accion::WaitingGate { .. }
            ) {
                continue;
            }
        }
        // COMPROMISO C3: a holder nobody can reach closes instead of
        // climbing to the owner in vain. The ticket's debt is not lost:
        // the PM that owns its board row takes a commitment on it.
        let titular = ejecutor.titular(&e.para);
        if titular == Titular::Terminado {
            relay_log::compromiso::cerrar(base, &e.para, &e.id, "titular terminado", cuando)?;
            reporte.lineas.push(format!(
                "compromiso {} de {}: titular terminado",
                e.id, e.para
            ));
            if let Some(ticket) = ticket_de(&e) {
                asegurar_pm(base, &e, ticket, cuando, ejecutor, false)?;
            }
            continue;
        }
        if let Some(ticket) = ticket_de(&e) {
            let es_dev = e.para.starts_with("dev-");
            match ejecutor.situacion_ticket(ticket) {
                Situacion::Hecho(nota) => {
                    let cierre = format!("ticket {ticket} {nota}");
                    relay_log::compromiso::cerrar(base, &e.para, &e.id, &cierre, cuando)?;
                    reporte
                        .lineas
                        .push(format!("compromiso {} de {}: {cierre}", e.id, e.para));
                    continue;
                }
                // A live attempt holds the holder's clock — except the dev
                // rung: a launched-but-idle dev is exactly what it times.
                Situacion::Fuera if !(es_dev && titular == Titular::IdleSinEntrega) => {
                    continue;
                }
                Situacion::Fuera | Situacion::Espera => {}
            }
            if es_dev {
                // The dev rung of the ladder (COMPROMISO C3): the watcher
                // resumes the dev, so nothing is written to it here. The
                // rung counts the terms that find it idle; past `n_dev` the
                // dev's commitment closes and the supervisor's takes the
                // progress and the push. A busy or merely queued dev waits
                // without counting.
                if titular != Titular::IdleSinEntrega {
                    continue;
                }
                let Some(quieto) = relay_core::epoch_of(e.quieto_desde()) else {
                    reporte.omitidas += 1;
                    continue;
                };
                if ahora.saturating_sub(quieto) < plazo {
                    relay_log::compromiso::fijar_vence(
                        base,
                        &e,
                        Some(quieto.saturating_add(plazo)),
                    )?;
                    continue;
                }
                if e.empujes >= i64::try_from(cfg.n_dev).unwrap_or(i64::MAX) {
                    relay_log::compromiso::cerrar(
                        base,
                        &e.para,
                        &e.id,
                        "titular terminado",
                        cuando,
                    )?;
                    reporte.lineas.push(format!(
                        "compromiso {} de {}: titular terminado tras {} plazos sin entregar",
                        e.id, e.para, e.empujes
                    ));
                    asegurar_pm(base, &e, ticket, cuando, ejecutor, true)?;
                    continue;
                }
                relay_log::compromiso::contar_plazo_ocioso(base, &e, cuando, plazo)?;
                reporte.lineas.push(format!(
                    "compromiso {} de {}: sin entregar, plazo {} de {}",
                    e.id,
                    e.para,
                    e.empujes + 1,
                    cfg.n_dev
                ));
                continue;
            }
        } else if terminado(&e.de) {
            // OBLIGACION-DEV-TERMINADO: a question from a dev that is gone
            // has nobody to answer; what it owed on its ticket is the
            // ticket's commitment, which stays.
            relay_log::compromiso::cerrar(base, &e.para, &e.id, "solicitante terminado", cuando)?;
            reporte.lineas.push(format!(
                "compromiso {} de {}: solicitante terminado",
                e.id, e.para
            ));
            continue;
        }
        // A system sender takes no reply and, without an object, no event
        // ever fulfils it: such a row (opened before `abre` refused them)
        // closes instead of staying open forever. With an object (a PR or a
        // ticket) it is a commitment like any other.
        if relay_notify::format::is_system_sender(&e.de) && e.objeto.is_none() {
            relay_log::compromiso::cerrar(base, &e.para, &e.id, "sistema sin objeto", cuando)?;
            reporte.lineas.push(format!(
                "compromiso {} de {}: sistema sin objeto",
                e.id, e.para
            ));
            continue;
        }
        let Some(quieto) = relay_core::epoch_of(e.quieto_desde()) else {
            reporte.omitidas += 1;
            continue;
        };
        // VIGIA-SUPERVISOR: an escalation's only rung before the owner is
        // the supervisor itself; it never climbs through the technical role.
        if crate::compromiso::es_escalamiento(&e) {
            pasar_escalamiento(base, raiz, ahora, cuando, &e, quieto, ejecutor, reporte)?;
            continue;
        }
        let paso = paso(quieto, ahora, plazo);
        if paso == Paso::Nada {
            relay_log::compromiso::fijar_vence(base, &e, Some(quieto.saturating_add(plazo)))?;
            continue;
        }
        let antes = reporte.lineas.len();
        // COMPROMISO C4: the pass pushes the action `siguiente` derives
        // from the merged producer facts, never a per-producer text.
        let hechos = crate::siguiente::hechos_de(&e);
        let accion = crate::siguiente::siguiente(e.objeto.as_deref(), &hechos);
        let texto = crate::siguiente::texto(&accion, &e, &inbox, &po);
        enviar(raiz, &e.para, &texto, cuando, "", &clave(&e, ""), reporte)?;
        // Fingerprint climb (COMPROMISO C4): the same fingerprint
        // (object + action + state) counted `n_arriba` times with no
        // progress climbs one rung instead of repeating. One count per
        // term; the rung's own idempotency key keeps the climb to once
        // per quiet stretch even when the time ladder below also fires.
        let estado = format!("{}|{}", e.desde, e.quieto_desde());
        let hu = crate::siguiente::huella(e.objeto.as_deref(), &accion, &estado);
        let ultimo = e.huella_ts.as_deref().and_then(relay_core::epoch_of);
        let toca_contar = e.huella.as_deref() != Some(hu.as_str())
            || ultimo.is_none_or(|ts| ahora.saturating_sub(ts) >= plazo);
        let n_huella = if toca_contar {
            relay_log::compromiso::registrar_huella(base, &e, &hu, cuando)?
        } else {
            e.huella_n
        };
        let sube =
            cfg.n_arriba > 0 && u64::try_from(n_huella.max(0)).unwrap_or(u64::MAX) >= cfg.n_arriba;
        if sube {
            let tecnica = buzon_de("tecnica", "", ejecutor);
            if e.para == tecnica || e.para == po {
                asegurar_alarma_supervisor(base, raiz, ahora, cuando, &e, plazo, false, ejecutor)?;
                let texto_dueno = escalamiento_al_dueno(&e);
                let destino = destino_dueno(ejecutor, &e.para, &tecnica);
                enviar(
                    raiz,
                    &destino,
                    &texto_dueno,
                    cuando,
                    "",
                    &clave(&e, "dueno"),
                    reporte,
                )?;
            } else {
                let texto_tec = escalamiento(&e, plazo, &texto);
                enviar(
                    raiz,
                    &tecnica,
                    &texto_tec,
                    cuando,
                    "",
                    &clave(&e, "tecnica"),
                    reporte,
                )?;
            }
            relay_log::compromiso::reiniciar_huella(base, &e)?;
        }
        if paso != Paso::Recordar {
            let tecnica = buzon_de("tecnica", "", ejecutor);
            if e.para == tecnica || e.para == po {
                // The technical role's (or the PO's) own obligation goes
                // to the owner: no rung above them to escalate to, and
                // never a PM in between.
                asegurar_alarma_supervisor(base, raiz, ahora, cuando, &e, plazo, false, ejecutor)?;
                let texto = escalamiento_al_dueno(&e);
                let destino = destino_dueno(ejecutor, &e.para, &tecnica);
                enviar(
                    raiz,
                    &destino,
                    &texto,
                    cuando,
                    "",
                    &clave(&e, "dueno"),
                    reporte,
                )?;
            } else {
                let texto = escalamiento(&e, plazo, &texto);
                enviar(
                    raiz,
                    &tecnica,
                    &texto,
                    cuando,
                    "",
                    &clave(&e, "tecnica"),
                    reporte,
                )?;
                if paso == Paso::AlDueno {
                    let texto = escalamiento_al_dueno(&e);
                    enviar(
                        raiz,
                        &tecnica,
                        &texto,
                        cuando,
                        "",
                        &clave(&e, "dueno"),
                        reporte,
                    )?;
                }
            }
        }
        reporte.escalados += reporte.lineas.len() - antes;
    }
    // VENCIMIENTO-ACOTADO: a scoped pass also syncs the waits of its
    // tickets' open rows that are not due yet, so the expected event
    // (signature, gate verdict, release) changes the commitment on this
    // pass instead of at the next term expiry. Rows of other tickets are
    // not walked. This sync never escalates a PO wait (`escalar_po` false):
    // only the due row escalates, at its term — when the PO is told does
    // not change (point 4).
    if let Some(tickets) = solo {
        for ticket in tickets {
            let objeto = format!("ticket:{ticket}");
            for e in relay_log::compromiso::abiertas_objeto(base, &objeto)? {
                pasar_esperas(base, raiz, cuando, &po, &e, plazo, reporte, false)?;
            }
        }
    }
    Ok(())
}

/// VIGIA-SUPERVISOR: the ladder of the commitment an `Escalated` notice
/// opened. The supervisor is the only holder before the owner, so there is
/// no technical rung. The owner hears when the quiet clock reaches the
/// owner term (`edad >= term`), whatever the supervisor's life: an
/// unverifiable supervisor waits like a live one. The one exception is a
/// `Terminada` supervisor (its process is proven dead): the owner hears at
/// once, with the "supervisor sin proceso" text, never the overdue one.
/// The notice is `[al-dueño]` (with a wake) and goes out once per
/// escalation: its idempotency key is the quiet stretch's `dueno` key.
#[allow(clippy::too_many_arguments)]
fn pasar_escalamiento(
    base: &Connection,
    raiz: &Path,
    ahora: i64,
    cuando: &str,
    e: &relay_log::compromiso::Encargo,
    quieto: i64,
    ejecutor: &dyn Ejecutor,
    reporte: &mut Reporte,
) -> Result<(), Error> {
    use crate::compromiso::{
        clave, escalamiento_al_dueno, escalamiento_sin_proceso, VidaSupervisor,
    };
    let sup = ejecutor.supervisor();
    let term = sup.dueno_secs.max(1);
    let edad = ahora.saturating_sub(quieto);
    let terminada = sup.vida == VidaSupervisor::Terminada;
    if !terminada && edad < term {
        // Not due yet: wake exactly when the owner term runs out, not on the
        // generic ladder's next term.
        relay_log::compromiso::fijar_vence(base, e, Some(quieto.saturating_add(term)))?;
        return Ok(());
    }
    let antes = reporte.lineas.len();
    let destino = ejecutor.dueno().unwrap_or_else(|| e.para.clone());
    // The cause is part of the key: a supervisor proven dead must not have
    // its notice swallowed as a duplicate of the overdue one sent while it
    // was still alive (the row stays open across both).
    let (texto, clave_aviso) = if terminada {
        (
            escalamiento_sin_proceso(e),
            format!("{}:sin-proceso", clave(e, "dueno")),
        )
    } else {
        (escalamiento_al_dueno(e), clave(e, "dueno"))
    };
    // ALARMA-SALE-POR-CANAL: an escalation held by the supervisor
    // mailbox alarms too; «sin proceso» never waits for a signal.
    asegurar_alarma_supervisor(
        base,
        raiz,
        ahora,
        cuando,
        e,
        plazo_efectivo(ejecutor),
        terminada,
        ejecutor,
    )?;
    enviar(raiz, &destino, &texto, cuando, "", &clave_aviso, reporte)?;
    reporte.escalados += reporte.lineas.len() - antes;
    // The row stays open (the supervisor may still resolve); the loop's next
    // term re-checks it and the key (one per cause) keeps each notice to one.
    Ok(())
}

/// COMPROMISO C3: keep the ticket owed when its holder is gone. The PM
/// that owns the board row (else the PM that asked, `e.de`) takes an open
/// `ticket:` commitment if it has none; with `progreso` the row also
/// records progress now (the dev rung ran out), restarting its quiet
/// clock so its own push comes a term later, once.
fn asegurar_pm(
    base: &Connection,
    e: &relay_log::compromiso::Encargo,
    ticket: &str,
    cuando: &str,
    ejecutor: &dyn Ejecutor,
    progreso: bool,
) -> Result<(), Error> {
    let plazo = plazo_efectivo(ejecutor);
    let pm = ejecutor
        .pm_del_ticket(ticket)
        .or_else(|| ejecutor.es_buzon_de_rol(&e.de).then(|| e.de.clone()));
    let Some(pm) = pm else {
        return Ok(());
    };
    if pm == e.para {
        return Ok(());
    }
    let objeto = format!("ticket:{ticket}");
    let de = if ejecutor.es_buzon_de_rol(&e.de) {
        e.de.clone()
    } else {
        REMITENTE.to_string()
    };
    let id = format!("{}:{}", e.id, e.para);
    // COMPROMISO C4: through the single ensure point — if the PM already
    // owes the ticket (a producer ensured it), its facts merge instead of
    // opening a second row.
    let hechos = crate::siguiente::hechos_de(e);
    let asegurado = crate::compromiso::asegurar_con_plazo(
        base,
        &crate::compromiso::EnsureRequest {
            holder: &pm,
            message_id: &id,
            sender: &de,
            when: cuando,
            object: &objeto,
            origin: "asegurar-pm",
            facts: &hechos,
        },
        plazo,
    )?;
    if progreso {
        let maximo: i64 =
            base.query_row("SELECT COALESCE(MAX(id), 0) FROM eventos", [], |f| f.get(0))?;
        relay_log::compromiso::avanzar(base, &asegurado.encargo, maximo, cuando, plazo)?;
    }
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::mailbox_for;

    #[test]
    fn supervisor_mailbox_never_resolves_to_a_pm_branch_mailbox() {
        // Candado RETIRO-PMS-CODIGO: a PM segment in the branch (legacy
        // order ids) never mints a PM mailbox; `po` and legacy `pm`
        // recipients alike land on the resolved supervisor mailbox.
        assert_eq!(
            mailbox_for("pm", "dev/RUST-32-x--PM-rust--20261204-1", "PO"),
            "PO"
        );
        assert_eq!(mailbox_for("po", "dev/RUST-32-x--PM-rust--1", "PO"), "PO");
        assert_eq!(mailbox_for("pm", "dev/sem", "PO-declarado"), "PO-declarado");
    }
}
