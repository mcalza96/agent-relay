//! `registrar-pr --pedido-propio` (MERGE-PR-DEL-PO): a request with no dev
//! for a PR the PO opened itself.
//!
//! A merge goes through a request. A PR the PO opens by hand has none, so
//! `aprobar` and `mergear` refuse it ("PR sin pedido") and the only way out
//! was the owner's urgent route. This creates the missing request the same
//! way the launcher does (receipt, `Lanzado`, `Arrancado`, `Entregado`), so
//! from there `registrar-pr`, `aprobar`, the queue gate and `mergear` run
//! unchanged. Nothing here relaxes a gate and no verdict is written.
//!
//! What is refused (fail closed, nothing written):
//! - a caller that is not the `po` mailbox;
//! - a PR that is not open, or whose head is not `sha`;
//! - a PR authored by someone other than the forge account the caller runs as;
//! - a line PR (`pm/*`: those go through `--linea`) and a dev PR (`dev/*`:
//!   those already have their request).
//!
//! Review: the author is the PO, so its own `revisar ok` is refused
//! (`revisar_aplicar`); a PM's verdict or the owner's `/merge` after the last
//! commit is what lets it merge.

use crate::avisos_real::buzon_de_rol;
use crate::lanzador::registrar::registrar as registrar_lanzamiento;
use crate::lanzador::reserva::escribir;
use crate::lanzador::tick::qdir;
use crate::lanzamiento::ubicacion;
use relay_core::ids::PedidoId;
use relay_core::json::texto;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::path::Path;

/// What `--pedido-propio` receives.
pub struct Propio<'a> {
    pub root: &'a Path,
    /// The application's main checkout.
    pub project: &'a Path,
    pub pr: u64,
    pub sha: &'a str,
    /// `AGENT_RELAY_BUZON` of the caller.
    pub buzon: &'a str,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    /// Instant the events are stamped with.
    pub cuando: &'a str,
}

/// Id of the request that stands for PR `pr`.
#[must_use]
pub fn pedido_de(pr: u64) -> String {
    format!("PO-{pr}")
}

/// Session id a own request carries: one per request, so the launcher's
/// "one live session per request" check never ties two of them together.
#[must_use]
pub fn sesion_propia(id: &str) -> String {
    format!("propio-{id}")
}

fn lleno<'a>(v: &'a Value, ruta: &[&str]) -> &'a str {
    let mut actual = v;
    for clave in ruta {
        actual = actual.get(*clave).unwrap_or(&Value::Null);
    }
    actual.as_str().unwrap_or_default()
}

/// Creates the request of PR `pr` and returns its id. Idempotent: a second
/// call for the same PR answers the same id and writes nothing.
pub fn crear(p: &Propio<'_>) -> Result<String, String> {
    let po = buzon_de_rol(p.root, "po").unwrap_or_default();
    if p.buzon.is_empty() || p.buzon != po {
        return Err(format!(
            "--pedido-propio es del rol po: el buzón «{}» no lo es (el del po es «{po}»); un PR \
             de otro autor entra por su pedido o su línea",
            p.buzon
        ));
    }
    let repo = p.project.to_string_lossy().into_owned();
    let nombre = p.forja.nombre_forja(&repo)?;
    let crudo = p
        .forja
        .api(&repo, &format!("repos/{nombre}/pulls/{}", p.pr))?;
    let pr: Value =
        serde_json::from_str(&crudo).map_err(|_| format!("respuesta de PR #{} inválida", p.pr))?;
    if lleno(&pr, &["state"]) != "open" {
        return Err(format!(
            "el PR #{} no está abierto: no se crea pedido propio",
            p.pr
        ));
    }
    let rama = lleno(&pr, &["head", "ref"]);
    if rama.starts_with("pm/") {
        return Err(format!(
            "el PR #{} es de la línea «{rama}»: va por `registrar-pr --linea`, no por --pedido-propio",
            p.pr
        ));
    }
    if rama.starts_with("dev/") {
        return Err(format!(
            "el PR #{} es de la rama de dev «{rama}»: ya tiene su pedido; usa `registrar-pr --pedido`",
            p.pr
        ));
    }
    if lleno(&pr, &["head", "sha"]) != p.sha {
        return Err(
            "el SHA revisado no corresponde al head real del PR: no se crea pedido propio"
                .to_string(),
        );
    }
    if lleno(&pr, &["head", "repo", "full_name"]) != lleno(&pr, &["base", "repo", "full_name"]) {
        return Err(format!(
            "el PR #{} viene de un fork: no se crea pedido propio",
            p.pr
        ));
    }
    let autor = lleno(&pr, &["user", "login"]);
    let yo_crudo = p.forja.api(&repo, "user")?;
    let yo: Value =
        serde_json::from_str(&yo_crudo).map_err(|_| "respuesta de usuario inválida".to_string())?;
    let yo = lleno(&yo, &["login"]);
    if autor.is_empty() || autor != yo {
        return Err(format!(
            "el PR #{} es de «{autor}» y quien llama corre como «{yo}»: --pedido-propio solo \
             acepta un PR del propio autor",
            p.pr
        ));
    }

    let id = pedido_de(p.pr);
    PedidoId::nuevo(id.as_str()).map_err(|e| format!("id inválido ({e})"))?;
    if relay_log::launches_at(p.root)
        .iter()
        .any(|e| texto(e, "id") == id)
    {
        return Ok(id);
    }
    p.git
        .correr(p.project, &["fetch", "origin", "main"])
        .map_err(|e| e.to_string())?;
    let base = p
        .git
        .correr(p.project, &["rev-parse", "origin/main"])
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    let gestion = relay_config::gestion_declarada(p.project);
    let (directorio, _) = ubicacion(p.project, &id);
    let entrada = json!({
        "id": id,
        "ticket": id,
        "pm": p.buzon,
        "from": p.buzon,
        "title": lleno(&pr, &["title"]),
        "project": p.project,
        "directory": directorio,
        "branch": rama,
        "rama_pr": rama,
        "base": base,
        "gestion": gestion,
    });
    let mut encolado = entrada.as_object().cloned().unwrap_or_default();
    encolado.insert("status".into(), json!("encolado"));
    let ruta = qdir(p.root).join(format!("{id}.json"));
    escribir(p.root, &ruta, &Value::Object(encolado), p.cuando)?;
    registrar_lanzamiento(p.root, &entrada, &sesion_propia(&id), "", None, p.cuando)?;
    let mut datos = Map::new();
    datos.insert("commit".into(), json!(p.sha));
    datos.insert("propio".into(), json!(p.buzon));
    let cambio = Cambio {
        a: Some("delivered".to_string()),
        datos,
        ..Cambio::default()
    };
    recibo_escritor::actualizar(p.root, &id, &cambio, "pedido-propio")?;
    Ok(id)
}
