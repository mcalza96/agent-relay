//! Idempotent worktree/branch retire effect (RUST-64, I2).
//!
//! Guard decisions and the retire effect behind the native close: the
//! porcelain half, the live-request half and the `Git` effect live here, so
//! `close` stays decision-only. Spanish recipes keep the exact Python wording.

use super::close::Error;
use relay_git::Git;
use std::path::PathBuf;

/// Parse one `worktree <dir>` / `branch <ref>` porcelain block pair.
fn bloques_porcelana(porcelana: &str) -> Vec<(String, Option<String>)> {
    let mut bloques = vec![];
    let mut directorio: Option<String> = None;
    let mut rama: Option<String> = None;
    for linea in porcelana.lines().chain(std::iter::once("")) {
        if let Some(resto) = linea.strip_prefix("worktree ") {
            if let Some(dir) = directorio.take() {
                bloques.push((dir, rama.take()));
            }
            directorio = Some(resto.to_string());
        } else if let Some(resto) = linea.strip_prefix("branch ") {
            rama = Some(resto.to_string());
        }
    }
    if let Some(dir) = directorio.take() {
        bloques.push((dir, rama.take()));
    }
    bloques
}

/// Same path on both sides: like `Path.resolve(strict=False)`. A missing
/// leaf resolves through the longest existing ancestor, so a retired
/// (already gone) dir still matches the porcelain spelling through
/// symlinked parents (`/tmp` on macOS).
fn normalizar(ruta: &str) -> PathBuf {
    let mut actual = PathBuf::from(ruta);
    let mut cola: Vec<std::ffi::OsString> = vec![];
    loop {
        if actual.exists() {
            if let Ok(resuelta) = std::fs::canonicalize(&actual) {
                let mut salida = resuelta;
                for tramo in cola.iter().rev() {
                    salida.push(tramo);
                }
                return salida;
            }
            return PathBuf::from(ruta);
        }
        match actual.file_name() {
            Some(nombre) => {
                cola.push(nombre.to_os_string());
                actual.pop();
            }
            None => return PathBuf::from(ruta),
        }
    }
}

fn misma_ruta(a: &str, b: &str) -> bool {
    normalizar(a) == normalizar(b)
}

/// `delete_branch_if_free` porcelain half: the checkout (other than the one
/// being retired) that still holds `ref_`, if any.
#[must_use]
pub fn guardia_porcelana(porcelana: &str, ref_: &str, excluir: Option<&str>) -> Option<String> {
    for (directorio, rama) in bloques_porcelana(porcelana) {
        if rama.as_deref() != Some(ref_) {
            continue;
        }
        let ajeno = match excluir {
            None => true,
            Some(fuera) => !misma_ruta(&directorio, fuera),
        };
        if ajeno {
            return Some(directorio);
        }
    }
    None
}

/// A live request naming the retiring branch (gathered from the receipts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PedidoVivo {
    /// Request id.
    pub pid: String,
    /// `branch` receipt field.
    pub branch: Option<String>,
    /// `rama_pr` receipt field.
    pub rama_pr: Option<String>,
    /// `pr`, `pr_abierta` or `pr_branch`-family head (`None` when unregistered).
    pub pr: Option<u64>,
    /// PR branch (`pr_branch`, `pr_abierta_rama` or `branch`).
    pub rama_de_pr: Option<String>,
}

/// `_motivo_pedido_vivo` half: why another live request keeps `ref_`.
/// The caller already dropped terminal receipts and the retiring request.
#[must_use]
pub fn motivo_pedido_vivo(ref_: &str, retira: &str, vivos: &[PedidoVivo]) -> Option<String> {
    let rama = ref_.strip_prefix("refs/heads/")?;
    for vivo in vivos {
        if vivo.pid == retira {
            continue;
        }
        let rama_de_pr = vivo.rama_de_pr.as_deref().or(vivo.branch.as_deref());
        let en_rama = vivo.branch.as_deref() == Some(rama) || vivo.rama_pr.as_deref() == Some(rama);
        if en_rama || (vivo.pr.is_some() && rama_de_pr == Some(rama)) {
            let mut motivo = format!("no se borra {ref_}: pedido {} sigue vivo", vivo.pid);
            if let Some(pr) = vivo.pr {
                motivo.push_str(&format!(" con la PR #{pr} abierta"));
            }
            return Some(motivo);
        }
    }
    None
}

/// What the retire effect did (idempotent: a second run reports `false`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hecho {
    /// A worktree dir existed and was removed.
    pub worktree_quitado: bool,
    /// The branch ref existed, was free, and was deleted.
    pub rama_borrada: bool,
    /// The branch stays: who keeps it (porcelain checkout or live request).
    pub rama_conservada: Option<String>,
}

