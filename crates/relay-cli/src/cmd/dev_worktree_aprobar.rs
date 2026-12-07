//! `relay dev_worktree aprobar <root> --pr N --sha SHA [--nota T]
//! [--candados-ok MOTIVO] [--sin-preview] [--completo]` (RUST-66 B): the
//! signature is native. `--candados-ok` is the owner's: it needs a decision
//! or typed authorization that cites it, as in the Python CLI.

use relay_config::roles;
use relay_engine::aprobar::{aprobar, Aprobacion};
use relay_engine::avisos_real::config_de;
use relay_engine::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_engine::firmante::{adapters, dir_adapters, Firmante, SistemaReal};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use std::path::{Path, PathBuf};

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

/// `args` start at `aprobar`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = ["--pr", "--sha", "--nota", "--candados-ok"];
    let root = args.iter().enumerate().skip(1).find_map(|(i, a)| {
        (!a.starts_with("--") && !con_valor.contains(&args[i - 1].as_str())).then_some(a)
    });
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree aprobar <root> --pr N --sha SHA");
        return 2;
    };
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
    let Some(pr) = flag(args, "--pr").and_then(|p| p.parse::<u64>().ok()) else {
        return falla("--pr debe ser entero positivo");
    };
    let Some(sha) = flag(args, "--sha") else {
        return falla("--sha es obligatorio");
    };
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    let candados = flag(args, "--candados-ok");
    if let Some(motivo) = candados.filter(|m| !m.trim().is_empty()) {
        let e = Exigencia {
            buzon,
            accion: "candados-ok",
            motivo,
            root: &root,
            base: &root,
            tipo: Some("candados-ok"),
            ticket: None,
        };
        if let Err(e) = exigir_decision_dueno(&e) {
            return falla(&e);
        }
    }
    let Some(repo) = crate::enrutador::raiz_repo() else {
        return falla("no se encontró la raíz de agent-relay (scripts/cli/relay.py)");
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
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    let resultado = aprobar(&Aprobacion {
        root: &root,
        pr,
        sha,
        nota: flag(args, "--nota"),
        candados_ok: candados,
        sin_preview: args.iter().any(|a| a == "--sin-preview"),
        buzon,
        firmante: &firmante,
        git: &GitCli,
        forja: &GhCli,
        relay: &relay,
    });
    match resultado {
        Ok(fila) => {
            if args.iter().any(|a| a == "--completo") {
                println!("{fila}");
            } else {
                println!("{}", crate::dev_worktree::resumir(fila, Path::new(&root)));
            }
            0
        }
        Err(e) => falla(&e),
    }
}
