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
//! - a dev PR (`dev/*`: those already have their request).
//!
//! A returned PR (`revisar devuelve` takes the receipt to `superseded`) is
//! fixed with a new head and registered again: like a PM's `lanzar --retry`,
//! that mints the next attempt of the same line (id `<line>-<n>`, same
//! ticket, `retry`), so the returned one is never read again.
//!
//! The ticket: with `--ticket T` the PR implements `T`, and its request is
//! named and stamped like any launched request of `T` (id `T--PO-<pr>`,
//! ticket `T`), so the launcher, the board and the terminal events read it
//! as `T`'s request. Without it the line is `PO-<pr>` and owns no ticket.
//!
//! Review: the PO's signature (`aprobar`) is the one review that decides, as
//! for every PR (REVISION-UNICA-PO); the owner's `/merge` after the last
//! commit still counts. A PM's `ok` is never required.

use crate::lanzador::registrar::registrar as registrar_lanzamiento;
use crate::lanzador::reserva::escribir;
use relay_config::buzon_de_rol_en;
use relay_core::ids::PedidoId;
use relay_core::json::texto;
use relay_core::GitHub;
use relay_engine_base::lanzador::tick::qdir;
use relay_engine_base::lanzamiento::ubicacion;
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
    /// The ticket the PR implements, if any.
    pub ticket: Option<&'a str>,
    /// `AGENT_RELAY_BUZON` of the caller.
    pub buzon: &'a str,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    /// Instant the events are stamped with.
    pub cuando: &'a str,
}

/// Ticket of the line of PR `pr` when it names none, and id of its first
/// attempt.
#[must_use]
pub fn pedido_de(pr: u64) -> String {
    format!("PO-{pr}")
}

/// Id of the first attempt of PR `pr`: `<ticket>--PO-<pr>` when it
/// implements `ticket` (the `<ticket>--…` shape every launched request has,
/// which the readers that take the ticket from the id rely on), else
/// [`pedido_de`].
fn linea(pr: u64, ticket: Option<&str>) -> String {
    match ticket {
        Some(t) => format!("{t}--{}", pedido_de(pr)),
        None => pedido_de(pr),
    }
}

/// Session id a own request carries: one per request, so the launcher's
/// "one live session per request" check never ties two of them together.
#[must_use]
pub fn sesion_propia(id: &str) -> String {
    format!("propio-{id}")
}

/// Whether `sesion` is the id [`sesion_propia`] gives: a request no dev ran,
/// so there is no session to observe or wait for.
#[must_use]
pub fn es_sesion_propia(sesion: &str) -> bool {
    sesion.starts_with("propio-")
}

/// Whether `id` is an own request's, in the shapes [`linea`] mints:
/// `PO-<pr>`, `PO-<pr>-<retry>`, `<ticket>--PO-<pr>` or with its retry.
#[must_use]
pub fn es_id_propio(id: &str) -> bool {
    let cola = id.rsplit("--").next().unwrap_or(id);
    let Some(resto) = cola.strip_prefix("PO-") else {
        return false;
    };
    let partes: Vec<&str> = resto.split('-').collect();
    (1..=2).contains(&partes.len())
        && partes
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn lleno<'a>(v: &'a Value, ruta: &[&str]) -> &'a str {
    let mut actual = v;
    for clave in ruta {
        actual = actual.get(*clave).unwrap_or(&Value::Null);
    }
    actual.as_str().unwrap_or_default()
}

/// Where the line of a PR stands.
enum Intento {
    /// An attempt whose receipt is not final: answered as is.
    Vivo(String),
    /// The id the next attempt takes; `retry` when an earlier one exists.
    Nuevo { id: String, retry: bool },
}

/// Whether `id` is an attempt of the line that starts at `base`: `base`
/// itself or `<base>-<n>`. By id, not by ticket: a ticket's dev requests
/// are not attempts of the PO's PR.
fn de_la_linea(id: &str, base: &str) -> bool {
    id.strip_prefix(base).is_some_and(|resto| {
        resto.is_empty()
            || resto
                .strip_prefix('-')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The attempt of the line `base` to answer. An attempt is live unless its
/// receipt is final; the next id follows the launcher's `<base>-<n>` rule.
fn intento(root: &Path, base: &str) -> Intento {
    let ids: Vec<String> = relay_log::launches_at(root)
        .iter()
        .map(|e| texto(e, "id").to_string())
        .filter(|id| de_la_linea(id, base))
        .collect();
    let final_ = |id: &str| {
        relay_log::receipt_at(root, id)
            .and_then(|r| r.get("status").and_then(Value::as_str).map(str::to_string))
            .is_some_and(|s| relay_log::consultas::es_final(&s))
    };
    if let Some(vivo) = ids.iter().find(|id| !final_(id)) {
        return Intento::Vivo(vivo.clone());
    }
    let mut id = base.to_string();
    let mut n = 0;
    while ids.contains(&id) || qdir(root).join(format!("{id}.json")).exists() {
        n += 1;
        id = format!("{base}-{n}");
    }
    Intento::Nuevo {
        id,
        retry: !ids.is_empty(),
    }
}

/// Creates the request of PR `pr` and returns its id. Idempotent: while an
/// attempt is live, a second call answers its id and writes nothing; once
/// it is final (returned, discarded) the call creates the next attempt.
pub fn crear(p: &Propio<'_>) -> Result<String, String> {
    if let Some(t) = p.ticket {
        let gestion = p.root.parent().unwrap_or(p.root);
        if !relay_core::ticket_id::es_ticket(t)
            || t.contains("--")
            || !crate::launch_check::existe_ticket(gestion, t)
        {
            return Err(format!(
                "--ticket «{t}» no es un ticket de esta gestión: sin fila ni archivo de ticket"
            ));
        }
    }
    let po = buzon_de_rol_en(p.root, "po").unwrap_or_default();
    if p.buzon.is_empty() || p.buzon != po {
        return Err(format!(
            "--pedido-propio es del rol po: el buzón «{}» no lo es (el del po es «{po}»); un PR \
             de otro autor entra por su pedido o su línea",
            p.buzon
        ));
    }
    // The application must be the one that owns this inbox: a project taken
    // from the wrong checkout (the tool's, say) would read another repo's PR.
    relay_engine_base::lanzamiento::vinculo(p.root, p.project, p.git)?;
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

    let ticket = p.ticket.map_or_else(|| pedido_de(p.pr), str::to_string);
    let (id, retry) = match intento(p.root, &linea(p.pr, p.ticket)) {
        Intento::Vivo(vivo) => return Ok(vivo),
        Intento::Nuevo { id, retry } => (id, retry),
    };
    PedidoId::nuevo(id.as_str()).map_err(|e| format!("id inválido ({e})"))?;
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
        "ticket": ticket,
        "retry": retry,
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
