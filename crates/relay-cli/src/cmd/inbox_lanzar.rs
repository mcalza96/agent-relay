//! `relay inbox lanzar` (RUST-91A-LANZADOR): enqueues one dev request and
//! fires the `lanzar` event so the launcher consumer runs now.

use relay_core::entorno::Sistema;
use relay_engine::consumidor::{asegurar, Evento, MaquinaReal};
use relay_engine::lanzador::encolar::{encolar, Pedido, PuertoOpencode};
use relay_harness::sesion::Opencode;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const VALORES: [&str; 8] = [
    "--pm",
    "--ticket",
    "--prompt",
    "--from",
    "--repo",
    "--linea",
    "--harness",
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
        env: &env,
        candado: Some(&candado),
    };
    let _ = asegurar(&e, &MaquinaReal);
}

pub fn run(args: &[String]) -> i32 {
    let mut pos = Vec::new();
    let mut flags: HashMap<&str, &str> = HashMap::new();
    let mut retry = false;
    let mut retry_sha: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if VALORES.contains(&a) && i + 1 < args.len() {
            flags.insert(a, &args[i + 1]);
            i += 2;
            continue;
        }
        if a == "--retry" {
            retry = true;
            if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                retry_sha = Some(&args[i + 1]);
                i += 2;
                continue;
            }
        } else {
            pos.push(a);
        }
        i += 1;
    }
    let (Some(root), Some(pm), Some(ticket), Some(prompt)) = (
        pos.first(),
        flags.get("--pm"),
        flags.get("--ticket"),
        flags.get("--prompt"),
    ) else {
        eprintln!("{}", relay_log::launch_usage());
        return 2;
    };
    // A retry relaunches with a cause from the closed list only (no free
    // text): without it the superseded event could not be counted per day.
    let cause = match (retry, flags.get("--causa").copied()) {
        (true, Some(raw)) => match relay_log::parse_relaunch_cause(raw) {
            Some(cause) => Some(cause),
            None => {
                eprintln!("{}", relay_log::launch_usage());
                return 2;
            }
        },
        (true, None) => {
            eprintln!("{}", relay_log::launch_usage());
            return 2;
        }
        (false, None) => None,
        (false, Some(_)) => {
            eprintln!("{}", relay_log::launch_usage());
            return 2;
        }
    };
    let root = Path::new(root);
    let q = Pedido {
        root,
        pm,
        ticket,
        prompt,
        sender: flags.get("--from").copied(),
        retry,
        cause,
        retry_sha,
        project: flags.get("--repo").copied(),
        linea: flags.get("--linea").copied(),
        harness: flags.get("--harness").copied(),
        auto: false,
        expected: None,
    };
    let real = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let puerto = PuertoOpencode {
        root: real.clone(),
        opencode: Opencode::del_entorno(&Sistema),
    };
    match encolar(&q, &puerto) {
        Ok(id) => {
            println!("{id}");
            evento_lanzar(&real);
            0
        }
        Err(e) => {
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
