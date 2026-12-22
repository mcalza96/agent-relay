//! RUST-ANCLA criterion 4: `relay ancla` composes the project and the epic; a
//! legacy `focus/lines/` is ignored with one warning. The pending block stays.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

/// Temp project acting as its own gestion: valid project and epic focus
/// files, plus a legacy line file that must be ignored.
fn proyecto() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-ancla-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(dir.join("focus").join("lines")).unwrap();
    std::fs::create_dir_all(dir.join("epic-ui")).unwrap();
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
        dir.join("epic-ui").join("EPIC.md"),
        "# Focus of epic ui\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> mandar la epica ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-10 | objective | epic | mandar la epica ui | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("focus").join("lines").join("ui.md"),
        "# Focus of line ui\n\n**Level:** line\n**State:** active\n**PM:** PM-ui\n\n## Objective\n\n> mandar la linea ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-2 | objective | line | mandar la linea ui | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    dir
}

/// `relay ancla <proyecto> [args]` with a controlled turn identity.
fn corre(dir: &Path, buzon: Option<&str>, extra: &[&str]) -> (i32, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("ancla").arg(dir).args(extra);
    for var in [
        "AGENT_RELAY_BUZON",
        "PM_LINE",
        "AGENT_RELAY_GESTION",
        "GESTION",
        "AGENT_RELAY_TEST_REPO",
        "AGENT_RELAY_TEST_GESTION_DIR",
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

fn cuenta(texto: &str, patrón: &str) -> usize {
    texto.matches(patrón).count()
}

#[test]
fn ancla_compone_proyecto_y_epica() {
    let dir = proyecto();
    let (rc, texto) = corre(&dir, None, &["--epic", "epic-ui"]);
    assert_eq!(rc, 0, "con épica sale 0");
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
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("epic-ui").join("EPIC.md").display()
        )),
        "trae el ancla de la épica"
    );
    assert!(
        texto.contains("mandar la epica ui"),
        "trae las palabras de la épica"
    );
    assert!(
        !texto.contains("lines/ui.md") && !texto.contains("mandar la linea ui"),
        "ignora el nivel de línea"
    );
    assert_eq!(
        cuenta(&texto, "[focus]"),
        1,
        "un solo aviso por focus/lines/:\n{texto}"
    );
    assert!(
        texto.contains("focus/lines") && texto.contains("is ignored"),
        "el aviso nombra focus/lines/:\n{texto}"
    );
    assert!(
        texto.contains("[pendientes]"),
        "trae el bloque de pendientes"
    );
    assert!(texto.contains("PO:"), "el bloque es del PO");
    assert!(
        !texto.contains("[ancla]"),
        "el foco válido no deja banderas"
    );
}

#[test]
fn ancla_sin_epica_no_inventa_un_nivel() {
    let dir = proyecto();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0);
    assert!(texto.contains("probar el ancla"), "trae el proyecto");
    assert!(
        !texto.contains(&format!(
            "<!-- {} -->",
            dir.join("epic-ui").join("EPIC.md").display()
        )) && !texto.contains("mandar la epica ui"),
        "sin épica no la inventa"
    );
    assert_eq!(cuenta(&texto, "[focus]"), 1, "un solo aviso:\n{texto}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn el_buzon_del_turno_sigue_armando_el_bloque_de_pendientes() {
    let dir = proyecto();
    let (rc, texto) = corre(&dir, Some("PM-ui"), &[]);
    assert_eq!(rc, 0, "con buzón sale 0");
    assert!(texto.contains("PM-ui:"), "el bloque es del buzón");
    assert!(
        texto.contains("filas: ninguna sin cerrar"),
        "el bloque lista sus filas"
    );
    assert!(
        !texto.contains("lines/ui.md"),
        "el buzón ya no trae la línea"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
