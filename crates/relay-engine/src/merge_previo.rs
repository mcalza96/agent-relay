//! What a merge can know without a suite, checked before it queues
//! (RUST-66 B): ports `merge_precheck.prechequear` and `_falta_preview`.
//! A doomed merge never takes a gate turn. It writes nothing and runs no
//! tests. The frontier stays with the worker (`close._merge_pr` and
//! `register`), which checks it again before anything reaches main.

use crate::firma_nativa::{self, Juicio};
use relay_core::texto::primera_linea;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::Value;
use std::path::Path;

const MAIN: &str = "refs/remotes/origin/main";

/// What a precheck reads.
pub struct Previo<'a> {
    pub project: &'a Path,
    pub root: &'a Path,
    pub gestion: &'a Path,
    pub pr: u64,
    pub head: Option<&'a str>,
    pub candados_ok: Option<&'a str>,
    pub merge_auto: bool,
    pub linea: Option<&'a str>,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
}

/// Whether a receipt of the PR has no preview registered (neither real
/// nor `--sin-preview`); unreadable receipts do not decide.
#[must_use]
pub fn falta_preview(root: &Path, pr: u64) -> bool {
    let ids = recibos::pedidos_de_pr(root, pr);
    let docs = crate::receipt_base::docs_de(root, &ids);
    ids.iter().any(|id| {
        docs.get(id).cloned().flatten().is_some_and(|d| {
            d.get("pr").and_then(Value::as_u64) == Some(pr) && d.get("preview").is_none()
        })
    })
}

/// `(state, head)` of the PR from the forge, or `None` without an answer.
fn vista(p: &Previo) -> Option<(String, String)> {
    let repo = p.project.to_string_lossy();
    let nombre = p.forja.nombre_forja(&repo).ok()?;
    let texto = p
        .forja
        .api(&repo, &format!("repos/{nombre}/pulls/{}", p.pr))
        .ok()?;
    let v = crate::merged_watch::PrView::from_rest(&serde_json::from_str(&texto).ok()?)?;
    let estado = match v.state {
        crate::merged_watch::PrState::Open => "OPEN",
        crate::merged_watch::PrState::Merged => "MERGED",
        crate::merged_watch::PrState::Closed => "CLOSED",
    };
    Some((estado.to_string(), v.head))
}

/// Paths both sides touched since their base: the candidates for a text
/// conflict, for the message only.
fn en_conflicto(git: &dyn Git, project: &Path, main: &str, head: &str) -> Vec<String> {
    let Ok(base) = git.correr(project, &["merge-base", main, head]) else {
        return Vec::new();
    };
    let lado = |punta: &str| -> Vec<String> {
        git.correr(project, &["diff", "--name-only", base.trim(), punta])
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default()
    };
    let de_main = lado(main);
    lado(head)
        .into_iter()
        .filter(|f| de_main.contains(f))
        .collect()
}

/// `(clean, conflicted files)` of merging `head` onto `main`, untouched tree.
pub fn previa_fusion(
    git: &dyn Git,
    project: &Path,
    main: &str,
    head: &str,
) -> Result<(bool, Vec<String>), String> {
    match git.correr(
        project,
        &["merge-tree", "--write-tree", "--no-messages", main, head],
    ) {
        Ok(_) => Ok((true, Vec::new())),
        Err(relay_git::Error::Git { detalle, .. })
            if detalle.is_empty() || detalle.contains("conflict") =>
        {
            Ok((false, en_conflicto(git, project, main, head)))
        }
        Err(e) => Err(format!(
            "no se pudo pre-chequear la fusión ({e}); no se mergeó"
        )),
    }
}

/// Why a merge may not queue: the signature policy is unmet (the merge
/// waits for a signature), or any other check refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Freno {
    Firma(String),
    Otro(String),
}

impl Freno {
    #[must_use]
    pub fn motivo(&self) -> &str {
        match self {
            Freno::Firma(m) | Freno::Otro(m) => m,
        }
    }
}

