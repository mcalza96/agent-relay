#![forbid(unsafe_code)]
//! Registration checks: the delivery matches the launch, the observed
//! PR replaces nothing silently, and the engine rule only fires on a
//! delivered request without a PR (`register._pr_registration`,
//! `engine_register.motivo_espera`/`aplica`).

use super::MOTIVO_SHA_REVISADO;
use serde::{Deserialize, Serialize};

/// Why the engine rule does not register today; the flag says whether the
/// PM must decide (port of `motivo_espera`).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn motivo_espera(
    estado: &str,
    pr: Option<u64>,
    linea: Option<&str>,
    pid: &str,
    pendientes_sin_este: usize,
    linea_pr: Option<u64>,
    linea_corrige: bool,
    linea_existe: bool,
    linea_estado: Option<&str>,
    integrada: bool,
) -> Option<(String, bool)> {
    if estado != "delivered" || pr.is_some() {
        return None;
    }
    let linea = linea?;
    if pendientes_sin_este > 0 {
        let n = pendientes_sin_este;
        return Some((
            format!(
                "línea {linea} con {n} pedido{} sin integrar",
                if n > 1 { "s" } else { "" }
            ),
            false,
        ));
    }
    if linea_pr.is_some() && !linea_corrige {
        return None;
    }
    if !linea_existe {
        return Some((format!("pedido huérfano: línea {linea} sin registro"), true));
    }
    if linea_estado.is_some_and(|e| e == "closed" || e == "discarded") {
        return Some((format!("línea {linea} cerrada sin PR"), true));
    }
    if !integrada {
        return Some((
            format!("pedido {pid} sin integrar en la línea {linea}"),
            false,
        ));
    }
    None
}

/// Whether the engine rule fires (port of `aplica`).
///
/// `gate_vigente`, `registro_reciente` and `lote_con_pr_propia` are gathered
/// caller-side (gate ledger, receipt marks, batch rule): this only decides.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn aplica(
    estado: &str,
    pr: Option<u64>,
    pr_head: Option<&str>,
    commit: Option<&str>,
    reubicada: bool,
    reubicando: bool,
    excepcion: bool,
    espera: bool,
    linea: Option<&str>,
    integrada: bool,
    pendientes_sin_este: usize,
    gate_vigente: bool,
    registro_reciente: bool,
    lote_con_pr_propia: bool,
    comentario_merge: bool,
) -> bool {
    if estado != "delivered" {
        return false;
    }
    if comentario_merge {
        return true;
    }
    if linea.is_none()
        && pr.is_some()
        && pr_head.is_some()
        && reubicada
        && commit != pr_head
        && !reubicando
    {
        return true;
    }
    let gate = gate_vigente || registro_reciente;
    if linea.is_none()
        && pr.is_some()
        && pr_head.is_some()
        && commit != pr_head
        && !reubicada
        && !reubicando
        && !excepcion
        && !espera
        && !gate
    {
        return true;
    }
    if pr.is_some() {
        return false;
    }
    if lote_con_pr_propia {
        return true;
    }
    if linea.is_none() {
        return true;
    }
    if integrada && pendientes_sin_este == 0 {
        return true;
    }
    false
}

/// The observed PR the registration reuses, as the rule validated it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observada {
    /// PR number.
    pub numero: u64,
    /// `owner/name`.
    pub repo: String,
    /// Head branch.
    pub rama: String,
    /// Exact head sha (40 hex).
    pub head: String,
}

/// The old PR the request had registered, when the number changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vieja {
    /// Old PR number.
    pub numero: u64,
    /// Its `owner/name`.
    pub repo: String,
    /// Its head, to compare with the new one (`RELEVO-PR-SIN-DESCARTE`).
    pub head: String,
}

/// The delivery matches the launch the receipt was born from.
pub fn entrega_corresponde(
    entrada: &std::collections::BTreeMap<String, String>,
    datos: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let mismas = [
        "id",
        "project",
        "branch",
        "base",
        "gestion",
        "directory",
        "session",
    ]
    .iter()
    .all(|clave| entrada.get(*clave) == datos.get(*clave));
    mismas
        .then_some(())
        .ok_or_else(|| "la entrega no corresponde al lanzamiento".to_string())
}

