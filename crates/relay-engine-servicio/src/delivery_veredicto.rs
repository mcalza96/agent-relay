//! One verdict per commit (ENTREGAR-UNA-VEZ): a green `--revisar` stamps the
//! order's receipt keyed by the tree SHA, never by time. A real `entregar`
//! of the same tree reuses that verdict and skips the quick phase; a different
//! tree runs it again. The presign always runs: it depends on main too.

#![forbid(unsafe_code)]

use relay_git::arbol::Git;
use serde_json::Value;
use std::path::Path;

/// Receipt field carrying the tree the green `--revisar` saw.
pub const ARBOL: &str = "revisado_tree";
/// Receipt field carrying the commit the green `--revisar` saw.
pub const SHA: &str = "revisado_sha";

/// The tree SHA of `sha` in `project` (`rev-parse <sha>^{tree}`).
pub fn arbol(git: &dyn Git, project: &Path, sha: &str) -> Result<String, String> {
    git.correr(project, &["rev-parse", &format!("{sha}^{{tree}}")])
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}

/// Whether the receipt of `id` already carries a green `--revisar` verdict
/// for `tree`. A missing receipt, a final one, or another tree answers no.
#[must_use]
pub fn vigente(root: &Path, id: &str, tree: &str) -> bool {
    relay_log::receipt_at(root, id)
        .and_then(|d| d.get(ARBOL).and_then(Value::as_str).map(str::to_string))
        .is_some_and(|t| t == tree)
}

/// Stamp a green `--revisar` verdict for `tree`/`sha` on the receipt of
/// `id`. `Ok(false)` when there is no receipt to stamp (or a final one):
/// the caller still answers `listo-para-entregar`, only without a reusable
/// verdict. Any other write failure surfaces, so a lost verdict is loud.
pub fn guardar(root: &Path, id: &str, tree: &str, sha: &str) -> Result<bool, String> {
    let vigente = relay_log::receipt_at(root, id);
    let Some(doc) = vigente else {
        return Ok(false);
    };
    if doc
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|e| matches!(relay_log::consultas::normalizar(e), "closed" | "discarded"))
    {
        return Ok(false);
    }
    let mut datos = serde_json::Map::new();
    datos.insert(ARBOL.into(), Value::String(tree.to_string()));
    datos.insert(SHA.into(), Value::String(sha.to_string()));
    relay_request::recibo_escritor::actualizar(
        root,
        id,
        &relay_request::recibo_escritor::Cambio {
            datos,
            ..Default::default()
        },
        "relay-cli",
    )?;
    Ok(true)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;
    use relay_git::arbol::FalsoGit;

    #[test]
    fn sin_recibo_no_hay_veredicto_y_guardar_no_falla() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(!vigente(dir.path(), "T-1--PM-a--001", "arbol"));
        assert!(!guardar(dir.path(), "T-1--PM-a--001", "arbol", "sha").expect("guardar"));
    }

    #[test]
    fn guardar_sella_el_arbol_y_vigente_lo_reconoce() {
        let dir = tempfile::tempdir().expect("tempdir");
        let lanzar = dir.path().join(".lanzar");
        std::fs::create_dir_all(&lanzar).expect("mkdir");
        std::fs::write(
            lanzar.join("T-1--PM-a--001.delivery"),
            r#"{"id": "T-1--PM-a--001", "status": "lanzado"}"#,
        )
        .expect("write");
        assert!(!vigente(dir.path(), "T-1--PM-a--001", "arbol"));
        assert!(guardar(dir.path(), "T-1--PM-a--001", "arbol", "sha").expect("guardar"));
        assert!(vigente(dir.path(), "T-1--PM-a--001", "arbol"));
        assert!(!vigente(dir.path(), "T-1--PM-a--001", "otro-arbol"));
    }

    #[test]
    fn el_arbol_sale_de_rev_parse() {
        let git = FalsoGit::default().con("rev-parse abc^{tree}", Ok("arbol1\n"));
        let dir = std::path::Path::new("/repo");
        assert_eq!(arbol(&git, dir, "abc").expect("arbol"), "arbol1");
    }
}
