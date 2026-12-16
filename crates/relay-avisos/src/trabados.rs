//! Stuck tickets become obligations (EVENTOS-TRABADOS).
//!
//! A ticket that only its PM can unstick used to produce, at best, one
//! informational notice: once read (or missed) nothing reminded anyone and the
//! ticket waited forever (RUST-92-DIST: launch blocked 12-07 21:55, read
//! 12-08 15:05, five tickets idle ~20 h). Each pass now ensures the
//! `ticket:<ID>` commitment of the owning PM for every stuck ticket it can
//! act on and merges the stuck fact into its row (COMPROMISO C4), so the
//! commitment ladder pushes the action `siguiente` derives while nobody
//! works on the ticket, and only its outcome (integrated, dropped) closes it.
//!
//! Motives that only wait on other work (dependencies, overlap, quota, freeze)
//! open nothing.

#![forbid(unsafe_code)]

use std::path::Path;

use rusqlite::Connection;

use relay_notify::mailbox::{Mailbox, SendRequest};

use crate::Error;

/// System sender of these obligations.
pub const REMITENTE: &str = "lanzables";

/// One `relay lanzables` row: ticket, owning PM, motive (`None` = launchable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fila {
    pub ticket: String,
    pub pm: Option<String>,
    pub motivo: Option<String>,
}

/// A stuck ticket the PM can act on, with the fact `siguiente` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trabado {
    pub ticket: String,
    /// Mailbox that owes the action (the PM, or the technical role).
    pub para: String,
    /// Short kind, part of the delivery key.
    pub clase: &'static str,
    pub stuck: crate::siguiente::Stuck,
}

/// Both dependency motives `lanzables` words (the STATUS column and the
/// ticket's own `**Depende de:**`, LANZADOR-AUTO-IDENTIDAD): either one is a
/// wait the holder cannot act on.
const ESPERAS: [&str; 2] = [
    "dependencia abierta: ",
    "dependencia declarada en el ticket: ",
];

/// What a dependency motive waits on, or `None` for any other motive.
fn espera_de(motivo: &str) -> Option<&str> {
    ESPERAS
        .iter()
        .find_map(|p| motivo.strip_prefix(p))
        .map(str::trim)
}

/// Rows whose motive needs an action of their PM; `tecnica` takes rows without one.
#[must_use]
pub fn de_lanzables(filas: &[Fila], tecnica: &str) -> Vec<Trabado> {
    let mut out = Vec::new();
    for f in filas {
        let (clase, stuck) = match f.motivo.as_deref() {
            None => ("lanzable", crate::siguiente::Stuck::Launchable),
            Some(m) if m.starts_with("sin PM dueño") => {
                ("sin-pm", crate::siguiente::Stuck::NoPmOwner)
            }
            // COMPROMISO-C2 criterion 5: an open dependency is a fact to
            // merge (the pass stays quiet), never a notice to send.
            Some(m) if espera_de(m).is_some() => (
                "espera-dep",
                crate::siguiente::Stuck::WaitingDependency(
                    espera_de(m).unwrap_or_default().to_string(),
                ),
            ),
            _ => continue,
        };
        let para = match (&f.pm, clase) {
            (_, "sin-pm") | (None, _) => tecnica.to_string(),
            (Some(pm), _) => pm.clone(),
        };
        out.push(Trabado {
            ticket: f.ticket.clone(),
            para,
            clase,
            stuck,
        });
    }
    out
}

