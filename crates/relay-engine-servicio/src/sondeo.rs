//! Anti-polling (SONDEO): a session that repeats the same state probe while
//! nothing new happened is told to end its turn; the mailbox wakes it.
//!
//! 12-12: PM-rust ran one probe ~700 times, every 7-10 s («Sin cambios a las
//! 18:15:21Z…»); each probe was a full turn re-reading ~160k cached tokens
//! (1.19 G tokens re-read by the PMs in a day). The rule is harness-agnostic:
//! adapters ask `relay inbox sondeo` before each shell command.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Fragments that make a command a read of the flow's state.
const SONDAS: &[&str] = &[
    "relay db ",
    "relay estado",
    "relay lanzables",
    "relay gate_cola",
    "relay panel",
    "relay inbox read",
    "relay inbox leer",
    "relay inbox messages",
    "relay inbox check",
    "relay inbox traza",
    "gh pr view",
    "gh pr checks",
    "gh pr list",
    "gh run view",
    "gh run list",
    "merge-base --is-ancestor",
    "/.lanzar",
    "gate-logs",
    "/.sesiones/",
];

/// Fragments that make a command act, not only read: never a probe.
const ACCIONES: &[&str] = &[
    "inbox send",
    "inbox ack",
    "inbox retract",
    "inbox lanzar",
    "dev_worktree",
    "status marcar",
    "git push",
    "git commit",
    "git rebase",
    "gh pr create",
    "gh pr merge",
    "cargo ",
    "rm ",
    "mv ",
];

/// A repeated probe older than this passes again (the fallback when an
/// event never lands).
pub const VENTANA_S: f64 = 600.0;
/// Probes remembered per session.
const MEMORIA: usize = 32;

/// The command with collapsed spaces and every `…/bin/relay` as `relay`.
#[must_use]
pub fn normalizar(cmd: &str) -> String {
    cmd.split_whitespace()
        .map(|w| {
            let spelled = w.replace('\\', "/");
            if spelled.ends_with("/bin/relay")
                || spelled.ends_with("/bin/relay.exe")
                || w == "$R"
                || w == "\"$R\""
            {
                "relay"
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `cmd` only reads the flow's state.
#[must_use]
pub fn es_sonda(cmd: &str) -> bool {
    let n = normalizar(cmd);
    SONDAS.iter().any(|s| n.contains(s)) && !ACCIONES.iter().any(|a| n.contains(a))
}

/// One remembered probe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vista {
    pub comando: String,
    /// World mark (last event with news) when it ran.
    pub marca: i64,
    /// When it last ran, epoch seconds.
    pub epoch: f64,
}

/// What the rule says about one command.
#[derive(Debug, Clone, PartialEq)]
pub enum Veredicto {
    Pasa,
    /// Same probe, no news since `hace` seconds ago.
    Repetida {
        hace: f64,
    },
}

/// Pure: judge `cmd` against `memoria` and record it when it passes.
pub fn juzgar(memoria: &mut Vec<Vista>, cmd: &str, marca: i64, ahora: f64) -> Veredicto {
    if !es_sonda(cmd) {
        return Veredicto::Pasa;
    }
    recordar(memoria, &normalizar(cmd), marca, ahora)
}

/// Pure: `clave` repeats when the memory holds it with the same `marca`
/// less than [`VENTANA_S`] ago; otherwise it is recorded and passes.
pub fn recordar(memoria: &mut Vec<Vista>, clave: &str, marca: i64, ahora: f64) -> Veredicto {
    if let Some(v) = memoria.iter().find(|v| v.comando == clave) {
        let hace = ahora - v.epoch;
        if v.marca == marca && hace < VENTANA_S {
            return Veredicto::Repetida { hace };
        }
    }
    memoria.retain(|v| v.comando != clave);
    memoria.push(Vista {
        comando: clave.to_string(),
        marca,
        epoch: ahora,
    });
    if memoria.len() > MEMORIA {
        let sobra = memoria.len() - MEMORIA;
        memoria.drain(..sobra);
    }
    Veredicto::Pasa
}

/// Memory file of one session, beside `eventos.db`.
#[must_use]
pub fn ruta(inbox: &Path, sesion: &str) -> PathBuf {
    let limpio: String = sesion
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    relay_log::ruta_db(inbox)
        .with_file_name("sondeo")
        .join(format!("{limpio}.json"))
}

/// Judge `cmd` for `sesion` with the world mark of `inbox`, persisting the
/// memory. A broken memory or database passes (the guard never blocks on a
/// doubt).
pub fn revisar(inbox: &Path, sesion: &str, cmd: &str, ahora: f64) -> Veredicto {
    if !es_sonda(cmd) {
        return Veredicto::Pasa;
    }
    let Ok(base) = relay_log::conectar(&relay_log::ruta_db(inbox)) else {
        return Veredicto::Pasa;
    };
    let Ok(marca) = relay_log::consultas::marca_novedad(&base) else {
        return Veredicto::Pasa;
    };
    con_memoria(&ruta(inbox, sesion), &normalizar(cmd), marca, ahora)
}

/// EMPUJE-UNICO (12-12: one PM got the same `[compromiso abierto]` line
/// 375 times in an hour, each a full turn over ~150k of context): whether
/// the turn-end push of `texto` to `buzon` goes out. The same line is
/// pushed once per [`VENTANA_S`]; a changed fact changes the line and
/// passes at once. A broken memory pushes.
pub fn empuje(inbox: &Path, buzon: &str, texto: &str, ahora: f64) -> bool {
    let archivo = ruta(inbox, &format!("empuje-{buzon}"));
    con_memoria(&archivo, texto.trim(), 0, ahora) == Veredicto::Pasa
}

fn con_memoria(archivo: &Path, clave: &str, marca: i64, ahora: f64) -> Veredicto {
    let mut memoria: Vec<Vista> = std::fs::read_to_string(archivo)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let veredicto = recordar(&mut memoria, clave, marca, ahora);
    if veredicto == Veredicto::Pasa {
        if let Some(dir) = archivo.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(t) = serde_json::to_string(&memoria) {
            let _ = std::fs::write(archivo, t);
        }
    }
    veredicto
}
