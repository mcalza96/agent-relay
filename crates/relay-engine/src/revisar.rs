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

fn texto(valor: Option<&Value>) -> Option<String> {
    valor.and_then(Value::as_str).map(str::to_string)
}

/// `request.review`: validates and authorizes a `revisar` call over the
/// gathered receipt and launch record. Returns the revision to write, or
/// the recipe as `{error}`.
pub fn op_review(payload: &Value) -> Result<Value, String> {
    let id = texto(payload.get("id")).unwrap_or_default();
    let veredicto = texto(payload.get("veredicto")).unwrap_or_default();
    let motivo = texto(payload.get("motivo")).unwrap_or_default();
    if let Err(receta) = validar(&veredicto, motivo.trim()) {
        return Ok(serde_json::json!({"error": receta}));
    }
    let buzon = texto(payload.get("por")).unwrap_or_default();
    let dueno = texto(payload.get("dueno"));
    let po_buzon = texto(payload.get("po_buzon")).unwrap_or_default();
    let es_pm = payload
        .get("es_pm")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Err(receta) = autorizar(&buzon, dueno.as_deref(), &po_buzon, es_pm, &id) {
        return Ok(serde_json::json!({"error": receta}));
    }
    if !payload
        .get("tiene_recibo")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Ok(
            serde_json::json!({"error": format!("{id}: sin entrega registrada; no se puede revisar")}),
        );
    }
    let commit = texto(payload.get("commit"));
    let Some(commit) = commit.filter(|c| !c.is_empty()) else {
        return Ok(
            serde_json::json!({"error": format!("{id}: el recibo no tiene commit entregado; no se puede revisar")}),
        );
    };
    if veredicto == "devuelve" {
        let ticket = texto(payload.get("ticket")).unwrap_or_default();
        if ticket.is_empty() {
            return Ok(
                serde_json::json!({"error": format!("{id}: sin ticket; no se puede imprimir el returned")}),
            );
        }
        return Ok(serde_json::json!({
            "revision": {"veredicto": veredicto, "commit": commit, "por": buzon,
                         "motivo": motivo.trim()},
            "ticket": ticket,
        }));
    }
    Ok(serde_json::json!({
        "revision": {"veredicto": veredicto, "commit": commit, "por": buzon,
                     "motivo": motivo.trim()},
    }))
}

/// `request.review_brakes`: the PM brakes over the gathered receipts.
pub fn op_review_brakes(payload: &Value) -> Result<Value, String> {
    let recibos: Vec<Recibo> = payload
        .get("recibos")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(recibo_de).collect())
        .unwrap_or_default();
    Ok(serde_json::json!({"frenos": frenos(&recibos)}))
}
