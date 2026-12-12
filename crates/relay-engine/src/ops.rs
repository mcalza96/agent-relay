//! JSON plumbing of the `motor` bridge ops (RUST-51).
//!
//! Split out of [`crate::supervisor`] by the 400-line cap: every decision
//! here is a pure function over the payload, mirrored op by op in the unit
//! double (`scripts/tests/puente_doble.py`). The effects (kill, `ps`, pid
//! files, the mtime) stay in the Python bridges.
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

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

pub fn contar_relay(comandos: &[&str]) -> usize {
    comandos.iter().filter(|c| es_relay(c)).count()
}

fn es_relay(comando: &str) -> bool {
    comando
        .split_whitespace()
        .any(|token| token.ends_with("relay.py") || base_de(token) == "relay")
}

/// `reserva.titulo`: one title per attempt, so a late session never clashes.
pub fn titulo(ticket: &str, id: &str, intentos: i64) -> String {
    let base = format!("dev {ticket} [{id}]");
    if intentos >= 1 {
        format!("{base} #{intentos}")
    } else {
        base
    }
}

/// `reserva.vencida`: past the CLI margin (or the mtime, for phaseless
/// claims)? Mirrors `launcher/reservas.py::_vencio`; the caller passes the
/// file mtime, a null mtime (unreadable file) never expires.
pub fn vencida(
    limite: f64,
    ahora: f64,
    cli_desde: Option<f64>,
    fase: &str,
    mtime: Option<f64>,
) -> bool {
    if let Some(inicio) = cli_desde {
        return ahora - inicio >= limite;
    }
    if fase == "reservado" || fase == "preparado" {
        return true;
    }
    match mtime {
        Some(mtime) => ahora - mtime >= limite,
        None => false,
    }
}

/// `reserva.accion`: return the claim to the queue or hold it uncertain?
/// Only a sure, retryable, expired reservation without a session goes back.
pub fn accion(seguro: bool, intentos: usize, maximos: usize, vencida: bool) -> &'static str {
    if !seguro || intentos >= maximos || !vencida {
        "retener"
    } else {
        "devolver"
    }
}

/// `reserva.motivo_incierto`: the single notice held with an uncertain claim.
pub fn motivo_incierto(fase: &str) -> String {
    let fase = if fase.is_empty() { "desconocida" } else { fase };
    format!(
        "el lanzador terminó en fase {fase} sin sesión; reserva retenida, requiere reconciliación"
    )
}

#[cfg(test)]
mod tests_tabla {
    use super::{base_de, contar_relay, parsear_tabla, por_ejecutable};

    use std::collections::{HashMap, HashSet};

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

    #[test]
    fn por_ejecutable_climbs_ancestors_and_fails_closed() {
        let tabla: HashMap<String, (i64, String)> = HashMap::from([
            ("10".to_string(), (9, "/bin/sh".to_string())),
            ("9".to_string(), (1, "relay motor".to_string())),
        ]);
        let relay = HashSet::from(["relay".to_string()]);
        assert_eq!(por_ejecutable(&relay, &tabla, 10), Some(9));
        assert_eq!(por_ejecutable(&relay, &tabla, 1), None);
        assert_eq!(por_ejecutable(&relay, &tabla, 99), None);
        assert_eq!(por_ejecutable(&HashSet::new(), &tabla, 10), None);
        let ciclo: HashMap<String, (i64, String)> = HashMap::from([
            ("10".to_string(), (9, "sh".to_string())),
            ("9".to_string(), (10, "sh".to_string())),
        ]);
        assert_eq!(por_ejecutable(&relay, &ciclo, 10), None);
        let propio = HashMap::from([("10".to_string(), (10, "/opt/bin/Relay.EXE".to_string()))]);
        assert_eq!(por_ejecutable(&relay, &propio, 10), Some(10));
    }

    #[test]
    fn base_de_strips_path_case_and_exe() {
        assert_eq!(base_de("/opt/Python3.EXE args"), "python3");
        assert_eq!(base_de("relay motor"), "relay");
        assert_eq!(base_de("C:\\tools\\Relay.exe"), "relay");
        assert_eq!(base_de(""), "");
    }
}
