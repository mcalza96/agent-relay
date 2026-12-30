//! `proceso::listar_con_cpu`: the first call in a process already reports
//! real CPU, also after a `listar`, which does not measure it.
//!
//! One test per process: the snapshot handle is process-wide, so a second
//! test could see a warm handle and stop proving the first-call case.

#![cfg(unix)]
#![allow(clippy::expect_used)]

use std::process::{Command, Stdio};

#[test]
fn el_primer_listar_ya_trae_cpu_del_hijo_que_gira() {
    let mut hijo = Command::new("sh")
        .arg("-c")
        .arg("while :; do :; done")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("hijo que gira");
    // El hijo consume CPU antes de la primera foto.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let pid = hijo.id();
    let unmeasured = relay_core::proceso::listar().expect("snapshot legible");
    assert!(
        unmeasured.iter().all(|p| p.cpu_percent.is_none()),
        "a plain listing never passes for a measured one"
    );
    let tabla = relay_core::proceso::listar_con_cpu().expect("snapshot legible");
    let fila = tabla.iter().find(|p| p.pid == pid);
    hijo.kill().ok();
    hijo.wait().ok();
    let fila = fila.unwrap_or_else(|| panic!("hijo {pid} en la foto"));
    assert!(
        fila.cpu_percent > Some(0.0),
        "cpu del hijo que gira: {fila:?}"
    );
}
