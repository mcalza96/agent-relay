//! `turn-end` pendientes branch: a PM turn closes only on an empty or
//! blocked pending list.
//!
//! After promise/mandate/encargo, with `--to` and `--inbox`, no background
//! task and no closing question, the hook reads the PM's own pending
//! projection and holds the turn while it carries items that are actionable
//! now. An item is actionable when it waits on the PM (`delivered` needs a
//! review, `blocked` needs an answer) and waits on nobody else: no live
//! gate row and no live dev work for its ticket
//! ([`tiene_trabajo`](crate::turn_end::tiene_trabajo)), and no open
//! dependency on the boards. The oldest item comes first, at most five are
//! shown, each with its command.
//!
//! The projection is reused, never recomputed:
//! [`abiertas_de`](crate::pendientes::abiertas_de) is the same read-only
//! projection `relay pendientes --buzon` prints. The cap and the progress
//! rule are the same mechanism as
//! [`por_mandato`](crate::turn_end::por_mandato): the same fingerprint over
//! the list plus [`avance`](crate::turn_end::avance), the same
//! [`TOPE_EMPUJES`](crate::turn_end::TOPE_EMPUJES) counter, the same quiet
//! close past the cap with a `systemMessage` for the owner. Any unreadable
//! store fails open: the turn closes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// How many pending items the block reason shows; the fingerprint still
/// covers the whole actionable list.
const MAX_ITEMS: usize = 5;

/// One delivery waiting on the PM, oldest first, with the command that
/// moves it.
pub(crate) struct Pendiente {
    pub(crate) pid: String,
    pub(crate) ticket: String,
    pub(crate) comando: String,
}

/// The PM's actionable pending items, oldest first.
///
/// Reuses the `pendientes` projection filtered to `para`, keeping only rows
/// that wait on the PM and dropping rows that wait on someone else (a live
/// gate row, live dev work, an open board dependency). Fail-open: any
/// unreadable store yields no items, so the turn closes.
pub(crate) fn accionables(inbox: &Path, para: &str) -> Vec<Pendiente> {
    let gestion = inbox.parent().unwrap_or(inbox).to_path_buf();
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return Vec::new();
    };
    let abiertos = tickets_abiertos(&gestion);
    let mut items: Vec<(String, String, String)> = Vec::new();
    for (abierta, pm) in crate::pendientes::abiertas_de(inbox) {
        if pm != para || abierta.ticket.is_empty() {
            continue;
        }
        let estado = relay_log::consultas::normalizar(&abierta.status);
        if !matches!(estado, "delivered" | "blocked") {
            continue;
        }
        let objeto = format!("ticket:{}", abierta.ticket);
        if crate::turn_end::tiene_trabajo(&base, &gestion, &objeto) {
            continue;
        }
        if deps_abiertas(&gestion, &abierta.ticket, &abiertos) {
            continue;
        }
        let comando = if estado == "delivered" {
            format!("relay dev_worktree revisar {} ok|devuelve", abierta.pid)
        } else {
            format!(
                "relay inbox send {} --from {para} --re {} --to <quien-espera> <qué la desbloquea>",
                inbox.display(),
                abierta.pid,
            )
        };
        items.push((abierta.pid, abierta.ticket, comando));
    }
    let ts = ts_recibos(&base);
    items.sort_by(|a, b| match (ts.get(&a.0), ts.get(&b.0)) {
        (Some(x), Some(y)) => x.cmp(y).then_with(|| a.0.cmp(&b.0)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.0.cmp(&b.0),
    });
    items
        .into_iter()
        .map(|(pid, ticket, comando)| Pendiente {
            pid,
            ticket,
            comando,
        })
        .collect()
}

/// Cap-aware push, same fingerprint/counter as `por_mandato`.
///
/// Returns the push and how many actionable items it carries, so the hook
/// can log `push pendientes:<n>`.
pub(crate) fn por_pendientes(
    inbox: &Path,
    para: &str,
    avance: &str,
    esperando: bool,
) -> Option<(crate::turn_end::Empuje, usize)> {
    use crate::turn_end::{Empuje, TOPE_EMPUJES};
    let items = accionables(inbox, para);
    if items.is_empty() {
        return None;
    }
    let siguiente = crate::mandate::Siguiente {
        next: items
            .iter()
            .map(|i| format!("{} ({})", i.pid, i.ticket))
            .collect(),
        ..Default::default()
    };
    let huella = crate::turn_end::huella(&siguiente, avance, esperando);
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).ok()?;
    let clave = format!("pendientes:{para}");
    let seguidos = relay_log::mandato::empujar(
        &mut base,
        &clave,
        &huella,
        &relay_core::entorno::now_stamp(),
    )
    .ok()?;
    if seguidos <= TOPE_EMPUJES {
        Some((
            Empuje::Seguir(razon_pendientes(para, &items, inbox)),
            items.len(),
        ))
    } else if !esperando && seguidos == TOPE_EMPUJES + 1 {
        Some((
            Empuje::Tope(aviso_pendientes(para, items.len())),
            items.len(),
        ))
    } else {
        None
    }
}

