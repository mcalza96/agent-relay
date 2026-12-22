//! DEV-MUERE-ENTERO (criterion 3): `descartar` ends the live gate owners as
//! whole trees, not bare PIDs. A fake owner (`sh` with a `sleep` child in
//! another process group) planted as a running gate row is fully dead after
//! the discard, not just the owner.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{Mundo, ID};
use relay_core::proceso::{terminar_arbol, viva};
use std::process::Command;
use std::time::{Duration, Instant};

/// Direct children of `pid`, from the process table
/// (`proceso::listar`): `pgrep` does not exist on Windows.
fn hijos(pid: i32) -> Vec<i32> {
    let target = pid as u32;
    relay_core::proceso::listar()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.ppid == target)
        .map(|p| p.pid as i32)
        .collect()
}

/// Plant a running gate row owning `dueno` for this request.
fn fila_gate(m: &Mundo, dueno: u32) {
    let gestion = m.root.parent().unwrap().to_path_buf();
    let dir = gestion.join(".sesiones");
    std::fs::create_dir_all(&dir).unwrap();
    let fila = serde_json::json!({
        "id": "G-7",
        "seq": 7,
        "proyecto": m.app,
        "tipo": "entrega",
        "estado": "corriendo",
        "root": m.root.to_string_lossy(),
        "request_id": ID,
        "dueno": dueno,
    });
    std::fs::write(dir.join("gate-cola.jsonl"), format!("{fila}\n")).unwrap();
}

/// Bounded wait until `pid` is gone.
fn await_gone(pid: i32) {
    let limite = Instant::now() + Duration::from_secs(5);
    while viva(pid) {
        assert!(Instant::now() < limite, "pid {pid} outlived the discard");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn descartar_ends_the_live_gate_owner_tree_not_just_its_pid() {
    let m = Mundo::nuevo();
    // Fake owner: `sh` with a `sleep` child in another process group, so a
    // bare PID kill would orphan it.
    let mut dueno = Command::new(relay_core::proceso::shell().expect("a shell"))
        .arg("-c")
        .arg("set -m; sleep 300 & wait")
        .spawn()
        .unwrap();
    let pid = dueno.id() as i32;
    let limite = Instant::now() + Duration::from_secs(5);
    let nieto = loop {
        if let Some(&nieto) = hijos(pid).first() {
            break nieto;
        }
        assert!(Instant::now() < limite, "no sleep child appeared");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_ne!(nieto, pid);
    fila_gate(&m, dueno.id());
    let (code, v, err) = m.descartar(ID, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    let _ = dueno.wait();
    let _ = terminar_arbol(pid);
    await_gone(pid);
    await_gone(nieto);
}
