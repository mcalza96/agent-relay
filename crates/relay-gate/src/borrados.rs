//! `_candados_borrados` end to end (CANDADOS-GATE, M-344): the merge-base
//! against `origin/main`, the net diff, the test paths of the contract, the
//! scan and the verdict. The pure pieces already lived in `red`, `candados`
//! and `relay_rules::locks`; this module adds the git half the Python kept.

use crate::{candados, tipos_test};
use relay_git::arbol::Git;
use relay_rules::locks::{veredicto, Veredicto};
use relay_rules::red;
use std::collections::BTreeSet;
use std::path::Path;

/// The only ref the gate reads as main (`core/main.py::REF`).
pub const MAIN: &str = "refs/remotes/origin/main";

/// What the lock rule says about `head`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Salida {
    /// No deleted assertion, or the reason that covers them (`None` = no reason needed).
    Pasa(Option<String>),
    /// Deleted assertions without a reason: the exact rejection text and
    /// every finding (`path`, removed line) behind it, so the caller can
    /// show each one without rescanning. A `candados_ok` seal covers this.
    Rechazo(String, Vec<candados::Hallazgo>),
    /// Test-type violations (D-334): no seal covers them.
    Tipos(String),
}

/// The net work of one head and the assertions it deletes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lectura {
    /// `git diff` from the merge-base with main to the head.
    pub diff: String,
    pub hallados: Vec<candados::Hallazgo>,
    /// Functions the same diff removes without putting back (counted by
    /// [`candados::funciones_borradas_en_diff`] over `diff` above).
    pub funciones: Vec<candados::FuncionBorrada>,
}

/// The one reader of deleted assertions: the net diff of `head` since its
/// merge-base with `main`, whatever commit removed each line.
///
/// `Err` is a git failure, never "nothing deleted".
pub fn leer(
    git: &dyn Git,
    project: &Path,
    main: &str,
    head: &str,
    globs: &str,
) -> Result<Lectura, String> {
    let sha = git
        .correr(project, &["rev-parse", &format!("{head}^{{commit}}")])
        .map_err(|e| e.to_string())?;
    let (main, sha) = (main.trim(), sha.trim());
    let base = relay_git::base_de_trabajo(git, project, main, sha)
        .ok_or_else(|| format!("git merge-base {main} {sha}: sin base común"))?;
    let diff = git
        .correr(project, &["diff", "--unified=3", &base, sha, "--"])
        .map_err(|e| e.to_string())?;
    let pruebas: BTreeSet<String> = red::pruebas_en_diff(&diff, globs).into_iter().collect();
    let hallados = if pruebas.is_empty() {
        Vec::new()
    } else {
        candados::borrados_en_diff(&diff, sha, &pruebas)
    };
    let funciones = candados::funciones_borradas_en_diff(&diff, &pruebas);
    Ok(Lectura {
        diff,
        hallados,
        funciones,
    })
}

/// Deleted assertions of `head` against its merge-base with `origin/main`.
///
/// `Err` is a git failure (unknown commit, no `origin/main`): the caller
/// decides, as with the Python `ValueError` of `git`.
pub fn revisar(
    git: &dyn Git,
    project: &Path,
    head: &str,
    candados_ok: Option<&str>,
    globs: &str,
) -> Result<Salida, String> {
    revisar_con_lectura(git, project, head, candados_ok, globs).map(|(salida, _)| salida)
}

/// [`revisar`] with the [`Lectura`] it was judged over, so a caller that
/// also needs the deleted functions reads the diff once, not twice.
pub fn revisar_con_lectura(
    git: &dyn Git,
    project: &Path,
    head: &str,
    candados_ok: Option<&str>,
    globs: &str,
) -> Result<(Salida, Lectura), String> {
    let main = git
        .correr(project, &["rev-parse", MAIN])
        .map_err(|e| e.to_string())?;
    let lectura = leer(git, project, &main, head, globs)?;
    let Lectura {
        diff,
        hallados,
        funciones: _,
    } = lectura.clone();
    // D-334: test-type violations are judged first, on the same base...head
    // `diff` above (no new git plumbing). No seal covers them, so they take
    // precedence even when the lock rule also rejects: `Rechazo` would let a
    // `candados_ok` seal through a check it does not cover. The diff already
    // lists every touched path, so no file list is needed.
    let failed = tipos_test::check(&diff, &[]);
    if !failed.is_empty() {
        let texto = failed
            .iter()
            .map(|r| r.message.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        return Ok((Salida::Tipos(texto), lectura));
    }
    let resumen = candados::resumen(&hallados, candados::ARCHIVOS_EN_RESUMEN);
    let salida = match veredicto(!hallados.is_empty(), candados_ok.unwrap_or(""), &resumen) {
        Veredicto::Verde => Salida::Pasa(None),
        Veredicto::ConMotivo(m) => Salida::Pasa(Some(m)),
        Veredicto::Rechazo(texto) => Salida::Rechazo(texto, hallados),
    };
    Ok((salida, lectura))
}
