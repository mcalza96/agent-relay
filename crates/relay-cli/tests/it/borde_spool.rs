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
    // The store comes back; the motor pass replays what was kept, in order.
    std::fs::remove_dir_all(inbox.join(".relay").join("eventos.db")).expect("unblock");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    let root = inbox.to_string_lossy().into_owned();
    let pasar = relay(&inbox, &["avisos", "pasar", "--inbox", root.as_str()]);
    assert!(
        pasar.status.success(),
        "avisos pasar: {:?}",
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
    // Once: a second pass finds nothing to replay and changes nothing.
    let otra = relay(&inbox, &["avisos", "pasar", "--inbox", root.as_str()]);
    assert!(otra.status.success(), "second pass");
    let estado = relay_log::estado_agente::todos(&base)
        .get("ses-1")
        .map(|r| r.estado.clone());
    assert_eq!(estado.as_deref(), Some("working"), "replayed twice");
}
