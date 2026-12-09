//! TRAZA-AVISO: the path of one mailbox message, step by step.
//!
//! `written → decision → wake → seen → read`. Each step comes from one
//! deterministic source: the mailbox row, the wake rule over its text, the
//! wake log (`.wakes.log`), the `aviso.visto` facts the addressee's own
//! session recorded, and the ack cell. The first failing step is where the
//! message got lost.

use relay_log::aviso::{Hecho, TIPO_VISTO};
use relay_notify::format::Message;
use relay_notify::mailbox::seconds;

/// One step of the trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paso {
    pub nombre: &'static str,
    pub ok: bool,
    pub detalle: String,
}

fn paso(nombre: &'static str, ok: bool, detalle: String) -> Paso {
    Paso {
        nombre,
        ok,
        detalle,
    }
}

/// `(epoch, mailbox, rest)` of one wake-log line
/// (`2026-12-09 14:50 -0300 PM-x woke ses_… for M-1 M-2`).
fn linea_wake(linea: &str) -> Option<(i64, &str, &str)> {
    let mut partes = linea.splitn(5, ' ');
    let (fecha, hora, zona) = (partes.next()?, partes.next()?, partes.next()?);
    let buzon = partes.next()?;
    let resto = partes.next().unwrap_or("");
    Some((seconds(&format!("{fecha} {hora} {zona}"))?, buzon, resto))
}

/// The wake step: a `woke … for` line naming `id`, else what the waker
/// logged for the mailbox after the message was written.
fn despertar(buzon: &str, id: &str, enviado: Option<i64>, log: &str) -> Paso {
    let mut otros = Vec::new();
    for linea in log.lines() {
        let Some((ts, b, resto)) = linea_wake(linea) else {
            continue;
        };
        if b != buzon || enviado.is_some_and(|e| ts + 60 < e) {
            continue;
        }
        if let Some(ids) = resto.split_once(" for ").map(|(_, ids)| ids) {
            if resto.starts_with("woke ") && ids.split_whitespace().any(|x| x == id) {
                return paso("wake", true, linea.to_string());
            }
        }
        otros.push(linea);
    }
    let detalle = match otros.len() {
        0 => "no wake attempt logged for this mailbox since the message".to_string(),
        n => format!(
            "not woken for {id}; last of {n} attempts: {}",
            otros.last().copied().unwrap_or("")
        ),
    };
    paso("wake", false, detalle)
}

/// The trace of message `id` of `buzon`. `mensaje` is its mailbox row
/// (`None` when the id is not there), `log` the wake log and `hechos` its
/// recorded facts.
#[must_use]
pub fn pasos(
    buzon: &str,
    id: &str,
    mensaje: Option<&Message>,
    log: &str,
    hechos: &[Hecho],
) -> Vec<Paso> {
    let Some(m) = mensaje else {
        return vec![paso("written", false, format!("{id} is not in {buzon}"))];
    };
    let mut v = vec![paso(
        "written",
        true,
        format!("{} by {} at {}", m.id, m.sender, m.sent),
    )];
    let despierta = crate::ruteo::despierta(&m.text, &m.sender);
    v.push(paso(
        "decision",
        despierta,
        format!(
            "label [{}] from {}: {}",
            crate::ruteo::etiqueta(&m.text),
            m.sender,
            if despierta { "wakes" } else { "does not wake" }
        ),
    ));
    if despierta {
        v.push(despertar(buzon, id, seconds(&m.sent), log));
    }
    let vistos: Vec<String> = hechos
        .iter()
        .filter(|h| h.tipo == TIPO_VISTO)
        .map(|h| format!("{} at {}", h.actor, h.ts))
        .collect();
    v.push(paso(
        "seen",
        !vistos.is_empty(),
        if vistos.is_empty() {
            "the addressee never listed it (no `inbox read` showed it)".to_string()
        } else {
            vistos.join("; ")
        },
    ));
    let leido = !m.unread();
    v.push(paso(
        "read",
        leido,
        if leido {
            format!("ack {} by {}", m.read, m.ack_by)
        } else {
            "unread".to_string()
        },
    ));
    v
}

/// The verdict line: the first failing step, or delivered.
#[must_use]
pub fn veredicto(pasos: &[Paso]) -> String {
    match pasos.iter().find(|p| !p.ok) {
        Some(p) => format!("stuck at {}: {}", p.nombre, p.detalle),
        None => "delivered: seen and acked".to_string(),
    }
}

/// Plain-text report, one step per line.
#[must_use]
pub fn informe(pasos: &[Paso]) -> String {
    let mut s = String::new();
    for p in pasos {
        let marca = if p.ok { "ok  " } else { "FAIL" };
        s.push_str(&format!("{marca} {:<8} {}\n", p.nombre, p.detalle));
    }
    s.push_str(&veredicto(pasos));
    s
}
