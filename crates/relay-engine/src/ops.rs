//! JSON plumbing of the `motor` bridge ops (RUST-51).
//!
//! Split out of [`crate::supervisor`] by the 400-line cap: every decision
//! here is a pure function over the payload, mirrored op by op in the unit
//! double (`scripts/tests/puente_doble.py`). The effects (kill, `ps`, pid
//! files, the mtime) stay in the Python bridges.
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

/// `pid.clasificar`: the PID-ZOMBIE rule over gathered evidence.
///
/// A zombie stays in the table (kill 0 succeeds) but held no quota or lock:
/// `ps` state starting with `Z` reads as dead. `EPERM` counts as alive, and
/// without `ps` output nobody is declared dead (fail-safe). Mirrors
/// `core/pid.py::pid_vivo`; the bridge gathers `(kill, estado)` with the
/// syscalls, the decision lives here.
pub(crate) fn clasificar_op(payload: &Value) -> Value {
    let pid = payload.get("pid").and_then(Value::as_u64).unwrap_or(0);
    if pid == 0 {
        return json!({"viva": false});
    }
    let kill = payload.get("kill").and_then(Value::as_str).unwrap_or("ok");
    if kill == "ausente" {
        return json!({"viva": false});
    }
    if kill == "permiso" {
        return json!({"viva": true});
    }
    let estado = payload.get("estado").and_then(Value::as_str).unwrap_or("");
    json!({"viva": !estado.starts_with('Z')})
}

/// `procesos.parsear_tabla`: `{pid: (ppid, comando)}` from `ps` output.
///
/// One entry per line with three fields; anything else is skipped, like
/// `procesos.py::_tabla_procesos`. Pids travel as strings (JSON keys).
pub(crate) fn parsear_tabla_op(payload: &Value) -> Value {
    let texto = payload.get("texto").and_then(Value::as_str).unwrap_or("");
    json!({"tabla": parsear_tabla(texto)})
}

pub(crate) fn parsear_tabla(texto: &str) -> HashMap<String, (i64, String)> {
    let mut tabla = HashMap::new();
    for linea in texto.lines() {
        // `split(None, 2)` like the double: the command keeps its arguments.
        let Some((pid, resto)) = linea.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        let Some((ppid, comando)) = resto.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        let comando = comando.trim_start();
        let (Ok(pid), Ok(ppid), false) =
            (pid.parse::<i64>(), ppid.parse::<i64>(), comando.is_empty())
        else {
            continue;
        };
        tabla.insert(pid.to_string(), (ppid, comando.to_string()));
    }
    tabla
}

/// `procesos.script_en`: does the command run code inside `top`?
///
/// Only the first token or the first non-option token after it counts: a
/// worktree showing up as a later argument is not running code. `reales`
/// maps each candidate token to its resolved path (the bridge resolves with
/// the filesystem; the double with the same call, no subprocess); the match
/// against `top` lives here, like `procesos.py::script_en`.
pub(crate) fn script_en_op(payload: &Value) -> Value {
    let comando = payload.get("comando").and_then(Value::as_str).unwrap_or("");
    let top = payload.get("top").and_then(Value::as_str).unwrap_or("");
    let reales: HashMap<String, String> = payload
        .get("reales")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    json!({"dentro": script_en(comando, top, &reales)})
}

pub(crate) fn script_en(comando: &str, top: &str, reales: &HashMap<String, String>) -> bool {
    let trozos: Vec<&str> = comando.split_whitespace().collect();
    if trozos.is_empty() || top.is_empty() {
        return false;
    }
    let mut candidatos = vec![trozos[0]];
    for trozo in &trozos[1..] {
        if !trozo.starts_with('-') {
            candidatos.push(trozo);
            break;
        }
    }
    for trozo in candidatos {
        if !trozo.starts_with('/') {
            continue;
        }
        let real = reales.get(trozo).map(String::as_str).unwrap_or(trozo);
        if real == top || real.starts_with(&format!("{top}/")) {
            return true;
        }
    }
    false
}

