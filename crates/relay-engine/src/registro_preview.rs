//! PREVIEW-FUERA (RUST-66 B): ports `register._preview_pr`,
//! `_pr_registration` (observation without `require_open`),
//! `_pr_viejo_cerrado_sin_mergear`, `state._commit`, `_integrated` and
//! `registrar_sin_preview`. The only preview record is the empty one: the
//! PR is observed outside the lock and the receipt changes only if it is
//! still the photo that was observed.

use crate::lanzamiento;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_git::github::pulls;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::register_pr::validacion::{entrega_corresponde, validar_registro, Observada};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

fn texto<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// `rev-parse <sha>^{commit}` of a 7–40 hex sha.
pub fn commit(git: &dyn Git, project: &Path, valor: &str) -> Result<String, String> {
    if !(7..=40).contains(&valor.len()) || !valor.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("se requiere un SHA de commit".to_string());
    }
    git.correr(project, &["rev-parse", &format!("{valor}^{{commit}}")])
        .map(|s| s.trim().to_string())
        .map_err(|e| e.to_string())
}

/// Whether the delivered `tip` reached `sha`: ancestor, or every commit
/// already applied (`git cherry` all `-`). Unknown is an error.
pub fn integrado(
    git: &dyn Git,
    project: &Path,
    base: &str,
    sha: &str,
    tip: &str,
) -> Result<bool, String> {
    if git
        .correr(project, &["merge-base", "--is-ancestor", tip, sha])
        .is_ok()
    {
        return Ok(true);
    }
    // `--is-ancestor` exits 1 for "no"; anything else is a git failure.
    git.correr(project, &["cat-file", "-e", &format!("{tip}^{{commit}}")])
        .map_err(|_| "no se pudo comprobar la integración".to_string())?;
    let lineas = git
        .correr(project, &["cherry", sha, tip, base])
        .map_err(|e| e.to_string())?;
    let lineas: Vec<&str> = lineas.lines().collect();
    Ok(!lineas.is_empty() && lineas.iter().all(|l| l.starts_with("- ")))
}

fn plano(v: &Value) -> BTreeMap<String, String> {
    [
        "id",
        "project",
        "branch",
        "base",
        "gestion",
        "directory",
        "session",
    ]
    .iter()
    .filter_map(|k| {
        let x = v.get(*k)?;
        Some((
            (*k).to_string(),
            x.as_str().map_or_else(|| x.to_string(), str::to_string),
        ))
    })
    .collect()
}

/// The PR fields observed for `data` (`pr`, `pr_repo`, `pr_branch`,
/// `pr_head`, `pr_title`, maybe `pr_reemplazado`).
pub fn observar(
    entry: &Value,
    data: &Value,
    pr: u64,
    git: &dyn Git,
    forja: &dyn GitHub,
) -> Result<Map<String, Value>, String> {
    entrega_corresponde(&plano(entry), &plano(data))?;
    let project = Path::new(texto(entry, "project").unwrap_or_default());
    let repo = project.to_string_lossy();
    let ver = |n: u64| pulls::identidad(forja, &repo, n, false).map_err(|e| e.to_string());
    let pr_dato = data.get("pr").and_then(Value::as_u64);
    let observada = ver(pr)?;
    let (mut vieja_cerrada, mut mismo_head) = (None, None);
    if let Some(viejo) = pr_dato.filter(|v| *v != pr) {
        let vieja = ver(viejo)?;
        let crudo = forja.api(&repo, &format!("repos/{}/pulls/{viejo}", vieja.repo))?;
        let v: Value = serde_json::from_str(&crudo).map_err(|_| "respuesta de PR inválida")?;
        let o = v.as_object().ok_or("respuesta de PR inválida")?;
        vieja_cerrada = Some(
            o.get("state").and_then(Value::as_str) == Some("closed")
                && o.get("merged") != Some(&Value::Bool(true))
                && o.get("merged_at").is_none_or(Value::is_null),
        );
        mismo_head = Some(vieja.head == observada.head);
    }
    git.correr(project, &["check-ref-format", "--branch", &observada.rama])
        .map_err(|e| e.to_string())?;
    let estado = texto(data, "status").unwrap_or_default();
    let contiene = if estado == "delivered"
        && data
            .get("reubicando")
            .is_none_or(|r| r.is_null() || r == &json!(false))
    {
        let head = commit(git, project, observada.head.as_str())?;
        let tip = texto(data, "commit").unwrap_or_default();
        let base = texto(entry, "base").unwrap_or_default();
        Some(integrado(git, project, base, &head, tip)?)
    } else {
        None
    };
    let reemplazo = validar_registro(
        estado,
        pr_dato,
        pr,
        None,
        None,
        None,
        data.get("reubicando")
            .is_some_and(|r| !r.is_null() && r != &json!(false)),
        texto(data, "pr_repo"),
        &Observada {
            numero: pr,
            repo: observada.repo.clone(),
            rama: observada.rama.clone(),
            head: observada.head.as_str().to_string(),
        },
        None,
        vieja_cerrada,
        mismo_head,
        contiene,
        texto(entry, "id").unwrap_or_default(),
        texto(entry, "linea"),
    )?;
    let mut fuera = Map::new();
    fuera.insert("pr".into(), json!(pr));
    fuera.insert("pr_repo".into(), json!(observada.repo));
    fuera.insert("pr_branch".into(), json!(observada.rama));
    fuera.insert("pr_head".into(), json!(observada.head.as_str()));
    fuera.insert("pr_title".into(), json!(observada.titulo));
    if let Some(r) = reemplazo {
        fuera.insert("pr_reemplazado".into(), json!(r));
    }
    Ok(fuera)
}

/// Writes the empty preview of request `id` (never over a real one).
pub fn registrar_sin_preview(
    root: &Path,
    id: &str,
    pr: Option<u64>,
    git: &dyn Git,
    forja: &dyn GitHub,
) -> Result<Value, String> {
    // FUENTE-UNICA-R3 item 8: the previous receipt comes through the
    // single reader (`mostrar_recibos`, table first — a `--retry` launch
    // never projects the file and the native row stands in), never from a
    // hand-built `{id}.delivery` path.
    let previo: Value =
        crate::receipt_base::show(root, id).ok_or_else(|| format!("{id}: recibo ilegible"))?;
    if previo
        .get("preview")
        .is_some_and(|p| !p.is_null() && p != &json!("") && p != &json!(false))
    {
        return Err(format!(
            "el pedido {id} ya tiene preview real; no se pisa con --sin-preview"
        ));
    }
    let entry = lanzamiento::entrada(root, id, git)?;
    if previo.get("pr").is_none() {
        return Err("el PM debe registrar-pr antes del preview".to_string());
    }
    let numero = pr
        .or_else(|| previo.get("pr").and_then(Value::as_u64))
        .unwrap_or(0);
    let mut datos = observar(&entry, &previo, numero, git, forja)?;
    let visto = datos.get("pr_head").cloned().unwrap_or(Value::Null);
    if previo.get("pr_head").is_some_and(|h| h != &visto) {
        return Err("el head del PR cambió; el PM debe registrar-pr tras revisarlo".to_string());
    }
    datos.insert("preview".into(), Value::Null);
    datos.insert("preview_current".into(), json!(false));
    let cambio = Cambio {
        datos,
        esperado: Some(previo),
        mensaje_cambio: Some(
            "el pedido cambió durante la observación del PR; repite registrar-preview; no se registra"
                .to_string(),
        ),
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "registrar-preview")
}