/// `None` when the merge may queue; else the reason of the first check
/// that fails. Order: config, the PR's request, the open PR on that head
/// (already merged is no refusal), signatures, preview (manual merge with
/// UI), text conflict, deleted assertions. Without git or the forge it does
/// not refuse: the worker decides.
#[must_use]
pub fn prechequear(p: &Previo) -> Option<Freno> {
    let cfg = match relay_config::proyecto::leer(p.project) {
        Ok(c) => c,
        Err(e) => {
            return Some(Freno::Otro(primera_linea(
                &e.to_string(),
                "rechazado sin detalle",
            )))
        }
    };
    if recibos::pedidos_de_pr(p.root, p.pr).is_empty() {
        return Some(Freno::Otro(format!(
            "PR #{} sin pedido: la línea o el pedido ya no tiene entregas para mergear",
            p.pr
        )));
    }
    let vista = vista(p);
    if vista.as_ref().is_some_and(|(e, _)| e == "MERGED") {
        return None;
    }
    let actual = vista.as_ref().map(|(_, h)| h.clone());
    if let Some((estado, h)) = &vista {
        if estado != "OPEN" || p.head.is_some_and(|x| x != h) {
            let corto = |s: &str| s.chars().take(12).collect::<String>();
            return Some(Freno::Otro(format!(
                "PR #{} no está abierta con el head {} ({estado}, {}): el head fue modificado",
                p.pr,
                p.head.map_or_else(|| "None".to_string(), corto),
                corto(h)
            )));
        }
    }
    let head = p.head.map(str::to_string).or(actual)?;
    let ui = match firma_nativa::ui_de_pr(p.root, p.pr, p.git) {
        Ok(u) => u != Some(false),
        Err(e) => return Some(Freno::Otro(primera_linea(&e, "rechazado sin detalle"))),
    };
    let juicio = Juicio {
        project: p.project,
        root: p.root,
        gestion: p.gestion,
        pr: p.pr,
        sha: &head,
        ui: Some(ui),
        git: p.git,
    };
    if let Err(m) = firma_nativa::juzgar(&juicio) {
        return Some(Freno::Firma(primera_linea(&m, "política sin cumplir")));
    }
    if !p.merge_auto && ui && falta_preview(p.root, p.pr) {
        return Some(Freno::Otro(p.linea.map_or_else(
            || {
                "registra el preview (relay dev_worktree registrar-preview) o --sin-preview antes del merge"
                    .to_string()
            },
            |l| format!("registra el preview de la línea (registrar-preview --linea {l}) antes del merge"),
        )));
    }
    let main = p.git.correr(p.project, &["rev-parse", MAIN]).ok()?;
    let main = main.trim();
    p.git
        .correr(
            p.project,
            &["cat-file", "-e", &format!("{head}^{{commit}}")],
        )
        .ok()?;
    let al_dia = relay_git::ancestro(p.git, p.project, main, &head).unwrap_or(false);
    if !al_dia {
        match previa_fusion(p.git, p.project, main, &head) {
            Ok((true, _)) => {}
            Ok((false, archivos)) => {
                let lista: Vec<&str> = archivos.iter().take(5).map(String::as_str).collect();
                return Some(Freno::Otro(format!(
                    "el PR #{} atrasa origin/main con conflictos de texto ({}): ponla al día y \
vuelve a registrar",
                    p.pr,
                    lista.join(", ")
                )));
            }
            Err(_) => return None,
        }
    }
    let globs = cfg
        .tests_glob
        .clone()
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string());
    match relay_gate::borrados::revisar(p.git, p.project, &head, p.candados_ok, &globs) {
        Ok(relay_gate::borrados::Salida::Pasa(_)) => None,
        Ok(relay_gate::borrados::Salida::Rechazo(t)) => {
            Some(Freno::Otro(primera_linea(&t, "rechazado sin detalle")))
        }
        Err(e) => Some(Freno::Otro(primera_linea(&e, "rechazado sin detalle"))),
    }
}
