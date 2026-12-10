//! EVENTOS-T1e: which messages open an `[encargo]` obligation and what an
//! open one triggers (pure; rows live in `relay_log::encargos`).
//!
//! Every message that asks for action opens one (`abre`); system senders
//! never do unless they declare the object (their notices say "no se
//! responde"). An answer with `--re M-NNN` or an event on the object closes
//! it, never the ack. One term after opening the PM
//! gets a reminder; one more term and it escalates to the technical role,
//! each once (idempotency keys, like `obligaciones`).

use relay_log::encargos::Encargo;

use crate::ruteo::{es_sistema, etiqueta};

/// Term before the reminder, and again before the escalation (30 min, the
/// same as an unanswered review in `obligaciones::plazo_secs`).
pub const PLAZO_SECS: i64 = 30 * 60;

/// Whether delivering `texto` from `de` to `para` opens an obligation
/// (OBLIGATIONS-ONE-STORE: every message that asks for action is a row in
/// `eventos.db`, never a pattern over mailbox text):
/// - an `[encargo]` to a PM mailbox, from a person, or (S1) from a system
///   sender that declared the object whose event fulfils it (`con_objeto`);
/// - a `[bloqueo]` from a person (a dev, a PM, the PO);
/// - a `[decisión]` from a PM to a mailbox that is not a PM (a question to the
///   PO). The PO's `[decisión]` to a PM is a directive and opens nothing.
#[must_use]
pub fn abre(texto: &str, de: &str, para: &str, con_objeto: bool) -> bool {
    if de == para {
        return false;
    }
    let persona = !es_sistema(de);
    match etiqueta(texto).as_str() {
        "encargo" => para.starts_with("PM-") && (con_objeto || persona),
        "bloqueo" => persona,
        "decisión" | "decision" => persona && de.starts_with("PM-") && !para.starts_with("PM-"),
        _ => false,
    }
}

/// The object a sender implies when it declares none: a dev session is named
/// `dev-<TICKET>` (a rework may add `-R<n>`) or after the whole request,
/// `dev-<TICKET>--<PM>--<stamp>`, so what it asks for is about that ticket and ends when the ticket's request moves (relaunched,
/// delivered, discarded).
#[must_use]
pub fn objeto_implicito(de: &str) -> Option<String> {
    let ticket = de.strip_prefix("dev-")?;
    let ticket = ticket.split("--").next().unwrap_or(ticket);
    let ticket = match ticket.rsplit_once("-R") {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => ticket,
    };
    let objeto = format!("ticket:{ticket}");
    relay_log::encargos::objeto_valido(&objeto).then_some(objeto)
}

/// What an open `[encargo]` owes at `ahora` (epoch seconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paso {
    /// Still inside its term.
    Nada,
    /// Remind the PM.
    Recordar,
    /// Remind the PM and escalate to the technical role.
    Escalar,
}

/// Pure: the step for an obligation opened at `abierta` (epoch seconds).
#[must_use]
pub fn paso(abierta: i64, ahora: i64) -> Paso {
    let edad = ahora.saturating_sub(abierta);
    if edad >= 2 * PLAZO_SECS {
        Paso::Escalar
    } else if edad >= PLAZO_SECS {
        Paso::Recordar
    } else {
        Paso::Nada
    }
}

/// Idempotency key of the reminder (`sufijo` empty) or the escalation.
#[must_use]
pub fn clave(e: &Encargo, sufijo: &str) -> String {
    let base = format!("encargo:{}:{}", e.para, e.id);
    if sufijo.is_empty() {
        base
    } else {
        format!("{base}:{sufijo}")
    }
}

/// Reminder to the PM: names the id and what closes it.
///
/// A person sender is answered with `--re M-NNN`. A system sender takes no
/// reply (`inbox send --to <sistema>` is refused), so its reminder names the
/// fact that closes the obligation instead — a new head registered on the
/// PR, the merge, or the closed PR — and the blocker path (`[bloqueo]` to
/// the resolved PO mailbox citing the id, never a literal `PO.md` nobody
/// reads).
#[must_use]
pub fn recordatorio(e: &Encargo, inbox: &str, po: &str) -> String {
    if es_sistema(&e.de) {
        return format!(
            "[encargo] {id} de {de} sigue abierto desde {ts}. No se cierra respondiendo: \
             se cierra cuando la PR registre un head nuevo, se mergee o se cierre. \
             Si te traba, avisa al PO: `relay inbox send {inbox} --to {po} --from {para} --re {id} \
             \"[bloqueo] ...\"`. El ack no lo cierra; escribirlo en tu turno tampoco.",
            id = e.id,
            de = e.de,
            ts = e.abierta_ts,
            para = e.para,
        );
    }
    format!(
        "[encargo] {id} de {de} sigue abierto desde {ts}. Hazlo y responde, o di qué te \
         traba: `relay inbox send {inbox} --to {de} --from {para} --re {id} \"[respuesta] ...\"` \
         (o \"[bloqueo] ...\"). El ack no lo cierra; escribirlo en tu turno tampoco.",
        id = e.id,
        de = e.de,
        ts = e.abierta_ts,
        para = e.para,
    )
}