/// `procesos.por_ejecutable`: the pid running the caller, up the ancestors.
///
/// Walks from `yo` while the pid is unseen and above 1; a malformed entry
/// or a broken chain reads as absent (fail-closed), like
/// `procesos.py::proceso_por_ejecutable`. `tabla` is either the parsed map
/// or raw `ps` lines, which are parsed first.
pub(crate) fn por_ejecutable_op(payload: &Value) -> Value {
    let ejecutables: HashSet<String> = payload
        .get("ejecutables")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|e| e.to_string())
                .collect()
        })
        .unwrap_or_default();
    let tabla_valor = payload.get("tabla").cloned().unwrap_or(Value::Null);
    let tabla: HashMap<String, (i64, String)> = match &tabla_valor {
        Value::Array(lineas) => {
            let texto: Vec<&str> = lineas.iter().filter_map(Value::as_str).collect();
            parsear_tabla(&texto.join("\n"))
        }
        Value::Object(mapa) => mapa
            .iter()
            .filter_map(|(pid, entrada)| {
                let par = entrada.as_array()?;
                Some((
                    pid.clone(),
                    (par.first()?.as_i64()?, par.get(1)?.as_str()?.to_string()),
                ))
            })
            .collect(),
        _ => HashMap::new(),
    };
    let yo = payload.get("yo").and_then(Value::as_i64).unwrap_or(0);
    json!({"pid": por_ejecutable(&ejecutables, &tabla, yo)})
}

pub(crate) fn por_ejecutable(
    ejecutables: &HashSet<String>,
    tabla: &HashMap<String, (i64, String)>,
    yo: i64,
) -> Option<i64> {
    if ejecutables.is_empty() || yo <= 1 {
        return None;
    }
    let mut pid = yo;
    let mut vistos = HashSet::new();
    loop {
        if pid <= 1 || !vistos.insert(pid) {
            return None;
        }
        let (ppid, comando) = tabla.get(&pid.to_string())?;
        if ejecutables.contains(&base_de(comando)) {
            return Some(pid);
        }
        if *ppid <= 1 || *ppid == pid {
            return None;
        }
        pid = *ppid;
    }
}

/// `procesos.base`: executable base of the command, lowercased, no `.exe`.
pub(crate) fn base_op(payload: &Value) -> Value {
    let comando = payload.get("comando").and_then(Value::as_str).unwrap_or("");
    json!({"base": base_de(comando)})
}

