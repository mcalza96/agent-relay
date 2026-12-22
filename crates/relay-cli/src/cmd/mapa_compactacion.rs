//! `relay mapa-compactacion <inbox> --sesion <sid> --worktree <dir>`
//! (MAPA-COMPACTACION): the post-compaction code map for a dev session.
//!
//! The read the opencode adapter asks on its `context` hook: the core
//! probes the harness store for a compaction since the last recorded
//! map delivery, runs `[mapa] compactacion` over the worktree's changed
//! files (`relay_engine_base::lanzador::mapa::tras_compactar`), records the
//! delivery and prints the section — or nothing. Fail-open like every
//! consulta: any failure prints nothing and exits 0, so a turn never
//! blocks on the map. The PM path asks the same core from the wake
//! (`despertar`), where the compaction motive is already known.

use std::path::{Path, PathBuf};

use relay_core::entorno::Sistema;
use relay_engine_servicio::despertar_ancla::{anotar_mapa, debe_traer_mapa, mapas_entregados};
use relay_harness::harness_opencode::OpencodeHarness;
use relay_harness::sesion::Opencode;
use relay_harness::Harness;

fn uso() -> i32 {
    eprintln!(
        "usage: relay mapa-compactacion <inbox> --sesion <sid> --worktree <dir> [--base <sha>]"
    );
    2
}

/// `(proyecto, base)` of a request worktree from its launch marker; a
/// missing marker falls back to the worktree itself and `origin/main`.
fn proyecto_y_base(worktree: &Path, base_arg: Option<String>) -> (PathBuf, String) {
    let marcador = relay_engine::delivery::marker(worktree)
        .ok()
        .flatten()
        .unwrap_or_else(|| serde_json::json!({}));
    let proyecto = relay_core::json::texto(&marcador, "project");
    let proyecto = if proyecto.is_empty() {
        worktree.to_path_buf()
    } else {
        PathBuf::from(proyecto)
    };
    let base = base_arg
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| {
            let b = relay_core::json::texto(&marcador, "base");
            if b.is_empty() {
                "origin/main".to_string()
            } else {
                b.to_string()
            }
        });
    (proyecto, base)
}

/// The section for one already-probed compaction state: `None` when the
/// session did not compact since the last delivery or the map was
/// omitted fail-open. Every attempt logs its measurement event; when
/// `anotar` holds the delivery is recorded here (the adapter prints
/// the section right after), otherwise the caller records it once the
/// injection is confirmed.
pub fn consultar(
    inbox: &Path,
    sid: &str,
    worktree: &Path,
    proyecto: &Path,
    base: &str,
    compacto: Option<bool>,
    anotar: bool,
) -> Option<String> {
    if !debe_traer_mapa(compacto) {
        return None;
    }
    if anotar {
        anotar_mapa(inbox, sid, relay_core::entorno::epoch_now() * 1000.0);
    }
    let cfg = relay_engine_servicio::wakeup_config::leer_para(Some(proyecto))
        .ok()
        .and_then(|c| c.mapa);
    let (seccion, medicion) =
        relay_engine_base::lanzador::mapa::tras_compactar(cfg.as_ref(), worktree, proyecto, base);
    relay_engine_base::lanzador::mapa::registrar_compactacion(inbox, sid, &medicion);
    seccion
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(sid) = crate::args::tomar(args, "--sesion") else {
        return uso();
    };
    let Some(worktree_raw) = crate::args::tomar(args, "--worktree") else {
        return uso();
    };
    let inbox_raw = args.iter().find(|a| !a.starts_with('-'));
    let Some(inbox_raw) = inbox_raw else {
        return uso();
    };
    // The positional inbox goes through the single chokepoint: a flag or
    // an id answers the exact usage (exit 2) and the delivery record is
    // never written under an unchecked path.
    const USO_INBOX: &str =
        "usage: relay mapa-compactacion <inbox> --sesion <sid> --worktree <dir> [--base <sha>]";
    let inbox = match relay_core::inbox::require_inbox_arg(Some(inbox_raw), USO_INBOX) {
        Ok(resuelto) => resuelto,
        Err(texto) => {
            eprintln!("{texto}");
            return 2;
        }
    };
    let worktree = PathBuf::from(&worktree_raw);
    let (proyecto, base) = proyecto_y_base(&worktree, crate::args::tomar(args, "--base"));
    let Some(tienda) = Opencode::del_entorno(&Sistema) else {
        return 0;
    };
    let harness = OpencodeHarness::en(tienda.ruta());
    let ts = mapas_entregados(&inbox).get(&sid).copied().unwrap_or(0.0);
    let compacto = harness.compacto_desde(&sid, ts);
    if let Some(seccion) = consultar(&inbox, &sid, &worktree, &proyecto, &base, compacto, true) {
        println!("{seccion}");
    }
    0
}

#[cfg(test)]
mod positional_guard {
    #[test]
    fn flag_or_id_as_inbox_answers_usage_and_creates_nothing() {
        let flag = ["--sesion", "s", "--worktree", "w", "--help"]
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>();
        assert_eq!(super::run(&flag), 2);
        let id = ["G-1", "--sesion", "s", "--worktree", "w"]
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>();
        assert_eq!(super::run(&id), 2);
        assert!(
            !std::path::Path::new("--help").exists() && !std::path::Path::new("G-1").exists(),
            "a flag or an id as <inbox> must not create directories"
        );
    }
}
