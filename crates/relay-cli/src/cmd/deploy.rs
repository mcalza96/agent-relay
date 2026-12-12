//! Hosted deploy status and 24 h quota (RUST-66; ports `worktree/deploy.py`).
//!
//! - `relay despliegue estado <repo> <sha>` / `relay despliegue cupo <repo>`:
//!   JSON on stdout, the notice on stderr, exit 1 when the deploy failed.
//!   `deploy.aviso` only words the notice of a stored `resultado`.

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::epoch_of;
use relay_git::github::GhCli;
use relay_request::deploy;
use serde_json::Value;

const TOPE_VAR: &str = "AGENT_RELAY_TOPE_DESPLIEGUES";

fn tope() -> Option<u64> {
    deploy::tope(Sistema.var(TOPE_VAR).as_deref())
}

pub(crate) fn cupo(project: &str) -> Value {
    let ahora = epoch_of(Sistema.ahora().as_str()).unwrap_or(0);
    deploy::cupo(&GhCli, project, ahora, tope())
}

/// `relay despliegue estado <repo> <sha>` | `relay despliegue cupo <repo>`.
pub fn cli(args: &[String]) -> i32 {
    let resultado = match args {
        [accion, repo, sha] if accion == "estado" => deploy::estado(&GhCli, repo, sha),
        [accion, repo] if accion == "cupo" => cupo(repo),
        _ => {
            eprintln!("uso: relay despliegue estado <repo> <sha> | relay despliegue cupo <repo>");
            return 2;
        }
    };
    if let Some(texto) = deploy::aviso(&resultado) {
        eprintln!("{texto}");
    }
    println!("{resultado}");
    let estado = resultado.get("estado").and_then(Value::as_str);
    i32::from(matches!(estado, Some("bloqueado_cupo" | "fallido")))
}
