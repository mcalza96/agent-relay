//! RELAY-TIEMPOS: one JSON line per native `relay` run in the machine
//! registry dir (`AGENT_RELAY_DIR` when set, else `~/.agent-relay`) —
//! command, `args`, wall time, exit code, the `git`/`gh` calls it spawned
//! (`relay_core::medida`) and the CPU and peak memory of the run and of the
//! children it waited for (`relay_core::proceso::uso_propio`/`uso_hijos`):
//! wall time says how long a step held the line, CPU says what it cost the
//! machine. `args` is the subcommand, its action word and the flag names
//! (never values, paths or user text), plus the error class in brackets
//! (`[regla:x]`, `[uso]`, `[git]`, `[otro]`) when the run failed. Best
//! effort: a write failure never changes the run's outcome.

#![forbid(unsafe_code)]

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// ROTAR-ARCHIVOS-RELAY: the registry rotates to `tiempos.jsonl.1` at
/// 64 MB or after a week of growth, whichever comes first; the readers
/// add the rotated file when their window reaches it. A week matches the
/// default `relay metricas` window.
const ROTACION: relay_core::rotation::Rotation = relay_core::rotation::Rotation {
    max_bytes: 64 * 1024 * 1024,
    max_age: Duration::from_secs(7 * 86_400),
};

/// Most tokens the `args` field keeps: enough for a subcommand, its action
/// and the flags of a real run, short enough for one line.
const TOPE_ARGS: usize = 12;

static INICIO: OnceLock<(Instant, String, String)> = OnceLock::new();

/// Class of an error a command already printed (`regla:x`, `uso`, `git`,
/// `otro`): the exit code alone cannot tell a rule refusal from usage.
static CLASE: Mutex<Option<String>> = Mutex::new(None);

/// Marks the start of the run of `subcomando` with `resto` (its arguments).
pub fn empezar(subcomando: &str, resto: &[String]) {
    let primero = resto
        .first()
        .filter(|p| !p.starts_with(['/', '-', '.', '~']))
        .map_or(String::new(), |p| format!(" {p}"));
    let _ = INICIO.set((
        Instant::now(),
        format!("{subcomando}{primero}"),
        resumen_args(subcomando, resto),
    ));
}

/// Short, safe summary of `resto`: the subcommand, its action word and the
/// flag names. Values (`--flag=value` or the token after a flag), paths and
/// free text never reach the line.
fn resumen_args(subcomando: &str, resto: &[String]) -> String {
    let mut out = vec![subcomando.to_string()];
    let mut accion = false;
    let mut visto_flag = false;
    for token in resto {
        if token.starts_with('-') {
            visto_flag = true;
            let nombre = token.split('=').next().unwrap_or(token);
            if nombre.len() > 1 {
                out.push(nombre.to_string());
            }
        } else if !accion && !visto_flag && token_seguro(token) {
            out.push(token.clone());
            accion = true;
        }
        if out.len() >= TOPE_ARGS {
            break;
        }
    }
    out.join(" ")
}

