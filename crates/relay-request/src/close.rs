//! Close verdicts shared by the engine's close (`relay_engine_motor::cierre`):
//! the already-closed check, the `cerrado-por` stamp and the orphan-PR
//! close. Spanish recipes keep the exact Python wording.

use serde_json::Value;

/// What can fail when closing (library: `thiserror`, no `anyhow`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The verified receipt is not in main: same recipe as Python.
    #[error("{mensaje}")]
    VerificadoFueraDeMain {
        /// Full `--integrado ... sigue verified` recipe.
        mensaje: String,
    },
}

/// `_ya_cerrado`: a closed receipt only passes when its `verified` is still
/// in main; otherwise the caller must re-close with a containing SHA.
pub fn verificar_cierre(verificado: Option<&str>, sha: &str, en_main: bool) -> Result<(), Error> {
    if verificado.is_some_and(|v| !v.is_empty()) && en_main {
        return Ok(());
    }
    let corto: String = sha.chars().take(12).collect();
    Err(Error::VerificadoFueraDeMain {
        mensaje: format!(
            "--integrado {corto} no está en origin/main: usa un SHA que contenga \
             la entrega; el recibo sigue verified"
        ),
    })
}

/// Facts gathered caller-side for the `cerrado-por` stamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cuadro {
    /// The delivery tip is in `origin/main`.
    pub tip_en_main: bool,
    /// The request worktree dir still exists.
    pub existe_dir: bool,
    /// The worktree head is the delivered tip.
    pub cabeza_es_tip: bool,
    /// The receipt carries preview data.
    pub tiene_preview: bool,
    /// The receipt carries PR data.
    pub tiene_pr: bool,
    /// Integrated sha for the stamp.
    pub sha: String,
}

/// Whether the close integrated the content through another commit: the tip
/// is in main but neither the tip itself nor a forge merge put it there
/// (an empty merge: the same content landed under a different commit). The
/// PR then stays open with an empty diff and must be retired too.
#[must_use]
pub fn integrada_por_otro(tip_en_main: bool, por_forja: bool, tip_es_ancestro: bool) -> bool {
    tip_en_main && !por_forja && !tip_es_ancestro
}

/// Comment posted when an integrated-by-another close retires the PR.
#[must_use]
pub fn comentario_huerfana(sha: &str) -> String {
    let corto: String = sha.chars().take(12).collect();
    format!("contenido ya en main en {corto} por otro commit; cierre automático de la entrega, se cierra la PR (diff vacío).")
}

/// Best-effort close of the receipt's PR when its content reached main under
/// another commit (PR-AVISO-OBLIGACION): never fails, returns the posted
/// comment when it closed. `proyecto` is the application checkout the forge
/// seam shells out in. Reuses the receipt's PR number, never a new query.
pub fn cerrar_pr_huerfana(
    gh: &mut dyn relay_core::GitHub,
    proyecto: &str,
    datos: &Value,
    sha: &str,
    huerfana: bool,
) -> Option<String> {
    if !huerfana {
        return None;
    }
    let pr = datos.get("pr").and_then(Value::as_u64).filter(|n| *n > 0)?;
    let comentario = comentario_huerfana(sha);
    // A PR the forge already has merged/closed is done: no close, no comment.
    relay_git::retirar_pr(gh, proyecto, pr, &comentario)
        .ok()?
        .then_some(comentario)
}