/// Validates the registration inputs (port of `_pr_registration`).
///
/// `git` (`pull_identity`, `check-ref-format`, `_commit`) and the old-PR
/// state stay caller-side: `vieja_cerrada` is the already observed
/// `closed`-without-merge of the old PR, `mismo_head` whether the new
/// identity shares its head. Returns the replaced PR, if any.
#[allow(clippy::too_many_arguments)]
pub fn validar_registro(
    estado: &str,
    pr_dato: Option<u64>,
    pr: u64,
    rama_dada: Option<&str>,
    sha_dado: Option<&str>,
    sha_resuelto: Option<&str>,
    reubicando: bool,
    repo_dado: Option<&str>,
    observada: &Observada,
    _vieja: Option<&Vieja>,
    vieja_cerrada: Option<bool>,
    mismo_head: Option<bool>,
    contiene: Option<bool>,
    pid: &str,
    linea: Option<&str>,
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
    if repo_dado.unwrap_or(&observada.repo).to_lowercase() != observada.repo.to_lowercase() {
        return Err("ya existe otro repositorio registrado; no se sobrescribe".to_string());
    }
    if rama_dada.is_some_and(|rama| rama != observada.rama) {
        return Err("la rama indicada no corresponde al PR real".to_string());
    }
    if sha_dado.is_some() && sha_resuelto != Some(observada.head.as_str()) {
        return Err(MOTIVO_SHA_REVISADO.to_string());
    }
    if reubicando {
        return Err(
            "reubicación en curso; termina con reubicar --continuar o --abortar".to_string(),
        );
    }
    match (contiene, linea) {
        (Some(false), Some(nombre)) => Err(format!(
            "el head del PR no contiene la entrega {pid}; intégrala a la línea {nombre} \
             con `dev_worktree.py integrar` y registra el PR por línea con \
             `python3 dev_worktree.py registrar-pr --linea {nombre}`"
        )),
        (Some(false), None) => Err(
            "el head del PR no contiene la entrega; reubícala con dev_worktree.py reubicar \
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

/// Whether the request already owns `numero` (the PR belongs to the `Pedido`).
#[must_use]
pub fn pr_heredada(pr_dato: Option<u64>, numero: u64) -> bool {
    pr_dato == Some(numero)
}

/// Named replacements of `--reemplazo <test::name>` missing at the PR head.
///
/// Every named replacement must exist in the head for the registration to
/// accept it without an owner message; `existe` answers that (the caller
/// greps the head). `Ok(())` accepts, `Err` names the missing ones and the
/// registration refuses. A removed assert with no replacement is not this
/// case: it still routes to the owner (unchanged).
pub fn reemplazos_verificados(
    reemplazos: &[&str],
    existe: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
    let faltan: Vec<&str> = reemplazos.iter().copied().filter(|r| !existe(r)).collect();
    if faltan.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "replacement not found at head: {}",
            faltan.join(", ")
        ))
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn existing_replacements_pass_missing_one_is_refused() {
        let en_cabeza = [
            "tests/x.rs::renamed",
            "tests/y.rs::moved",
            "tests/z.rs::other",
        ];
        let existe = |r: &str| en_cabeza.contains(&r);
        assert!(reemplazos_verificados(&[], &existe).is_ok());
        assert!(
            reemplazos_verificados(&["tests/x.rs::renamed", "tests/y.rs::moved"], &existe).is_ok()
        );
        let solo_uno = ["tests/x.rs::renamed"];
        let existe_uno = |r: &str| solo_uno.contains(&r);
        let err =
            reemplazos_verificados(&["tests/x.rs::renamed", "tests/gone.rs::lost"], &existe_uno)
                .expect_err("missing replacement refuses");
        assert!(err.contains("tests/gone.rs::lost"), "{err}");
        assert!(!err.contains("tests/x.rs::renamed"), "{err}");
    }
}
