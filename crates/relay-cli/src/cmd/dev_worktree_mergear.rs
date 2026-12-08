//! `relay dev_worktree mergear <root> (--pedido ID | --pr N) [--candados-ok M]
//! [--sin-rojo M] [--head SHA] [--merge-auto] [--completo]`: queues the
//! merge, native (was `approvals._mergear_encolado`).

use relay_engine::decision_dueno::{exigir_decision_dueno, Exigencia};
use relay_engine::merge_cli::{mergear, Mergear};
use relay_git::arbol::GitCli;
use relay_git::github::GhCli;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}

/// `args` start at `mergear`.
pub fn run(args: &[String]) -> i32 {
    let con_valor = ["--pedido", "--pr", "--candados-ok", "--sin-rojo", "--head"];
    let root = args.iter().enumerate().skip(1).find_map(|(i, a)| {
        (!a.starts_with("--") && !con_valor.contains(&args[i - 1].as_str())).then_some(a)
    });
    let Some(root) = root else {
        eprintln!("uso: relay dev_worktree mergear <root> (--pedido ID | --pr N)");
        return 2;
    };
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
    let pr = match flag(args, "--pr").map(str::parse::<u64>) {
        None => None,
        Some(Ok(n)) => Some(n),
        Some(Err(_)) => return falla("--pr debe ser entero positivo"),
    };
    if flag(args, "--pedido").is_some() == pr.is_some() {
        return falla("indica --pedido o --pr (uno solo)");
    }
    // ROLES-CONFIG: `--sin-rojo` and `--candados-ok` are the owner's: each
    // needs a recorded decision that cites it.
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
        merge_auto: args.iter().any(|a| a == "--merge-auto"),
        git: &GitCli,
        forja: &GhCli,
        relay: &relay,
    });
    concluir(
        hecho,
        || crate::dev_worktree_cerrar::soltar_lanzador(&root),
        |v| {
            if args.iter().any(|a| a == "--completo") {
                println!("{v}");
            } else {
                println!("{}", crate::dev_worktree::resumir(v, Path::new(&root)));
            }
        },
    )
}

/// FONDO-A-EVENTOS: a queued merge frees a slot, so the launcher is
/// released; a refusal releases nothing.
fn concluir(
    hecho: Result<Value, String>,
    soltar: impl FnOnce(),
    imprimir: impl FnOnce(Value),
) -> i32 {
    match hecho {
        Ok(v) => {
            soltar();
            imprimir(v);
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

#[cfg(test)]
mod tests {
    use super::concluir;
    use serde_json::json;
    use std::cell::Cell;

    /// Was `test_fondo_a_eventos` (mergear half): a queued merge releases
    /// the launcher, a refused one does not.
    #[test]
    fn only_a_queued_merge_releases_the_launcher() {
        let soltado = Cell::new(0);
        let ok = concluir(Ok(json!({})), || soltado.set(soltado.get() + 1), |_| {});
        assert_eq!((ok, soltado.get()), (0, 1));
        let no = concluir(Err("no".into()), || soltado.set(soltado.get() + 1), |_| {});
        assert_eq!((no, soltado.get()), (2, 1));
    }
}
