//! One PR per request, inherited by every retry (RUST-62, I1).
//!
//! Pure decision half of `scripts/worktree/register.py`,
//! `scripts/worktree/open_pr.py` and `scripts/worktree/engine_register.py`.
//! The PR belongs to the `Pedido`, not the attempt: `registrar-pr` reuses
//! `pedido.pr` when it exists. `git` and `gh` stay caller-side (the Python
//! bridge gathers, like `relay-git::arbol`): every function here decides
//! over the inputs it receives, with the exact Spanish wording of the
//! Python rule it ports.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Statuses that never deliver again (`core.records.FINAL`).
pub const FINAL: [&str; 4] = ["discarded", "superseded", "dropped", "closed"];
/// A live launch with no receipt yet counts as alive (`SIN_ENTREGA` + `None`).
const SIN_ENTREGA: [&str; 3] = ["discarded", "superseded", "dropped"];
/// Statuses whose PR is retired for good: a returned round (`superseded`)
/// keeps the ticket's PR; these never do.
const RETIRED: [&str; 3] = ["discarded", "dropped", "closed"];
/// `register.MOTIVO_SHA_REVISADO`.
pub const MOTIVO_SHA_REVISADO: &str = "el SHA revisado no corresponde al head real del PR";
/// `register.REGLA_REINTENTABLE`.
pub const REGLA_REINTENTABLE: &str = "registrar";

/// A JSON `null` reads as an empty string: one receipt in flight (no branch yet)
/// must not void the whole receipt list.
fn null_as_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// Minimal receipt view: what the retry decisions read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recibo {
    /// Request id.
    #[serde(default, deserialize_with = "null_as_empty")]
    pub id: String,
    /// Ticket, when the receipt carries it.
    #[serde(default)]
    pub ticket: Option<String>,
    /// Branch of the attempt.
    #[serde(default, deserialize_with = "null_as_empty")]
    pub rama: String,
    /// Receipt status.
    #[serde(default)]
    pub estado: Option<String>,
    /// Delivered head (`commit` in the receipt file): the retry base when set.
    #[serde(default)]
    pub sha: Option<String>,
    /// Registered PR, when the attempt already registered.
    #[serde(default)]
    pub pr: Option<u64>,
    /// Registered PR branch.
    #[serde(default)]
    pub pr_rama: Option<String>,
    /// Open PR noted before registering (`RETRY-PR-UNICA`).
    #[serde(default)]
    pub pr_abierta: Option<u64>,
    /// Its branch.
    #[serde(default)]
    pub pr_abierta_rama: Option<String>,
}

/// A launch record: the only source that survives a receipt without ticket.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lanzamiento {
    /// Request id.
    #[serde(default)]
    pub id: String,
    /// Ticket of the launch.
    #[serde(default)]
    pub ticket: Option<String>,
    /// Branch of the launch.
    #[serde(default)]
    pub rama: Option<String>,
}

/// An open pull in the listing the forge already returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullLista {
    /// PR number.
    pub numero: u64,
    /// Head branch.
    pub rama: String,
    /// Head sha.
    pub cabeza: String,
}

/// Ticket of the receipt, or of its launch when the receipt lacks it.
///
/// `UNA-PR-POR-PEDIDO-RETRY`: the launch log resolves the ticket even for
/// receipts written before the launcher carried it.
#[must_use]
pub fn ticket_de(
    recibo_ticket: Option<&str>,
    por_id: &std::collections::BTreeMap<String, String>,
    pid: &str,
) -> Option<String> {
    recibo_ticket
        .map(str::to_string)
        .or_else(|| por_id.get(pid).cloned())
}

/// `(branch, pr)` of the live PR of the ticket (port of `rama_de_pr`).
///
/// Receipts and the launch log are the only sources. A receipt older than
/// the ticket field resolves through its id; a retired receipt never counts
/// and a returned round keeps the ticket's PR, newest receipt first.
#[must_use]
pub fn rama_de_recibos(
    recibos: &[Recibo],
    por_id: &std::collections::BTreeMap<String, String>,
    ticket: &str,
) -> Option<(String, u64)> {
    // Newest first by id: `deliveries` already sorts by id, but the motor's
    // pass list is path-sorted and leaves archived receipts last.
    let mut orden: Vec<&Recibo> = recibos.iter().collect();
    orden.sort_by(|a, b| b.id.cmp(&a.id));
    orden.into_iter().find_map(|datos| {
        if ticket_de(datos.ticket.as_deref(), por_id, &datos.id).as_deref() != Some(ticket) {
            return None;
        }
        if datos
            .estado
            .as_deref()
            .is_some_and(|e| RETIRED.contains(&relay_log::consultas::normalizar(e)))
        {
            return None;
        }
        let pr = datos.pr.or(datos.pr_abierta)?;
        let rama = datos
            .pr_rama
            .clone()
            .or_else(|| datos.pr_abierta_rama.clone())
            .unwrap_or_else(|| datos.rama.clone());
        if rama.is_empty() {
            return None;
        }
        Some((rama, pr))
    })
}

