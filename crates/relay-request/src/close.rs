//! Idempotent close and worktree/branch retirement (RUST-64, I2).
//!
//! Pure decisions over caller-gathered facts plus the idempotent retire
//! effect through [`relay_git::Git`]. The Python bridge (`worktree/close.py`,
//! `worktree/branch_guard.py`) keeps the receipt, preview, deploy and notice
//! orchestration until RUST-61/62/65/66/68; what moves here is the close
//! table (`Cerrado` only from `Mergeado`), the already-closed verdict, the
//! `cerrado-por` stamp, the branch-guard decisions and the retire effect
//! itself. Spanish recipes keep the exact Python wording.

use super::retiro::{retirar, PedidoVivo, Retiro};
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::PedidoId;
use relay_git::Git;
use serde_json::Value;

/// What the close table decides for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accion {
    /// Already `Cerrado`: return as-is, record no event (I2, single event).
    Nada,
    /// From `Mergeado`: retire the remains and record one `Cerrado`.
    Cerrar,
}

/// What can fail when closing (library: `thiserror`, no `anyhow`).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Close is only valid from `Mergeado` (`Cerrado` is idempotent).
    #[error("cerrar solo desde Mergeado: el pedido esta en {estado}")]
    SoloDesdeMergeado {
        /// State name (`Estado::nombre`).
        estado: String,
    },
    /// The verified receipt is not in main: same recipe as Python.
    #[error("{mensaje}")]
    VerificadoFueraDeMain {
        /// Full `--integrado ... sigue verified` recipe.
        mensaje: String,
    },
    /// Git or filesystem failure while retiring.
    #[error("retiro: {0}")]
    Retiro(#[from] relay_git::Error),
    /// Filesystem failure while retiring (missing dir is not a failure).
    #[error("retiro en {ruta}: {motivo}")]
    Fs {
        /// Worktree dir that failed.
        ruta: String,
        /// OS message.
        motivo: String,
    },
    /// Log failures of the native path (`cerrar`).
    #[error("registro: {0}")]
    Registro(#[from] relay_log::Error),
    /// Bad actor or instant on the native path.
    #[error("hecho invalido: {0}")]
    Hecho(String),
}

/// `Cerrado` only from `Mergeado`; `Cerrado` itself is a no-op (I2).
pub fn decidir(estado: &Estado) -> Result<Accion, Error> {
    match estado {
        Estado::Cerrado => Ok(Accion::Nada),
        Estado::Mergeado => Ok(Accion::Cerrar),
        otro => Err(Error::SoloDesdeMergeado {
            estado: otro.nombre().to_string(),
        }),
    }
}

/// Legacy receipt half of [`decidir`]: `closed` is a no-op, `verified` (the
/// delivery is in main) and `delivered` with the delivery integrated close;
/// anything else is rejected with the same recipe.
pub fn decidir_legado(estado_recibo: &str, integrado_en_main: bool) -> Result<Accion, Error> {
    match estado_recibo {
        "closed" => Ok(Accion::Nada),
        "verified" | "delivered" if integrado_en_main => Ok(Accion::Cerrar),
        otro => Err(Error::SoloDesdeMergeado {
            estado: otro.to_string(),
        }),
    }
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
    gh.cerrar_pr(proyecto, pr, &comentario).ok()?;
    Some(comentario)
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

/// Native-close inputs: the request, what to retire and who signs the event.
pub struct CierreArgs<'a> {
    /// Request being closed.
    pub pedido: &'a PedidoId,
    /// Worktree and branch to retire.
    pub retiro: &'a Retiro,
    /// Other live requests (their receipts may keep the branch).
    pub vivos: &'a [PedidoVivo],
    /// Event actor.
    pub actor: &'a str,
    /// Event instant (RFC 3339, caller clock).
    pub ahora: &'a str,
    /// Event origin key.
    pub origen: &'a str,
}

/// Native close over the event log (RUST-65/68 caller; the Python bridge
/// keeps receipt sync until then): decide from the projection, retire the
/// remains, and record exactly one `Cerrado`. Re-closing is a no-op that
/// records nothing: same state, single event.
pub fn cerrar(
    base: &mut rusqlite::Connection,
    git: &impl Git,
    args: &CierreArgs<'_>,
) -> Result<Pedido, Error> {
    let vigente = relay_log::leer(base, args.pedido)?
        .ok_or_else(|| Error::Hecho(format!("pedido desconocido {}", args.pedido.as_str())))?;
    match decidir(vigente.estado())? {
        Accion::Nada => {
            retirar(git, args.retiro, args.vivos)?;
            Ok(vigente)
        }
        Accion::Cerrar => {
            retirar(git, args.retiro, args.vivos)?;
            let evento = Evento::Cerrado {
                pedido: args.pedido.clone(),
                actor: Actor::nuevo(args.actor).map_err(Error::Hecho)?,
                en: Instante::nuevo(args.ahora).map_err(Error::Hecho)?,
            };
            let transicion = relay_log::registrar(base, &evento, args.origen, None)?;
            Ok(transicion.nuevo_pedido().clone())
        }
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
