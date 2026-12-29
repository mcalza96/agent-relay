//! Owner actions need a decision or a typed authorization that cites
//! them. Replaces test_roles::test_decision_dueño_citada and the typed
//! authorization checks of `roles.autorizacion_citada`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine_servicio::decision_dueno::{
    autorizacion_citada, exigir_decision_dueno, roles_con_autoriza, Exigencia,
};
use std::path::Path;

fn config(base: &Path, texto: &str) {
    std::fs::create_dir_all(base.join(".agent-relay")).unwrap();
    std::fs::write(base.join(".agent-relay/proyecto.toml"), texto).unwrap();
}

fn exigir(base: &Path, buzon: &str, motivo: &str, tipo: Option<&str>) -> Result<(), String> {
    exigir_decision_dueno(&Exigencia {
        buzon,
        accion: "sin-rojo",
        motivo,
        root: base,
        base,
        tipo,
        ticket: Some("T-1"),
    })
}

#[test]
fn without_config_or_declared_action_nothing_is_required() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join(".git")).unwrap();
    assert!(exigir(d.path(), "PM-x", "", None).is_ok());
    config(d.path(), "[roles.po]\nbuzon = \"claude\"\n");
    assert!(exigir(d.path(), "PM-x", "", None).is_ok());
}

/// The usual layout: a gestion that is no git repo, under a home whose
/// `.agent-relay` holds the machine's files, not a project's.
#[test]
fn the_machine_folder_above_the_gestion_is_not_its_project() {
    let casa = tempfile::tempdir().unwrap();
    std::fs::create_dir(casa.path().join(".git")).unwrap();
    let maquina = casa.path().join(".agent-relay");
    std::fs::create_dir(&maquina).unwrap();
    std::fs::write(maquina.join("config.toml"), "").unwrap();
    std::fs::write(maquina.join("proyectos.toml"), "").unwrap();
    let inbox = casa.path().join("app-gestion/inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    assert_eq!(exigir(&inbox, "PO", "M-1", None), Ok(()));
    // The gestion's own declaration still rules.
    config(
        &casa.path().join("app-gestion"),
        "[roles.dueno]\nbuzon = \"dueno\"\nacciones = [\"sin-rojo\"]\n",
    );
    assert!(exigir(&inbox, "PO", "M-1", None).is_err());
}

#[test]
fn the_motive_must_cite_a_decision_that_names_the_action() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path();
    config(
        base,
        "[roles.dueno]\nbuzon = \"dueno\"\nacciones = [\"sin-rojo\"]\n",
    );
    std::fs::create_dir(base.join("decisiones")).unwrap();
    std::fs::write(
        base.join("decisiones/d.md"),
        "OK del dueño M-42: autoriza --sin-rojo\n",
    )
    .unwrap();
    assert!(exigir(base, "dueno", "M-42", None).is_ok());
    let e = exigir(base, "dueno", "sin motivo", None).unwrap_err();
    assert!(e.contains("decisión del dueño"), "{e}");
    assert!(exigir(base, "dueno", "M-43", None).is_err());
    assert!(exigir(base, "dueno", "XM-42", None).is_err());
}

#[test]
fn a_typed_authorization_counts_only_once_answered_by_its_role() {
    let d = tempfile::tempdir().unwrap();
    let base = d.path();
    config(
        base,
        "[roles.dueno]\nbuzon = \"dueno\"\nacciones = [\"sin-rojo\"]\n\
         [roles.tecnica]\nbuzon = \"claude\"\nacciones = [\"autoriza:sin-rojo\"]\n",
    );
    std::fs::write(
        base.join("claude.md"),
        "| M-7 | PM-x | hoy | autorizacion tipo=sin-rojo ticket=T-1 head=- PM=PM-x motivo=rojo ajeno |\n",
    )
    .unwrap();
    assert_eq!(
        autorizacion_citada(base, "sin-rojo", Some("T-1"), "M-7", base),
        ("sin-respuesta", "M-7".to_string())
    );
    assert_eq!(
        autorizacion_citada(base, "files", Some("T-1"), "M-7", base).0,
        "otro-tipo"
    );
    assert_eq!(
        autorizacion_citada(base, "sin-rojo", Some("T-2"), "M-7", base).0,
        "otro-ticket"
    );
    let e = exigir(base, "dueno", "M-7", Some("sin-rojo")).unwrap_err();
    assert!(e.contains("no fue respondido"), "{e}");
    std::fs::write(
        base.join("PM-x.md"),
        "| M-9 | claude | hoy | [respuesta] OK a M-7 |\n",
    )
    .unwrap();
    assert!(exigir(base, "dueno", "M-7", Some("sin-rojo")).is_ok());
}

#[test]
fn roles_con_autoriza_devuelve_el_buzon_compartido_por_tecnica_y_po() {
    // `tecnica` and `po` share a mailbox in the real gestion: it authorizes
    // and the technical answer counts.
    let d = tempfile::tempdir().unwrap();
    let base = d.path();
    config(
        base,
        "[roles.dueno]\nbuzon = \"dueno\"\nacciones = [\"sin-rojo\"]\n\
         [roles.tecnica]\nbuzon = \"claude\"\nacciones = [\"autoriza:candados-ok\", \"autoriza:sin-rojo\"]\n\
         [roles.po]\nbuzon = \"claude\"\n",
    );
    assert_eq!(
        roles_con_autoriza("autoriza:candados-ok", base),
        vec!["claude".to_string()]
    );
    std::fs::write(
        base.join("claude.md"),
        "| M-7 | PM-x | hoy | autorizacion tipo=sin-rojo ticket=T-1 head=- PM=PM-x motivo=rojo ajeno |\n",
    )
    .unwrap();
    std::fs::write(
        base.join("PM-x.md"),
        "| M-9 | claude | hoy | [respuesta] OK a M-7 |\n",
    )
    .unwrap();
    assert!(exigir(base, "dueno", "M-7", Some("sin-rojo")).is_ok());
}
