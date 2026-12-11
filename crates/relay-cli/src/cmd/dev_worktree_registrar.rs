//! `relay dev_worktree registrar-pr <root> (--pedido ID | --linea L) --pr N
//! --sha SHA [--sin-rojo MOTIVO] [--candados-ok MOTIVO] [--estado-ok MOTIVO]
//! [--regate MOTIVO] [--completo]` (RUST-66 B): registration is native.
//! `--sin-rojo` and `--candados-ok` are the owner's: each needs a decision or
//! typed authorization that cites it. `--regate` is accepted for the old CLI;
//! registration runs no suite, so it has no effect.

use relay_config::roles;
use relay_engine::avanzar::FINAL;
use relay_engine::avisos_real::{config_de, EntornoReal};
use relay_engine::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_engine::firmante::{adapters, dir_adapters, sesion_registrada, Firmante, SistemaReal};
use relay_engine::lanzamiento::entrada;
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

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}

fn falla(e: &str) -> i32 {
    eprintln!(
        "error: {e}\nNo retires manualmente la entrega. Usa el inbox registrado y \
         conserva el error completo (sin ocultarlo con tail)."
    );
    2
}

/// Line requests not final and already integrated (`line_requests` +
/// `linea_integrada`).
fn de_linea(root: &Path, linea: &str) -> Vec<String> {
    relay_request::recibos::recibos_con_ruta(root)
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

/// `args` start at `registrar-pr`.
pub fn run(args: &[String]) -> i32 {
    let root = args.iter().enumerate().skip(1).find_map(|(i, a)| {
        (!a.starts_with("--") && !CON_VALOR.contains(&args[i - 1].as_str())).then_some(a)
    });
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree registrar-pr <root> (--pedido ID | --linea L) --pr N --sha SHA");
        return 2;
    };
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
    let (pedido, linea) = (flag(args, "--pedido"), flag(args, "--linea"));
    if pedido.is_some() == linea.is_some() {
        return falla("registrar-pr exige --pedido o --linea, uno solo");
    }
    let Some(pr) = flag(args, "--pr").and_then(|p| p.parse::<u64>().ok()) else {
        return falla("--pr debe ser entero positivo");
    };
    let Some(sha) = flag(args, "--sha") else {
        return falla("--sha es obligatorio");
    };
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    let (sin_rojo, candados) = (flag(args, "--sin-rojo"), flag(args, "--candados-ok"));
    for (accion, motivo) in [("sin-rojo", sin_rojo), ("candados-ok", candados)] {
        if let Some(motivo) = motivo.filter(|m| !m.trim().is_empty()) {
            let e = Exigencia {
                buzon,
                accion,
                motivo,
                root: &root,
                base: &root,
                tipo: Some(accion),
                ticket: pedido,
            };
            if let Err(e) = exigir_decision_dueno(&e) {
                return falla(&e);
            }
        }
    }
    let Some(repo) = crate::raiz::raiz_repo() else {
        return falla("no se encontró la raíz de agent-relay (ni checkout ni skill instalada)");
    };
    let lista = adapters(&dir_adapters(&repo));
    let propio = roles::harness(&config_de(&repo).roles_vigentes(), "dev")
        .unwrap_or_default()
        .to_string();
    let sistema = SistemaReal;
    let firmante = Firmante {
        root: &root,
        adapters: &lista,
        propio: &propio,
        sistema: &sistema,
    };
    let firma = match sesion_registrada(&firmante, buzon) {
        Ok(f) => f,
        Err(e) => return falla(&e),
    };
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    let entorno = EntornoReal {
        root: root.clone(),
        relay: Some(relay.clone()),
    };
    let ids: Vec<String> = match (pedido, linea) {
        (Some(p), _) => vec![p.to_string()],
        (None, Some(l)) => de_linea(&root, l),
        (None, None) => Vec::new(),
    };
    let mut forja = GhCli;
    let mut filas = Vec::new();
    for id in &ids {
        let project = match entrada(&root, id, &GitCli) {
            Ok(e) => e
                .get("project")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            Err(e) => return falla(&e),
        };
        let mut r = Registro {
            root: &root,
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
        match registrar(&mut r) {
            Ok(fila) => filas.push(fila),
            Err(e) => return falla(&e),
        }
    }
    let salida = if linea.is_some() {
        Value::Array(filas)
    } else {
        filas.pop().unwrap_or(Value::Null)
    };
    if args.iter().any(|a| a == "--completo") {
        println!("{salida}");
    } else {
        println!("{}", crate::dev_worktree::resumir(salida, &root));
    }
    0
}
