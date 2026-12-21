//! Per-process tally of external calls (RELAY-TIEMPOS): how many `git` and
//! `gh` processes a `relay` run spawned and how long they took. The CLI
//! writes the tally with the run's own duration, so a slow command shows
//! whether its time is its own or its children's.

#![forbid(unsafe_code)]

use std::sync::Mutex;
use std::time::Duration;

/// Slowest calls kept per run.
const TOPE_LENTAS: usize = 3;

/// Calls of one external tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cuenta {
    /// Processes spawned.
    pub n: u32,
    /// Wall time spent in them, milliseconds.
    pub ms: u64,
}

/// What this process spent outside itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    /// `git` processes.
    pub git: Cuenta,
    /// `gh` processes.
    pub gh: Cuenta,
    /// Slowest calls: `(ms, "tool sub")`, longest first.
    pub lentas: Vec<(u64, String)>,
}

static TALLY: Mutex<Tally> = Mutex::new(Tally {
    git: Cuenta { n: 0, ms: 0 },
    gh: Cuenta { n: 0, ms: 0 },
    lentas: Vec::new(),
});

/// Last external call that failed (`"git"`/`"gh"`): the timing line's error
/// class falls back to it when the command gives no rule of its own.
static ULTIMO_FALLO: Mutex<Option<&'static str>> = Mutex::new(None);

/// Records that a call of `herramienta` failed. Best effort, like the tally.
pub fn externo_fallo(herramienta: &str) {
    let Ok(mut ultimo) = ULTIMO_FALLO.lock() else {
        return;
    };
    *ultimo = Some(if herramienta == "gh" { "gh" } else { "git" });
}

/// Last external tool that failed, if any.
#[must_use]
pub fn ultimo_fallo() -> Option<&'static str> {
    ULTIMO_FALLO.lock().ok().and_then(|ultimo| *ultimo)
}

/// Records one external call: `herramienta` is `git` or `gh`, `args` its
/// arguments (only the first two non-flag words are kept).
pub fn externo(herramienta: &str, args: &[&str], duracion: Duration) {
    let ms = u64::try_from(duracion.as_millis()).unwrap_or(u64::MAX);
    let Ok(mut t) = TALLY.lock() else {
        return;
    };
    let cuenta = if herramienta == "gh" {
        &mut t.gh
    } else {
        &mut t.git
    };
    cuenta.n = cuenta.n.saturating_add(1);
    cuenta.ms = cuenta.ms.saturating_add(ms);
    let etiqueta = std::iter::once(herramienta)
        .chain(args.iter().copied().filter(|a| !a.starts_with('-')).take(2))
        .collect::<Vec<_>>()
        .join(" ");
    t.lentas.push((ms, etiqueta));
    t.lentas.sort_by_key(|l| std::cmp::Reverse(l.0));
    t.lentas.truncate(TOPE_LENTAS);
}

/// The tally so far.
#[must_use]
pub fn actual() -> Tally {
    TALLY.lock().map(|t| t.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_tool_and_keeps_the_slowest() {
        externo(
            "git",
            &["-C", "/r", "fetch", "origin", "main"],
            Duration::from_millis(30),
        );
        externo(
            "gh",
            &["api", "repos/o/a/pulls/7"],
            Duration::from_millis(50),
        );
        externo("git", &["rev-parse", "HEAD"], Duration::from_millis(1));
        let t = actual();
        assert!(t.git.n >= 2 && t.gh.n >= 1);
        assert!(t.git.ms >= 31 && t.gh.ms >= 50);
        assert_eq!(t.lentas[0].1, "gh api repos/o/a/pulls/7");
        assert!(t.lentas.len() <= TOPE_LENTAS);
    }

    #[test]
    fn a_failed_external_call_is_remembered_by_tool() {
        externo_fallo("git");
        assert_eq!(ultimo_fallo(), Some("git"));
    }
}
