//! `proceso::sigue`: a recorded process (pid + start time) still runs only
//! while that same process lives; a reused pid or a dead one does not.
#![allow(clippy::expect_used)]

use relay_core::proceso::{inicio, sigue};

#[test]
fn the_recorded_process_runs_only_while_it_is_the_same_one() {
    let yo = std::process::id();
    let desde = inicio(yo).expect("own start time");
    assert!(sigue(yo, desde));
    assert!(
        !sigue(yo, desde + 1),
        "another start time is another process"
    );
    let mut hijo = std::process::Command::new("true").spawn().expect("spawns");
    let pid = hijo.id();
    hijo.wait().expect("waits");
    assert!(!sigue(pid, desde), "an ended process does not run");
    assert_eq!(inicio(0), None);
}

/// A receipt pid now held by a process whose start time cannot be read
/// (another user's daemon on macOS, the pid recycled after a reboot) is not
/// provably the dev: it gets no signal and the dev reads as gone, instead of
/// a `SinPrueba` the motor retries every minute.
#[test]
fn a_live_pid_whose_start_time_cannot_be_read_is_not_signalled() {
    use relay_core::proceso::{listar, terminar_identidad, viva, Detencion, Fuente};
    let tabla = listar().expect("process table");
    // Only a childless foreign process qualifies: even the old code never
    // signalled it (an unreadable start never matches the sweep), so the
    // test touches no real process either way. Linux reads every start
    // time, so it has no candidate and the check is skipped there.
    let Some(ajeno) = tabla.iter().find(|p| {
        p.pid > 1
            && p.start_time == 0
            && !p.zombie
            && i32::try_from(p.pid).is_ok_and(viva)
            && !tabla.iter().any(|h| h.ppid == p.pid)
    }) else {
        return;
    };
    let r = terminar_identidad(ajeno.pid, 1_765_000_000);
    assert_eq!(r, Detencion::Probada(Fuente::Ausente), "pid {}", ajeno.pid);
    assert!(
        i32::try_from(ajeno.pid).is_ok_and(viva),
        "the foreign process is untouched"
    );
}
