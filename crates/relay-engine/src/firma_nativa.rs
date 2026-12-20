//! Native gathering of the signature judgement (RUST-66 B): ports
//! `ui_de_pr`, `_ui_de_recibo`, `_ticket_pide_preview`, `_ui_en_diff`,
//! `_sesion_de_buzon`, `_sign_payload`, `_juzgar`
//! from `scripts/worktree/approvals.py` and `devueltas` from review.py.
//! The decisions stay where they are (`op_ui`, `op_review_brakes`,
//! [`firmar::exigir`]); this module only reads receipts, tickets, the
//! sessions registry, the project config and git.

use crate::firmar::{self, Exigir, FirmaUsada};
use relay_config::proyecto::{self, UiValor};
use relay_config::roles;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::{json, Map, Value};
use std::path::Path;

const ROLES: [&str; 2] = ["po", "tecnica"];

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty())
}

/// The receipts of PR `pr`: `(id, data)`; an unreadable one is `{}`.
fn recibos_de_pr(root: &Path, pr: u64) -> Vec<(String, Value)> {
    let ids = recibos::pedidos_de_pr(root, pr);
    let docs = crate::receipt_base::docs_de(root, &ids);
    ids.into_iter()
        .map(|id| {
            let d = docs
                .get(&id)
                .cloned()
                .flatten()
                .unwrap_or_else(|| json!({}));
            (id, d)
        })
        .collect()
}

/// Whether a header line says `preview: si` (`_TICKET_PREVIEW`).
fn linea_pide_preview(linea: &str) -> bool {
    let l = linea.trim().to_lowercase();
    let resto = ["preview:", "**preview:**", "**preview**:"]
        .iter()
        .find_map(|p| {
            l.strip_prefix(p).or_else(|| {
                // `preview :` with blanks before the colon.
                (*p == "preview:")
                    .then(|| l.strip_prefix("preview"))
                    .flatten()
                    .map(str::trim_start)
                    .and_then(|r| r.strip_prefix(':'))
            })
        });
    resto.is_some_and(|r| r.trim() == "si")
}

/// Whether the request's ticket declares `preview: si` in its header.
fn ticket_pide_preview(root: &Path, datos: &Value) -> bool {
    let gestion = s(datos, "gestion")
        .map(std::path::PathBuf::from)
        .or_else(|| root.parent().map(Path::to_path_buf));
    let ticket = s(datos, "ticket")
        .map(str::to_string)
        .or_else(|| s(datos, "id").map(|i| i.split("--").next().unwrap_or(i).to_string()));
    let (Some(gestion), Some(ticket)) = (gestion, ticket) else {
        return false;
    };
    let mut rutas: Vec<_> = std::fs::read_dir(&gestion)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path().join("tickets").join(format!("{ticket}.md")))
        .filter(|p| p.is_file())
        .collect();
    rutas.sort();
    let Some(texto) = rutas.first().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return false;
    };
    let mut texto = texto.trim_start();
    if texto.starts_with("# ") {
        texto = texto.split_once('\n').map_or("", |(_, r)| r).trim_start();
    }
    for linea in texto.lines() {
        if linea.trim().is_empty() || ["#", "```", "~~~"].iter().any(|p| linea.starts_with(p)) {
            break;
        }
        if linea_pide_preview(linea) {
            return true;
        }
    }
    false
}

/// Whether a file of `base...pr_head` matches a declared UI glob; fail
/// closed (true) without head or git.
fn ui_en_diff(globs: &[String], datos: &Value, git: &dyn Git) -> bool {
    let Some(head) = s(datos, "pr_head") else {
        return true;
    };
    let base = s(datos, "base").unwrap_or(relay_git::fusion::REMOTO);
    let proyecto = s(datos, "project").unwrap_or("");
    let rango = format!("{base}...{head}");
    let Ok(salida) = git.correr(Path::new(proyecto), &["diff", "--name-only", &rango]) else {
        return true;
    };
    salida
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .any(|ruta| globs.iter().any(|g| relay_rules::red::fnmatch(g, ruta)))
}

