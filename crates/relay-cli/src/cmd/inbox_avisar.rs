//! `relay inbox avisar` (RUST-93B2-HUBS-OPS B1): the production door over
//! [`relay_avisos::envio::enviar`] (routing + dedup + replacement + wake).
//!
//! Python callers (`gate/queue_exec`, `sweep/watch`, `sweep/skill_sync`,
//! `cli/relay`, `board/launchable`, `worktree/delivery`,
//! `worktree/evidence`) invoke this subcommand instead of importing
//! `messaging.routing`: no routing logic stays in Python. The notice world
//! is [`relay_engine::avisos_real::EntornoReal`], the same one every engine
//! writer shares.
//!
//! `relay inbox avisar <root> --clase C --remitente R --texto T
//! [--pm P] [--ticket K] [--pr N] [--objeto O] [--head H] [--hecho F]`:
//! prints the id of the row written (or reused) and exits 0; a consultable
//! class prints nothing. Misuse exits 2, a rejected notice exits 1.

use relay_avisos::envio::Envio;
use relay_engine::avisos_real::EntornoReal;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Value flags of this subcommand.
const VALUE_FLAGS: &[&str] = &[
    "--clase",
    "--remitente",
    "--texto",
    "--pm",
    "--ticket",
    "--pr",
    "--objeto",
    "--head",
    "--hecho",
];

fn usage() -> i32 {
    eprintln!(
        "usage: relay inbox avisar <root> --clase CLASE --remitente REMITENTE --texto TEXTO \
         [--pm BUZON] [--ticket ID] [--pr N] [--objeto OBJETO] [--head HEAD] [--hecho HECHO]"
    );
    2
}

fn fail(reason: &str) -> i32 {
    eprintln!("relay inbox avisar: {reason}");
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

/// The relay waking a mailbox: the installed binary, never a wake under the
/// suite (same rule as `inbox send`: `SCRUM_TEST_REPO` launches nothing).
fn relay_para_despertar() -> Option<PathBuf> {
    if std::env::var("SCRUM_TEST_REPO").is_ok_and(|v| !v.trim().is_empty()) {
        return None;
    }
    std::env::current_exe().ok()
}

/// Native subcommand entry point.
pub fn run(args: &[String]) -> i32 {
    let (pos, flags) = parse_args(args);
    let Some(root) = pos.first() else {
        return usage();
    };
    let (Some(clase), Some(remitente), Some(texto)) = (
        flags.get("--clase"),
        flags.get("--remitente"),
        flags.get("--texto"),
    ) else {
        return usage();
    };
    if root.starts_with('-') || clase.is_empty() || remitente.is_empty() || texto.is_empty() {
        return usage();
    }
    let pr: Option<u64> = match flags.get("--pr") {
        None => None,
        Some(raw) => match raw.parse() {
            Ok(n) => Some(n),
            Err(_) => return fail(&format!("invalid --pr {raw:?}")),
        },
    };
    let resolved = relay_core::inbox::resolve_inbox(Path::new(root));
    let entorno = EntornoReal {
        root: resolved.clone(),
        relay: relay_para_despertar(),
    };
    let envio = Envio {
        clase,
        remitente,
        texto,
        ticket: flags.get("--ticket").map(String::as_str),
        pr,
        pm: flags.get("--pm").map(String::as_str),
        objeto: flags.get("--objeto").map(String::as_str),
        head: flags.get("--head").map(String::as_str),
        hecho: flags.get("--hecho").map(String::as_str),
    };
    match relay_avisos::envio::enviar(&resolved, &envio, &entorno) {
        Ok(Some(mid)) => {
            println!("{mid}");
            0
        }
        Ok(None) => 0,
        Err(e) => fail(&e),
    }
}