/// The `cerrado-por` stamp: when the tip is already in main but the request
/// still carried worktree, preview or PR data, the close notes it.
#[must_use]
pub fn sello_cierre(cuadro: &Cuadro) -> Option<String> {
    if cuadro.tip_en_main
        && (!cuadro.existe_dir
            || !cuadro.cabeza_es_tip
            || !cuadro.tiene_preview
            || !cuadro.tiene_pr)
    {
        Some(format!("integracion-en-main {}", cuadro.sha))
    } else {
        None
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    //! Named pins for the already-closed verdict and the `cerrado-por`
    //! stamp the Python bridge used to compute inline.
    use super::*;
    use serde_json::json;

    #[test]
    fn already_closed_passes_when_verified_is_still_in_main() {
        assert!(verificar_cierre(Some("abc123"), "abc123xxx", true).is_ok());
    }

    #[test]
    fn already_closed_rejects_verified_outside_main_with_recipe() {
        let err = verificar_cierre(Some("abc123"), "abc123xxx", false)
            .expect_err("verified outside main rejects");
        assert!(
            err.to_string().starts_with("--integrado abc123xxx"),
            "same recipe as Python: {err}"
        );
    }

    #[test]
    fn already_closed_rejects_missing_verified_with_recipe() {
        let err = verificar_cierre(None, "abc123xxx", true).expect_err("missing verified rejects");
        assert!(err.to_string().contains("el recibo sigue verified"));
    }

    fn stamp_case(tip_en_main: bool, missing: bool) -> Cuadro {
        Cuadro {
            tip_en_main,
            existe_dir: !missing,
            cabeza_es_tip: !missing,
            tiene_preview: !missing,
            tiene_pr: !missing,
            sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
        }
    }

    #[test]
    fn stamp_notes_integration_in_main_when_remains_are_gone() {
        let sello = sello_cierre(&stamp_case(true, true)).expect("stamp");
        assert!(
            sello.starts_with("integracion-en-main "),
            "same stamp: {sello}"
        );
    }

    #[test]
    fn stamp_stays_quiet_when_everything_is_still_present() {
        assert_eq!(sello_cierre(&stamp_case(true, false)), None);
    }

    #[test]
    fn stamp_stays_quiet_when_tip_is_not_in_main() {
        assert_eq!(sello_cierre(&stamp_case(false, true)), None);
    }

    #[test]
    fn integrated_by_another_is_only_the_empty_merge_case() {
        assert!(integrada_por_otro(true, false, false));
        assert!(!integrada_por_otro(true, true, false), "forge merge");
        assert!(!integrada_por_otro(true, false, true), "tip in main");
        assert!(!integrada_por_otro(false, false, false));
    }

    #[test]
    fn integrated_by_another_close_retires_the_pr_with_a_comment() {
        use relay_core::testkit::github::FalsoGitHub;
        let mut gh = FalsoGitHub::default();
        let sha = "a".repeat(40);
        let nota =
            cerrar_pr_huerfana(&mut gh, "/p/app", &json!({"pr": 7}), &sha, true).expect("closed");
        assert_eq!(gh.cerradas, vec![7]);
        assert_eq!(gh.comentarios.len(), 1);
        assert_eq!(gh.comentarios[0].0, 7);
        assert!(
            gh.comentarios[0].1.contains(&sha[..12]),
            "the comment names the containing sha: {}",
            gh.comentarios[0].1
        );
        assert_eq!(gh.comentarios[0].1, nota);
    }

    #[test]
    fn no_pr_close_without_an_orphan_or_a_number() {
        use relay_core::testkit::github::FalsoGitHub;
        let sha = "b".repeat(40);
        let mut gh = FalsoGitHub::default();
        assert_eq!(
            cerrar_pr_huerfana(&mut gh, "/p/app", &json!({"pr": 7}), &sha, false),
            None
        );
        assert_eq!(
            cerrar_pr_huerfana(&mut gh, "/p/app", &json!({}), &sha, true),
            None
        );
        assert_eq!(
            cerrar_pr_huerfana(&mut gh, "/p/app", &json!({"pr": 0}), &sha, true),
            None
        );
        assert!(gh.cerradas.is_empty() && gh.comentarios.is_empty());
    }

    #[test]
    fn a_merged_pr_is_neither_closed_nor_commented() {
        use relay_core::testkit::github::FalsoGitHub;
        let sha = "d".repeat(40);
        let mut gh = FalsoGitHub::default().con(
            "pr view 7",
            Ok(r#"{"state":"MERGED","mergeCommit":{"oid":"abc"}}"#),
        );
        assert_eq!(
            cerrar_pr_huerfana(&mut gh, "/p/app", &json!({"pr": 7}), &sha, true),
            None
        );
        assert!(gh.cerradas.is_empty() && gh.comentarios.is_empty());
    }

    #[test]
    fn a_forge_failure_never_fails_the_close() {
        use relay_core::testkit::github::FalsoGitHub;
        let sha = "c".repeat(40);
        let mut gh = FalsoGitHub::default().con("pr close 7", Err("GH 503"));
        assert_eq!(
            cerrar_pr_huerfana(&mut gh, "/p/app", &json!({"pr": 7}), &sha, true),
            None
        );
        assert!(gh.cerradas.is_empty());
    }
}
