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

/// A signature row with the decided annotations (`heredada`, `cubre`).
#[derive(Debug, Clone)]
pub struct FirmaUsada {
    /// The full stored row, plus the decided keys.
    pub fila: Map<String, Value>,
}

/// A PM `ok` the merge decision reads: the head it binds, who reviewed and
/// who authored the request (`propio`), who may never review it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionPm {
    pub head: String,
    pub por: String,
    pub autor: Option<String>,
}

impl RevisionPm {
    /// Whether this `ok` covers `sha`: the exact head, or another head with
    /// the same merged tree (`misma`, like a signature). The request's author
    /// never approves its own request.
    fn cubre(&self, sha: &str, misma: &dyn Fn(&str) -> bool) -> bool {
        if self.autor.as_deref() == Some(self.por.as_str()) {
            return false;
        }
        self.head == sha || (sha_valido(&self.head) && misma(&self.head))
    }
}

/// The review that covers `sha`: the head it was given on (`sha` itself, or
/// another head with the same merged tree), whether it is the owner's
/// `/merge` bound to a signature naming its comment URL, and the PM who
/// reviewed. The exact head wins over an inherited one. The one owner of
/// "this review covers this head": `exigir` demands it, and the queue
/// records an inherited approval from it (EVENTO-APROBADA).
#[must_use]
pub fn revision_que_cubre(e: &Exigir) -> Option<Cobertura> {
    let cubre = |head: &str| head == e.sha || (sha_valido(head) && (e.misma)(head));
    let del_dueno = e.merge_dueno.iter().filter(|(head, url)| {
        cubre(head)
            && e.filas.iter().any(|f| {
                f.get("sha").and_then(Value::as_str) == Some(head.as_str())
                    && f.get("nota")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.contains(url.as_str()))
            })
    });
    let candidatas = del_dueno
        .map(|(head, _)| Cobertura {
            head: head.clone(),
            del_dueno: true,
            por: None,
        })
        .chain(
            e.revisiones
                .iter()
                .filter(|r| r.cubre(e.sha, e.misma))
                .map(|r| Cobertura {
                    head: r.head.clone(),
                    del_dueno: false,
                    por: Some(r.por.clone()).filter(|p| !p.is_empty()),
                }),
        )
        .collect::<Vec<_>>();
    let exacta = candidatas.iter().position(|c| c.head == e.sha);
    let i = exacta.or((!candidatas.is_empty()).then_some(0))?;
    candidatas.into_iter().nth(i)
}

/// The review [`revision_que_cubre`] found for a head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cobertura {
    /// The head the review was given on.
    pub head: String,
    /// The owner's `/merge`, not a PM `ok`.
    pub del_dueno: bool,
    /// The PM who reviewed, if recorded.
    pub por: Option<String>,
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
    /// PM `ok` facts of the PR (typed events and legacy receipt revisions).
    pub revisiones: &'a [RevisionPm],
    /// Heads the owner authorized with `/merge`, with the comment URL the
    /// signature must name (`(head, url)` from the receipt marker).
    pub merge_dueno: &'a [(String, String)],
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
    // Exact rows, first-seen order per role (later duplicates overwrite).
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
             relay dev_worktree aprobar {} --pr {} --sha {}{detalle}",
            pendientes.join(", "),
            e.pr,
            e.sha,
            e.root,
            e.pr,
            e.sha,
        ));
    }
    if revision_que_cubre(e).is_none() {
        return Err(format!(
            "falta revisar ok del PM para PR #{} sobre HEAD {}; el PM (o el PO, nunca el autor) \
             revisa con: relay dev_worktree revisar <pedido> ok",
            e.pr, e.sha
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
