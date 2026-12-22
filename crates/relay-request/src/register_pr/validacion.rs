#![forbid(unsafe_code)]
//! Registration checks: the delivery matches the launch and the observed
//! PR replaces nothing silently (`register._pr_registration`).

/// Validates the registration inputs (port of `_pr_registration`).
///
/// `git` (`pull_identity`, `check-ref-format`, `_commit`) and the old-PR
/// state stay caller-side: `vieja_cerrada` is the already observed
/// `closed`-without-merge of the old PR, `mismo_head` whether the new
/// identity shares its head. `mergeada` is caller-checked too (the forge
/// reports the PR merged and the merge commit in `origin/main` has the
/// observed head as a parent): it exempts the `contiene` lineage check.
/// Returns the replaced PR, if any.
#[allow(clippy::too_many_arguments)]
pub fn validar_registro(
    estado: &str,
    pr_dato: Option<u64>,
    pr: u64,
    reubicando: bool,
    repo_dado: Option<&str>,
    repo_observado: &str,
    vieja_cerrada: Option<bool>,
    mismo_head: Option<bool>,
    contiene: Option<bool>,
    mergeada: bool,
) -> Result<Option<u64>, String> {
    if estado != "delivered" {
        return Err("solo una entrega pendiente admite registrar PR o preview".to_string());
    }
    let mut reemplazo = None;
    if pr_dato.is_some_and(|anterior| anterior != pr) {
        let anterior = pr_dato.unwrap_or(0);
        let cerrada = vieja_cerrada.unwrap_or(false);
        if !cerrada && mismo_head != Some(true) {
            return Err(format!(
                "cierra el PR #{anterior} primero; ya existe un PR distinto registrado \
                 y no se sobrescribe"
            ));
        }
        reemplazo = Some(anterior);
    }
    if repo_dado.unwrap_or(repo_observado).to_lowercase() != repo_observado.to_lowercase() {
        return Err("ya existe otro repositorio registrado; no se sobrescribe".to_string());
    }
    if reubicando {
        return Err(
            "reubicación en curso; termina con reubicar --continuar o --abortar".to_string(),
        );
    }
    // A forge-merged PR integrated its judged head as the merge's parent
    // (already checked caller-side): the head need not descend from the
    // delivery for the registration to stand.
    match contiene {
        _ if mergeada => Ok(reemplazo),
        Some(false) => Err(
            "el head del PR no contiene la entrega; reubícala con relay dev_worktree reubicar \
             y abre el PR desde la rama del pedido"
                .to_string(),
        ),
        _ => Ok(reemplazo),
    }
}

/// The head to merge of PR `numero` (port of `head_de_pr`).
///
/// Reads the `pr_head` of the `delivered` receipts of the PR. With none,
/// `None` (a signature before the registration, or a legacy receipt). Two
/// different heads, or a request with the PR but without `pr_head` next to
/// another with it, fail closed.
pub fn head_de_pr(numero: u64, cabezas: &[Option<String>]) -> Result<Option<String>, String> {
    let registradas: std::collections::BTreeSet<&str> =
        cabezas.iter().filter_map(|h| h.as_deref()).collect();
    if registradas.is_empty() {
        return Ok(None);
    }
    if registradas.len() != 1 || cabezas.iter().any(Option::is_none) {
        let mut lista: Vec<&str> = registradas.into_iter().collect();
        lista.sort_unstable();
        return Err(format!(
            "PR #{numero}: los pedidos registran heads distintos ({}); repite registrar-pr",
            lista.join(", ")
        ));
    }
    Ok(registradas.into_iter().next().map(str::to_string))
}

/// Validates the report's `## Transiciones` section (MAQUINA-CONTRATO-C).
///
/// The single pure check lives in `relay_core::maquina` (shared with the
/// gate queue) and its one Spanish rendering next to `TransitionsError`
/// (`render_refusal_es`); this only forwards the verdict as a validation
/// error, like every other error in this module. `maquina` carries the
/// validated commit's own `docs/MAQUINA.md` text (`None` uses the compiled
/// catalog, when the commit brings no such file). An unparseable catalog
/// fails closed through the same refusal. Returns the named transitions in
/// report order.
pub fn require_report_transitions(
    report: &str,
    maquina: Option<&str>,
) -> Result<Vec<relay_core::maquina::NamedTransition>, String> {
    let verdict = match maquina {
        Some(md) => relay_core::maquina::report_transitions_with_maquina(report, md),
        None => relay_core::maquina::report_transitions(report),
    };
    verdict.map_err(|e| e.render_refusal_es(None))
}
