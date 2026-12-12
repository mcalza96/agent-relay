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

/// LANZADOR-AUTO-IDENTIDAD: a dependency declared only in the ticket
/// file's `**Depende de:**` (STATUS cell empty) blocks the launch with an
/// explicit motive; once that ticket is closed the row is launchable.
#[test]
fn a_dependency_declared_only_in_the_ticket_file_blocks_the_launch() {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-lanzables-dep-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let gestion = dir.join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    let status = |x_state: &str| {
        format!(
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
             |---|---|---|---|---|---|---|\n\
             | T-DEP | pm/a |  | pending |  |  |  |\n\
             | X-1 | pm/a |  | {x_state} |  |  |  |\n"
        )
    };
    std::fs::write(epic.join("STATUS.md"), status("pending")).unwrap();
    std::fs::write(
        epic.join("tickets").join("T-DEP.md"),
        "# T-DEP\n\n**Depende de:** X-1\n\n## Files\n\n- `src/t.py`\n",
    )
    .unwrap();
    std::fs::write(
        epic.join("tickets").join("X-1.md"),
        "# X-1\n\n## Files\n\n- `src/x.py`\n",
    )
    .unwrap();
    std::fs::write(gestion.join("inbox").join("PM-a.md"), "").unwrap();
    let consultar = |gestion: &Path| -> serde_json::Value {
        let salida = Command::new(binario())
            .args(["lanzables", "--json", "--gestion"])
            .arg(gestion)
            .output()
            .expect("el binario relay corre");
        assert_eq!(
            salida.status.code(),
            Some(0),
            "rc 0: {}",
            String::from_utf8_lossy(&salida.stderr)
        );
        serde_json::from_slice(&salida.stdout).expect("el stdout es JSON")
    };
    let motivo_de = |respuesta: &serde_json::Value, ticket: &str| -> serde_json::Value {
        let filas = respuesta
            .get("filas")
            .and_then(|v| v.as_array())
            .expect("trae filas");
        filas
            .iter()
            .find(|f| f.get("ticket").and_then(|v| v.as_str()) == Some(ticket))
            .unwrap_or_else(|| panic!("falta {ticket}"))
            .get("motivo")
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    };
    let abierto = consultar(&gestion);
    assert_eq!(
        motivo_de(&abierto, "T-DEP"),
        serde_json::json!("dependencia declarada en el ticket: X-1")
    );
    std::fs::write(epic.join("STATUS.md"), status("closed")).unwrap();
    let cerrado = consultar(&gestion);
    assert!(
        motivo_de(&cerrado, "T-DEP").is_null(),
        "con X-1 cerrada, T-DEP es lanzable: {:?}",
        motivo_de(&cerrado, "T-DEP")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sin_json_sale_2() {
    let salida = Command::new(binario())
        .arg("lanzables")
        .output()
        .expect("el binario relay corre");
    assert_eq!(salida.status.code(), Some(2), "sin --json sale 2");
}

#[test]
fn lanzables_json_muestra_semilla_e_hijo_fuera_de_orden() {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("relay-lanzables-orden-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let gestion = dir.join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    std::fs::write(
        epic.join("STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | SEM-1 | pm/a |  | pending |  |  |  |\n\
         | H-A | pm/a |  | pending |  |  |  |\n\
         | H-B | pm/a |  | pending |  |  |  |\n",
    )
    .unwrap();
    for (id, texto) in [
        (
            "SEM-1",
            "# SEM-1\n\nclase: bug\n\nestado: semilla\n\n## Files\n\n- `src/s.py`\n",
        ),
        (
            "H-A",
            "# H-A\n\n**Madre:** `epic-x/tickets/MADRE.md`\n\n## Files\n\n- `src/ha.py`\n",
        ),
        (
            "H-B",
            "# H-B\n\n**Madre:** `epic-x/tickets/MADRE.md`\n\n## Files\n\n- `src/hb.py`\n",
        ),
    ] {
        std::fs::write(epic.join("tickets").join(format!("{id}.md")), texto).unwrap();
    }
    std::fs::write(gestion.join("inbox").join("PM-a.md"), "").unwrap();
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
    assert_eq!(
        por_ticket["SEM-1"].get("motivo").and_then(|v| v.as_str()),
        Some("SEM-1 es semilla: detalla el ticket y borra `estado: semilla` antes de lanzar")
    );
    assert!(
        por_ticket["H-A"].get("motivo").is_none_or(|v| v.is_null()),
        "el primer hijo pasa: {:?}",
        por_ticket["H-A"].get("motivo")
    );
    assert_eq!(
        por_ticket["H-B"].get("motivo").and_then(|v| v.as_str()),
        Some(
            "H-B es hijo 2 de epic-x/tickets/MADRE.md: declara Depende (al menos el hermano anterior)"
        )
    );
    let _ = std::fs::remove_dir_all(&dir);
}