/// Requests whose launch was blocked and that are still the last one of their
/// ticket, unless an earlier request of that ticket already closed it (M-6780:
/// a leftover blocked launch of a closed ticket has nothing left to act on).
pub fn bloqueados(base: &Connection, tecnica: &str) -> Result<Vec<Trabado>, Error> {
    let mut stmt = base.prepare(
        "SELECT r.id, COALESCE(json_extract(r.datos, '$.pm'), ''),
                COALESCE(json_extract(r.datos, '$.error'), '')
         FROM recibos r
         WHERE json_extract(r.datos, '$.status') = 'blocked'
           AND NOT EXISTS (SELECT 1 FROM recibos o
                           WHERE substr(o.id, 1, instr(o.id, '--')) = substr(r.id, 1, instr(r.id, '--'))
                             AND o.ts > r.ts)
           AND NOT EXISTS (SELECT 1 FROM recibos c
                           WHERE substr(c.id, 1, instr(c.id, '--')) = substr(r.id, 1, instr(r.id, '--'))
                             AND json_extract(c.datos, '$.status') IN ('closed', 'dropped'))
         ORDER BY r.id",
    )?;
    let filas = stmt.query_map([], |f| {
        Ok((
            f.get::<_, String>(0)?,
            f.get::<_, String>(1)?,
            f.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for fila in filas {
        let (id, pm, error) = fila?;
        let Some((ticket, _)) = id.split_once("--") else {
            continue;
        };
        let corto: String = error.chars().take(160).collect();
        out.push(Trabado {
            ticket: ticket.to_string(),
            para: if pm.starts_with("PM-") {
                pm
            } else {
                tecnica.to_string()
            },
            clase: "bloqueado",
            stuck: crate::siguiente::Stuck::BlockedLaunch(format!("{id} ({corto})")),
        });
    }
    Ok(out)
}

/// Ensures one commitment per stuck ticket and merges its fact; sends the
/// notice only when the commitment is new, and returns a line per new one.
///
/// `de` is who the PM answers to (the technical role): replies and the
/// escalation both reach it. When another producer already ensured the
/// ticket commitment, this pass only merges the stuck fact — the pass
/// later pushes the single action `siguiente` derives (COMPROMISO C4).
pub fn abrir(
    base: &Connection,
    raiz: &Path,
    trabados: &[Trabado],
    de: &str,
    cuando: &str,
    po: &str,
) -> Result<Vec<String>, Error> {
    let mut lineas = Vec::new();
    for t in trabados {
        let objeto = format!("ticket:{}", t.ticket);
        let hechos = crate::siguiente::Hechos {
            stuck: Some(t.stuck.clone()),
            ..Default::default()
        };
        // COMPROMISO-C2 criterion 5: a ticket waiting on an open
        // dependency merges its waiting fact silently — no notice now,
        // and the ladder pass stays quiet while the fact stands.
        if matches!(t.stuck, crate::siguiente::Stuck::WaitingDependency(_)) {
            let message_id = format!("espera-dep:{}", t.ticket);
            crate::compromiso::asegurar_compromiso(
                base,
                &crate::compromiso::EnsureRequest {
                    holder: &t.para,
                    message_id: &message_id,
                    sender: de,
                    when: cuando,
                    object: &objeto,
                    origin: "espera-dep",
                    facts: &hechos,
                },
            )?;
            continue;
        }
        // EMPUJE-ESPERA-PO: a ticket already waiting on the PO (registered
        // PR awaiting signature or merge, or this holder's open `[bloqueo]`
        // to the PO) is not a stuck ticket of its holder: merge the facts
        // silently, send no notice, and let the pass escalate to the PO.
        if let Some(detalle) = crate::siguiente::espera_po_vivo(base, &t.para, &objeto, po) {
            let hechos_po = crate::siguiente::Hechos {
                stuck: Some(t.stuck.clone()),
                waiting_po: Some(detalle),
                ..Default::default()
            };
            let message_id = format!("espera-po:{}", t.ticket);
            crate::compromiso::asegurar_compromiso(
                base,
                &crate::compromiso::EnsureRequest {
                    holder: &t.para,
                    message_id: &message_id,
                    sender: de,
                    when: cuando,
                    object: &objeto,
                    origin: "espera-po",
                    facts: &hechos_po,
                },
            )?;
            continue;
        }
        if relay_log::compromiso::abierta_en(base, &t.para, &objeto)?.is_some() {
            crate::compromiso::asegurar_compromiso(
                base,
                &crate::compromiso::EnsureRequest {
                    holder: &t.para,
                    message_id: "",
                    sender: de,
                    when: cuando,
                    object: &objeto,
                    origin: "",
                    facts: &hechos,
                },
            )?;
            continue;
        }
        let accion = crate::siguiente::siguiente(Some(&objeto), &hechos);
        let sintetica = crate::siguiente::fila_sintetica(&t.para, de, cuando, Some(&objeto));
        let texto = crate::siguiente::texto(&accion, &sintetica, &raiz.to_string_lossy(), "");
        let clave = format!(
            "trabado:{}:{}:{}",
            t.ticket,
            t.clase,
            cuando.get(..10).unwrap_or(cuando)
        );
        let texto = crate::ruteo::marcado(&texto);
        let resultado = Mailbox::new(raiz, &t.para)?.send(&SendRequest {
            sender: REMITENTE,
            text: &texto,
            when: cuando,
            ticket: "",
            event: Some(&clave),
        })?;
        let origen = format!("trabado:{}", t.clase);
        let asegurado = crate::compromiso::asegurar_compromiso(
            base,
            &crate::compromiso::EnsureRequest {
                holder: &t.para,
                message_id: &resultado.id,
                sender: de,
                when: cuando,
                object: &objeto,
                origin: &origen,
                facts: &hechos,
            },
        )?;
        if resultado.duplicated || !asegurado.is_new {
            continue;
        }
        lineas.push(format!(
            "{PREFIJO}{} ({}) → {}: {}",
            t.ticket, t.clase, t.para, resultado.id
        ));
    }
    Ok(lineas)
}

/// Drops the stuck fact of every open ticket commitment whose ticket is no
/// longer stuck: the commitment outlives its condition, but a stale fact
/// kept pushing «está lanzable» on a ticket already delivered (12-12:
/// NR-ENGINE-DESPERTAR, R2 delivered 20:48, alarm at 21:19). Returns how
/// many rows changed. A released row is re-armed (`vence_ts = ahora + plazo`):
/// while retained it had none.
pub fn soltar(
    base: &Connection,
    vigentes: &[Trabado],
    ahora: i64,
    plazo: i64,
) -> Result<usize, Error> {
    let mut cambiadas = 0;
    for e in relay_log::compromiso::abiertos(base)? {
        let Some(ticket) = e.objeto.as_deref().and_then(|o| o.strip_prefix("ticket:")) else {
            continue;
        };
        let mut hechos = crate::siguiente::hechos_de(&e);
        if hechos.stuck.is_none() || vigentes.iter().any(|t| t.ticket == ticket) {
            continue;
        }
        hechos.stuck = None;
        let json = serde_json::to_string(&hechos).map_err(|x| Error::Drenaje(x.to_string()))?;
        relay_log::compromiso::fijar_hechos(base, &e, &json)?;
        relay_log::compromiso::fijar_vence(base, &e, Some(ahora.saturating_add(plazo)))?;
        cambiadas += 1;
    }
    Ok(cambiadas)
}

/// Head of a line whose stuck-ticket `[encargo]` reached a mailbox.
const PREFIJO: &str = "trabado ";

/// The mailbox an [`abrir`] line wrote to, if it wrote to one.
#[must_use]
pub fn avisado(linea: &str) -> Option<&str> {
    let resto = linea.strip_prefix(PREFIJO)?;
    let (_, tras) = resto.split_once(" → ")?;
    tras.split_once(": ").map(|(para, _)| para)
}
