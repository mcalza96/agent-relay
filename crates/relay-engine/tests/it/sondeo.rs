//! SONDEO: a repeated state probe with no news is refused; news, another
//! command or the window lets it pass (12-12: PM-rust polled ~700 times).
#![allow(clippy::unwrap_used)]

use relay_engine::sondeo::{es_sonda, juzgar, revisar, Veredicto, VENTANA_S};

const PROBE: &str =
    "INB=/g/inbox; for P in CONS-MAQUINA--PM-rust--1; do relay db pedido $INB $P; done; date -u";

#[test]
fn probes_and_actions_are_told_apart() {
    assert!(es_sonda(PROBE));
    assert!(es_sonda("/x/.agents/skills/s/bin/relay estado /g"));
    assert!(es_sonda("gh pr view 1601 --json state"));
    assert!(es_sonda("ls -lt /g/inbox/.lanzar/ | grep 44652 | head -1"));
    assert!(!es_sonda("cargo test -p relay-log --test x"));
    assert!(!es_sonda(
        "relay inbox send /g/inbox --from PM-x --to claude \"[bloqueo] y\""
    ));
    assert!(!es_sonda(
        "relay dev_worktree entregar /g/inbox --pedido P --commit c"
    ));
    assert!(!es_sonda("git status --short"));
}

#[test]
fn the_same_probe_without_news_is_refused_until_news_or_the_window() {
    let mut m = Vec::new();
    assert_eq!(juzgar(&mut m, PROBE, 10, 0.0), Veredicto::Pasa);
    assert_eq!(
        juzgar(&mut m, PROBE, 10, 8.0),
        Veredicto::Repetida { hace: 8.0 }
    );
    // Spacing does not make it new.
    assert!(matches!(
        juzgar(&mut m, &PROBE.replace(' ', "  "), 10, 9.0),
        Veredicto::Repetida { .. }
    ));
    // Another probe is not the same one.
    assert_eq!(juzgar(&mut m, "gh pr view 1", 10, 9.0), Veredicto::Pasa);
    // News since: it passes and becomes the new reference.
    assert_eq!(juzgar(&mut m, PROBE, 11, 20.0), Veredicto::Pasa);
    assert!(matches!(
        juzgar(&mut m, PROBE, 11, 25.0),
        Veredicto::Repetida { .. }
    ));
    // The window is the fallback when no event lands.
    assert_eq!(juzgar(&mut m, PROBE, 11, 20.0 + VENTANA_S), Veredicto::Pasa);
    // Work commands never count.
    assert_eq!(juzgar(&mut m, "cargo test -p x", 11, 1.0), Veredicto::Pasa);
    assert_eq!(juzgar(&mut m, "cargo test -p x", 11, 2.0), Veredicto::Pasa);
}

#[test]
fn the_memory_persists_per_session_beside_the_database() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    assert_eq!(revisar(inbox, "ses_a", PROBE, 100.0), Veredicto::Pasa);
    assert!(matches!(
        revisar(inbox, "ses_a", PROBE, 107.0),
        Veredicto::Repetida { .. }
    ));
    // Another session keeps its own memory.
    assert_eq!(revisar(inbox, "ses_b", PROBE, 107.0), Veredicto::Pasa);
}
