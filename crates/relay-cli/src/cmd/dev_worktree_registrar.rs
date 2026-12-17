//! `relay dev_worktree registrar-pr <root> (--pedido ID | --linea L |
//! --pedido-propio) --pr N --sha SHA [--sin-rojo MOTIVO] [--candados-ok MOTIVO]
//! [--estado-ok MOTIVO] [--regate MOTIVO] [--completo]`: registration is native.
//! `--pedido-propio` (the `po` mailbox only) first creates the request of a PR
//! the PO opened itself (`relay_engine::pedido_propio`), then registers it. `--sin-rojo` and
//! `--candados-ok` are the owner's: each needs a decision or typed
//! authorization that cites it. `--regate` is accepted but has no effect:
//! registration runs no suite.

use crate::args::{flag, flag_present, posicional};
use relay_avisos::envio::Entorno;
use relay_config::roles;
use relay_core::json::texto;
use relay_engine::avanzar::FINAL;
use relay_engine::avisos_real::{config_de, EntornoReal};
use relay_engine::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_engine::firmante::{adapters, dir_adapters, sesion_registrada, Firmante, SistemaReal};
use relay_engine::lanzamiento::entrada;
use relay_engine::pedido_propio::{crear, Propio};
use relay_engine::registro_pr::{registrar, Registro};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use serde_json::Value;
use std::path::{Path, PathBuf};

const CON_VALOR: [&str; 8] = [
    "--pedido",
    "--linea",
    "--pr",
    "--sha",
    "--sin-rojo",
    "--candados-ok",
    "--estado-ok",
    "--regate",
];

fn falla(e: &str) -> i32 {
    eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
    2
}

/// Line requests not final and already integrated (`line_requests` +
/// `linea_integrada`).
fn de_linea(root: &Path, linea: &str) -> Vec<String> {
    relay_log::receipts_with_path_at(root)
        .into_iter()
        .filter(|(_, _, d)| {
            d.get("linea").and_then(Value::as_str) == Some(linea)
                && !d
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|s| FINAL.contains(&relay_log::consultas::normalizar(s)))
                && d.get("linea_integrada")
                    .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
        })
        .map(|(id, _, _)| id)
        .collect()
}

/// The application's main checkout: the first entry of `git worktree list`
/// (the PO may run from one of its worktrees).
fn checkout_principal(repo: &Path) -> Result<PathBuf, String> {
    use relay_git::arbol::Git;
    let lista = GitCli
        .correr(repo, &["worktree", "list", "--porcelain"])
        .map_err(|e| e.to_string())?;
    lista
        .lines()
        .find_map(|l| l.strip_prefix("worktree "))
        .map(PathBuf::from)
        .ok_or_else(|| "no se halló el checkout principal de la aplicación".to_string())
}

/// `args` start at `registrar-pr`.
pub fn run(args: &[String]) -> i32 {
    let root = posicional(&args[1..], &CON_VALOR);
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree registrar-pr <root> (--pedido ID | --linea L | --pedido-propio) --pr N --sha SHA");
        return 2;
    };
    let root = match relay_core::inbox::require_inbox(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => return falla(&e),
    };
    match ejecutar(args, &root) {
        Ok(salida) => {
            if flag_present(args, "--completo") {
                println!("{salida}");
            } else {
                println!("{}", crate::dev_worktree::resumir(salida, &root));
            }
            0
        }
        Err(e) => falla(&e),
    }
}

fn ejecutar(args: &[String], root: &Path) -> Result<Value, String> {
    let (pedido, linea) = (flag(args, "--pedido"), flag(args, "--linea"));
    let es_propio = flag_present(args, "--pedido-propio");
    if es_propio {
        if pedido.is_some() || linea.is_some() {
            return Err("--pedido-propio no se combina con --pedido ni --linea".to_string());
        }
    } else if pedido.is_some() == linea.is_some() {
        return Err("registrar-pr exige --pedido, --linea o --pedido-propio, uno solo".to_string());
    }
    let pr = flag(args, "--pr")
        .and_then(|p| p.parse::<u64>().ok())
        .ok_or("--pr debe ser entero positivo")?;
    let sha = flag(args, "--sha").ok_or("--sha es obligatorio")?;
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    let (sin_rojo, candados) = (flag(args, "--sin-rojo"), flag(args, "--candados-ok"));
    for (accion, motivo) in [("sin-rojo", sin_rojo), ("candados-ok", candados)] {
        if let Some(motivo) = motivo.filter(|m| !m.trim().is_empty()) {
            exigir_decision_dueno(&Exigencia {
                buzon,
                accion,
                motivo,
                root,
                base: root,
                tipo: Some(accion),
                ticket: pedido,
            })?;
        }
    }
    let repo = crate::raiz::raiz_repo().ok_or(crate::raiz::ROOT_NOT_FOUND)?;
    let lista = adapters(&dir_adapters(&repo));
    let propio = roles::harness(&config_de(&repo).roles_vigentes(), "dev")
        .unwrap_or_default()
        .to_string();
    let firmante = Firmante {
        root,
        adapters: &lista,
        propio: &propio,
        sistema: &SistemaReal,
    };
    let firma = sesion_registrada(&firmante, buzon)?;
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay: Some(relay.clone()),
    };
    let mut forja = GhCli;
    let ids: Vec<String> = match (pedido, linea) {
        (Some(p), _) => vec![p.to_string()],
        (None, Some(l)) => de_linea(root, l),
        (None, None) if es_propio => {
            let principal = checkout_principal(&repo)?;
            let cuando = Entorno::cuando(&entorno);
            vec![crear(&Propio {
                root,
                project: &principal,
                pr,
                sha,
                buzon,
                git: &GitCli,
                forja: &forja,
                cuando: &cuando,
            })?]
        }
        (None, None) => Vec::new(),
    };
    let mut filas = Vec::new();
    for id in &ids {
        let project = texto(&entrada(root, id, &GitCli)?, "project").to_string();
        let mut r = Registro {
            root,
            request_id: id,
            pr,
            sha,
            via_linea: linea.is_some(),
            sin_rojo,
            candados_ok: candados,
            estado_ok: flag(args, "--estado-ok"),
            firma: firma.as_ref().map(|(h, s)| (buzon, h.as_str(), s.as_str())),
            tool: &repo,
            cupo: crate::deploy::cupo(&project),
            git: &GitCli,
            forja: &mut forja,
            relay: &relay,
            entorno: &entorno,
        };
        filas.push(registrar(&mut r)?);
    }
    Ok(if linea.is_some() {
        Value::Array(filas)
    } else {
        filas.pop().unwrap_or(Value::Null)
    })
}
