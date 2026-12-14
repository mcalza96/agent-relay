//! RELAY-TIEMPOS: one JSON line per native `relay` run in the machine
//! registry dir (`AGENT_RELAY_DIR` when set, else `~/.agent-relay`) —
//! `tiempos.jsonl` holds command, wall time, exit code and the `git`/`gh`
//! calls it spawned (`relay_core::medida`). Best effort: a write failure
//! never changes the run's outcome.

#![forbid(unsafe_code)]

use std::io::Write;
use std::sync::OnceLock;
use std::time::Instant;

static INICIO: OnceLock<(Instant, String)> = OnceLock::new();

/// Marks the start of the run of `comando` (subcommand plus its first word).
pub fn empezar(comando: String) {
    let _ = INICIO.set((Instant::now(), comando));
}

/// The line for a run of `comando` that took `ms` and ended with `code`.
fn linea(comando: &str, ms: u64, code: i32, t: &relay_core::medida::Tally) -> String {
    let lentas: Vec<serde_json::Value> = t
        .lentas
        .iter()
        .map(|(ms, c)| serde_json::json!([ms, c]))
        .collect();
    serde_json::json!({
        "ts": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        "cmd": comando,
        "ms": ms,
        "code": code,
        "git": [t.git.n, t.git.ms],
        "gh": [t.gh.n, t.gh.ms],
        "lentas": lentas,
    })
    .to_string()
}

/// Appends this run's line, then exits with `code`. The directory is the
/// machine registry dir (`AGENT_RELAY_DIR` when set, else `~/.agent-relay`),
/// the same resolution every other caller shares.
pub fn salir(code: i32) -> ! {
    if let (Some((inicio, comando)), Some(dir)) =
        (INICIO.get(), relay_core::entorno::agent_relay_dir())
    {
        let ms = u64::try_from(inicio.elapsed().as_millis()).unwrap_or(u64::MAX);
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("tiempos.jsonl"))
        {
            let _ = writeln!(
                f,
                "{}",
                linea(comando, ms, code, &relay_core::medida::actual())
            );
        }
    }
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_core::medida::{Cuenta, Tally};

    #[test]
    fn line_carries_command_time_and_external_calls() {
        let t = Tally {
            git: Cuenta { n: 3, ms: 40 },
            gh: Cuenta { n: 1, ms: 900 },
            lentas: vec![(900, "gh api".into())],
        };
        let v: serde_json::Value =
            serde_json::from_str(&linea("dev_worktree registrar-pr", 1200, 0, &t)).unwrap();
        assert_eq!(v["cmd"], "dev_worktree registrar-pr");
        assert_eq!(v["ms"], 1200);
        assert_eq!(v["git"], serde_json::json!([3, 40]));
        assert_eq!(v["gh"], serde_json::json!([1, 900]));
        assert_eq!(v["lentas"][0], serde_json::json!([900, "gh api"]));
    }
}
