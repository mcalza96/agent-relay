//! Hosted deploy status and 24 h quota (RUST-66; ports `worktree/deploy.py`).
//!
//! - `relay despliegue estado <repo> <sha>` / `relay despliegue cupo <repo>`:
//!   JSON on stdout, the notice on stderr, exit 1 when the deploy failed.
//! - `relay request deploy --payload-json {"op": "deploy.estado"|"deploy.cupo", ...}`:
//!   bridge for `close.py` and `register.py`, `{"resultado": ..., "aviso": ...}`;
//!   `deploy.aviso` only words the notice of a stored `resultado`.

use relay_avisos::obligaciones::epoch_of;
use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_git::github::GhCli;
use relay_request::deploy;
use serde_json::{json, Value};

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

/// `relay request deploy --payload-json {...}`.
pub fn request(args: &[String]) -> i32 {
    let crudo = args
        .iter()
        .position(|a| a == "--payload-json")
        .and_then(|i| args.get(i + 1));
    let Some(payload) = crudo.and_then(|c| serde_json::from_str::<Value>(c).ok()) else {
        eprintln!("uso: relay request deploy --payload-json {{\"op\":OP, ...}}");
        return 1;
    };
    let texto = |k: &str| payload.get(k).and_then(Value::as_str).unwrap_or("");
    let resultado = match texto("op") {
        "deploy.estado" => deploy::estado(&GhCli, texto("project"), texto("sha")),
        "deploy.cupo" => cupo(texto("project")),
        "deploy.aviso" => payload.get("resultado").cloned().unwrap_or(Value::Null),
        otra => {
            eprintln!("relay request deploy: op desconocida {otra:?}");
            return 1;
        }
    };
    let aviso = deploy::aviso(&resultado);
    println!("{}", json!({"resultado": resultado, "aviso": aviso}));
    0
}
