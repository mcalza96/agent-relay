//! RELAY-TIEMPOS: one JSON line per native `relay` run in the machine
//! registry dir (`AGENT_RELAY_DIR` when set, else `~/.agent-relay`) —
//! command, wall time, exit code, the `git`/`gh` calls it spawned
//! (`relay_core::medida`) and the CPU and peak memory of the run and of the
//! children it waited for (`relay_core::proceso::uso_propio`/`uso_hijos`):
//! wall time says how long a step held the line, CPU says what it cost the
//! machine. Best effort: a write failure never changes the
//! run's outcome.

#![forbid(unsafe_code)]

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// ROTAR-ARCHIVOS-RELAY: the registry rotates to `tiempos.jsonl.1` at
/// 64 MB or after a week of growth, whichever comes first; the readers
/// add the rotated file when their window reaches it. A week matches the
/// default `relay metricas` window.
const ROTACION: relay_core::rotation::Rotation = relay_core::rotation::Rotation {
    max_bytes: 64 * 1024 * 1024,
    max_age: Duration::from_secs(7 * 86_400),
};

static INICIO: OnceLock<(Instant, String)> = OnceLock::new();

/// Marks the start of the run of `comando` (subcommand plus its first word).
pub fn empezar(comando: String) {
    let _ = INICIO.set((Instant::now(), comando));
}

/// What a run cost: `[own, children]` CPU ms and peak resident MB.
struct Costo {
    propio: relay_core::proceso::Uso,
    hijos: relay_core::proceso::Uso,
}

/// The line for a run of `comando` that took `ms` and ended with `code`.
fn linea(
    comando: &str,
    ms: u64,
    code: i32,
    t: &relay_core::medida::Tally,
    costo: &Costo,
) -> String {
    let mb = |u: &relay_core::proceso::Uso| u.rss_mb.map(f64::round);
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
        "cpu": [costo.propio.cpu_ms.round(), costo.hijos.cpu_ms.round()],
        "rss": [mb(&costo.propio), mb(&costo.hijos)],
    })
    .to_string()
}

/// Appends this run's line (rotating the registry when due), then exits
/// with `code`. The directory is the
/// machine registry dir (`AGENT_RELAY_DIR` when set, else `~/.agent-relay`),
/// the same resolution every other caller shares.
pub fn salir(code: i32) -> ! {
    if let (Some((inicio, comando)), Some(dir)) =
        (INICIO.get(), relay_core::entorno::agent_relay_dir())
    {
        let ms = u64::try_from(inicio.elapsed().as_millis()).unwrap_or(u64::MAX);
        let _ = std::fs::create_dir_all(&dir);
        let _ = relay_core::rotation::append_line(
            &dir.join("tiempos.jsonl"),
            &linea(
                comando,
                ms,
                code,
                &relay_core::medida::actual(),
                &Costo {
                    propio: relay_core::proceso::uso_propio(),
                    hijos: relay_core::proceso::uso_hijos(),
                },
            ),
            &ROTACION,
        );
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
        let costo = Costo {
            propio: relay_core::proceso::Uso {
                cpu_ms: 30.4,
                rss_mb: Some(12.6),
            },
            hijos: relay_core::proceso::Uso {
                cpu_ms: 250.0,
                rss_mb: None,
            },
        };
        let v: serde_json::Value =
            serde_json::from_str(&linea("dev_worktree registrar-pr", 1200, 0, &t, &costo)).unwrap();
        assert_eq!(v["cmd"], "dev_worktree registrar-pr");
        assert_eq!(v["ms"], 1200);
        assert_eq!(v["git"], serde_json::json!([3, 40]));
        assert_eq!(v["gh"], serde_json::json!([1, 900]));
        assert_eq!(v["lentas"][0], serde_json::json!([900, "gh api"]));
        assert_eq!(v["cpu"], serde_json::json!([30.0, 250.0]));
        assert_eq!(v["rss"], serde_json::json!([13.0, null]));
    }
}
