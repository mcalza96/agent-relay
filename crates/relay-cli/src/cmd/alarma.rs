//! `relay alarma`: production alarms over [`relay_request::alarmas`].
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

/// Value flags of this subcommand.
const VALUE_FLAGS: &[&str] = &["--id", "--pr", "--head", "--sha", "--tipo", "--detalle"];
const USO: &str = "usage: relay alarma infra-interrumpida <root> --id ID [--pr N] \
     [--head HEAD] [--sha SHA] [--tipo TIPO] [--detalle TEXTO]";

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
    let crate::args::Parseados { pos, flags, .. } =
        crate::args::parsear(args, VALUE_FLAGS, &[], None, &[]);
    let Some(root) = pos.first().filter(|r| !r.starts_with('-')) else {
        return crate::salida::uso(USO);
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
        Err(e) if e == "missing --id" => return crate::salida::uso(USO),
        Err(e) => return crate::salida::falla("relay alarma infra-interrumpida", &e),
    };
    // The positional root goes through the single chokepoint: a flag or an
    // id answers the exact usage (exit 2) and the alarm writes nothing
    // under an unchecked path.
    let resolved = match relay_core::inbox::require_inbox_arg(Some(root), USO) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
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
        Err(e) => crate::salida::falla("relay alarma infra-interrumpida", &e),
    }
}

/// Native subcommand entry point.
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("infra-interrumpida") => infra_interrumpida(&args[1..]),
        _ => crate::salida::uso("usage: relay alarma <infra-interrumpida> ..."),
    }
}

#[cfg(test)]
mod positional_guard {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn flag_or_id_as_root_answers_usage_and_creates_nothing() {
        assert_eq!(
            run(&args(&["infra-interrumpida", "--help", "--id", "1"])),
            2
        );
        assert_eq!(run(&args(&["infra-interrumpida", "G-1", "--id", "1"])), 2);
        assert!(
            !std::path::Path::new("--help").exists()
                && !std::path::Path::new("G-1").exists(),
            "a flag or an id as <root> must not create directories"
        );
    }
}
