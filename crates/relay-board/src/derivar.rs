//! Pure board derivation: the row state from receipts and `origin/main`.
//!
//! Ports `board/status.py::estado_derivado` (with `MOTIVOS`, `DERIVADOS`,
//! `MANUALES`, `_pedido_posterior` and `_fecha_iso`) and `deriva_returned`
//! from `core/records.py`. No IO here and no `std::env`: the caller gathers
//! the receipts, the launch records with their liveness, and the `en_main`
//! verdicts (through the `relay-git` `Git` trait outside), then calls
//! [`derivar`]. The `returned` check reuses
//! [`relay_request::revisar::deriva_returned`]; the `en_main` short-circuit
//! stays here, like the Python `deriva_returned(recibo, en_main)`.
#![forbid(unsafe_code)]

use relay_core::names::board_state_of;

/// States the derivation writes (`status.DERIVADOS`).
pub const DERIVADOS: [&str; 4] = ["pending", "in progress", "reported", "closed"];
/// Hand-written states (`status.MANUALES`); `returned` also derives.
pub const MANUALES: [&str; 3] = ["deferred", "dropped", "returned"];

/// Why each derived state holds (`status.MOTIVOS`).
pub const MOTIVOS: [(&str, &str); 5] = [
    ("closed", "entrega en origin/main"),
    ("reported", "PR registrada abierta en el recibo"),
    ("returned", "revisión devuelta del recibo vigente"),
    ("in progress", "pedido vivo o entrega sin integrar"),
    ("pending", "sin pedido vivo ni entrega en main"),
];

/// The motive for a derived state, or `""` for manual/unknown states.
///
/// Callers reporting `closed` prefer the forge reason (`pr_close.razon`)
/// when there is one, like `status._diferencias`.
#[must_use]
pub fn motivo_para(derivado: &str) -> &str {
    MOTIVOS
        .iter()
        .find(|(estado, _)| *estado == derivado)
        .map_or("", |(_, motivo)| *motivo)
}

/// A delivery receipt with its precomputed `en_main` verdict.
///
/// `datos` is the raw receipt; only `id`, `revision` and `pr` are read here.
/// `en_main` comes from the caller (closed receipt, `commit`/`integrado`
/// ancestor of main, or an empty merge), like `status.en_main`.
#[derive(Debug, Clone)]
pub struct Entrega {
    /// Request id (`entregas_de` key).
    pub id: String,
    /// The receipt itself.
    pub datos: serde_json::Value,
    /// Whether the delivery is already in `origin/main`.
    pub en_main: bool,
}

/// A launch record with its precomputed liveness (`records.vivo` outside).
#[derive(Debug, Clone)]
pub struct Lanzamiento {
    /// Request id.
    pub id: String,
    /// Owning ticket.
    pub ticket: String,
    /// The launch `ts` (`AAAA-MM-DD…`), or `""` without one.
    pub ts: String,
    /// Whether the launch is still alive.
    pub vivo: bool,
}

/// Same, over plain text (the regex only checks the shape, not the range).
fn fecha_iso_texto(texto: &str) -> Option<String> {
    let t = texto.trim();
    let fecha = t.get(..10)?;
    if fecha.len() != 10 {
        return None;
    }
    let b = fecha.as_bytes();
    let es_dig = |c: u8| c.is_ascii_digit();
    if !(es_dig(b[0])
        && es_dig(b[1])
        && es_dig(b[2])
        && es_dig(b[3])
        && b[4] == b'-'
        && es_dig(b[5])
        && es_dig(b[6])
        && b[7] == b'-'
        && es_dig(b[8])
        && es_dig(b[9]))
    {
        return None;
    }
    if t.as_bytes().get(10).is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(fecha.to_string())
}

/// A `returned FECHA` mark in the cell (`FECHA_MARCA_RE`, case-sensitive).
fn fecha_marca(celda: &str) -> Option<String> {
    let b = celda.as_bytes();
    let marca = b"returned";
    let mut i = 0;
    while i + marca.len() <= b.len() {
        if &b[i..i + marca.len()] == marca
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
        {
            let mut j = i + marca.len();
            if j < b.len() && b[j].is_ascii_whitespace() {
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some(fecha) = celda.get(j..j + 10) {
                    let resto = &celda[j..];
                    if fecha_iso_texto(fecha).is_some()
                        && resto[10..]
                            .chars()
                            .next()
                            .is_none_or(|c| !c.is_ascii_digit())
                    {
                        return Some(fecha.to_string());
                    }
                }
            }
        }
        i += 1;
    }
    None
}

/// Whether a launch of the ticket ran after the cell's `returned FECHA`.
///
/// Without a comparable date in the cell or the launch there is no evidence
/// here: the delivery in main still wins on its own (`status._pedido_posterior`).
#[must_use]
pub fn pedido_posterior(celda: &str, ticket: &str, lanzamientos: &[Lanzamiento]) -> bool {
    let Some(marca) = fecha_marca(celda) else {
        return false;
    };
    lanzamientos
        .iter()
        .any(|l| l.ticket == ticket && fecha_iso_texto(l.ts.trim()).is_some_and(|f| f > marca))
}

fn texto_opt(v: Option<&serde_json::Value>) -> &str {
    v.and_then(|v| v.as_str()).unwrap_or_default()
}

