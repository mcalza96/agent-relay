//! `relay status reactivar` lifts a `deferred` decision: it records the
//! derived state (not another `deferred`) and the row becomes launchable.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};
use std::process::Command;

fn relay() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn gestion_con_filas() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let epica = dir.path().join("epic-x");
    std::fs::create_dir_all(epica.join("tickets")).unwrap();
    std::fs::create_dir_all(dir.path().join("inbox")).unwrap();
    std::fs::write(
        epica.join("STATUS.md"),
        "# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-1 algo | pm/a | — | pending 2026-12-09 | — | — | 2026-12-09 |\n\
         | T-2 otro | pm/a | — | pending 2026-12-09 | — | — | 2026-12-09 |\n",
    )
    .unwrap();
    for ticket in ["T-1", "T-2"] {
        std::fs::write(
            epica.join("tickets").join(format!("{ticket}.md")),
            format!("# {ticket}\n\n## Files\n\n- `src/{ticket}.py`\n"),
        )
        .unwrap();
    }
    std::fs::write(dir.path().join("inbox/PM-a.md"), "").unwrap();
    dir
}

fn correr(args: &[&str]) -> std::process::Output {
    Command::new(relay())
        .args(args)
        .env("AGENT_RELAY_BUZON", "claude")
        .output()
        .unwrap()
}

fn decisiones(gestion: &Path) -> std::collections::BTreeMap<String, relay_log::TicketDecision> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&gestion.join("inbox")))
    else {
        return std::collections::BTreeMap::new();
    };
    relay_log::latest_ticket_decisions(&base).unwrap()
}

fn linea(gestion: &Path, ticket: &str) -> String {
    let status = std::fs::read_to_string(gestion.join("epic-x/STATUS.md")).unwrap();
    status
        .lines()
        .find(|l| l.contains(&format!("| {ticket} ")))
        .unwrap_or_else(|| panic!("sin fila {ticket}:\n{status}"))
        .to_string()
}

fn fila_lanzables(gestion: &Path, ticket: &str) -> serde_json::Value {
    let out = Command::new(relay())
        .args(["lanzables", "--json", "--gestion"])
        .arg(gestion)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("lanzables --json");
    v["filas"]
        .as_array()
        .expect("trae filas")
        .iter()
        .find(|f| f["ticket"] == ticket)
        .unwrap_or_else(|| panic!("{ticket} no está en lanzables: {v}"))
        .clone()
}

#[test]
fn reactivar_saca_un_deferred_a_pending_y_lo_hace_lanzable() {
    let g = gestion_con_filas();
    let raiz = g.path().to_str().unwrap();
    let out = correr(&[
        "status",
        "marcar",
        raiz,
        "T-2",
        "deferred",
        "--nota",
        "espera turno",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(decisiones(g.path())["T-2"].state, "deferred");
    assert!(linea(g.path(), "T-2").contains("| deferred"));

    let out = correr(&[
        "status",
        "reactivar",
        raiz,
        "T-2",
        "--nota",
        "turno disponible",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let salida = String::from_utf8_lossy(&out.stdout);
    assert!(
        salida.contains("T-2: deferred → pending"),
        "salida de reactivar:\n{salida}"
    );
    let decision = &decisiones(g.path())["T-2"];
    assert_eq!(decision.state, "pending", "{decision:?}");
    assert_eq!(decision.note, "reactivado: turno disponible");
    let fila = linea(g.path(), "T-2");
    assert!(fila.contains("| pending"), "{fila}");
    assert!(fila.contains("(reactivado: turno disponible)"), "{fila}");
    assert!(!fila.contains("deferred"), "{fila}");

    // La decisión nueva gobierna: sincronizar no vuelve a sembrar el deferred.
    let out = correr(&["status", "sincronizar", raiz]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let fila = linea(g.path(), "T-2");
    assert!(fila.contains("| pending"), "{fila}");
    assert!(!fila.contains("deferred"), "{fila}");

    let fila_lanzable = fila_lanzables(g.path(), "T-2");
    assert_eq!(
        fila_lanzable["motivo"],
        serde_json::Value::Null,
        "T-2 debe salir lanzable, sin motivo deferred: {fila_lanzable}"
    );
}

#[test]
fn reactivar_sobre_una_fila_no_deferred_sigue_rechazando() {
    let g = gestion_con_filas();
    let raiz = g.path().to_str().unwrap();
    let out = correr(&[
        "status",
        "reactivar",
        raiz,
        "T-1",
        "--nota",
        "turno disponible",
    ]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("T-1: reactivar solo sale de deferred (la fila está en «pending»)"),
        "stderr:\n{stderr}"
    );
    assert!(!decisiones(g.path()).contains_key("T-1"));
    let fila = linea(g.path(), "T-1");
    assert!(fila.contains("| pending"), "{fila}");
    assert!(!fila.contains("reactivado"), "{fila}");
}
