//! Hosted deploy (Vercel, Netlify…) seen from GitHub, with no provider
//! credentials (RUST-66; ports `worktree/deploy.py`).
//!
//! - [`estado`]: did the integrated commit get deployed? A "rate limited" or
//!   "quota" failure is `bloqueado_cupo`: main has it, the site does not.
//! - [`cupo`]: deploys in the last 24 h; with a cap, `cerca` from 80 %.
//!
//! A repo with no hosted deploy answers `sin_estado` / 0 and nothing changes.

use relay_avisos::obligaciones::epoch_of;
use relay_core::entorno::GitHub;
use serde_json::{json, Map, Value};

const PALABRAS_CUPO: [&str; 5] = [
    "rate limit",
    "rate-limit",
    "quota",
    "cuota",
    "limit exceeded",
];
const UMBRAL_CERCA: f64 = 0.8;
const VENTANA_S: i64 = 24 * 3600;

fn estado_de(s: &Value) -> &str {
    s.get("state").and_then(Value::as_str).unwrap_or("")
}

fn url_de(s: &Value) -> Option<&str> {
    s.get("target_url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
}

fn url_nula(url: Option<&str>) -> Value {
    url.map_or(Value::Null, |u| Value::String(u.to_string()))
}

/// Pure: GitHub lists statuses newest first; the newest of each context wins.
#[must_use]
pub fn clasificar(statuses: &[Value]) -> Value {
    let mut ultimos: Vec<(&str, &Value)> = Vec::new();
    for s in statuses {
        let contexto = s.get("context").and_then(Value::as_str).unwrap_or("");
        if !ultimos.iter().any(|(c, _)| *c == contexto) {
            ultimos.push((contexto, s));
        }
    }
    if ultimos.is_empty() {
        return json!({"estado": "sin_estado"});
    }
    for (_, s) in &ultimos {
        if matches!(estado_de(s), "failure" | "error") {
            let desc = s.get("description").and_then(Value::as_str).unwrap_or("");
            let cupo = PALABRAS_CUPO
                .iter()
                .any(|p| desc.to_lowercase().contains(p));
            return json!({
                "estado": if cupo { "bloqueado_cupo" } else { "fallido" },
                "contexto": s.get("context").cloned().unwrap_or(Value::Null),
                "detalle": desc,
                "target_url": url_nula(url_de(s)),
            });
        }
    }
    if let Some(pend) = ultimos.iter().find(|(_, s)| estado_de(s) == "pending") {
        return json!({"estado": "pendiente", "target_url": url_nula(url_de(pend.1))});
    }
    let url = ultimos
        .iter()
        .filter(|(_, s)| estado_de(s) == "success")
        .find_map(|(_, s)| url_de(s));
    json!({"estado": "desplegado", "target_url": url_nula(url)})
}

/// Pure: deploys created in the window (ahora − 24 h, ahora].
#[must_use]
pub fn contar(deployments: &[Value], ahora: i64) -> u64 {
    let desde = ahora - VENTANA_S;
    let creados = deployments.iter().filter_map(|d| {
        d.get("created_at")
            .and_then(Value::as_str)
            .and_then(epoch_of)
    });
    creados.filter(|c| desde < *c && *c <= ahora).count() as u64
}

/// Pure: `AGENT_RELAY_TOPE_DESPLIEGUES` as a positive integer, else no cap.
#[must_use]
pub fn tope(valor: Option<&str>) -> Option<u64> {
    let v = valor?.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok().filter(|n| *n > 0)
}

/// Pure.
#[must_use]
pub fn evaluar_cupo(usados: u64, tope: Option<u64>) -> Value {
    match tope {
        Some(t) if t > 0 => json!({
            "ultimas_24h": usados, "tope": t, "cerca": usados as f64 >= t as f64 * UMBRAL_CERCA,
        }),
        _ => json!({"ultimas_24h": usados, "tope": null, "cerca": false}),
    }
}

fn api(gh: &dyn GitHub, project: &str, ruta: &str) -> Result<Vec<Value>, String> {
    // The origin remote names a GitHub repo with no API call (gh quota);
    // only another forge pays `gh repo view`.
    let repo = gh
        .repo_visto(project)
        .or_else(|_| gh.nombre_forja(project))?;
    let cuerpo = gh.api(project, &ruta.replace("{repo}", &repo))?;
    serde_json::from_str(&cuerpo).map_err(|e| format!("gh api: {e}"))
}

/// Deploy status of `sha` from its commit statuses.
pub fn estado(gh: &dyn GitHub, project: &str, sha: &str) -> Value {
    match api(
        gh,
        project,
        &format!("repos/{{repo}}/commits/{sha}/statuses"),
    ) {
        Ok(statuses) => {
            let mut fila = Map::new();
            fila.insert("sha".into(), sha.into());
            if let Value::Object(resto) = clasificar(&statuses) {
                fila.extend(resto);
            }
            Value::Object(fila)
        }
        Err(e) => json!({"estado": "desconocido", "detalle": e}),
    }
}

/// Deploys of the last 24 h against `tope` (`AGENT_RELAY_TOPE_DESPLIEGUES`).
pub fn cupo(gh: &dyn GitHub, project: &str, ahora: i64, tope: Option<u64>) -> Value {
    match api(gh, project, "repos/{repo}/deployments?per_page=100") {
        Ok(lista) => evaluar_cupo(contar(&lista, ahora), tope),
        Err(e) => json!({"ultimas_24h": null, "tope": tope, "cerca": false, "detalle": e}),
    }
}

/// Text for stderr when the PO or the PM must act; `None` when nothing to say.
#[must_use]
pub fn aviso(r: &Value) -> Option<String> {
    let campo = |k: &str| match r.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => "None".to_string(),
        Some(v) => v.to_string(),
    };
    match r.get("estado").and_then(Value::as_str) {
        Some("bloqueado_cupo") => Some(format!(
            "ALERTA: integrado sin desplegar — {}: {}. Producción no tiene este commit; \
             avisa al dueño y no lo des por cerrado en el sitio.",
            campo("contexto"),
            campo("detalle").trim_end_matches('.')
        )),
        Some("fallido") => Some(format!(
            "ALERTA: el despliegue falló — {}: {}.",
            campo("contexto"),
            campo("detalle")
        )),
        Some("pendiente") => Some(
            "Despliegue pendiente: confírmalo con `relay despliegue estado` antes de anunciar el cierre."
                .to_string(),
        ),
        _ if r.get("cerca").and_then(Value::as_bool) == Some(true) => Some(format!(
            "Cupo de despliegues: {}/{} en 24 h. Junta entregas en la línea en vez de un push por pedido.",
            campo("ultimas_24h"),
            campo("tope")
        )),
        _ => None,
    }
}
