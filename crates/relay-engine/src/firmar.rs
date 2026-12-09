//! RUST-61: signing binds the exact registered head (I3).
//!
//! Pure decision half of `scripts/worktree/approvals.py`: a `Firmada{head}`
//! only exists when `head == pr.head`. The Python bridge gathers (receipts,
//! signature rows, mailbox roles, `misma_fusion` over git) and the binary
//! decides; every recipe keeps the exact Spanish wording the Python rules
//! used, so the ported tests pin the same text.

use serde_json::{Map, Value};

/// Signature roles, in mailbox order (`_ROLES`).
pub const ROLES: [&str; 2] = ["po", "tecnica"];

/// First 12 hex chars, as the recipes show (`sha[:12]`).
fn corto(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

/// A 40-char lowercase hex SHA (`_SHA`).
#[must_use]
pub fn sha_valido(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The head check of `exigir` (MERGE-HEAD-DE-LA-PR): anything but the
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

/// Whether any touched file falls inside a protected zone.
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

/// Required roles with protected zones in force (APPROVALS-TO-PM).
///
/// A PR without UI whose diff touches no protected zone needs no signature:
/// the PM's `revisar ok` plus a green gate merge it. With UI the preview
/// rule always applies, even outside every zone. Inside a zone the usual
/// `politica` applies. Callers fail closed: an unknown diff counts as
/// touching, so this function never sees the unknown case as `false`.
pub fn politica_zonas(
    ui: bool,
    toca: bool,
    configuradas: Option<&[String]>,
) -> Result<Vec<String>, String> {
    if ui || toca {
        politica(ui, configuradas)
    } else {
        Ok(Vec::new())
    }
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

/// PO-TECNICO (`_rechazar_doble_firma`): one actor never signs twice for the
/// same PR and SHA. `firma` is the verified `(harness, sesion)`; without it
/// there is nothing to match (legacy rows). `requeridas` is the policy in
/// force: an earlier signature under a role it does not require counts for
/// nothing, so it is not a second signature (2026-12-08, #1302: signed as `po`
/// before registering, when the policy still assumed UI, then the no-UI
/// policy required `tecnica` and the same actor could never sign it).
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

/// A signature row with the decided annotations (`heredada`, `cubre`).
#[derive(Debug, Clone)]
pub struct FirmaUsada {
    /// The full stored row, plus the decided keys.
    pub fila: Map<String, Value>,
}

/// Inputs of `exigir`, gathered by the bridge.
pub struct Exigir<'a> {
    /// The PR number (only for recipes).
    pub pr: u64,
    /// The exact head under judgement.
    pub sha: &'a str,
    /// The dev_worktree root (only for the recipe).
    pub root: &'a str,
    /// The registered head (`head_de_pr`), if any.
    pub registrado: Option<&'a str>,
    /// PM brakes (`devueltas`), already computed.
    pub frenos: &'a [String],
    /// The required roles (`politica`).
    pub requeridas: &'a [String],
    /// Every signature row of the PR (any role, any sha).
    pub filas: &'a [Map<String, Value>],
    /// Whether the row's tree merges to the same tree as `sha`
    /// (`misma_fusion`, gathered over git by the caller).
    pub misma: &'a dyn Fn(&str) -> bool,
    /// Mailbox a role holds today (`_buzon_de_rol`).
    pub buzon_de: &'a dyn Fn(&str) -> String,
    /// Roles a mailbox holds today (`_roles_de_buzon`).
    pub roles_de: &'a dyn Fn(&str) -> Vec<String>,
    /// Verified session of a mailbox, if registered.
    pub sesion_de: &'a dyn Fn(&str) -> Option<(String, String)>,
}

/// The full `exigir` decision: exact rows, inherited rows (same merged
/// tree, FIRMA-DELTA / COLA-REUBICA-ARBOL) and covered roles (same mailbox,
/// same session). Refusals carry the exact recipe.
pub fn exigir(e: &Exigir) -> Result<Vec<FirmaUsada>, String> {
    cabeza_ok(e.registrado, e.sha, e.pr)?;
    if !e.frenos.is_empty() {
        return Err(e.frenos.join("; "));
    }
    let requeridas: std::collections::BTreeSet<&str> =
        e.requeridas.iter().map(String::as_str).collect();
    let filas: Vec<&Map<String, Value>> = e
        .filas
        .iter()
        .filter(|f| {
            f.get("por")
                .and_then(Value::as_str)
                .is_some_and(|p| ROLES.contains(&p))
        })
        .collect();
    // Exact rows, first-seen order per role (later duplicates overwrite,
    // as the Python dict does).
    let mut exactas: Vec<(String, Map<String, Value>)> = Vec::new();
    for fila in &filas {
        let por = fila.get("por").and_then(Value::as_str).unwrap_or_default();
        if requeridas.contains(por) && fila.get("sha").and_then(Value::as_str) == Some(e.sha) {
            if let Some(prev) = exactas.iter_mut().find(|(p, _)| p == por) {
                prev.1 = (*fila).clone();
            } else {
                exactas.push((por.to_string(), (*fila).clone()));
            }
        }
    }
    let mut usadas: Vec<(String, Map<String, Value>)> = exactas;
    let pendientes = |usadas: &[(String, Map<String, Value>)]| {
        let mut out: Vec<String> = requeridas
            .iter()
            .filter(|r| !usadas.iter().any(|(p, _)| p == *r))
            .map(|r| r.to_string())
            .collect();
        out.sort();
        out
    };
    // Same merged tree with main is the SAME approval (FIRMA-DELTA): it
    // only covers the signed role and writes no new rows.
    for rol in pendientes(&usadas) {
        for fila in &filas {
            let origen = fila.get("sha").and_then(Value::as_str).unwrap_or_default();
            if fila.get("por").and_then(Value::as_str) != Some(rol.as_str())
                || origen == e.sha
                || !sha_valido(origen)
            {
                continue;
            }
            if (e.misma)(origen) {
                let mut heredada = (*fila).clone();
                heredada.insert(
                    "heredada".to_string(),
                    Value::String(format!(
                        "heredada de {} (mismo árbol fusionado)",
                        corto(origen)
                    )),
                );
                usadas.push((rol.clone(), heredada));
                break;
            }
        }
    }
    // One mailbox holding both roles signs once (FIRMA-ROLES-UNIDOS).
    for rol in pendientes(&usadas) {
        let candidatas: Vec<Map<String, Value>> = usadas
            .iter()
            .map(|(_, f)| f.clone())
            .chain(
                filas
                    .iter()
                    .filter(|f| f.get("sha").and_then(Value::as_str) == Some(e.sha))
                    .map(|f| (*f).clone()),
            )
            .collect();
        for f in &candidatas {
            let buzon = (e.buzon_de)(f.get("por").and_then(Value::as_str).unwrap_or_default());
            if (e.roles_de)(&buzon).iter().any(|r| r == &rol) {
                let mut cubre = f.clone();
                cubre.insert(
                    "cubre".to_string(),
                    Value::String(format!("cubre {rol} (mismo buzón)")),
                );
                usadas.push((rol.clone(), cubre));
                break;
            }
        }
    }
    // PO-TECNICO: po and tecnica are one identity; a verified signature of
    // the occupant covers the pending role with no second signature.
    for rol in pendientes(&usadas) {
        let buzon = (e.buzon_de)(&rol);
        let Some(sesion) = (e.sesion_de)(&buzon) else {
            continue;
        };
        let snapshot: Vec<Map<String, Value>> = usadas.iter().map(|(_, f)| f.clone()).collect();
        for f in &snapshot {
            let par = (
                f.get("harness").and_then(Value::as_str).map(str::to_string),
                f.get("sesion").and_then(Value::as_str).map(str::to_string),
            );
            if par == (Some(sesion.0.clone()), Some(sesion.1.clone())) {
                let mut cubre = f.clone();
                cubre.insert(
                    "cubre".to_string(),
                    Value::String(format!("cubre {rol} (misma sesión del rol)")),
                );
                usadas.push((rol.clone(), cubre));
                break;
            }
        }
    }
    let pendientes = pendientes(&usadas);
    if !pendientes.is_empty() {
        let heredadas: Vec<String> = {
            let mut hs: Vec<String> = usadas
                .iter()
                .filter_map(|(_, f)| {
                    f.get("heredada")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect();
            hs.sort();
            hs.dedup();
            hs
        };
        let detalle = if heredadas.is_empty() {
            String::new()
        } else {
            format!("; {}", heredadas.join("; "))
        };
        return Err(format!(
            "faltan aprobaciones {} para PR #{} sobre HEAD {}; registra con: \
             dev_worktree.py aprobar {} --pr {} --sha {}{detalle}",
            pendientes.join(", "),
            e.pr,
            e.sha,
            e.root,
            e.pr,
            e.sha,
        ));
    }
    Ok(usadas
        .into_iter()
        .map(|(_, fila)| FirmaUsada { fila })
        .collect())
}

/// Sorted, deduplicated `heredada` notes (what `exigir` prints).
#[must_use]
pub fn heredadas(usadas: &[FirmaUsada]) -> Vec<String> {
    let mut hs: Vec<String> = usadas
        .iter()
        .filter_map(|u| {
            u.fila
                .get("heredada")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();
    hs.sort();
    hs.dedup();
    hs
}
