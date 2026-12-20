//! Signing binds the exact registered head.
//!
//! Pure decision half of the approval check: an `Approved{head}`
//! only exists when `head == pr.head`. The gatherer brings (receipts,
//! signature rows, mailbox roles, `misma_fusion` over git) and the binary
//! decides; every recipe keeps the exact Spanish wording, so the pinned
//! tests keep passing.

use relay_core::texto::corto;
use serde_json::{Map, Value};

/// Signature roles, in mailbox order.
pub const ROLES: [&str; 2] = ["po", "tecnica"];

/// A 40-char lowercase hex SHA (`_SHA`).
#[must_use]
pub fn sha_valido(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The head check of the signature judgement (MERGE-HEAD-DE-LA-PR): anything but the
/// registered head is refused with the recipe. No registered head (a
/// signature before registering) leaves the check open.
pub fn cabeza_ok(registrado: Option<&str>, propuesto: &str, pr: u64) -> Result<(), String> {
    if let Some(head) = registrado {
        if head != propuesto {
            return Err(format!(
                "el sha {} no es el head registrado de la PR #{pr} ({}); \
                 las firmas y el merge van sobre el head exacto",
                corto(propuesto),
                corto(head)
            ));
        }
    }
    Ok(())
}

/// The only signature rule (`politica`): with UI the roles of
/// `merge_autoriza`, without UI those of `merge_autoriza_sin_ui`.
pub fn politica(ui: bool, configuradas: Option<&[String]>) -> Result<Vec<String>, String> {
    let clave = if ui {
        "merge_autoriza"
    } else {
        "merge_autoriza_sin_ui"
    };
    let firmas: Vec<String> = match configuradas {
        Some(lista) => lista.to_vec(),
        None => {
            if ui {
                vec!["po".to_string()]
            } else {
                vec!["tecnica".to_string()]
            }
        }
    };
    let validas = firmas.iter().all(|f| ROLES.contains(&f.as_str()));
    let unicas = {
        let mut vistas = std::collections::BTreeSet::new();
        firmas.iter().all(|f| vistas.insert(f))
    };
    if firmas.is_empty() || !validas || !unicas {
        return Err(format!(
            "configuración: {clave} debe ser una lista no vacía de roles de firma"
        ));
    }
    Ok(firmas)
}

/// The policy narrowed by the protected zones: outside every `[firma]`
/// zone the automatic reviewers decide, so no signature is required. Inside
/// (or with an unknown diff: the caller fails closed) it is [`politica`].
pub fn politica_zonas(
    ui: bool,
    configuradas: Option<&[String]>,
    en_zona: bool,
) -> Result<Vec<String>, String> {
    let roles = politica(ui, configuradas)?;
    Ok(if en_zona { roles } else { Vec::new() })
}

/// Whether any touched file falls inside a protected zone: where the
/// automatic reviewers may decide (`revisores`) and where the signature
/// policy applies ([`politica_zonas`]).
///
/// Zones are globs from config (`[firma] zonas`), never hard-coded paths;
/// matching is the same case-sensitive `fnmatch` the UI rule uses (`*`
/// crosses `/`, so `crates/relay-gate/**` covers nested files).
#[must_use]
pub fn toca_zona(zonas: &[String], archivos: &[&str]) -> bool {
    zonas
        .iter()
        .any(|g| archivos.iter().any(|a| relay_rules::red::fnmatch(g, a)))
}

/// Which role the mailbox signs as (`aprobar`): its first role in mailbox
/// order, or — when that one is not required — another required role the
/// mailbox also holds (FIRMA-ROLES-UNIDOS). `ocupados` is never empty (the
/// caller raises `sin identidad válida` first).
pub fn rol_firmante(requeridas: &[String], ocupados: &[String]) -> Result<String, String> {
    let por = ROLES
        .iter()
        .find(|r| ocupados.iter().any(|o| o == *r))
        .map_or("", |r| r);
    if requeridas.iter().any(|r| r == por) {
        return Ok(por.to_string());
    }
    ROLES
        .iter()
        .find(|r| ocupados.iter().any(|o| o == *r) && requeridas.iter().any(|q| q == *r))
        .map(|r| r.to_string())
        .ok_or_else(|| format!("firma {por} no exigida por la política de este PR"))
}

/// PO-TECNICO: one actor never signs twice for the same PR and SHA.
/// `firma` is the verified `(harness, sesion)`; without it there is
/// nothing to match (legacy rows). `requeridas` is the policy in force:
/// an earlier signature under a role it does not require counts for
/// nothing, so it is not a second signature (a signature as `po` before
/// registering, when the policy still assumed UI, left the same actor
/// unable to sign `tecnica` under the no-UI policy).
pub fn doble_firma(
    filas: &[Map<String, Value>],
    pr: u64,
    sha: &str,
    por: &str,
    firma: Option<(&str, &str)>,
    requeridas: &[String],
) -> Result<(), String> {
    let Some((harness, sesion)) = firma else {
        return Ok(());
    };
    for fila in filas {
        if fila.get("pr").and_then(Value::as_u64) != Some(pr) {
            continue;
        }
        let otro = fila.get("por").and_then(Value::as_str).unwrap_or_default();
        if fila.get("sha").and_then(Value::as_str) != Some(sha) || otro == por {
            continue;
        }
        if !ROLES.contains(&otro) || !requeridas.iter().any(|r| r == otro) {
            continue;
        }
        let par = (
            fila.get("harness").and_then(Value::as_str),
            fila.get("sesion").and_then(Value::as_str),
        );
        if par == (Some(harness), Some(sesion)) {
            return Err(format!(
                "el rol ya firmó como {otro}: una sola firma del rol por PR y SHA \
                 (nunca dos firmas del mismo actor)"
            ));
        }
    }
    Ok(())
}
