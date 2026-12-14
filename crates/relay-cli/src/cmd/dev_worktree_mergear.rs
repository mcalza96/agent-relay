//! `relay dev_worktree mergear <root> (--pedido ID | --pr N) [--candados-ok M]
//! [--sin-rojo M] [--head SHA] [--merge-auto] [--completo]`: queues the merge,
//! native. A queued merge resolves without touching the launcher: the motor's
//! `lanzar` rule launches from its own tick; a refusal changes nothing.

use crate::args::{flag, flag_present, posicional};
use relay_engine::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_engine::merge_cli::{mergear, Mergear};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use std::path::{Path, PathBuf};

/// `args` start at `mergear`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = ["--pedido", "--pr", "--candados-ok", "--sin-rojo", "--head"];
    let root = posicional(&args[1..], &con_valor);
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree mergear <root> (--pedido ID | --pr N)");
        return 2;
    };
    let root = match relay_config::raiz_buzon(Path::new(&root)) {
        Ok(buzon) => buzon,
        Err(e) => return falla(&e),
    };
    let pr = match flag(args, "--pr").map(str::parse::<u64>) {
        None => None,
        Some(Ok(n)) => Some(n),
        Some(Err(_)) => return falla("--pr debe ser entero positivo"),
    };
    if flag(args, "--pedido").is_some() == pr.is_some() {
        return falla("indica --pedido o --pr (uno solo)");
    }
    // `--sin-rojo` and `--candados-ok` are the owner's: each needs a recorded
    // decision that cites it.
    let buzon = std::env::var("AGENT_RELAY_BUZON").unwrap_or_default();
    for accion in ["sin-rojo", "candados-ok"] {
        let Some(motivo) = flag(args, &format!("--{accion}")).filter(|m| !m.trim().is_empty())
        else {
            continue;
        };
        let e = Exigencia {
            buzon: buzon.trim(),
            accion,
            motivo,
            root: &root,
            base: &root,
            tipo: Some(accion),
            ticket: flag(args, "--pedido"),
        };
        if let Err(e) = exigir_decision_dueno(&e) {
            return falla(&e);
        }
    }
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    let hecho = mergear(&Mergear {
        root: &root,
        pedido: flag(args, "--pedido"),
        pr,
        candados_ok: flag(args, "--candados-ok"),
        sin_rojo: flag(args, "--sin-rojo"),
        head: flag(args, "--head"),
        merge_auto: flag_present(args, "--merge-auto"),
        git: &GitCli,
        forja: &GhCli,
        relay: &relay,
    });
    match hecho {
        Ok(v) => {
            if flag_present(args, "--completo") {
                println!("{v}");
            } else {
                println!("{}", crate::dev_worktree::resumir(v, Path::new(&root)));
            }
            0
        }
        Err(e) => falla(&e),
    }
}

fn falla(e: &str) -> i32 {
    eprintln!(
        "error: {e}\nNo retires manualmente la entrega. Usa el inbox registrado y \
         conserva el error completo (sin ocultarlo con tail)."
    );
    2
}
