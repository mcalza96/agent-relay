//! `relay dev_worktree linea descartar <root> --linea X --motivo "..."`: retire a PM
//! line without merging (RUST-66 tramo 3b). Native replacement of
//! `worktree.lines.discard_line` and `close.descartar_linea`: the worktree identity
//! is checked before, every integrated request must have an idle dev session, the
//! git/GitHub/lock half runs in `relay_request::lineas_descarte`, and the requests
//! that go back lose their line fields after.

use std::path::{Path, PathBuf};

use crate::dev_worktree_integrar::{exigir_idle, harness_propio};
use relay_engine::consumidor::ahora_iso;
use relay_engine::lanzamiento::entrada;
use relay_git::arbol::GitCli;
use relay_request::lineas_descarte::descartar_linea;
use relay_request::lineas_sync::en_linea;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::recibos::recibos_con_ruta;
use relay_request::register_pr::FINAL;
use serde_json::Value;

/// Fields a request loses when its line is discarded.
const SIN_LINEA: [&str; 4] = ["linea_integrada", "pr", "pr_head", "preview"];

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Same truth as `lineas_descarte`: not null, false, "" or 0.
fn integrado(v: &Value) -> bool {
    v.get("linea_integrada")
        .is_some_and(|x| !matches!(x, Value::Null | Value::Bool(false)) && x != "" && x != 0)
}

/// Discards `nombre`. Returns the retired line record.
pub fn descartar(root: &Path, nombre: &str, motivo: &str) -> Result<Value, String> {
    let ruta = relay_request::lineas::ruta(root, nombre)?;
    if !ruta.is_file() {
        return Err(format!("la línea {nombre} no existe"));
    }
    if !motivo.trim().is_empty() {
        let ln: Value = std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or_else(|| format!("registro de la línea {nombre} ilegible"))?;
        if PathBuf::from(texto(&ln, "directory")).exists() {
            en_linea(&ln)?;
        }
    }
    let git = GitCli;
    for (id, _, data) in recibos_con_ruta(root) {
        if texto(&data, "linea") != nombre
            || FINAL.contains(&relay_log::consultas::normalizar(texto(&data, "status")))
        {
            continue;
        }
        if integrado(&data) {
            let entry = entrada(root, &id, &git)?;
            let proyecto = PathBuf::from(texto(&entry, "project"));
            exigir_idle(root, &entry, Some(&data), &harness_propio(&proyecto))?;
        }
    }
    let hecho = descartar_linea(root, nombre, motivo, &ahora_iso())?;
    let devueltos = hecho
        .get("devueltos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for id in devueltos.iter().filter_map(Value::as_str) {
        let entregado = recibos_con_ruta(root)
            .into_iter()
            .any(|(i, _, d)| i == id && texto(&d, "status") == "delivered");
        if entregado {
            let cambio = Cambio {
                quitar: SIN_LINEA.iter().map(|s| (*s).to_string()).collect(),
                ..Cambio::default()
            };
            recibo_escritor::actualizar(root, id, &cambio, "descartar")?;
        }
    }
    Ok(hecho.get("linea").cloned().unwrap_or(Value::Null))
}
