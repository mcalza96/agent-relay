//! Native gathering of the signature judgement (RUST-66 B): ports
//! `ui_de_pr`, `_ui_de_recibo`, `_ticket_pide_preview`, `_ui_en_diff`,
//! `_sesion_de_buzon` and `_juzgar` from `scripts/worktree/approvals.py`.
//! Since PUNTO-UNICO-MERGE the judgement is one question - is there an
//! `Approved` in force over the head? - and the merge decision
//! ([`relay_core::merge_decision`]) owns the policy. This module only reads
//! receipts, tickets, the sessions registry, the project config, the event
//! log and git.

use relay_config::proyecto::{self, UiValor};
use relay_core::evento::ApprovalSource;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::{json, Value};
use std::path::Path;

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
            zonas.is_empty() || crate::firmar::toca_zona(zonas, &refs)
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
    pub git: &'a dyn Git,
}

/// One approval the log recorded, as [`juzgar`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aprobacion {
    /// The head the approval was given on.
    pub head: String,
    /// Who decided it (`Approved.source`; a legacy row reads by signer).
    pub source: ApprovalSource,
    /// `head` is not the judged one: the same merged tree covers it.
    pub heredada: bool,
    /// The signer, when the row names one.
    pub por: Option<String>,
    /// The row's note (the owner's `/merge` URL lives here).
    pub nota: Option<String>,
}

/// The strength of an approval source for the zone rule: the supervisor and
/// the owner sign, the reviewers and the PM only decide outside a zone.
fn rango(source: ApprovalSource) -> u8 {
    match source {
        ApprovalSource::Owner | ApprovalSource::Supervisor => 3,
        ApprovalSource::Reviewers => 2,
        ApprovalSource::Pm => 1,
    }
}

/// The one signature question (PUNTO-UNICO-MERGE): is there an `Approved` in
/// force over `j.sha`? The exact head wins over an inherited one; another
/// head covers when its fusion with main is the same tree (FIRMA-DELTA,
/// COLA-REUBICA-ARBOL). `None` means the signature is missing. Which
/// sources count is the merge decision's rule, not this reader's.
pub fn juzgar(j: &Juicio) -> Result<Option<Aprobacion>, String> {
    let registrado = recibos::head_registrado(j.root, j.pr)?;
    crate::firmar::cabeza_ok(registrado.as_deref(), j.sha, j.pr)?;
    let pedidos = recibos::pedidos_de_pr(j.root, j.pr);
    let mut candidatas: Vec<Aprobacion> = Vec::new();
    // The event log: every source, with the head it was given on.
    if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(j.root)) {
        for fila in relay_log::aprobaciones(&base).map_err(|e| e.to_string())? {
            let Some(pedido) = fila.get("pedido").and_then(Value::as_str) else {
                continue;
            };
            if !pedidos.iter().any(|p| p == pedido) {
                continue;
            }
            let Some(head) = fila.get("head").and_then(Value::as_str) else {
                continue;
            };
            let Some(source) = fila
                .get("source")
                .and_then(Value::as_str)
                .and_then(ApprovalSource::parse)
            else {
                continue;
            };
            candidatas.push(Aprobacion {
                head: head.to_string(),
                source,
                heredada: false,
                por: fila
                    .get("actor")
                    .and_then(Value::as_str)
                    .filter(|a| !a.is_empty())
                    .map(str::to_string),
                nota: fila
                    .get("nota")
                    .and_then(Value::as_str)
                    .filter(|n| !n.is_empty())
                    .map(str::to_string),
            });
        }
    }
    // The signature rows as the readers knew them (the legacy frozen file is
    // imported into the log, never a second source): a role signature is the
    // supervisor's, a row without a signer the PM's.
    for fila in recibos::firmas_de_pr(j.gestion, j.pr) {
        let Some(head) = fila.get("sha").and_then(Value::as_str) else {
            continue;
        };
        let por = fila.get("por").and_then(Value::as_str).unwrap_or_default();
        let con_firmante = ["harness", "sesion"]
            .iter()
            .any(|k| fila.get(*k).is_some_and(|v| !v.is_null()));
        let source = if con_firmante || matches!(por, "po" | "tecnica") {
            ApprovalSource::Supervisor
        } else {
            ApprovalSource::de_firmante(false)
        };
        candidatas.push(Aprobacion {
            head: head.to_string(),
            source,
            heredada: false,
            por: (!por.is_empty()).then(|| por.to_string()),
            nota: fila
                .get("nota")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty())
                .map(str::to_string),
        });
    }
    let mut exacta: Option<Aprobacion> = None;
    let mut heredada: Option<Aprobacion> = None;
    for aprob in candidatas {
        if aprob.head == j.sha {
            if exacta
                .as_ref()
                .is_none_or(|a| rango(aprob.source) > rango(a.source))
            {
                exacta = Some(aprob);
            }
            continue;
        }
        if heredada
            .as_ref()
            .is_none_or(|a| rango(aprob.source) > rango(a.source))
            && crate::firmar::sha_valido(&aprob.head)
            && relay_git::fusion::misma_fusion(j.git, j.project, &aprob.head, j.sha, None)
        {
            heredada = Some(Aprobacion {
                heredada: true,
                ..aprob
            });
        }
    }
    Ok(exacta.or(heredada))
}

/// The signature that covers `j.sha` ([`juzgar`]): the head it was given on
/// (`j.sha` itself, or another head with the same merged tree), who signed
/// and whether it is the owner's `/merge`. `None` without an approval. The
/// queue records an inherited approval from it (EVENTO-APROBADA,
/// COLA-REUBICA-ARBOL).
pub fn firma_que_cubre(j: &Juicio) -> Result<Option<Cobertura>, String> {
    let Some(aprob) = juzgar(j)? else {
        return Ok(None);
    };
    let del_dueno = aprob.source == ApprovalSource::Owner
        || merge_dueno_de_pr(j.root, j.pr).iter().any(|(h, url)| {
            *h == aprob.head
                && aprob
                    .nota
                    .as_deref()
                    .is_some_and(|n| n.contains(url.as_str()))
        });
    Ok(Some(Cobertura {
        head: aprob.head,
        del_dueno,
        por: aprob.por,
        source: if del_dueno {
            ApprovalSource::Owner
        } else {
            aprob.source
        },
        heredada: aprob.heredada,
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
    /// Who decided it.
    pub source: ApprovalSource,
    /// Another head with the same merged tree covers the judged one.
    pub heredada: bool,
}
