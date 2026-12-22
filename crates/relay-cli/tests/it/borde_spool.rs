//! SPOOL: a `relay borde` report that cannot reach the store waits on disk
//! and the next successful call or motor pass replays it in order, once.
#![allow(clippy::expect_used)]

use std::path::Path;
use std::process::Output;

fn relay(inbox: &Path, args: &[&str]) -> Output {
    relay_core::testkit::bin::relay!()
        .args(args)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn borde(inbox: &Path, sesion: &str, estado: &str) -> Output {
    let root = inbox.to_string_lossy().into_owned();
    relay(
        inbox,
        &[
            "borde",
            root.as_str(),
            "--sesion",
            sesion,
            "--estado",
            estado,
        ],
    )
}

#[test]
fn a_report_with_the_store_down_waits_in_the_spool_and_replays_in_order() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path().join("inbox");
    // A directory where the database should be: every open refuses, fast.
    std::fs::create_dir_all(inbox.join(".relay").join("eventos.db")).expect("blocked store");
    for estado in ["idle", "working"] {
        let out = borde(&inbox, "ses-1", estado);
        assert!(
            out.status.success(),
            "a hook must exit 0 with the store down ({estado}): {:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // The store comes back; the next successful report replays what was
    // kept, in order. The trigger is a report of another session: its own
    // report lands after the drain, so it cannot mask a wrong replay
    // order for ses-1. (A full `avisos pasar` replays too, but on a
    // low-disk gate its pass sizes the machine's disk with `du` for up to
    // ~30 s; the spool drain this test owns needs none of that.)
    std::fs::remove_dir_all(inbox.join(".relay").join("eventos.db")).expect("unblock");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    let pasar = borde(&inbox, "ses-2", "working");
    assert!(
        pasar.status.success(),
        "replaying call: {:?}",
        String::from_utf8_lossy(&pasar.stderr)
    );
    let estado = relay_log::estado_agente::todos(&base)
        .get("ses-1")
        .map(|r| r.estado.clone());
    assert_eq!(
        estado.as_deref(),
        Some("working"),
        "the spool was not replayed, or not in order (idle after working)"
    );
    // Once: a second successful report finds nothing to replay and
    // changes nothing.
    let otra = borde(&inbox, "ses-2", "working");
    assert!(otra.status.success(), "second call");
    let estado = relay_log::estado_agente::todos(&base)
        .get("ses-1")
        .map(|r| r.estado.clone());
    assert_eq!(estado.as_deref(), Some("working"), "replayed twice");
}
