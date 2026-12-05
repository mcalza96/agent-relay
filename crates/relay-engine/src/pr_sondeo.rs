//! Sondeo GitHub tras el binario (RUST-63).
#![forbid(unsafe_code)]
use crate::pr_vigia::{self, ErrorForja, EstadoPr, Forja, Vigia, Vigilado};
use relay_core::ids::{NumeroPr, PedidoId, Sha};
use relay_core::GitHub;
use relay_git::{es_repositorio, GhCli, GitCli};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
fn transitorio(d: &str) -> bool {
    d.to_lowercase().contains("rate limit")
}
fn fallo(arg: &str, detalle: &str) -> String {
    if transitorio(detalle) {
        format!("transitorio: gh {arg}: {detalle}")
    } else {
        format!("gh {arg}: {detalle}")
    }
}
fn fallo_git(e: &relay_git::Error) -> String {
    let t = e.to_string();
    if transitorio(&t) {
        format!("transitorio: {t}")
    } else {
        t
    }
}
struct ForjaGh {
    repo: String,
    nombre: String,
}
impl Forja for ForjaGh {
    fn vista(&mut self, pr: NumeroPr) -> Result<pr_vigia::VistaPr, ErrorForja> {
        let ruta = format!("repos/{}/pulls/{}", self.nombre, pr.get());
        let crudo = GhCli.api(&self.repo, &ruta).map_err(|d| {
            if transitorio(&d) {
                ErrorForja::Transitorio(d)
            } else {
                ErrorForja::Duro(d)
            }
        })?;
        let v: Value = serde_json::from_str(&crudo)
            .map_err(|_| ErrorForja::Duro("respuesta de PR inválida".into()))?;
        vista_de_api(&v).ok_or_else(|| ErrorForja::Duro("respuesta de PR inválida".into()))
    }
}
pub fn vista_de_api(v: &Value) -> Option<pr_vigia::VistaPr> {
    let m = v.as_object()?;
    let fusionado = m.get("merged").and_then(Value::as_bool).unwrap_or(false);
    let crudo = m.get("state").and_then(Value::as_str)?;
    let estado = if fusionado {
        EstadoPr::Mergeada
    } else {
        match crudo {
            "open" => EstadoPr::Abierta,
            "closed" => EstadoPr::Cerrada,
            _ => return None,
        }
    };
    let cabeza = m.get("head")?.get("sha")?.as_str()?;
    if Sha::nuevo(cabeza.to_string()).is_err() {
        return None;
    }
    let fusion = m
        .get("merge_commit_sha")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            m.get("mergeCommit")?
                .as_object()?
                .get("oid")?
                .as_str()
                .map(str::to_string)
        });
    Some(pr_vigia::VistaPr {
        estado,
        cabeza: cabeza.to_string(),
        fusion,
    })
}
pub fn op_identidad(payload: &Value) -> Result<Value, String> {
    let repo = payload
        .get("repo")
        .and_then(Value::as_str)
        .ok_or("pr.identidad: la carga trae {\"repo\": DIR}")?;
    let numero = payload
        .get("numero")
        .and_then(Value::as_u64)
        .ok_or("pr.identidad: la carga trae {\"numero\": N}")?;
    if numero < 1 {
        return Err("PR inválido".to_string());
    }
    let exigir = payload
        .get("exigir_abierta")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match relay_git::identidad(&GhCli, repo, numero, exigir) {
        Ok(id) => Ok(
            json!({"pr": id.numero, "pr_repo": id.repo, "pr_branch": id.rama, "pr_head": id.head.as_str(), "pr_title": id.titulo}),
        ),
        Err(e) => Err(fallo_git(&e)),
    }
}
pub fn op_abiertas(payload: &Value) -> Result<Value, String> {
    let repo = payload
        .get("repo")
        .and_then(Value::as_str)
        .ok_or("pr.abiertas: la carga trae {\"repo\": DIR}")?;
    let gh = GhCli;
    let origen = gh
        .repo_visto(repo)
        .map_err(|d| fallo("config --get remote.origin.url", &d))?;
    let forja = gh.nombre_forja(repo).map_err(|d| fallo("repo view", &d))?;
    if !es_repositorio(&forja) || forja.to_lowercase() != origen.to_lowercase() {
        return Err(
            "GitHub devolvió un repositorio distinto de origin o sin identidad válida".into(),
        );
    }
    let crudo = gh
        .api(
            repo,
            &format!("repos/{forja}/pulls?state=open&base=main&per_page=100"),
        )
        .map_err(|d| fallo("api pulls", &d))?;
    let mut encontradas = Vec::new();
    for pagina in paginas(&crudo)? {
        let lista = pagina
            .as_array()
            .ok_or("respuesta de PRs paginada inválida")?;
        for pr in lista {
            if pr.get("state").and_then(Value::as_str) == Some("closed")
                || pr.get("draft").and_then(Value::as_bool).unwrap_or(false)
            {
                continue;
            }
            if pr
                .get("base")
                .and_then(|b| b.get("ref"))
                .and_then(Value::as_str)
                != Some("main")
            {
                continue;
            }
            validar_abierta(&forja, pr)?;
            encontradas.push(pr.clone());
        }
    }
    Ok(json!({"nombre": forja, "pulls": encontradas}))
}
pub fn paginas(crudo: &str) -> Result<Vec<Value>, String> {
    let v: Value = serde_json::from_str(crudo).map_err(|_| "respuesta de PRs paginada inválida")?;
    let lista = v.as_array().ok_or("respuesta de PRs paginada inválida")?;
    if lista.iter().all(|p| p.is_array()) {
        return Ok(lista.clone());
    }
    if lista.iter().all(|p| p.is_object()) {
        return Ok(vec![v]);
    }
    Err("respuesta de PRs paginada inválida".into())
}
pub fn validar_abierta(forja: &str, pr: &Value) -> Result<(), String> {
    let numero = pr.get("number").and_then(Value::as_u64).unwrap_or(0);
    let cabeza = pr
        .get("head")
        .and_then(|h| h.get("sha"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let base_repo = pr
        .get("base")
        .and_then(|b| b.get("repo"))
        .and_then(|r| r.get("full_name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let url = pr.get("html_url").and_then(Value::as_str).unwrap_or("");
    let (esquema, resto) = url.split_once("://").unwrap_or(("", ""));
    let (anfitrion, ruta) = resto.split_once('/').unwrap_or(("", ""));
    let ok = pr.get("state").and_then(Value::as_str) == Some("open")
        && pr.get("draft").and_then(Value::as_bool) == Some(false)
        && numero >= 1
        && pr.get("title").is_some_and(|t| t.is_string())
        && !url.is_empty()
        && cabeza.len() == 40
        && cabeza.bytes().all(|b| b.is_ascii_hexdigit())
        && base_repo == forja
        && esquema == "https"
        && !anfitrion.is_empty()
        && ruta.trim_end_matches('/') == format!("{forja}/pull/{numero}");
    if ok {
        Ok(())
    } else {
        Err("PR sin identidad, estado o repositorio verificable".into())
    }
}
pub fn op_cierres(payload: &Value) -> Result<Value, String> {
    let repo = payload
        .get("repo")
        .and_then(Value::as_str)
        .ok_or("pr.cierres: la carga trae {\"repo\": DIR}")?;
    let nombre = payload
        .get("nombre")
        .and_then(Value::as_str)
        .ok_or("pr.cierres: la carga trae {\"nombre\": owner/name}")?;
    let entrega = payload.get("entrega").cloned().unwrap_or(Value::Null);
    let numero = entrega.get("pr").and_then(Value::as_u64);
    let rama = entrega
        .get("branch")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if rama.is_empty()
        || !rama
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || !rama
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
    {
        return Err("entrega sin rama administrada".into());
    }
    let gh = GhCli;
    let candidatos: Vec<Value> = if let Some(n) = numero {
        if n < 1 {
            return Err("número de PR inválido en entrega".into());
        }
        let crudo = gh
            .api(repo, &format!("repos/{nombre}/pulls/{n}"))
            .map_err(|d| fallo(&format!("api repos/{nombre}/pulls/{n}"), &d))?;
        vec![serde_json::from_str(&crudo).map_err(|_| "cierre sin objeto PR")?]
    } else {
        let dueno = nombre.split('/').next().unwrap_or("");
        let mut cabeza = String::new();
        for b in rama.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                cabeza.push(b as char);
            } else {
                cabeza.push_str(&format!("%{b:02X}"));
            }
        }
        let crudo = gh.api(repo, &format!("repos/{nombre}/pulls?state=closed&head={dueno}:{cabeza}&base=main&per_page=100")).map_err(|d| fallo("api pulls", &d))?;
        let mut todos = Vec::new();
        for pagina in paginas(&crudo).map_err(|_| "respuesta de cierres paginada inválida")? {
            todos.extend(
                pagina
                    .as_array()
                    .ok_or("respuesta de cierres paginada inválida")?
                    .clone(),
            );
        }
        todos
    };
    let esperada = entrega
        .get("pr_branch")
        .and_then(Value::as_str)
        .unwrap_or(&rama)
        .to_string();
    let mut validados = Vec::new();
    for pr in &candidatos {
        validar_cierre(nombre, &esperada, numero, pr)?;
        validados.push(pr.clone());
    }
    if validados.len() > 1 {
        return Err("más de un PR de cierre para la misma entrega; requiere revisión".into());
    }
    Ok(json!({"cierres": validados}))
}
pub fn validar_cierre(
    nombre: &str,
    esperada: &str,
    numero: Option<u64>,
    pr: &Value,
) -> Result<(), String> {
    if !pr.is_object() {
        return Err("cierre sin objeto PR".into());
    }
    let base = pr
        .get("base")
        .filter(|b| b.is_object())
        .cloned()
        .unwrap_or(Value::Null);
    let cabeza = pr
        .get("head")
        .filter(|h| h.is_object())
        .cloned()
        .unwrap_or(Value::Null);
    let num = pr.get("number").and_then(Value::as_u64).unwrap_or(0);
    let base_ok = base.get("ref").and_then(Value::as_str) == Some("main")
        && base
            .get("repo")
            .and_then(|r| r.get("full_name"))
            .and_then(Value::as_str)
            == Some(nombre);
    let cabeza_ok = cabeza.get("ref").and_then(Value::as_str) == Some(esperada);
    if !base_ok || !cabeza_ok || num < 1 || numero.is_some_and(|n| num != n) {
        return Err("PR de cierre no corresponde a la entrega/repositorio".into());
    }
    let url = pr.get("html_url").and_then(Value::as_str).unwrap_or("");
    let (esquema, resto) = url.split_once("://").unwrap_or(("", ""));
    let (anfitrion, ruta) = resto.split_once('/').unwrap_or(("", ""));
    if esquema != "https"
        || anfitrion.is_empty()
        || ruta.trim_end_matches('/') != format!("{nombre}/pull/{num}")
    {
        return Err("URL inválida del PR de cierre".into());
    }
    Ok(())
}
pub fn op_vigilar(payload: &Value) -> Result<Value, String> {
    let repo = payload
        .get("repo")
        .and_then(Value::as_str)
        .ok_or("pr.vigilar: la carga trae {\"repo\": DIR}")?;
    let base = payload
        .get("base")
        .and_then(Value::as_str)
        .unwrap_or("main");
    let turno = payload.get("turno").and_then(Value::as_u64).unwrap_or(0);
    let camino_estado = payload
        .get("estado")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let lista = payload
        .get("vigilados")
        .and_then(Value::as_array)
        .ok_or("pr.vigilar: la carga trae {\"vigilados\": [...]}")?;
    if lista.is_empty() {
        return Ok(json!({"mergeados": [], "consultas": 0}));
    }
    let nombre = GhCli
        .repo_visto(repo)
        .map_err(|d| fallo("config --get remote.origin.url", &d))?;
    let mut vigilados = Vec::new();
    for v in lista {
        let pedido = v
            .get("pedido")
            .and_then(Value::as_str)
            .ok_or("pr.vigilar: vigilado sin {\"pedido\"}")?;
        let pr = v
            .get("pr")
            .and_then(Value::as_u64)
            .ok_or("pr.vigilar: vigilado sin {\"pr\"}")?;
        let cabezas: Vec<Sha> = v
            .get("cabezas")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter_map(|s| Sha::nuevo(s.to_string()).ok())
                    .collect()
            })
            .unwrap_or_default();
        vigilados.push(Vigilado {
            pedido: PedidoId::nuevo(pedido.to_string()).map_err(|e| e.to_string())?,
            pr: NumeroPr::nuevo(pr).map_err(|e| e.to_string())?,
            cabezas,
            repo: PathBuf::from(repo),
        });
    }
    let mut vigia = match camino_estado.clone() {
        Some(c) if !c.as_os_str().is_empty() => {
            Vigia::cargar(&c, pr_vigia::TOPE_CONSULTAS, pr_vigia::ESPERA_TRANSITORIO)
        }
        _ => Vigia::nuevo(pr_vigia::TOPE_CONSULTAS, pr_vigia::ESPERA_TRANSITORIO),
    };
    let mut forja = ForjaGh {
        repo: repo.to_string(),
        nombre,
    };
    let salida = vigia.tick(turno, &vigilados, &mut forja, &GitCli, base);
    if let Some(c) = camino_estado {
        if !c.as_os_str().is_empty() {
            let _ = vigia.guardar(&c);
        }
    }
    let _ = Path::new(repo);
    Ok(
        json!({"mergeados": salida.mergeados.iter().map(|m| json!({"pedido": m.pedido.to_string(), "pr": m.pr.get(), "sha": m.sha.as_str()})).collect::<Vec<_>>(), "consultas": salida.consultas}),
    )
}
