//! Object feed for commitments and alarms (CONS-MAQUINA R3).
//!
//! `movimiento` and `repo_de_pr` used to read `recibo.escrito` events, which
//! `registrar_recibo` no longer emits. This module is their single reader of
//! the typed domain events that replace them: one pass over the events after
//! a watermark, with each event's object identity (`pr`, `head`, `repo`) and
//! legacy status derived from its own payload. The repo comes from the
//! pedido's receipt row, the only place that still records it — typed events
//! never carry one.

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::Error;

/// Typed domain events: the only types the object feed reads. The dead
/// `recibo.escrito`, the gate facts and the check heartbeat never name a
/// pedido object.
const TIPOS: &[&str] = &[
    "Lanzado",
    "Arrancado",
    "Entregado",
    "ARevision",
    "PrAbierta",
    "Firmada",
    "Approved",
    "EncoladaMerge",
    "Mergeada",
    "Cerrado",
    "Detenido",
    "Caido",
    "Devuelto",
    "Descartado",
    "Reintentado",
    "DevolucionAnulada",
    "CierreHistorico",
    "GateTerminado",
];

/// `IN` list for the typed domain events above.
fn lista_tipos() -> String {
    TIPOS
        .iter()
        .map(|t| format!("'{t}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// One typed domain event of a pedido with its object identity: the feed
/// `compromiso::movimiento` and `alarmas::repo_de_pr` share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hecho {
    /// `eventos.id`: the commitment watermark moves here on progress.
    pub evento: i64,
    /// The pedido the event belongs to.
    pub pedido: String,
    /// Legacy status the event lands (`delivered`, `closed`, ...): the
    /// receipt vocabulary commitments and alarms speak.
    pub status: String,
    /// PR number as text, when the pedido names one.
    pub pr: Option<String>,
    /// `head` the event registers, when it carries one.
    pub head: Option<String>,
    /// `pr_repo` from the pedido's receipt row (typed events never carry it).
    pub pr_repo: Option<String>,
    /// Legacy status of the pedido at the watermark (`None`: born after it).
    pub previo: Option<String>,
}

/// Legacy status the event lands, from its own variant: the same vocabulary
/// `proyectar_recibo::estado_legacy` gives the resulting state, so the
/// commitment notes read exactly like the old receipt ones. `GateTerminado`
/// keeps the queue on green (`integrado`) and returns the order on red
/// (`superseded`, the state its transition lands).
fn estado_de(tipo: &str, datos: &Value) -> Option<&'static str> {
    match tipo {
        "Lanzado" => Some("encolado"),
        "Arrancado" => Some("lanzado"),
        "Entregado" => Some("delivered"),
        "ARevision" => Some("verified"),
        "PrAbierta" => Some("registrado"),
        "Firmada" | "Approved" => Some("firmado"),
        "EncoladaMerge" => Some("integrado"),
        "Mergeada" => Some("mergeado"),
        "Cerrado" => Some("closed"),
        "Detenido" => Some("bloqueado"),
        "Caido" => Some("sin_entrega"),
        "Devuelto" => Some("superseded"),
        "Descartado" => Some("descartado"),
        "Reintentado" => Some("encolado"),
        "DevolucionAnulada" => Some("registrado"),
        "CierreHistorico" => match datos.get("CierreHistorico")?.get("estado")?.as_str()? {
            "Cerrado" => Some("closed"),
            "Devuelto" => Some("superseded"),
            "Descartado" => Some("descartado"),
            _ => None,
        },
        "GateTerminado" => {
            let verde = datos.get("GateTerminado")?.get("verde")?.as_bool()?;
            Some(if verde { "integrado" } else { "superseded" })
        }
        _ => None,
    }
}

/// `head` the event registers, from its own payload (`Entregado`,
/// `PrAbierta`, `Approved` (and the legacy `Firmada`) and `GateTerminado` carry one; a launch base or a
/// review tree is not a registered head).
fn head_de(tipo: &str, datos: &Value) -> Option<String> {
    datos
        .get(tipo)?
        .get("head")
        .and_then(Value::as_str)
        .filter(|h| !h.is_empty())
        .map(str::to_string)
}

/// Last `head` a `tipo` event registered for `pedido`, if any: the PR head
/// (`PrAbierta`) or the delivered commit (`Entregado`) a receipt lost when
/// its rework replaced the row (DEVOLUCION-ANULADA restores them).
pub fn ultimo_head(base: &Connection, pedido: &str, tipo: &str) -> Result<Option<String>, Error> {
    let datos: Option<String> = base
        .query_row(
            "SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = ?2 ORDER BY id DESC LIMIT 1",
            [pedido, tipo],
            |f| f.get(0),
        )
        .optional()?;
    Ok(datos
        .and_then(|d: String| serde_json::from_str::<Value>(&d).ok())
        .and_then(|v| head_de(tipo, &v)))
}

/// `?, ?, …` placeholders for an `IN` list of `n` values.
fn marcas(n: usize) -> String {
    (0..n).map(|_| "?").collect::<Vec<_>>().join(",")
}

/// Typed domain events after `desde`, oldest first, with each event's object
/// identity. `pr` comes from the event itself (`PrAbierta` carries it, also
/// visible in the generated `pr` column) or from the pedido's other typed
/// events and receipt row; `pr_repo` always comes from the receipt row; the
/// status is the legacy status the variant lands (see [`estado_de`]).
/// Closed-over history (`recibo.escrito`) is never read: every field here is
/// a recorded typed fact or the live receipt payload.
pub fn hechos(base: &Connection, desde: i64) -> Result<Vec<Hecho>, Error> {
    let lista = lista_tipos();
    let mut filas = base.prepare(&format!(
        "SELECT id, pedido, tipo, datos, CAST(pr AS TEXT) FROM eventos
          WHERE id > ?1 AND tipo IN ({lista}) ORDER BY id"
    ))?;
    let crudas = filas
        .query_map([desde], |f| {
            Ok((
                f.get::<_, i64>(0)?,
                f.get::<_, String>(1)?,
                f.get::<_, String>(2)?,
                f.get::<_, String>(3)?,
                f.get::<_, Option<String>>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if crudas.is_empty() {
        return Ok(Vec::new());
    }
    let mut pedidos: Vec<String> = crudas.iter().map(|(_, p, _, _, _)| p.clone()).collect();
    pedidos.sort();
    pedidos.dedup();

    // One PR per pedido for life: the last `PrAbierta` names it, before or
    // after the watermark.
    let mut pr_por_pedido: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    {
        let sql = format!(
            "SELECT pedido, CAST(pr AS TEXT) FROM eventos
              WHERE tipo = 'PrAbierta' AND pr IS NOT NULL AND pedido IN ({}) ORDER BY id",
            marcas(pedidos.len())
        );
        let mut consulta = base.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> =
            pedidos.iter().map(|p| p as &dyn rusqlite::ToSql).collect();
        let filas = consulta.query_map(params.as_slice(), |f| {
            Ok((f.get::<_, String>(0)?, f.get::<_, String>(1)?))
        })?;
        for fila in filas {
            let (pedido, pr) = fila?;
            pr_por_pedido.insert(pedido, pr);
        }
    }

    // Receipt payload per pedido: the repo (typed events never carry one)
    // and the PR fallback for a pedido whose PR never opened as an event.
    let mut repo_por_pedido: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut pr_fila: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    {
        let sql = format!(
            "SELECT id, CAST(json_extract(datos, '$.pr') AS TEXT), json_extract(datos, '$.pr_repo')
              FROM recibos WHERE id IN ({})",
            marcas(pedidos.len())
        );
        let mut consulta = base.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> =
            pedidos.iter().map(|p| p as &dyn rusqlite::ToSql).collect();
        let filas = consulta.query_map(params.as_slice(), |f| {
            Ok((
                f.get::<_, String>(0)?,
                f.get::<_, Option<String>>(1)?,
                f.get::<_, Option<String>>(2)?,
            ))
        })?;
        for fila in filas {
            let (id, pr, repo): (String, Option<String>, Option<String>) = fila?;
            if let Some(pr) = pr.filter(|p| !p.is_empty() && p != "0") {
                pr_fila.insert(id.clone(), pr);
            }
            if let Some(repo) = repo.filter(|r| !r.is_empty()) {
                repo_por_pedido.insert(id, repo);
            }
        }
    }

    // Ticket -> PR attribution: a retry pedido's delivery events name no
    // PR (delivery documents never carry it), so its `Entregado` at a new
    // head stayed invisible to a `pr:` commitment until `registrar-pr`
    // named the PR (#1673, ALARMA-ROJO-CIERRA). When every pedido of the
    // ticket that ever named a PR agrees on one number, attribute it; a
    // ticket whose retries named several PRs stays unattributed.
    let mut prefijos: Vec<String> = pedidos
        .iter()
        .map(|p| p.split("--").next().unwrap_or(p.as_str()).to_string())
        .collect();
    prefijos.sort();
    prefijos.dedup();
    let mut por_ticket: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    if !prefijos.is_empty() {
        let marcas_pref = marcas(prefijos.len());
        let params_pref: Vec<&dyn rusqlite::ToSql> =
            prefijos.iter().map(|p| p as &dyn rusqlite::ToSql).collect();
        let mut vistos: std::collections::HashMap<String, std::collections::BTreeSet<String>> =
            std::collections::HashMap::new();
        let mut anotar = |pedido: &str, pr: String| {
            let ticket = pedido.split("--").next().unwrap_or(pedido);
            vistos.entry(ticket.to_string()).or_default().insert(pr);
        };
        {
            let sql = format!(
                "SELECT pedido, CAST(pr AS TEXT) FROM eventos \
                 WHERE tipo = 'PrAbierta' AND pr IS NOT NULL \
                   AND instr(pedido, '--') > 1 \
                   AND substr(pedido, 1, instr(pedido, '--') - 1) IN ({marcas_pref})"
            );
            let mut consulta = base.prepare(&sql)?;
            let filas = consulta.query_map(params_pref.as_slice(), |f| {
                Ok((f.get::<_, String>(0)?, f.get::<_, String>(1)?))
            })?;
            for fila in filas {
                let (pedido, pr) = fila?;
                anotar(&pedido, pr);
            }
        }
        {
            let sql = format!(
                "SELECT id, CAST(json_extract(datos, '$.pr') AS TEXT) FROM recibos \
                 WHERE json_extract(datos, '$.pr') IS NOT NULL \
                   AND CAST(json_extract(datos, '$.pr') AS TEXT) NOT IN ('', '0') \
                   AND instr(id, '--') > 1 \
                   AND substr(id, 1, instr(id, '--') - 1) IN ({marcas_pref})"
            );
            let mut consulta = base.prepare(&sql)?;
            let filas = consulta.query_map(params_pref.as_slice(), |f| {
                Ok((f.get::<_, String>(0)?, f.get::<_, String>(1)?))
            })?;
            for fila in filas {
                let (pedido, pr) = fila?;
                anotar(&pedido, pr);
            }
        }
        for (ticket, prs) in vistos {
            if prs.len() == 1 {
                if let Some(pr) = prs.into_iter().next() {
                    por_ticket.insert(ticket, pr);
                }
            }
        }
    }

    // Legacy status at the watermark per pedido: the last typed event at or
    // below it (`None`: the pedido is born after the watermark).
    let mut previo_por_pedido: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    {
        let sql = format!(
            "SELECT pedido, tipo, datos FROM eventos
              WHERE id <= ?1 AND tipo IN ({lista}) AND pedido IN ({}) ORDER BY id",
            marcas(pedidos.len())
        );
        let mut consulta = base.prepare(&sql)?;
        let mut params: Vec<&dyn rusqlite::ToSql> = vec![&desde];
        params.extend(pedidos.iter().map(|p| p as &dyn rusqlite::ToSql));
        let filas = consulta.query_map(params.as_slice(), |f| {
            Ok((
                f.get::<_, String>(0)?,
                f.get::<_, String>(1)?,
                f.get::<_, String>(2)?,
            ))
        })?;
        for fila in filas {
            let (pedido, tipo, texto): (String, String, String) = fila?;
            let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
                motivo: e.to_string(),
            })?;
            if let Some(status) = estado_de(&tipo, &datos) {
                previo_por_pedido.insert(pedido, status.to_string());
            }
        }
    }

    let mut out = Vec::with_capacity(crudas.len());
    for (id, pedido, tipo, texto, pr_evento) in crudas {
        let datos: Value = serde_json::from_str(&texto).map_err(|e| Error::Json {
            motivo: e.to_string(),
        })?;
        let Some(status) = estado_de(&tipo, &datos) else {
            continue;
        };
        let pr = pr_evento
            .or_else(|| pr_por_pedido.get(&pedido).cloned())
            .or_else(|| pr_fila.get(&pedido).cloned())
            .or_else(|| {
                por_ticket
                    .get(pedido.split("--").next().unwrap_or(&pedido))
                    .cloned()
            });
        out.push(Hecho {
            evento: id,
            previo: previo_por_pedido.get(&pedido).cloned(),
            pedido: pedido.clone(),
            status: status.to_string(),
            pr,
            head: head_de(&tipo, &datos),
            pr_repo: repo_por_pedido.get(&pedido).cloned(),
        });
    }
    Ok(out)
}

/// Last `head` registered for PR `n` in the typed events, if any: the
/// opening-head lookup for a legacy `pr:N` object, and the repo-agnostic
/// half of the alarm's object naming.
pub fn cabeza_pr(base: &Connection, n: &str) -> Result<Option<String>, Error> {
    let mut ultimo = None;
    for hecho in hechos(base, 0)? {
        if hecho.pr.as_deref() == Some(n) {
            if let Some(head) = hecho.head {
                ultimo = Some(head);
            }
        }
    }
    Ok(ultimo)
}

/// Last `pr_repo` recorded for PR `n` in the typed object feed, if any.
pub fn repo_pr(base: &Connection, n: &str) -> Result<Option<String>, Error> {
    let mut ultimo = None;
    for hecho in hechos(base, 0)? {
        if hecho.pr.as_deref() == Some(n) {
            if let Some(repo) = hecho.pr_repo.filter(|r| !r.is_empty()) {
                ultimo = Some(repo);
            }
        }
    }
    Ok(ultimo)
}
