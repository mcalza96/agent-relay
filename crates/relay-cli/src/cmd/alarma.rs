//! `relay alarma` (RUST-93B2-HUBS-OPS B3): production alarms over
//! [`relay_request::alarmas`].
//!
//! `relay alarma infra-interrumpida <root> --id ID [--pr N] [--head H]
//! [--sha S] [--detalle D]`: the live case is `gate_ejecutar`, which
//! invokes this subcommand instead of importing `worktree.approvals` for
//! the notice. Routing, dedup and replacement live in
//! [`relay_request::alarmas::alarma_infra_interrumpida`]; this file only
//! gathers the CLI argv into the queue row the alarm reads.
//!
//! Exit 0 prints the notice text; exit 0 with no output means the fact was
//! already noticed (the caller treats it like `None`).

use relay_gate::cola::Entrada;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

/// Value flags of this subcommand.
const VALUE_FLAGS: &[&str] = &["--id", "--pr", "--head", "--sha", "--tipo", "--detalle"];

fn usage() -> i32 {
    eprintln!(
        "usage: relay alarma infra-interrumpida <root> --id ID [--pr N] \
         [--head HEAD] [--sha SHA] [--tipo TIPO] [--detalle TEXTO]"
    );
    2
}

fn fail(reason: &str) -> i32 {
    eprintln!("relay alarma infra-interrumpida: {reason}");
    1
}

fn parse_args(args: &[String]) -> (Vec<String>, HashMap<String, String>) {
    let mut pos = Vec::new();
    let mut flags = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if VALUE_FLAGS.contains(&a.as_str()) && i + 1 < args.len() {
            flags.insert(a.clone(), args[i + 1].clone());
            i += 2;
        } else {
            pos.push(a.clone());
            i += 1;
        }
    }
    (pos, flags)
}

/// The relay waking a mailbox: nothing under the suite (same rule as
/// `inbox send`: `SCRUM_TEST_REPO` launches nothing).
pub(crate) fn relay_para_despertar() -> Option<std::path::PathBuf> {
    if std::env::var("SCRUM_TEST_REPO").is_ok_and(|v| !v.trim().is_empty()) {
        return None;
    }
    std::env::current_exe().ok()
}

/// The queue row the alarm reads: only the fields
/// `alarma_infra_interrumpida` looks at (`id`, `pr`, `head`, `sha`).
fn fila(flags: &HashMap<String, String>) -> Result<Entrada, String> {
    let Some(id) = flags.get("--id").filter(|s| !s.is_empty()) else {
        return Err("missing --id".to_string());
    };
    let pr: Option<u64> = match flags.get("--pr") {
        None => None,
        Some(raw) => Some(raw.parse().map_err(|_| format!("invalid --pr {raw:?}"))?),
    };
    serde_json::from_value::<Entrada>(json!({
        "id": id,
        "pr": pr,
        "head": flags.get("--head"),
        "sha": flags.get("--sha"),
        "tipo": flags.get("--tipo"),
    }))
    .map_err(|e| format!("invalid row ({e})"))
}

fn infra_interrumpida(args: &[String]) -> i32 {
    let (pos, flags) = parse_args(args);
    let Some(root) = pos.first().filter(|r| !r.starts_with('-')) else {
        return usage();
    };
    let detalle = flags.get("--detalle").cloned().unwrap_or_else(|| {
        pos[1..]
            .iter()
            .filter(|a| !a.starts_with('-'))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    });
    let fila = match fila(&flags) {
        Ok(fila) => fila,
        Err(e) if e == "missing --id" => return usage(),
        Err(e) => return fail(&e),
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: resolved.clone(),
        relay: relay_para_despertar(),
    };
    match relay_request::alarmas::alarma_infra_interrumpida(&resolved, &fila, &detalle, &entorno) {
        Ok(Some(texto)) => {
            println!("{texto}");
            0
        }
        Ok(None) => 0,
        Err(e) => fail(&e),
    }
}

/// Native subcommand entry point.
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("infra-interrumpida") => infra_interrumpida(&args[1..]),
        _ => {
            eprintln!("usage: relay alarma <infra-interrumpida> ...");
            2
        }
    }
}