/// Previous head a retry without a PR continues (PM-MECHANICAL-BY-CODE 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Previa {
    /// Delivered SHA, else the tip of the attempt's branch.
    pub base: String,
    /// Attempt it belongs to (names the conflict notice).
    pub intento: String,
    /// Its branch (resolves the tip caller-side when undelivered).
    pub rama: String,
}

/// Latest attempt head of `ticket` excluding `pid`, newest launch first.
///
/// The delivered SHA wins; without delivery the caller resolves `rama`
/// through `cabezas` (git stays caller-side). Receipts older than the ticket
/// field resolve through `por_id`, like `rama_de_recibos`. Attempts whose
/// receipt is terminal (`FINAL`: discarded, superseded, dropped, closed)
/// never seed a retry: their work was deliberately retired. `None` when no
/// attempt leaves a resolvable head, and the launch starts from main.
#[must_use]
pub fn previa_sin_pr(
    recibos: &[Recibo],
    por_id: &std::collections::BTreeMap<String, String>,
    ticket: &str,
    pid: &str,
    lanzamientos: &[Lanzamiento],
    cabezas: &std::collections::BTreeMap<String, String>,
) -> Option<Previa> {
    let por_recibo: std::collections::BTreeMap<&str, &Recibo> =
        recibos.iter().map(|d| (d.id.as_str(), d)).collect();
    lanzamientos.iter().rev().find_map(|e| {
        if e.id == pid || e.id.is_empty() {
            return None;
        }
        if ticket_de(e.ticket.as_deref(), por_id, &e.id).as_deref() != Some(ticket) {
            return None;
        }
        let rec = por_recibo.get(e.id.as_str());
        if rec.is_some_and(|r| {
            r.estado
                .as_deref()
                .is_some_and(|s| FINAL.contains(&relay_log::consultas::normalizar(s)))
        }) {
            return None;
        }
        let rama = rec
            .map(|r| r.rama.clone())
            .filter(|r| !r.is_empty())
            .or_else(|| e.rama.clone())
            .unwrap_or_default();
        let sha = rec.and_then(|r| r.sha.clone()).filter(|s| !s.is_empty());
        if let Some(base) = sha {
            return Some(Previa {
                base,
                intento: e.id.clone(),
                rama,
            });
        }
        cabezas
            .get(&rama)
            .filter(|s| !s.is_empty())
            .map(|tip| Previa {
                base: tip.clone(),
                intento: e.id.clone(),
                rama,
            })
    })
}

/// Someone else's open PR sharing the ticket or the head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ajena {
    /// PR number.
    pub numero: u64,
    /// Head branch.
    pub rama: String,
    /// Request owning that branch, if any.
    #[serde(default)]
    pub pedido: Option<String>,
    /// Its receipt status (`None` counts as alive); `Some("_ILEGIBLE")` fails closed.
    #[serde(default)]
    pub estado: Option<String>,
}

