//! Stuck tickets become obligations (EVENTOS-TRABADOS).
//!
//! A ticket that only its PM can unstick used to produce, at best, one
//! informational notice: once read (or missed) nothing reminded anyone and the
//! ticket waited forever (RUST-92-DIST: launch blocked 12-07 21:55, read
//! 12-08 15:05, five tickets idle ~20 h). Each pass now opens one `[encargo]`
//! with object `ticket:<ID>` to the PM for every stuck ticket it can act on, so
//! the commitment ladder reminds and escalates it while nobody works on the
//! ticket, and only the ticket's outcome (integrated, dropped) closes it.
//!
//! Motives that only wait on other work (dependencies, overlap, quota, freeze)
//! open nothing.

#![forbid(unsafe_code)]

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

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

/// A stuck ticket the PM can act on, with what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trabado {
    pub ticket: String,
    /// Mailbox that owes the action (the PM, or the technical role).
    pub para: String,
    /// Short kind, part of the delivery key.
    pub clase: &'static str,
    pub accion: String,
}

/// Rows whose motive needs an action of their PM; `tecnica` takes rows without one.
#[must_use]
pub fn de_lanzables(filas: &[Fila], tecnica: &str) -> Vec<Trabado> {
    let mut out = Vec::new();
    for f in filas {
        let (clase, accion) = match f.motivo.as_deref() {
            None => ("lanzable", "está lanzable y nadie lo lanzó: lánzalo, o responde por qué espera".to_string()),
            Some("sin archivos declarados") => (
                "sin-files",
                "no se puede lanzar: le falta `## Files` con rutas completas entre backticks (- `crates/...`)".to_string(),
            ),
            Some(m) if m.starts_with("sin PM dueño") => {
                ("sin-pm", "no tiene PM dueño de su lane: asígnalo con `relay status reasignar`".to_string())
            }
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
            accion,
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
            para: if pm.starts_with("PM-") { pm } else { tecnica.to_string() },
            clase: "bloqueado",
            accion: format!(
                "su lanzamiento {id} quedó bloqueado ({corto}): corrige la causa y relánzalo, o descártalo con motivo"
            ),
        });
    }
    Ok(out)
}

/// Whether `t`'s holder already owes the ticket: one commitment per holder,
/// closed only by the ticket's outcome.
fn cubierto(base: &Connection, t: &Trabado) -> Result<bool, Error> {
    let objeto = format!("ticket:{}", t.ticket);
    let abierta: Option<i64> = base
        .query_row(
            "SELECT 1 FROM encargos WHERE para = ?1 AND objeto = ?2 AND cerrada_ts IS NULL LIMIT 1",
            params![t.para, objeto],
            |f| f.get(0),
        )
        .optional()?;
    Ok(abierta.is_some())
}

/// Opens one obligation per uncovered stuck ticket; returns a line per new one.
///
/// `de` is who the PM answers to (the technical role): replies and the
/// escalation both reach it.
pub fn abrir(
    base: &Connection,
    raiz: &Path,
    trabados: &[Trabado],
    de: &str,
    cuando: &str,
) -> Result<Vec<String>, Error> {
    let mut lineas = Vec::new();
    for t in trabados {
        if cubierto(base, t)? {
            continue;
        }
        let texto = format!("[encargo] {}: {}.", t.ticket, t.accion);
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
        if resultado.duplicated {
            continue;
        }
        let objeto = format!("ticket:{}", t.ticket);
        relay_log::encargos::abrir(base, &t.para, &resultado.id, de, cuando, Some(&objeto))?;
        base.execute(
            "UPDATE encargos SET origen = ?3 WHERE para = ?1 AND id = ?2",
            params![t.para, resultado.id, format!("trabado:{}", t.clase)],
        )?;
        lineas.push(format!(
            "{PREFIJO}{} ({}) → {}: {}",
            t.ticket, t.clase, t.para, resultado.id
        ));
    }
    Ok(lineas)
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
