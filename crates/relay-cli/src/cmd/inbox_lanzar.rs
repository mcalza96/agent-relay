//! `relay inbox lanzar`: enqueues one dev request and fires the
//! `lanzar` event so the launcher consumer runs now.

use relay_core::entorno::Sistema;
use relay_engine::consumidor::{asegurar, CriadorReal, Evento};
use relay_engine::lanzador::encolar::{encolar, waiting_in_queue, Pedido, PuertoHarness};
use relay_harness::sesion::Opencode;
use std::path::{Path, PathBuf};

const VALORES: [&str; 8] = [
    "--pm",
    "--ticket",
    "--prompt",
    "--from",
    "--repo",
    "--harness",
    "--modelo",
    "--causa",
];

/// The relay that runs the consumer: the installed skill's binary, never the
/// caller's (`invoca_consumidor`). `None` while the skill has no binary (a
/// reinstall is replacing it): falling back to the caller once let a
/// `target/debug/relay` own the launcher lock for minutes (2026-12-09).
pub fn relay_instalado(skill: &Path) -> Option<PathBuf> {
    let instalado = skill.join("bin/relay");
    instalado.is_file().then_some(instalado)
}

/// Fires the `lanzar` consumer event so the launcher runs now.
///
/// Without an installed binary it fires nothing: the motor's own tick takes
/// the queue.
pub fn evento_lanzar(root: &Path) {
    let Some(argv_relay) = relay_instalado(&relay_engine::lanzador::comprobar::skill()) else {
        eprintln!("relay: sin binario instalado en la skill; el motor toma la cola");
        return;
    };
    let argv = vec![
        argv_relay.to_string_lossy().into_owned(),
        "lanzar".into(),
        root.to_string_lossy().into_owned(),
    ];
    let qd = relay_engine::lanzador::tick::qdir(root);
    let candado = qd.join(relay_engine::lanzador::consumo::TICK_LOCK);
    let log = relay_engine::consumidor::ruta(root, "lanzar", "log");
    // The caller's environment minus its identity (IDENTIDAD-NO-SE-HEREDA):
    // an empty env left the tick without HOME, PATH and SCRUM_SELF_HOSTED.
    let env = relay_engine::merge_encolar::entorno_sin_identidad(&argv_relay);
    let e = Evento {
        nombre: "lanzar",
        raiz: root,
        argv: &argv,
        log: Some(&log),
        candado: Some(&candado),
    };
    let mut criador = CriadorReal {
        env: &env,
        cwd: root,
    };
    let _ = asegurar(&e, relay_core::entorno::epoch_now(), &mut criador);
}

pub fn run(args: &[String]) -> i32 {
    let parsed = crate::args::parsear(args, &VALORES, &[], None, &["--retry"]);
    let (pos, flags) = (&parsed.pos, &parsed.flags);
    let retry_sha: Option<&str> = parsed.opcionales.get("--retry").and_then(|v| v.as_deref());
    let retry = parsed.opcionales.contains_key("--retry");
    let (Some(root), Some(ticket), Some(prompt)) =
        (pos.first(), flags.get("--ticket"), flags.get("--prompt"))
    else {
        return crate::salida::uso(&relay_log::launch_usage());
    };
    // A lane is a grouping, not an owner: --pm survives one stage as an
    // accepted no-op and ROLES-SIN-PREFIJO-PM deletes it.
    if flags.contains_key("--pm") {
        eprintln!("relay: --pm es obsoleto y se ignora (se borra en ROLES-SIN-PREFIJO-PM)");
    }
    // A retry relaunches with a closed cause from the review list
    // (RETRY-CAUSA-REVISION): without `--causa` the previous request's
    // `Devuelto` cause is inherited inside `encolar`, whose refusal is the
    // exact usage below.
    let cause = match (retry, flags.get("--causa")) {
        (true, Some(raw)) => match relay_log::parse_revision_cause(raw) {
            Some(cause) => Some(cause),
            None => return crate::salida::uso(&relay_log::launch_usage()),
        },
        (true, None) => None,
        (false, Some(_)) => {
            return crate::salida::uso(&relay_log::launch_usage());
        }
        (false, None) => None,
    };
    // The positional root goes through the single chokepoint: a flag or an
    // id answers the exact usage (exit 2) and nothing below creates a
    // queue directory under it.
    let uso = relay_log::launch_usage();
    let real = match relay_core::inbox::require_inbox_arg(Some(root.as_str()), &uso) {
        Ok(resuelto) => resuelto,
        Err(texto) => return crate::salida::uso(&texto),
    };
    let root: &Path = &real;
    let q = Pedido {
        root,
        pm: None,
        ticket,
        prompt,
        sender: flags.get("--from").map(String::as_str),
        retry,
        cause,
        retry_sha,
        project: flags.get("--repo").map(String::as_str),
        harness: flags.get("--harness").map(String::as_str),
        modelo: flags.get("--modelo").map(String::as_str),
        rework: None,
    };
    let puerto = PuertoHarness::new(&real, Opencode::del_entorno(&Sistema));
    match encolar(&q, &puerto) {
        Ok(id) => {
            println!("{id}");
            let espera = waiting_in_queue(&real, &id);
            if !espera.is_empty() {
                println!("queued: waits for {}", espera.join(", "));
            }
            evento_lanzar(&real);
            0
        }
        Err(e) => {
            // The retry-cause refusal is the exact usage (same shape and
            // exit as the gate above), not an `error:` line.
            if e == relay_log::launch_usage() {
                return crate::salida::uso(&e);
            }
            eprintln!("error: {e}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::relay_instalado;

    #[test]
    fn a_skill_without_binary_fires_no_consumer() {
        let dir = std::env::temp_dir().join(format!("relay-sin-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        assert_eq!(relay_instalado(&dir), None);
        std::fs::write(dir.join("bin/relay"), "").unwrap();
        assert_eq!(relay_instalado(&dir), Some(dir.join("bin/relay")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