/// Other open PRs of the ticket or with this head (port of `otras_del_ticket`).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn otras_ajenas(
    lanzamientos: &[Lanzamiento],
    recibos: &[Recibo],
    por_id: &std::collections::BTreeMap<String, String>,
    pid: &str,
    ticket: &str,
    rama_propia: Option<&str>,
    sha: &str,
    pulls: &[PullLista],
    ilegibles: &[String],
) -> Vec<Ajena> {
    let por_recibo: std::collections::BTreeMap<&str, &Recibo> =
        recibos.iter().map(|d| (d.id.as_str(), d)).collect();
    let propios = por_recibo.get(pid);
    let rama_propia = rama_propia
        .map(str::to_string)
        .or_else(|| {
            lanzamientos
                .iter()
                .find(|e| e.id == pid)
                .and_then(|e| e.rama.clone())
        })
        .or_else(|| propios.and_then(|d| (!d.rama.is_empty()).then(|| d.rama.clone())));
    let mut por_rama: std::collections::BTreeMap<String, (String, Option<String>)> =
        std::collections::BTreeMap::new();
    for datos in lanzamientos {
        if datos.id == pid || datos.rama.as_deref().unwrap_or("").is_empty() {
            continue;
        }
        let suyo = datos.ticket.as_deref() == Some(ticket)
            || ticket_de(None, por_id, &datos.id).as_deref() == Some(ticket);
        if !suyo {
            continue;
        }
        let estado = if ilegibles.contains(&datos.id) {
            Some("_ILEGIBLE".to_string())
        } else {
            por_recibo
                .get(datos.id.as_str())
                .and_then(|d| d.estado.clone())
        };
        por_rama.insert(
            datos.rama.clone().unwrap_or_default(),
            (datos.id.clone(), estado),
        );
    }
    for datos in recibos {
        if datos.id == pid
            || lanzamientos.iter().any(|e| e.id == datos.id)
            || datos.rama.is_empty()
            || datos.ticket.as_deref() != Some(ticket)
        {
            continue;
        }
        let estado = if ilegibles.contains(&datos.id) {
            Some("_ILEGIBLE".to_string())
        } else {
            datos.estado.clone()
        };
        por_rama.insert(datos.rama.clone(), (datos.id.clone(), estado));
    }
    let mut encontradas = Vec::new();
    for pr in pulls {
        if rama_propia.as_deref() == Some(pr.rama.as_str()) {
            continue;
        }
        let (pedido, estado) = por_rama
            .get(&pr.rama)
            .cloned()
            .map(|(p, e)| (Some(p), e))
            .unwrap_or((None, None));
        if pedido.is_none() && pr.cabeza != sha {
            continue;
        }
        encontradas.push(Ajena {
            numero: pr.numero,
            rama: pr.rama.clone(),
            pedido,
            estado,
        });
    }
    encontradas
}

/// What `exigir_unica` decides per foreign PR: the superseded attempt is
/// marked, never closed here (`PR-UNICA-POR-CABEZA`, FUENTE-UNICA-S6: the
/// single closer is `Registrar::cerrar_superseded`, by world transition).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionAjenas {
    /// Mark the attempt's receipt `superseded` in favor of the new order.
    Supersede {
        /// PR the mark retires (read back from the receipt when closing).
        pr: u64,
        /// Attempt it belonged to.
        pedido: String,
    },
}

/// Superseded (`Supersede`) or rejected: the exact Python wording, byte-for-byte.
pub fn exigir_unica(
    ajenas: &[Ajena],
    ticket: &str,
    sha: &str,
    propia: Option<u64>,
) -> Result<Vec<DecisionAjenas>, String> {
    let mut cierres = Vec::new();
    for ajena in ajenas {
        if Some(ajena.numero) == propia {
            continue;
        }
        if ajena.estado.as_deref() == Some("_ILEGIBLE") {
            let pedido = ajena.pedido.clone().unwrap_or_default();
            return Err(format!(
                "no se pudo leer el estado del pedido {pedido} del ticket {ticket}; \
                 no se cierra ni se abre otra PR"
            ));
        }
        if let Some(pedido) = ajena.pedido.clone() {
            if ajena
                .estado
                .as_deref()
                .is_some_and(|e| SIN_ENTREGA.contains(&relay_log::consultas::normalizar(e)))
            {
                cierres.push(DecisionAjenas::Supersede {
                    pr: ajena.numero,
                    pedido,
                });
                continue;
            }
            return Err(format!(
                "el ticket {ticket} ya tiene la PR #{} abierta por el pedido {pedido}, \
                 que sigue vivo; descarta uno de los dos pedidos; no se abre otra PR",
                ajena.numero
            ));
        }
        return Err(format!(
            "la PR #{} ya tiene la cabeza {sha}; ciérrala o registra esa; no se abre otra PR",
            ajena.numero
        ));
    }
    Ok(cierres)
}

/// Reasons the motor resolves alone: they never wake the PM before the cap.
///
/// `AVISO-MOTOR-UNA-VEZ`: the reviewed SHA of `registrar` heals with relocate
/// plus re-register; the reason stays in the receipt.
#[must_use]
pub fn es_reintentable(regla: &str, motivo: &str) -> bool {
    regla == REGLA_REINTENTABLE && motivo.starts_with(MOTIVO_SHA_REVISADO)
}

pub mod validacion;
