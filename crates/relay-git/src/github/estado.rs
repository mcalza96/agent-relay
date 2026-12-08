//! The `agent-relay/gate` commit status (MD-7): the gate verdict on GitHub,
//! so branch protection can require it.

use std::path::Path;

use relay_core::GitHub;

use super::{correr, es_sha40, GhCli};
use crate::Error;

/// Context of the status every gate verdict publishes.
pub const CONTEXTO: &str = "agent-relay/gate";

/// Arguments of `gh api` that publish `head`'s status on `nombre` (owner/name).
#[must_use]
pub fn argumentos(nombre: &str, head: &str, verde: bool) -> Vec<String> {
    let (estado, texto) = if verde {
        ("success", "merge gate green")
    } else {
        ("failure", "merge gate red: the order went back to its PM")
    };
    let (ruta, estado, contexto, texto) = (
        format!("repos/{nombre}/statuses/{head}"),
        format!("state={estado}"),
        format!("context={CONTEXTO}"),
        format!("description={texto}"),
    );
    let args = [
        "api", "-X", "POST", &ruta, "-f", &estado, "-f", &contexto, "-f", &texto,
    ];
    args.iter().map(ToString::to_string).collect()
}

/// Publishes the gate status of `head` in the repository checked out at `repo`.
pub fn publicar(repo: &Path, head: &str, verde: bool) -> Result<(), String> {
    if !es_sha40(head) {
        return Err(format!("head invalido para el estado: {head:?}"));
    }
    let ruta = repo.to_string_lossy();
    let nombre = GhCli.nombre_forja(&ruta)?;
    let args = argumentos(&nombre, head, verde);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    correr(&ruta, &refs)
        .map(|_| ())
        .map_err(|e: Error| e.to_string())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn red_and_green_publish_the_gate_context_on_the_head() {
        let head = "a".repeat(40);
        let rojo = argumentos("dueno/repo", &head, false);
        assert!(rojo.contains(&format!("repos/dueno/repo/statuses/{head}")));
        assert!(rojo.contains(&"state=failure".to_string()));
        assert!(rojo.contains(&format!("context={CONTEXTO}")));
        assert!(argumentos("dueno/repo", &head, true).contains(&"state=success".to_string()));
    }

    #[test]
    fn a_short_head_is_refused_before_calling_the_forge() {
        let resultado = publicar(Path::new("."), "abc", true);
        assert!(matches!(resultado, Err(e) if e.contains("head invalido")));
    }
}