/// Block text: the pending count, the oldest items first with one command
/// each.
fn razon_pendientes(para: &str, items: &[Pendiente], inbox: &Path) -> String {
    let lista: Vec<String> = items
        .iter()
        .take(MAX_ITEMS)
        .map(|i| format!("entrega {} (ticket {}): `{}`", i.pid, i.ticket, i.comando))
        .collect();
    let resto = if items.len() > MAX_ITEMS {
        format!(
            " (and {} more: `relay pendientes --buzon {para}`)",
            items.len() - MAX_ITEMS
        )
    } else {
        String::new()
    };
    format!(
        "turn-end: {para} has {} pending items needing you: {}. Do one now with its command, or answer what blocks it. Inbox: {}.{resto}",
        items.len(),
        lista.join("; "),
        inbox.display(),
    )
}

/// Owner-facing notice when the cap closes a turn with items still pending.
fn aviso_pendientes(para: &str, n: usize) -> String {
    use crate::turn_end::TOPE_EMPUJES;
    format!(
        "turn-end: {para} stopped with {n} pending items after {TOPE_EMPUJES} nudges with no \
         commit or edit in between. Review them (`relay pendientes --buzon {para}`) or clear \
         what blocks each one."
    )
}

/// Delivery timestamps by pedido id (the `recibos` table vote); oldest
/// sorts first, unknown sorts last. Best effort: an unreadable table means
/// pid order.
fn ts_recibos(base: &rusqlite::Connection) -> BTreeMap<String, String> {
    let mut ts = BTreeMap::new();
    let Ok(mut consulta) = base.prepare("SELECT id, ts FROM recibos WHERE sufijo = '.delivery'")
    else {
        return ts;
    };
    let Ok(filas) = consulta.query_map([], |fila| {
        Ok((fila.get::<_, String>(0)?, fila.get::<_, String>(1)?))
    }) else {
        return ts;
    };
    for fila in filas.filter_map(|r| r.ok()) {
        ts.insert(fila.0, fila.1);
    }
    ts
}

/// Open tickets over every epic board, by ticket name.
fn tickets_abiertos(gestion: &Path) -> BTreeSet<String> {
    let mut abiertos = BTreeSet::new();
    let Ok(epicas) = std::fs::read_dir(gestion) else {
        return abiertos;
    };
    for epica in epicas.filter_map(|e| e.ok()) {
        if !epica.file_name().to_string_lossy().starts_with("epic-") {
            continue;
        }
        let texto = std::fs::read_to_string(epica.path().join("STATUS.md")).unwrap_or_default();
        for linea in texto.lines().filter(|l| l.starts_with("| ")) {
            let celdas: Vec<&str> = linea.split('|').map(str::trim).collect();
            let (Some(ticket), Some(estado)) = (celdas.get(1), celdas.get(4)) else {
                continue;
            };
            let ticket = ticket.split_whitespace().next().unwrap_or("");
            if !es_ticket(ticket) {
                continue;
            }
            if !["closed", "dropped", "deferred"]
                .iter()
                .any(|f| estado.to_lowercase().starts_with(f))
            {
                abiertos.insert(ticket.to_string());
            }
        }
    }
    abiertos
}

/// Whether `ticket` waits on another open ticket named in its Depends cell.
fn deps_abiertas(gestion: &Path, ticket: &str, abiertos: &BTreeSet<String>) -> bool {
    let Ok(epicas) = std::fs::read_dir(gestion) else {
        return false;
    };
    for epica in epicas.filter_map(|e| e.ok()) {
        if !epica.file_name().to_string_lossy().starts_with("epic-") {
            continue;
        }
        let texto = std::fs::read_to_string(epica.path().join("STATUS.md")).unwrap_or_default();
        for linea in texto.lines().filter(|l| l.starts_with("| ")) {
            let celdas: Vec<&str> = linea.split('|').map(str::trim).collect();
            let (Some(nombre), Some(deps)) = (celdas.get(1), celdas.get(3)) else {
                continue;
            };
            if nombre.split_whitespace().next().unwrap_or("") != ticket {
                continue;
            }
            return deps
                .split([',', ';'])
                .flat_map(|parte| parte.split_whitespace())
                .map(|t| t.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-'))
                .filter(|t| es_ticket(t))
                .any(|t| t != ticket && abiertos.contains(t));
        }
    }
    false
}

/// A board ticket name: uppercase start with a dash, like the mandate scope.
fn es_ticket(token: &str) -> bool {
    token.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && token.contains('-')
}