/// Paths changed by `sha` against `origin/main` (`None` when git cannot
/// tell: the caller fails closed and treats the diff as protected).
fn archivos_de_pr(project: &Path, sha: &str, git: &dyn Git) -> Option<Vec<String>> {
    let rango = format!("refs/remotes/origin/main...{sha}");
    let salida = git.correr(project, &["diff", "--name-only", &rango]).ok()?;
    Some(
        salida
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// Whether the diff of `sha` against `origin/main` touches a protected
/// zone: the reviewers decide only outside them (`revisores`). Fail
/// closed: an unknown diff, or no declared zones, counts as touching.
#[must_use]
pub fn toca_zona_pr(project: &Path, sha: &str, zonas: &[String], git: &dyn Git) -> bool {
    archivos_de_pr(project, sha, git)
        .map(|archivos| {
            let refs: Vec<&str> = archivos.iter().map(String::as_str).collect();
            zonas.is_empty() || firmar::toca_zona(zonas, &refs)
        })
        .unwrap_or(true)
}
/// The one UI rule of a PR: `None` without a delivery that says it. The
/// first receipt that decides wins (`op_ui` walks them in order).
pub fn ui_de_pr(root: &Path, pr: u64, git: &dyn Git) -> Result<Option<bool>, String> {
    let mut filas = Vec::new();
    let mut declarado = "otro";
    for (_, d) in recibos_de_pr(root, pr) {
        if d.get("pr").and_then(Value::as_u64) != Some(pr) {
            continue;
        }
        let ui = s(&d, "project")
            .and_then(|p| proyecto::leer(Path::new(p)).ok())
            .and_then(|c| c.ui);
        let globs = match &ui {
            Some(UiValor::Fijo(false)) => {
                declarado = "falso";
                None
            }
            Some(UiValor::Globs(g)) => {
                declarado = "lista";
                Some(ui_en_diff(g, &d, git))
            }
            _ => None,
        };
        let preview = d.get("preview");
        let con_valor = preview.is_some_and(|p| match p {
            Value::Null | Value::Bool(false) => false,
            Value::String(x) => !x.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
            _ => true,
        });
        filas.push(json!({
            "pr": pr, "tiene_preview": preview.is_some(), "preview": con_valor,
            "pide_preview": ticket_pide_preview(root, &d), "globs": globs,
        }));
    }
    Ok(crate::firma_ops::ui(pr, declarado, &filas))
}

/// PM brakes: a live `devuelve` on the delivered commit.
pub fn frenos(root: &Path, pr: u64) -> Result<Vec<String>, String> {
    let lista: Vec<Value> = recibos_de_pr(root, pr)
        .into_iter()
        .map(|(id, d)| {
            json!({"id": id, "commit": d.get("commit"),
                   "revision": d.get("revision").filter(|r| r.is_object())})
        })
        .collect();
    Ok(crate::revisar::frenos_sobre(&lista))
}

/// Heads the owner authorized with `/merge` on PR `pr`, paired with the
/// comment URL: the receipt marker the motor writes only after reading the
/// owner's comment. A signature whose note names the URL is the owner's.
pub fn merge_dueno_de_pr(root: &Path, pr: u64) -> Vec<(String, String)> {
    // The single receipt reader (table plus gap files): a base created by a
    // notice must not hide a receipt the files still hold.
    relay_log::receipts_at(root)
        .into_values()
        .filter(|d| {
            d.get("pr").and_then(Value::as_u64) == Some(pr)
                && d.get("status").and_then(Value::as_str) == Some("delivered")
        })
        .filter_map(|doc| {
            let marca = doc.get(crate::reglas::MARCA_FIRMA_GITHUB)?;
            let head = s(marca, "head")?;
            let url = s(marca, "nota").filter(|u| u.starts_with("https://"))?;
            Some((head.to_string(), url.to_string()))
        })
        .collect()
}

/// `(harness, session)` registered for the mailbox, if verified.
#[must_use]
pub fn sesion_de_buzon(root: &Path, buzon: &str) -> Option<(String, String)> {
    let texto = std::fs::read_to_string(root.join(".pm-sessions.json")).ok()?;
    let registro: Value = serde_json::from_str(&texto).ok()?;
    let e = registro.get(buzon)?;
    if e.get("creating").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    Some((s(e, "harness")?.to_string(), s(e, "id")?.to_string()))
}

/// What a judgement reads.
pub struct Juicio<'a> {
    pub project: &'a Path,
    pub root: &'a Path,
    pub gestion: &'a Path,
    pub pr: u64,
    pub sha: &'a str,
    /// `None` reads it from the receipts (`ui_de_pr is not False`).
    pub ui: Option<bool>,
    pub git: &'a dyn Git,
}

/// The signature that covers `j.sha` when `juzgar` passes: the head it was
/// given on (`j.sha` itself, or another head with the same merged tree),
/// who signed and whether it is the owner's `/merge`. The exact head wins
/// over an inherited one. `None` while the policy is not met. The queue
/// records an inherited approval from it (EVENTO-APROBADA,
/// COLA-REUBICA-ARBOL).
pub fn firma_que_cubre(j: &Juicio) -> Result<Option<Cobertura>, String> {
    let Ok(usadas) = juzgar(j) else {
        return Ok(None);
    };
    let firmas: Vec<(&str, &Map<String, Value>)> = usadas
        .iter()
        .filter_map(|u| {
            let sha = u.fila.get("sha").and_then(Value::as_str)?;
            firmar::sha_valido(sha).then_some((sha, &u.fila))
        })
        .collect();
    let Some((head, fila)) = firmas
        .iter()
        .find(|(sha, _)| *sha == j.sha)
        .or_else(|| firmas.first())
    else {
        return Ok(None);
    };
    let nota = fila.get("nota").and_then(Value::as_str).unwrap_or_default();
    let del_dueno = merge_dueno_de_pr(j.root, j.pr)
        .iter()
        .any(|(h, url)| h == head && nota.contains(url.as_str()));
    Ok(Some(Cobertura {
        head: (*head).to_string(),
        del_dueno,
        por: fila
            .get("por")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(str::to_string),
    }))
}

/// The signature [`firma_que_cubre`] found for a head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cobertura {
    /// The head the signature was given on.
    pub head: String,
    /// The owner's `/merge`, not the PO's own signature.
    pub del_dueno: bool,
    /// The signing role, if recorded.
    pub por: Option<String>,
}