/// Whether the receipt's `devuelve` review derives `returned`.
///
/// Reuses `relay_request::revisar::deriva_returned` (`veredicto == devuelve`
/// and bound to the delivered commit); the `en_main` veto is the Python
/// `deriva_returned(recibo, en_main)` first argument.
#[must_use]
pub fn deriva_returned(recibo: &serde_json::Value, en_main: bool) -> bool {
    if en_main {
        return false;
    }
    let revision = recibo.get("revision").and_then(|v| v.as_object()).map(|r| {
        relay_request::revisar::Revision {
            veredicto: texto_opt(r.get("veredicto")).to_string(),
            commit: r.get("commit").and_then(|v| v.as_str()).map(str::to_string),
            motivo: texto_opt(r.get("motivo")).to_string(),
        }
    });
    relay_request::revisar::deriva_returned(&relay_request::revisar::Recibo {
        id: texto_opt(recibo.get("id")).to_string(),
        commit: recibo
            .get("commit")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        revision,
    })
}

/// Whether the receipt decides the row: a discarded or superseded attempt
/// never does; a `closed` receipt is the integration itself and stays.
#[must_use]
pub fn decides_row(entrega: &Entrega) -> bool {
    let status = entrega
        .datos
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    !relay_log::consultas::es_final(status) || relay_log::consultas::normalizar(status) == "closed"
}

/// Whether the receipt records an integrated attempt: the `mergeado`
/// status a `Mergeada` event projects, or an imported `merged_at`. A squash
/// merge leaves the PR head out of main, so `en_main` alone misses it.
fn merged(entrega: &Entrega) -> bool {
    let status = entrega
        .datos
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    matches!(
        relay_log::consultas::normalizar(status),
        "mergeado" | "mergeada" | "integrado"
    ) || entrega.datos.get("merged_at").is_some_and(|v| !v.is_null())
}

/// The single state computation, from receipts and `origin/main`.
///
/// Mirrors `status.estado_derivado` decision order: sticky `deferred` /
/// `dropped`; `returned` unless a merge in main or a posterior launch wins;
/// live launches beat deliveries; the last deciding delivery decides
/// (`returned`, squash-close, `in progress` without PR, `reported` with PR,
/// `closed` when the deliveries cover the declared `## Partes`); forge PR
/// closes; migration grace for written `closed`/`reported` without any
/// receipt or live launch; else `pending`. Returns `(derivado, motivo)`.
///
/// A fallen attempt does not decide when the other deciding attempts
/// include an integrated one and cover the declared parts, and it never
/// counts as one of those parts.
///
/// FUENTE-UNICA-S6: no `Cierra:`-trailer input (the mechanism is dead).
#[must_use]
pub fn derivar(
    ticket: &str,
    celda: &str,
    entregas: &[Entrega],
    lanzamientos: &[Lanzamiento],
    partes_len: usize,
    pr_closed: bool,
) -> (String, String) {
    let escrito = board_state_of(celda).unwrap_or_default();
    if escrito == "deferred" || escrito == "dropped" {
        return (escrito.to_string(), String::new());
    }
    if escrito == "returned"
        && !entregas.iter().any(|e| e.en_main)
        && !pedido_posterior(celda, ticket, lanzamientos)
    {
        let motivo = motivo_para("returned").to_string();
        return ("returned".to_string(), motivo);
    }
    let ids: std::collections::BTreeSet<&str> = entregas.iter().map(|e| e.id.as_str()).collect();
    let vivos: Vec<&Lanzamiento> = lanzamientos
        .iter()
        .filter(|l| l.ticket == ticket && !ids.contains(l.id.as_str()) && l.vivo)
        .collect();
    if !vivos.is_empty() {
        let motivo = motivo_para("in progress").to_string();
        return ("in progress".to_string(), motivo);
    }
    let integrated = |e: &Entrega| e.en_main || merged(e);
    let mut decidibles: Vec<&Entrega> = entregas.iter().filter(|e| decides_row(e)).collect();
    let standing: Vec<&Entrega> = decidibles
        .iter()
        .copied()
        .filter(|e| !relay_log::consultas::is_fallen_attempt(&e.datos))
        .collect();
    let covered = standing.len() >= partes_len.max(1);
    if covered && standing.iter().any(|e| integrated(e)) {
        decidibles = standing;
    }
    if let Some(vigente) = decidibles.last() {
        let puesta = integrated(vigente);
        if deriva_returned(&vigente.datos, puesta) {
            let motivo = motivo_para("returned").to_string();
            return ("returned".to_string(), motivo);
        }
        if !puesta && pr_closed {
            let motivo = motivo_para("closed").to_string();
            return ("closed".to_string(), motivo);
        }
        if !puesta && vigente.datos.get("pr").is_none() {
            let motivo = motivo_para("in progress").to_string();
            return ("in progress".to_string(), motivo);
        }
        if !puesta {
            let motivo = motivo_para("reported").to_string();
            return ("reported".to_string(), motivo);
        }
        if covered {
            let motivo = motivo_para("closed").to_string();
            return ("closed".to_string(), motivo);
        }
    }
    if pr_closed {
        let motivo = motivo_para("closed").to_string();
        return ("closed".to_string(), motivo);
    }
    if entregas.is_empty() && vivos.is_empty() && (escrito == "closed" || escrito == "reported") {
        let motivo = motivo_para(escrito).to_string();
        return (escrito.to_string(), motivo);
    }
    let motivo = motivo_para("pending").to_string();
    ("pending".to_string(), motivo)
}