pub(crate) fn base_de(comando: &str) -> String {
    let primero = comando.split_whitespace().next().unwrap_or("");
    let base = primero
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

/// `procesos.contar_relay`: how many command lines run `relay`.
///
/// A line counts when any whitespace-separated token is the `relay` binary
/// or a `relay.py` script, like the storm the daemon watches for. Pure over
/// the payload so the unit double answers the same.
pub(crate) fn contar_relay_op(payload: &Value) -> Value {
    let comandos: Vec<&str> = payload
        .get("comandos")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    json!({"n": contar_relay(&comandos)})
}

pub fn contar_relay(comandos: &[&str]) -> usize {
    comandos.iter().filter(|c| es_relay(c)).count()
}

fn es_relay(comando: &str) -> bool {
    comando
        .split_whitespace()
        .any(|token| token.ends_with("relay.py") || base_de(token) == "relay")
}

/// `reserva.titulo`: one title per attempt, so a late session never clashes.
pub(crate) fn titulo_op(payload: &Value) -> Value {
    let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
    let intentos = payload.get("intentos").and_then(Value::as_i64).unwrap_or(0);
    let base = format!("dev {ticket} [{id}]");
    let titulo = if intentos >= 1 {
        format!("{base} #{intentos}")
    } else {
        base
    };
    json!({"titulo": titulo})
}

/// `reserva.vencida`: past the CLI margin (or the mtime, for phaseless
/// claims)? Mirrors `launcher/reservas.py::_vencio`; the bridge passes the
/// file mtime, a null mtime (unreadable file) never expires.
pub(crate) fn vencida_op(payload: &Value) -> Value {
    let limite = payload.get("limite").and_then(Value::as_f64).unwrap_or(0.0);
    let ahora = payload.get("ahora").and_then(Value::as_f64).unwrap_or(0.0);
    if let Some(inicio) = payload.get("cli_desde").and_then(Value::as_f64) {
        return json!({"vencida": ahora - inicio >= limite});
    }
    let fase = payload.get("fase").and_then(Value::as_str).unwrap_or("");
    if fase == "reservado" || fase == "preparado" {
        return json!({"vencida": true});
    }
    match payload.get("mtime").and_then(Value::as_f64) {
        Some(mtime) => json!({"vencida": ahora - mtime >= limite}),
        None => json!({"vencida": false}),
    }
}

/// `reserva.accion`: return the claim to the queue or hold it uncertain?
/// Only a sure, retryable, expired reservation without a session goes back.
pub(crate) fn accion_op(payload: &Value) -> Value {
    let seguro = payload
        .get("seguro")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let intentos = payload.get("intentos").and_then(Value::as_u64).unwrap_or(0) as usize;
    let maximos = payload.get("maximos").and_then(Value::as_u64).unwrap_or(0) as usize;
    let vencida = payload
        .get("vencida")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let accion = if !seguro || intentos >= maximos || !vencida {
        "retener"
    } else {
        "devolver"
    };
    json!({"accion": accion})
}

/// `reserva.motivo_incierto`: the single notice held with an uncertain claim.
pub(crate) fn motivo_incierto_op(payload: &Value) -> Value {
    let fase = payload
        .get("fase")
        .and_then(Value::as_str)
        .unwrap_or("desconocida");
    let fase = if fase.is_empty() { "desconocida" } else { fase };
    json!({"motivo": format!(
        "el lanzador terminó en fase {fase} sin sesión; reserva retenida, requiere reconciliación"
    )})
}

/// `worktree.gitdir_de`: the pointer suffix of a `.git` file, if it is one.
pub(crate) fn gitdir_de_op(payload: &Value) -> Value {
    let texto = payload.get("texto").and_then(Value::as_str).unwrap_or("");
    let sufijo = texto.strip_prefix("gitdir: ").map(str::to_string);
    json!({"sufijo": sufijo})
}

/// `worktree.validar`: the marker belongs to this directory, or it is refused.
pub(crate) fn validar_op(payload: &Value) -> Value {
    let directory = payload
        .get("directory")
        .and_then(Value::as_str)
        .unwrap_or("");
    let datos = payload.get("datos").cloned().unwrap_or(Value::Null);
    let valido = datos
        .get("directory")
        .and_then(Value::as_str)
        .is_some_and(|d| d == directory)
        && datos.is_object();
    if valido {
        json!({"valida": true, "error": Value::Null})
    } else {
        json!({"valida": false, "error": "metadata de worktree inconsistente"})
    }
}

/// `worktree.barrido`: what the background sweep does with a dev worktree.
///
/// Pure decision: the caller gathers receipt status, dev liveness and main
/// ancestry, then executes through `worktree.close`, so its safety checks
/// still apply. Anything else conserves: the sweep never touches it.
pub(crate) fn barrido_op(payload: &Value) -> Value {
    let estado = payload.get("estado").and_then(Value::as_str).unwrap_or("");
    let terminal = payload
        .get("terminal")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let integrada = payload
        .get("integrada")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let accion = if !terminal {
        "keep"
    } else if estado == "delivered" && integrada {
        "close"
    } else if estado == "superseded" {
        "discard"
    } else if estado == "closed" || estado == "descartado" || estado == "dropped" {
        "remove"
    } else {
        "keep"
    };
    json!({"accion": accion})
}

#[cfg(test)]
mod tests_tabla {
    use super::{barrido_op, contar_relay, parsear_tabla};
    use serde_json::{json, Value};

    #[test]
    fn keeps_commands_with_arguments() {
        let tabla =
            parsear_tabla("    1     0 /sbin/launchd\n 7897  6506 claude --resume\n 9  1 a  b");
        assert_eq!(
            tabla.get("7897"),
            Some(&(6506, "claude --resume".to_string()))
        );
        assert_eq!(tabla.get("1"), Some(&(0, "/sbin/launchd".to_string())));
        assert_eq!(tabla.get("9"), Some(&(1, "a  b".to_string())));
    }

    #[test]
    fn counts_relay_binary_and_script() {
        let comandos = [
            "/sbin/launchd",
            "python3 /opt/relay/relay.py inbox send",
            "/opt/relay/bin/relay motor tick",
            "relay --version",
            "python3 relay.py",
            "claude --resume",
        ];
        assert_eq!(contar_relay(&comandos), 4);
        assert_eq!(contar_relay(&["launchd", "claude"]), 0);
    }

    fn barrido(estado: &str, terminal: bool, integrada: bool) -> String {
        barrido_op(&json!({"estado": estado, "terminal": terminal, "integrada": integrada}))
            .get("accion")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    #[test]
    fn barrido_routes_terminal_deliveries() {
        assert_eq!(barrido("delivered", true, true), "close");
        assert_eq!(barrido("delivered", true, false), "keep");
        assert_eq!(barrido("delivered", false, true), "keep");
        assert_eq!(barrido("superseded", true, false), "discard");
        assert_eq!(barrido("superseded", false, true), "keep");
        assert_eq!(barrido("closed", true, true), "remove");
        assert_eq!(barrido("ilegible", true, true), "keep");
        assert_eq!(barrido("", true, true), "keep");
    }
}
