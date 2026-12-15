//! RUST-93B2-HUBS-OPS B3: `relay alarma infra-interrumpida` is the
//! production door over `relay_request::alarmas::alarma_infra_interrumpida`.
//! The live case is a queue row with no JUnit: one notice, then silence.

use std::path::PathBuf;
use std::process::Command;

fn relay(args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
    // The native alarm wakes the addressee; the suite never launches anything.
    cmd.env("SCRUM_TEST_REPO", "1");
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

#[test]
fn infra_interrumpida_notices_once_per_fact() {
    let dir = tempfile::tempdir().unwrap();
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.path().join(".relay")).unwrap();
    let root = dir.path().to_string_lossy().to_string();
    let base = [
        "alarma",
        "infra-interrumpida",
        &root,
        "--id",
        "G-7",
        "--pr",
        "5",
        "--head",
        "abc123",
        "--detalle",
        "sin-resultados: no junit",
    ];
    let (code, out, err) = relay(&base);
    assert_eq!(code, 0, "the alarm must succeed: {err}");
    assert!(
        out.contains("interrumpido"),
        "the alarm prints the notice text: {out:?}"
    );

    // Same fact: already noticed, silence with exit 0.
    let (code2, out2, err2) = relay(&base);
    assert_eq!(code2, 0, "a repeated fact must still exit 0: {err2}");
    assert!(
        out2.trim().is_empty(),
        "a repeated fact prints nothing: {out2:?}"
    );

    // Misuse (no --id) exits 2.
    let (bad, _, _) = relay(&["alarma", "infra-interrumpida", &root]);
    assert_eq!(bad, 2);
}