/// Escalation of an obligation the technical role itself owes: it goes to
/// the owner, never back to the same mailbox as a `[bloqueo]`.
#[must_use]
pub fn escalamiento_al_dueno(e: &Encargo) -> String {
    format!(
        "[al-dueño] obligación vencida: {para} no respondió {id} de {de} (abierto desde {ts}).",
        para = e.para,
        id = e.id,
        de = e.de,
        ts = e.abierta_ts,
    )
}

/// Escalation to the technical role.
#[must_use]
pub fn escalamiento(e: &Encargo) -> String {
    format!(
        "[bloqueo] {para} no respondió {id} de {de} (abierto desde {ts}, recordado a los {min} \
         min). Revisa su sesión.",
        para = e.para,
        id = e.id,
        de = e.de,
        ts = e.abierta_ts,
        min = PLAZO_SECS / 60,
    )
}

/// OBLIGACION-DEV-TERMINADO: the requester `dev-<TICKET>` already ended with
/// a terminal receipt (`descartado`, `entregado`, `cerrado`, either spelling),
/// so answering is pointless: the motor closes instead of reminding forever,
/// and a `--re` reply closes without delivering.
#[must_use]
pub fn solicitante_terminado(inbox: &std::path::Path, de: &str) -> bool {
    let resto = match de.strip_prefix("dev-") {
        Some(r) if !r.is_empty() => r,
        _ => return false,
    };
    let base = resto.split("--").next().unwrap_or(resto);
    if base.is_empty() {
        return false;
    }
    let mut candidatos = vec![base.to_string()];
    // A rework run appends `-R<n>` to the ticket; the receipt may carry the
    // ticket with or without it (`PY-CUT-GATE` vs `PY-CUT-GATE-R1`).
    if let Some((sin, n)) = base.rsplit_once("-R") {
        if !sin.is_empty()
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
            && !candidatos.contains(&sin.to_string())
        {
            candidatos.push(sin.to_string());
        }
    }
    candidatos
        .iter()
        .any(|ticket| recibo_terminal(inbox, ticket))
}

/// Receipt states that end the requester's run: the ticket's trio, either
/// spelling (new writers emit the canonical one, old ones the Spanish one).
fn estado_terminal(estado: &str) -> bool {
    matches!(
        relay_log::consultas::normalizar(estado),
        "discarded" | "closed"
    ) || matches!(estado, "delivered" | "entregado")
}

/// Ticket of a receipt: its `ticket`, or the id prefix before the first
/// `--` when it carries none (same fallback as the receipt readers).
fn ticket_de_recibo(datos: &serde_json::Value, id: &str) -> Option<String> {
    if let Some(ticket) = datos.get("ticket").and_then(|v| v.as_str()) {
        return Some(ticket.to_string());
    }
    let prefijo = id.split("--").next().unwrap_or("");
    let mut letras = prefijo.chars();
    let valido = letras.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && letras.all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    valido.then(|| prefijo.to_string())
}

/// Whether any `.delivery` (live or archived) of `ticket` is terminal.
fn recibo_terminal(inbox: &std::path::Path, ticket: &str) -> bool {
    let lanzar = inbox.join(".lanzar");
    let mut rutas = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&lanzar) {
        for entrada in rd.flatten() {
            let camino = entrada.path();
            if camino.is_file() && camino.extension().is_some_and(|x| x == "delivery") {
                rutas.push(camino);
            }
        }
    }
    let mut pila = vec![lanzar.join("archivo")];
    while let Some(dir) = pila.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entrada in rd.flatten() {
            let camino = entrada.path();
            if camino.is_dir() {
                pila.push(camino);
            } else if camino.extension().is_some_and(|x| x == "delivery") {
                rutas.push(camino);
            }
        }
    }
    rutas.into_iter().any(|ruta| {
        let texto = match std::fs::read_to_string(&ruta) {
            Ok(t) => t,
            Err(_) => return false,
        };
        let datos: serde_json::Value = match serde_json::from_str(&texto) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let estado = match datos.get("status").and_then(|v| v.as_str()) {
            Some(e) => e,
            None => return false,
        };
        if !estado_terminal(estado) {
            return false;
        }
        let id = datos.get("id").and_then(|v| v.as_str()).map_or_else(
            || {
                ruta.file_stem()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned())
            },
            str::to_string,
        );
        ticket_de_recibo(&datos, &id).is_some_and(|t| t == ticket)
    })
}
