//! `relay dev_worktree registrar-pr <root> (--pedido ID | --pedido-propio
//! [--ticket ID]) --pr N --sha SHA [--sin-rojo MOTIVO] [--candados-ok MOTIVO]
//! [--estado-ok MOTIVO] [--regate MOTIVO] [--completo]`: registration is native.
//! `--pedido-propio` (the `po` mailbox only) first creates the request of a PR
//! the PO opened itself (`relay_engine::pedido_propio`), tied to the ticket it
//! implements when `--ticket` names one, then registers it. The
//! application is the checkout it runs from, or `--repo DIR`: never the tool's. `--sin-rojo` and
//! `--candados-ok` are the owner's: each needs a decision or typed
//! authorization that cites it. `--regate` is accepted but has no effect:
//! registration runs no suite.

use crate::args::{flag, flag_present, posicional};
use relay_config::roles;
use relay_core::json::texto;
use relay_engine::avisos_real::{config_de, EntornoReal};
use relay_engine::pedido_propio::{crear, Propio};
use relay_engine_base::firmante::{
    adapters, dir_adapters, sesion_registrada, Firmante, SistemaReal,
};
use relay_engine_base::lanzamiento::entrada;
use relay_engine_motor::registro_pr::{registrar, Registro};
use relay_engine_servicio::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use serde_json::Value;
use std::path::{Path, PathBuf};

const CON_VALOR: [&str; 9] = [
    "--repo",
    "--pedido",
    "--ticket",
    "--pr",
    "--sha",
    "--sin-rojo",
    "--candados-ok",
    "--estado-ok",
    "--regate",
];

pub const USO: &str = "uso: relay dev_worktree registrar-pr <root> (--pedido ID | --pedido-propio [--ticket ID]) --pr N --sha SHA";

fn falla(e: &str) -> i32 {
    eprintln!("error: {e}\n{}", crate::dev_worktree::AVISO_NO_RETIRAR);
    2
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
        eprintln!("{USO}");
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
    let pedido = flag(args, "--pedido");
    let es_propio = flag_present(args, "--pedido-propio");
    if es_propio == pedido.is_some() {
        return Err("registrar-pr exige --pedido o --pedido-propio, uno solo".to_string());
    }
    let ticket = flag(args, "--ticket");
    if ticket.is_some() && !es_propio {
        return Err(
            "--ticket solo va con --pedido-propio: un pedido lanzado ya trae su ticket".to_string(),
        );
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
    let relay = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay: Some(relay.clone()),
    };
    let mut forja = GhCli;
    let ids: Vec<String> = match pedido {
        Some(p) => vec![p.to_string()],
        None if es_propio => {
            let desde = match flag(args, "--repo") {
                Some(r) => PathBuf::from(r),
                None => std::env::current_dir().map_err(|e| e.to_string())?,
            };
            let principal = checkout_principal(&desde)?;
            // RFC 3339, as the event log requires; the avisos clock prints for people.
            let cuando = relay_core::tiempo::ahora_iso();
            vec![crear(&Propio {
                root,
                project: &principal,
                pr,
                sha,
                ticket,
                buzon,
                git: &GitCli,
                forja: &forja,
                cuando: &cuando,
            })?]
        }
        None => Vec::new(),
    };
    let mut filas = Vec::new();
    for id in &ids {
        let project = texto(&entrada(root, id, &GitCli)?, "project").to_string();
        let mut r = Registro {
            root,
            request_id: id,
            pr,
            sha,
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
    Ok(filas.pop().unwrap_or(Value::Null))
}
