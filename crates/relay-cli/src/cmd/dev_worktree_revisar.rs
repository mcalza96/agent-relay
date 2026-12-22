//! `relay dev_worktree revisar <id> ok|devuelve|anula [--motivo M] [--causa C] [--root R]
//! [--completo]`: the PM/PO verdict, native. `devuelve` exige `--motivo` y
//! `--causa` de la lista cerrada (`relay_log::REVISION_CAUSES`).

use crate::args::{flag, flag_present};
use relay_engine_entrega::revisar_aplicar::{revisar, Revision};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use std::path::{Path, PathBuf};

pub fn uso() -> String {
    format!(
        "uso: relay dev_worktree revisar <id> ok|devuelve|anula [--motivo M] [--causa {}] [--root R]",
        relay_log::revision_choice_syntax()
    )
}

/// `args` start at `revisar`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = ["--motivo", "--causa", "--root"];
    let posicionales: Vec<&str> = args
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(i, a)| !a.starts_with("--") && !con_valor.contains(&args[i - 1].as_str()))
        .map(|(_, a)| a.as_str())
        .collect();
    // Both forms are the same action: `revisar <root> <id> <veredicto>` and
    // the ticket's `revisar <id> <veredicto>` with `--root` (or the cwd's).
    let (raiz, id, veredicto) = match posicionales[..] {
        [id, veredicto] => (flag(args, "--root"), id, veredicto),
        [raiz, id, veredicto] => (Some(raiz), id, veredicto),
        _ => {
            eprintln!("{}", uso());
            return 2;
        }
    };
    if !matches!(veredicto, "ok" | "devuelve" | "anula") {
        eprintln!("error: veredicto debe ser ok, devuelve o anula");
        return 2;
    }
    let causa = flag(args, "--causa").unwrap_or_default();
    if veredicto == "devuelve" && relay_log::parse_revision_cause(causa.trim()).is_none() {
        eprintln!("error: {}", relay_log::review_usage());
        return 2;
    }
    let root = match raiz {
        Some(r) => match relay_core::inbox::require_inbox(Path::new(r)) {
            Ok(buzon) => buzon,
            Err(e) => {
                eprintln!("error: {e}");
                return 2;
            }
        },
        None => relay_config::gestion_declarada(&std::env::current_dir().unwrap_or_default())
            .join("inbox"),
    };
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    if veredicto == "anula" {
        let motivo = flag(args, "--motivo").unwrap_or_default();
        return match relay_engine_entrega::revisar_aplicar::anular(&root, id, motivo, buzon.trim())
        {
            Ok(fila) => {
                println!("{fila}");
                0
            }
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        };
    }
    let relay = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
    let hecho = revisar(&Revision {
        root: &root,
        id,
        veredicto,
        motivo: flag(args, "--motivo").unwrap_or_default(),
        causa: causa.trim(),
        por: buzon.trim(),
        git: &GitCli,
        forja: &GhCli,
        relay: &relay,
    });
    match hecho {
        Ok(h) => {
            if let Some(m) = h.marcar {
                println!("{m}");
            }
            let revisiones = h
                .fila
                .get("revisiones")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            if flag_present(args, "--completo") {
                println!("{}", h.fila);
            } else {
                println!("{}", crate::dev_worktree::resumir(h.fila, Path::new(&root)));
            }
            if let Some(revisiones) = revisiones {
                println!("{revisiones}");
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}