/// An argument that reads as a word, not a path, a flag value or user text:
/// short, ASCII and free of separators.
fn token_seguro(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 40
        && !token.starts_with(['/', '.', '~', '-', '@'])
        && !token.contains(['/', '\\', '=', ':'])
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// The `[regla:x]` name a refusal carries, if any.
pub fn regla_de(motivo: &str) -> Option<&str> {
    motivo.lines().find_map(|linea| {
        let inicio = linea.find("[regla:")?;
        let resto = &linea[inicio + 7..];
        let fin = resto.find(']')?;
        Some(&resto[..fin])
    })
}

/// Records the class of an error the command already printed: its rule when
/// it names one, else the last failed external tool, else `otro`.
pub fn anotar_fallo(motivo: &str) {
    let clase = match regla_de(motivo) {
        Some(regla) => format!("regla:{regla}"),
        None => match relay_core::medida::ultimo_fallo() {
            Some("git") => "git".to_string(),
            _ => "otro".to_string(),
        },
    };
    if let Ok(mut anotada) = CLASE.lock() {
        *anotada = Some(clase);
    }
}

/// The class a failed run gets, or `None` when it did not fail. What a
/// command annotated wins (it knows more than the code); then the code (`2`
/// is usage) and the last failed external call.
fn clase_del_error(code: i32, anotada: Option<&str>, ultimo_fallo: Option<&str>) -> Option<String> {
    if code == 0 {
        return None;
    }
    if let Some(clase) = anotada {
        return Some(clase.to_string());
    }
    if code == 2 {
        return Some("uso".to_string());
    }
    match ultimo_fallo {
        Some("git") => Some("git".to_string()),
        _ => Some("otro".to_string()),
    }
}

/// What a run cost: `[own, children]` CPU ms and peak resident MB.
struct Costo {
    propio: relay_core::proceso::Uso,
    hijos: relay_core::proceso::Uso,
}

/// The line for a run of `comando` with `args` that took `ms` and ended
/// with `code`; `clase` is the error class when it failed.
fn linea(
    comando: &str,
    args: &str,
    ms: u64,
    code: i32,
    clase: Option<&str>,
    t: &relay_core::medida::Tally,
    costo: &Costo,
) -> String {
    let mb = |u: &relay_core::proceso::Uso| u.rss_mb.map(f64::round);
    let lentas: Vec<serde_json::Value> = t
        .lentas
        .iter()
        .map(|(ms, c)| serde_json::json!([ms, c]))
        .collect();
    let args = match (args.is_empty(), clase) {
        (_, None) => args.to_string(),
        (true, Some(clase)) => format!("[{clase}]"),
        (false, Some(clase)) => format!("{args} [{clase}]"),
    };
    serde_json::json!({
        "ts": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
        "cmd": comando,
        "args": args,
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
    if let (Some((inicio, comando, args)), Some(dir)) =
        (INICIO.get(), relay_core::entorno::agent_relay_dir())
    {
        let ms = u64::try_from(inicio.elapsed().as_millis()).unwrap_or(u64::MAX);
        let anotada = CLASE.lock().ok().and_then(|c| c.clone());
        let clase = clase_del_error(code, anotada.as_deref(), relay_core::medida::ultimo_fallo());
        let _ = std::fs::create_dir_all(&dir);
        let _ = relay_core::rotation::append_line(
            &dir.join("tiempos.jsonl"),
            &linea(
                comando,
                args,
                ms,
                code,
                clase.as_deref(),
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

    fn costo() -> Costo {
        Costo {
            propio: relay_core::proceso::Uso {
                cpu_ms: 30.4,
                rss_mb: Some(12.6),
            },
            hijos: relay_core::proceso::Uso {
                cpu_ms: 250.0,
                rss_mb: None,
            },
        }
    }

    fn json(linea: &str) -> serde_json::Value {
        serde_json::from_str(linea).unwrap()
    }

    #[test]
    fn line_carries_command_args_time_and_external_calls() {
        let t = Tally {
            git: Cuenta { n: 3, ms: 40 },
            gh: Cuenta { n: 1, ms: 900 },
            lentas: vec![(900, "gh api".into())],
        };
        let v = json(&linea(
            "dev_worktree registrar-pr",
            "dev_worktree registrar-pr --pedido --commit",
            1200,
            0,
            None,
            &t,
            &costo(),
        ));
        assert_eq!(v["cmd"], "dev_worktree registrar-pr");
        assert_eq!(v["args"], "dev_worktree registrar-pr --pedido --commit");
        assert_eq!(v["ms"], 1200);
        assert_eq!(v["git"], serde_json::json!([3, 40]));
        assert_eq!(v["gh"], serde_json::json!([1, 900]));
        assert_eq!(v["lentas"][0], serde_json::json!([900, "gh api"]));
        assert_eq!(v["cpu"], serde_json::json!([30.0, 250.0]));
        assert_eq!(v["rss"], serde_json::json!([13.0, null]));
    }

    #[test]
    fn args_keep_the_action_and_flag_names_but_no_values_or_paths() {
        let resto = [
            "entregar",
            "/Users/mcalzadilla/agent-relay-gestion/inbox",
            "--pedido",
            "TIEMPOS-CON-ARGS--20261220193031-70047",
            "--commit=111348527aeb",
            "--regate",
            "rojo suelto",
        ]
        .map(String::from);
        assert_eq!(
            resumen_args("dev_worktree", &resto),
            "dev_worktree entregar --pedido --commit --regate"
        );
    }

    #[test]
    fn free_text_after_the_action_is_not_kept() {
        let resto = ["send", "PM", "hola", "mundo"].map(String::from);
        assert_eq!(resumen_args("inbox", &resto), "inbox send");
    }

    #[test]
    fn a_rule_error_line_and_a_usage_line_carry_their_class() {
        let t = Tally::default();
        let regla = clase_del_error(2, Some("regla:mapas"), None);
        let v = json(&linea(
            "dev_worktree entregar",
            "dev_worktree entregar --pedido --commit",
            10,
            2,
            regla.as_deref(),
            &t,
            &costo(),
        ));
        assert_eq!(
            v["args"],
            "dev_worktree entregar --pedido --commit [regla:mapas]"
        );

        let uso = clase_del_error(2, None, None);
        let v = json(&linea(
            "dev_worktree entregar",
            "dev_worktree entregar",
            10,
            2,
            uso.as_deref(),
            &t,
            &costo(),
        ));
        assert_eq!(v["args"], "dev_worktree entregar [uso]");
    }

    #[test]
    fn a_failed_run_without_a_rule_falls_to_git_else_other() {
        assert_eq!(
            clase_del_error(1, None, Some("git")),
            Some("git".to_string())
        );
        assert_eq!(clase_del_error(1, None, None), Some("otro".to_string()));
        assert_eq!(clase_del_error(0, None, Some("git")), None);
    }

    #[test]
    fn a_rule_is_read_from_the_motive() {
        assert_eq!(
            regla_de("error: [regla:fase-rapida] rojo\nNo retires la entrega"),
            Some("fase-rapida")
        );
        assert_eq!(regla_de("sin regla"), None);
    }
}
