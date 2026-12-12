//! RUST-61: the PM/PO review verdict.
//!
//! Pure decision half of `scripts/worktree/review.py` (`revisar` writes the
//! verdict on the receipt; only `devuelve` brakes the merge). The one-shot
//! reviewer A/B was retired (owner, 2026-12-07).

use serde_json::Value;

/// Review verdicts (`_VEREDICTOS`).
pub const VEREDICTOS: [&str; 2] = ["ok", "devuelve"];

/// Validates the `revisar` verdict and motive: unknown verdicts and a
/// `devuelve` without motive are refused with the recipe.
pub fn validar(veredicto: &str, motivo: &str) -> Result<(), String> {
    if !VEREDICTOS.contains(&veredicto) {
        return Err(format!(
            "veredicto «{veredicto}» desconocido; usa: {}",
            VEREDICTOS.join(", ")
        ));
    }
    if veredicto == "devuelve" && motivo.trim().is_empty() {
        return Err("revisar devuelve exige --motivo con el porqué".to_string());
    }
    Ok(())
}

/// Authorizes the reviewer (`_autorizado`): only the owning PM or the PO,
/// never the dev who delivered. `es_pm` and `po_buzon` come from the roles
/// config, `dueno` from the launch record (gathered by the caller).
pub fn autorizar(
    buzon: &str,
    dueno: Option<&str>,
    po_buzon: &str,
    es_pm: bool,
    pedido: &str,
) -> Result<(), String> {
    if buzon.trim().is_empty() {
        return Err("revisar exige identidad (AGENT_RELAY_BUZON)".to_string());
    }
    if !es_pm {
        return Err(format!(
            "{buzon} no puede revisar: solo el PM dueño del pedido o el PO; nunca el dev que entregó"
        ));
    }
    if buzon != po_buzon && Some(buzon) != dueno {
        return Err(format!(
            "{buzon} no es el PM dueño de {pedido} ({}) ni el PO; no puede revisar",
            dueno.unwrap_or_default()
        ));
    }
    Ok(())
}

/// A receipt view: what the brakes read.
#[derive(Debug, Clone, Default)]
pub struct Recibo {
    /// Request id.
    pub id: String,
    /// The delivered commit, if the receipt has one.
    pub commit: Option<String>,
    /// The recorded review, if any.
    pub revision: Option<Revision>,
}

/// A recorded review.
#[derive(Debug, Clone, Default)]
pub struct Revision {
    /// `ok` or `devuelve`.
    pub veredicto: String,
    /// The commit the review binds to.
    pub commit: Option<String>,
    /// Why it was returned.
    pub motivo: String,
}

fn recibo_de(valor: &Value) -> Recibo {
    let revision = valor.get("revision").and_then(Value::as_object).map(|r| {
        let texto = |k: &str| {
            r.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        Revision {
            veredicto: texto("veredicto"),
            commit: r.get("commit").and_then(Value::as_str).map(str::to_string),
            motivo: texto("motivo"),
        }
    });
    Recibo {
        id: valor
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        commit: valor
            .get("commit")
            .and_then(Value::as_str)
            .map(str::to_string),
        revision,
    }
}

/// Whether the review binds the delivered commit (`vigente`).
#[must_use]
pub fn vigente(recibo: &Recibo) -> bool {
    recibo
        .revision
        .as_ref()
        .is_some_and(|r| recibo.commit.is_some() && r.commit == recibo.commit)
}

/// Whether the receipt derives a `returned` brake (`deriva_returned`).
#[must_use]
pub fn deriva_returned(recibo: &Recibo) -> bool {
    recibo
        .revision
        .as_ref()
        .is_some_and(|r| r.veredicto == "devuelve" && vigente(recibo))
}

/// The PM brakes (`devueltas`): a live `devuelve` names the request and
/// the motive. An old `devuelve` on a previous commit does not brake the
/// new delivery.
#[must_use]
pub fn frenos(recibos: &[Recibo]) -> Vec<String> {
    recibos
        .iter()
        .filter(|r| deriva_returned(r))
        .map(|r| {
            format!(
                "el PM devolvió el pedido {}: {}",
                r.id,
                r.revision.as_ref().map_or("", |v| v.motivo.as_str())
            )
        })
        .collect()
}

/// A validated review ready to write on the receipt.
#[derive(Debug)]
pub struct RevisionLista {
    pub revision: Value,
    pub ticket: Option<String>,
}

/// `request.review` as a direct call: validates and authorizes a
/// `revisar` call over the gathered receipt and launch record. `Err`
/// carries the recipe the caller surfaces.
#[allow(clippy::too_many_arguments)]
pub fn review(
    id: &str,
    veredicto: &str,
    motivo: &str,
    por: &str,
    dueno: Option<&str>,
    po_buzon: &str,
    es_pm: bool,
    tiene_recibo: bool,
    commit: Option<&str>,
    ticket: Option<&str>,
) -> Result<RevisionLista, String> {
    validar(veredicto, motivo.trim())?;
    autorizar(por, dueno, po_buzon, es_pm, id)?;
    if !tiene_recibo {
        return Err(format!("{id}: sin entrega registrada; no se puede revisar"));
    }
    let commit = commit.filter(|c| !c.is_empty());
    let Some(commit) = commit else {
        return Err(format!(
            "{id}: el recibo no tiene commit entregado; no se puede revisar"
        ));
    };
    if veredicto == "devuelve" {
        let ticket = ticket.unwrap_or_default();
        if ticket.is_empty() {
            return Err(format!(
                "{id}: sin ticket; no se puede imprimir el returned"
            ));
        }
        return Ok(RevisionLista {
            revision: serde_json::json!({
                "veredicto": veredicto, "commit": commit, "por": por,
                "motivo": motivo.trim(),
            }),
            ticket: Some(ticket.to_string()),
        });
    }
    Ok(RevisionLista {
        revision: serde_json::json!({
            "veredicto": veredicto, "commit": commit, "por": por,
            "motivo": motivo.trim(),
        }),
        ticket: None,
    })
}

/// `request.review_brakes` as a direct call: the PM brakes over the
/// gathered receipts (JSON rows).
pub fn frenos_sobre(recibos: &[Value]) -> Vec<String> {
    let recibos: Vec<Recibo> = recibos.iter().map(recibo_de).collect();
    frenos(&recibos)
}
