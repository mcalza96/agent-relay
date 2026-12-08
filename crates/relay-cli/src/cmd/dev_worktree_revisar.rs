//! `relay dev_worktree revisar <id> ok|devuelve [--motivo M] [--root R]
//! [--completo]` (MOTOR-REVISAR): the PM/PO verdict, native. Was
//! `worktree/review.py`.

use relay_engine::lanzamiento::gestion_de;
use relay_engine::revisar_aplicar::{revisar, Revision};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use std::path::{Path, PathBuf};

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}

/// `args` start at `revisar`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = ["--motivo", "--root"];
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
            eprintln!("uso: relay dev_worktree revisar <id> ok|devuelve [--motivo M] [--root R]");
            return 2;
        }
    };
    if !matches!(veredicto, "ok" | "devuelve") {
        eprintln!("error: veredicto debe ser ok o devuelve");
        return 2;
    }
    let root = match raiz {
        Some(r) => std::fs::canonicalize(r).unwrap_or_else(|_| PathBuf::from(r)),
        None => gestion_de(&std::env::current_dir().unwrap_or_default()).join("inbox"),
    };
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    let hecho = revisar(&Revision {
        root: &root,
        id,
        veredicto,
        motivo: flag(args, "--motivo").unwrap_or_default(),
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
            if args.iter().any(|a| a == "--completo") {
                println!("{}", h.fila);
            } else {
                println!("{}", crate::dev_worktree::resumir(h.fila, Path::new(&root)));
            }
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    }
}