/// What to retire: the request worktree and its branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retiro {
    /// Checkout holding the repo (for `git -C`).
    pub proyecto: PathBuf,
    /// Worktree dir; missing is not a failure (I2).
    pub dir: PathBuf,
    /// Full branch ref (`refs/heads/...`).
    pub rama_ref: String,
    /// Expected tip for `update-ref -d` (`None` deletes any tip).
    pub tip: Option<String>,
    /// Retiring request id: its own receipts never keep the branch.
    pub retira: String,
}

/// Idempotent retire: remove the worktree when present, delete the branch
/// ref only when no other checkout or live request holds it and its tip
/// reaches some remote ref (a local-only tip is never deleted). A missing
/// worktree or ref completes the retire all the same.
pub fn retirar(git: &impl Git, retiro: &Retiro, vivos: &[PedidoVivo]) -> Result<Hecho, Error> {
    let mut hecho = Hecho {
        worktree_quitado: false,
        rama_borrada: false,
        rama_conservada: None,
    };
    if retiro.dir.exists() {
        let dir = retiro.dir.to_string_lossy().to_string();
        let _ = git.correr(&retiro.proyecto, &["worktree", "unlock", &dir]);
        git.correr(&retiro.proyecto, &["worktree", "remove", "--force", &dir])?;
        hecho.worktree_quitado = true;
    }
    let existe = git
        .correr(
            &retiro.proyecto,
            &["rev-parse", "--verify", &retiro.rama_ref],
        )
        .is_ok();
    if !existe {
        return Ok(hecho);
    }
    let porcelana = git.correr(&retiro.proyecto, &["worktree", "list", "--porcelain"])?;
    let dir = retiro.dir.to_string_lossy().to_string();
    if let Some(ajeno) = guardia_porcelana(&porcelana, &retiro.rama_ref, Some(&dir)) {
        hecho.rama_conservada = Some(format!(
            "no se borra {}: sigue en checkout en {ajeno}",
            retiro.rama_ref
        ));
        return Ok(hecho);
    }
    if let Some(motivo) = motivo_pedido_vivo(&retiro.rama_ref, &retiro.retira, vivos) {
        hecho.rama_conservada = Some(motivo);
        return Ok(hecho);
    }
    let actual = git
        .correr(
            &retiro.proyecto,
            &["rev-parse", "--verify", &retiro.rama_ref],
        )
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if !relay_git::punta_a_salvo(git, &retiro.proyecto, &actual) {
        hecho.rama_conservada = Some(format!(
            "no se borra {} (tip {actual}): el tip no está en origin/main ni en ninguna \
             rama remota; se conserva la rama",
            retiro.rama_ref
        ));
        return Ok(hecho);
    }
    let mut args = vec!["update-ref", "-d", retiro.rama_ref.as_str()];
    if let Some(tip) = retiro.tip.as_deref() {
        args.push(tip);
    }
    git.correr(&retiro.proyecto, &args)?;
    hecho.rama_borrada = true;
    Ok(hecho)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    //! RUST-64 R2: the branch-guard and already-closed decisions the Python
    //! double-classes pinned (`GuardaConDobles`, `GuardaPorPedido` in
    //! `scripts/tests/unit/worktree/test_branch_guard.py`). Those classes go
    //! away; these tests are their named replacements: same porcelain
    //! strings, same receipts, same verdicts.
    use super::*;

    const GUARD_REF: &str = "refs/heads/dev/R";
    const GUARD_MAIN: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const GUARD_TIP: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn porcelain_shared() -> String {
        format!(
            "worktree /repo\nHEAD {GUARD_MAIN}\nbranch refs/heads/main\n\n\
             worktree /tmp/wt-A\nHEAD {GUARD_TIP}\nbranch {GUARD_REF}\n\n\
             worktree /tmp/wt-B\nHEAD {GUARD_TIP}\nbranch {GUARD_REF}\n"
        )
    }

    fn porcelain_main_only() -> String {
        format!("worktree /repo\nHEAD {GUARD_MAIN}\nbranch refs/heads/main\n")
    }

    #[test]
    fn guard_keeps_branch_while_other_checkout_holds_it() {
        assert_eq!(
            guardia_porcelana(&porcelain_shared(), GUARD_REF, Some("/tmp/wt-A")),
            Some("/tmp/wt-B".to_string())
        );
    }

    #[test]
    fn guard_releases_branch_when_retiring_the_last_checkout() {
        let only_b = format!(
            "worktree /repo\nHEAD {GUARD_MAIN}\nbranch refs/heads/main\n\n\
             worktree /tmp/wt-B\nHEAD {GUARD_TIP}\nbranch {GUARD_REF}\n"
        );
        assert_eq!(
            guardia_porcelana(&only_b, GUARD_REF, Some("/tmp/wt-B")),
            None
        );
    }

    #[test]
    fn guard_without_exclusion_counts_every_worktree() {
        assert_eq!(
            guardia_porcelana(&porcelain_shared(), GUARD_REF, None),
            Some("/tmp/wt-A".to_string())
        );
    }

    /// Was `test_branch_guard::test_worktree_huerfano_se_detecta_por_su_branch_line`.
    #[test]
    fn guard_sees_an_orphan_checkout_by_its_branch_line() {
        let orphan = porcelain_shared().replace(
            &format!("HEAD {GUARD_TIP}"),
            &format!("HEAD {}", "0".repeat(40)),
        );
        assert_eq!(
            guardia_porcelana(&orphan, GUARD_REF, Some("/tmp/wt-A")),
            Some("/tmp/wt-B".to_string())
        );
    }

    #[test]
    fn guard_without_foreign_checkout_releases() {
        assert_eq!(
            guardia_porcelana(&porcelain_main_only(), GUARD_REF, None),
            None
        );
    }

    fn live_request(pid: &str) -> PedidoVivo {
        PedidoVivo {
            pid: pid.to_string(),
            branch: None,
            rama_pr: Some("dev/R".to_string()),
            pr: Some(7),
            rama_de_pr: Some("dev/R".to_string()),
        }
    }

    #[test]
    fn live_request_with_open_pr_keeps_the_branch() {
        let motivo = motivo_pedido_vivo(GUARD_REF, "A", &[live_request("B")]);
        let motivo = motivo.expect("live request keeps the branch");
        assert!(motivo.contains('B'), "names the live request: {motivo}");
        assert!(motivo.contains("PR #7"), "names the open PR: {motivo}");
    }

    #[test]
    fn filtered_receipts_keep_nothing() {
        // The caller already dropped terminal receipts and the retiring
        // request itself (`branch_guard` gathers `vivos` that way;
        // `DescartarRamaCompartida` covers the gathering with real receipts):
        // nothing live keeps the branch.
        assert_eq!(motivo_pedido_vivo(GUARD_REF, "A", &[]), None);
    }

    #[test]
    fn retiring_request_does_not_keep_its_own_branch() {
        assert_eq!(
            motivo_pedido_vivo(GUARD_REF, "A", &[live_request("A")]),
            None
        );
    }

    #[test]
    fn open_pr_in_other_fields_still_keeps_the_branch() {
        let otro = PedidoVivo {
            pid: "B".to_string(),
            branch: Some("otra".to_string()),
            rama_pr: None,
            pr: Some(9),
            rama_de_pr: Some("dev/R".to_string()),
        };
        let motivo = motivo_pedido_vivo(GUARD_REF, "A", &[otro]);
        let motivo = motivo.expect("open PR keeps the branch");
        assert!(motivo.contains("PR #9"), "names the open PR: {motivo}");
    }

    #[test]
    fn porcelain_and_receipt_halves_compose() {
        // Porcelain is clean and a live request holds the branch: the retire
        // keeps it for the request, never for a checkout.
        assert_eq!(
            guardia_porcelana(&porcelain_main_only(), GUARD_REF, None),
            None
        );
        assert!(motivo_pedido_vivo(GUARD_REF, "A", &[live_request("B")]).is_some());
    }

    #[test]
    fn retirar_keeps_a_branch_whose_tip_is_local_only() {
        use relay_git::arbol::FalsoGit;
        // A missing dir skips the worktree ops; unscripted git reads fail,
        // so no remote holds the tip and the branch must stay.
        let git = FalsoGit::default()
            .con("rev-parse --verify refs/heads/dev/R", Ok(GUARD_TIP))
            .con(
                "worktree list --porcelain",
                Ok("worktree /repo\nHEAD xxx\nbranch refs/heads/main\n"),
            );
        let retiro = Retiro {
            proyecto: PathBuf::from("/repo"),
            dir: PathBuf::from("/wt-ausente"),
            rama_ref: GUARD_REF.to_string(),
            tip: Some(GUARD_TIP.to_string()),
            retira: "A".to_string(),
        };
        let hecho = retirar(&git, &retiro, &[]).expect("retire keeps");
        assert!(!hecho.worktree_quitado);
        assert!(!hecho.rama_borrada);
        let motivo = hecho.rama_conservada.expect("a keep reason");
        assert!(motivo.contains(GUARD_REF), "names the branch: {motivo}");
        assert!(motivo.contains("se conserva la rama"), "{motivo}");
    }
}
