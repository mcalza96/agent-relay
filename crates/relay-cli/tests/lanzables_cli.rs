//! RUST-52 `relay lanzables`: the native query answers over a fixture
//! gestion (red on main, where the subcommand does not exist: exit 2).
//!
//! Only std: the fixture is copied to a tempdir and the binary runs with
//! `--gestion` pointing at it (no git needed: `CliDiffs` degrades to empty).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn copiar(recurso: &Path, destino: &Path) {
    if recurso.is_dir() {
        std::fs::create_dir_all(destino).unwrap();
        let mut entradas: Vec<PathBuf> = std::fs::read_dir(recurso)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entradas.sort();
        for entrada in entradas {
            copiar(&entrada, &destino.join(entrada.file_name().unwrap()));
        }
    } else {
        std::fs::copy(recurso, destino).unwrap();
    }
}

/// Tempdir copy of the engine parity fixture (`tests/fixtures/gestion`).
fn fixture() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-lanzables-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copiar(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("relay-engine")
            .join("tests")
            .join("fixtures")
            .join("gestion"),
        &dir.join("gestion"),
    );
    dir
}

fn esperado() -> Vec<serde_json::Value> {
    let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("relay-engine")
        .join("tests")
        .join("fixtures")
        .join("lanzables-esperado.json");
    serde_json::from_str(&std::fs::read_to_string(ruta).unwrap()).unwrap()
}

#[test]
fn lanzables_json_trae_los_tickets_y_motivos() {
    let dir = fixture();
    let gestion = dir.join("gestion");
    let salida = Command::new(binario())
        .args(["lanzables", "--json", "--gestion"])
        .arg(&gestion)
        .output()
        .expect("el binario relay corre");
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let respuesta: serde_json::Value =
        serde_json::from_slice(&salida.stdout).expect("el stdout es JSON");
    let filas = respuesta
        .get("filas")
        .and_then(|v| v.as_array())
        .expect("trae filas");
    let por_ticket: std::collections::BTreeMap<&str, &serde_json::Value> = filas
        .iter()
        .map(|f| (f.get("ticket").and_then(|v| v.as_str()).unwrap(), f))
        .collect();
    for fila in &esperado() {
        let ticket = fila.get("ticket").and_then(|v| v.as_str()).unwrap();
        let got = por_ticket
            .get(ticket)
            .unwrap_or_else(|| panic!("falta {ticket}"));
        for clave in [
            "motivo",
            "pm",
            "files",
            "linea",
            "avisar",
            "cumplidas",
            "alertas",
        ] {
            assert_eq!(got.get(clave), fila.get(clave), "{clave} de {ticket}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn puente_cola_pedido_abierto_responde_el_id() {
    let carga = serde_json::json!({
        "op": "cola.pedido_abierto",
        "cola": [{"id": "Q-1", "ticket": "T-1", "estado": "lanzado"}],
        "registros": [],
        "ticket": "T-1",
    });
    let salida = Command::new(binario())
        .args(["lanzables", "--payload-json", &carga.to_string()])
        .output()
        .expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(0), "rc 0");
    let respuesta: serde_json::Value = serde_json::from_slice(&salida.stdout).unwrap();
    assert_eq!(respuesta.get("id").and_then(|v| v.as_str()), Some("Q-1"));
    let cerrado = serde_json::json!({
        "op": "cola.pedido_abierto",
        "cola": [{"id": "Q-9", "ticket": "T-9", "estado": "cerrado"}],
        "registros": [],
        "ticket": "T-9",
    });
    let salida = Command::new(binario())
        .args(["lanzables", "--payload-json", &cerrado.to_string()])
        .output()
        .expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(0), "rc 0");
    let respuesta: serde_json::Value = serde_json::from_slice(&salida.stdout).unwrap();
    assert!(respuesta.get("id").is_none() || respuesta.get("id") == Some(&serde_json::Value::Null));
}

#[test]
fn puente_op_desconocida_falla_1_y_sin_json_uso_2() {
    let salida = Command::new(binario())
        .args(["lanzables", "--payload-json", r#"{"op":"no.existe"}"#])
        .output()
        .expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(1), "op desconocida sale 1");
    let salida = Command::new(binario())
        .args(["lanzables", "--payload-json", "no-json"])
        .output()
        .expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(1), "payload roto sale 1");
    let salida = Command::new(binario())
        .arg("lanzables")
        .output()
        .expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(2), "sin --json sale 2");
}