/// The signatures that satisfy the policy, or the exact recipe: gathers the
/// `Exigir` of `j` (receipts, rows, roles, git) for the pure decision
/// [`firmar::exigir`].
pub fn juzgar(j: &Juicio) -> Result<Vec<FirmaUsada>, String> {
    let ui = match j.ui {
        Some(u) => u,
        None => ui_de_pr(j.root, j.pr, j.git)? != Some(false),
    };
    let cfg = proyecto::leer(j.project).map_err(|e| e.to_string())?;
    let mapa = relay_config::roles_efectivos(&cfg);
    let configuradas =
        (ui && !cfg.merge_autoriza.is_empty()).then_some(cfg.merge_autoriza.as_slice());
    // Outside every `[firma]` zone the reviewers decide: no signature is
    // required. Inside (or unknown diff) the PO's signature is the review;
    // the PM's `ok` is never required (its `devuelve` still brakes).
    let zonas: &[String] = cfg
        .firma
        .as_ref()
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    let en_zona = toca_zona_pr(j.project, j.sha, zonas, j.git);
    let requeridas = firmar::politica_zonas(ui, configuradas, en_zona)?;
    let registrado = recibos::head_registrado(j.root, j.pr)?;
    let frenos = frenos(j.root, j.pr)?;
    let filas: Vec<Map<String, Value>> = recibos::firmas_de_pr(j.gestion, j.pr);
    let buzon = |rol: &str| roles::buzon_de_rol(&mapa, rol).unwrap_or(rol).to_string();
    let roles_de = |b: &str| {
        ROLES
            .iter()
            .filter(|r| buzon(r) == b)
            .map(|r| (*r).to_string())
            .collect::<Vec<_>>()
    };
    let sesion = |b: &str| sesion_de_buzon(j.root, b);
    let misma = |origen: &str| {
        relay_git::fusion::misma_fusion(&GitRef(j.git), j.project, origen, j.sha, None)
    };
    let root = j.root.to_string_lossy();
    firmar::exigir(&Exigir {
        pr: j.pr,
        sha: j.sha,
        root: &root,
        registrado: registrado.as_deref(),
        frenos: &frenos,
        requeridas: &requeridas,
        filas: &filas,
        misma: &misma,
        buzon_de: &buzon,
        roles_de: &roles_de,
        sesion_de: &sesion,
    })
}

/// `&dyn Git` as an `impl Git` for the generic git helpers.
struct GitRef<'a>(&'a dyn Git);

impl Git for GitRef<'_> {
    fn correr(&self, repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
        self.0.correr(repo, args)
    }
}
