//! RUST-ANCLA criterion 4: a temp project with `focus/PROJECT.md` and one
//! line yields the expected anchor; with a PM `AGENT_RELAY_BUZON` the PM
//! anchor and its pending block come out. Both cases live in this one test.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

/// Temp project acting as its own gestion: valid focus files (no flags).
fn proyecto() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-ancla-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(dir.join("focus").join("lines")).unwrap();
    std::fs::write(
        dir.join(".agent-relay").join("local.toml"),
        format!("gestion = '{}'\n", dir.display()),
    )
    .unwrap();
    std::fs::write(
        dir.join(".agent-relay").join("proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-ui\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | probar el ancla | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("focus").join("lines").join("ui.md"),
        "# Focus of line ui\n\n**Level:** line\n**State:** active\n**PM:** PM-ui\n\n## Objective\n\n> mandar la linea ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-2 | objective | line | mandar la linea ui | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    dir
}

/// `relay ancla <proyecto>` with a controlled turn identity.
fn corre(dir: &Path, buzon: Option<&str>) -> (i32, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("ancla").arg(dir);
    for var in [
        "AGENT_RELAY_BUZON",
        "PM_LINE",
        "SCRUM_GESTION",
        "GESTION",
        "SCRUM_TEST_REPO",
        "SCRUM_TEST_GESTION_DIR",
    ] {
        cmd.env_remove(var);
    }
    if let Some(b) = buzon {
        cmd.env("AGENT_RELAY_BUZON", b);
    }
    let salida = cmd.output().unwrap();
    let rc = salida.status.code().unwrap_or(1);
    (rc, String::from_utf8_lossy(&salida.stdout).into_owned())
}

#[test]
fn ancla_de_proyecto_y_de_linea() {
    let dir = proyecto();
    // No mailbox: the project anchor plus the PO pending block, no flags.
    let (rc, texto) = corre(&dir, None);
    assert_eq!(rc, 0, "sin buzón sale 0");
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("focus").join("PROJECT.md").display()
        )),
        "trae el ancla del proyecto"
    );
    assert!(
        texto.contains("probar el ancla"),
        "trae las palabras del PO"
    );
    assert!(!texto.contains("lines/ui.md"), "sin buzón no trae la línea");
    assert!(
        texto.contains("[pendientes]"),
        "trae el bloque de pendientes"
    );
    assert!(texto.contains("PO:"), "el bloque es del PO");
    assert!(!texto.contains("[focus]"), "el foco resuelve sin avisos");
    assert!(
        !texto.contains("[ancla]"),
        "el foco válido no deja banderas"
    );
    // PM mailbox: project plus line anchor, and the PM pending block.
    let (rc, texto) = corre(&dir, Some("PM-ui"));
    assert_eq!(rc, 0, "con buzón sale 0");
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("focus").join("lines").join("ui.md").display()
        )),
        "trae el ancla de la línea"
    );
    assert!(
        texto.contains("mandar la linea ui"),
        "trae las palabras de la línea"
    );
    assert!(texto.contains("PM-ui:"), "el bloque es del PM");
    assert!(
        texto.contains("filas: ninguna sin cerrar"),
        "el bloque lista sus filas"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
