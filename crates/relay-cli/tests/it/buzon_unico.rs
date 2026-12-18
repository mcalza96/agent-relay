//! PO-BUZON-UNICO: one resolver for the PO (and technical) mailbox.
//!
//! The owner declares the mailbox in the management; the app checkout
//! declares none. This lock changes the declared value to an arbitrary test
//! mailbox and fails if any enumerated consumer still resolves the historic
//! `PO`/`claude`: it proves the requirement, not a single configuration.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Test mailboxes: neither the historic `PO`/`claude` nor each other.
const PO: &str = "PO-de-prueba";
const TEC: &str = "TEC-de-prueba";
const SESION: &str = "S-PRUEBA";

struct Arbol {
    _dir: tempfile::TempDir,
    app: PathBuf,
    gestion: PathBuf,
    inbox: PathBuf,
}

fn arbol() -> Arbol {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = dir.path().join("app");
    let gestion = dir.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(app.join(".agent-relay")).expect("app config dir");
    std::fs::create_dir_all(gestion.join(".agent-relay")).expect("gestion config dir");
    std::fs::create_dir_all(inbox.join(".relay")).expect("inbox marker");
    std::fs::write(
        gestion.join(".agent-relay/proyecto.toml"),
        format!(
            "[roles.po]\nbuzon = \"{PO}\"\n\n\
             [roles.tecnica]\nbuzon = \"{TEC}\"\n\
             acciones = [\"aprobar:tecnica\", \"mergear\", \"autoriza:candados-ok\"]\n"
        ),
    )
    .expect("gestion config");
    std::fs::write(
        app.join(".agent-relay/proyecto.toml"),
        "[roles.dev]\nharness = \"opencode\"\n",
    )
    .expect("app config");
    std::fs::write(
        app.join(".agent-relay/local.toml"),
        format!("gestion = \"{}\"\n", gestion.display()),
    )
    .expect("app local");
    // A real checkout root: `relay registrar` resolves the git top level,
    // never the worktree that hosts the test runner.
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&app)
        .status()
        .expect("git runs");
    assert!(git.success(), "git init");
    relay_gate::arbol_config::escribir_vigente(&app).expect("generated tree");
    Arbol {
        _dir: dir,
        app,
        gestion,
        inbox,
    }
}

/// Runs the binary in the fixture app with the ambient management variables
/// cleared: the suite pins its own repo/gestion so no real one can leak in.
fn relay(t: &Arbol, args: &[&str]) -> (i32, String, String) {
    let salida = Command::new(env!("CARGO_BIN_EXE_relay"))
        .args(args)
        .current_dir(&t.app)
        .env("SCRUM_TEST_REPO", &t.app)
        .env("SCRUM_TEST_GESTION_DIR", &t.gestion)
        .env_remove("SCRUM_GESTION")
        .env_remove("GESTION")
        .env_remove("AGENT_RELAY_BUZON")
        .env_remove("AGENT_RELAY_SESION")
        .output()
        .expect("relay runs");
    (
        salida.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

fn filas(ruta: &Path) -> usize {
    std::fs::read_to_string(ruta)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.trim_start().starts_with("| M-"))
        .count()
}

#[test]
fn every_consumer_follows_the_declared_po_mailbox() {
    let t = arbol();
    let app_cfg = relay_config::leer(&t.app).expect("app config");
    let mut malos: Vec<String> = Vec::new();
    let mut check = |nombre: &str, visto: &str, esperado: &str| {
        if visto != esperado {
            malos.push(format!(
                "{nombre}: resolved {visto:?}, expected {esperado:?}"
            ));
        }
    };

    // relay-config: the single resolver.
    check(
        "relay_config::po_de(app config)",
        &relay_config::po_de(&app_cfg),
        PO,
    );
    check(
        "relay_config::po_de_en(app)",
        &relay_config::po_de_en(&t.app),
        PO,
    );
    check(
        "relay_config::buzon_de_rol_en(inbox, tecnica)",
        &relay_config::buzon_de_rol_en(&t.inbox, "tecnica").unwrap_or_default(),
        TEC,
    );
    check(
        "relay_config::po_con_accion(app, autoriza:candados-ok)",
        &relay_config::po_con_accion(&t.app, "autoriza:candados-ok"),
        TEC,
    );
    check(
        "relay_config::po_que_mergea(app)",
        &relay_config::po_que_mergea(&t.app.to_string_lossy()),
        TEC,
    );

    // relay-board: board and gate identity.
    check(
        "relay_board::ancla::buzon_po(app)",
        &relay_board::ancla::buzon_po(&t.app).unwrap_or_default(),
        PO,
    );
    let valores = relay_board::identidad::valores_en(&t.app).expect("board values");
    check(
        "relay_board::identidad::valores_en(app).po",
        &valores.po,
        PO,
    );
    check(
        "relay_board::identidad::valores_en(app).buzones",
        &valores.buzones.join(","),
        &format!("{PO},{TEC}"),
    );

    // relay-engine: wakeup, notices, routing and authorization.
    let ficha = relay_engine::wakeup_config::ficha_json(Some(&t.inbox), PO).expect("wakeup ficha");
    check(
        "relay_engine::wakeup_config::ficha_json(inbox).po",
        ficha.get("po").and_then(Value::as_str).unwrap_or_default(),
        PO,
    );
    check(
        "relay_engine::wakeup_config::ficha_json(inbox).gestionada",
        &ficha
            .get("gestionada")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .to_string(),
        "true",
    );
    check(
        "relay_engine::avisos_real::asistente(inbox)",
        &relay_engine::avisos_real::asistente(&t.inbox),
        PO,
    );
    check(
        "relay_engine::destinatario_envio::validar_para_envio(inbox, po)",
        &format!(
            "{:?}",
            relay_engine::destinatario_envio::validar_para_envio(&t.inbox, PO)
        ),
        "Ok(())",
    );
    check(
        "relay_engine::decision_dueno::roles_con_autoriza(autoriza:candados-ok)",
        &relay_engine::decision_dueno::roles_con_autoriza("autoriza:candados-ok", &t.inbox)
            .join(","),
        TEC,
    );
    let buzones = relay_engine::ops_worktree::buzones(&t.inbox).expect("worktree mailboxes");
    check(
        "relay_engine::ops_worktree::buzones(inbox)[po]",
        buzones.get("po").map(String::as_str).unwrap_or_default(),
        PO,
    );
    check(
        "relay_engine::ops_worktree::buzones(inbox)[tecnica]",
        buzones
            .get("tecnica")
            .map(String::as_str)
            .unwrap_or_default(),
        TEC,
    );

    // relay-observe: deployment metrics.
    check(
        "relay_observe::metricas::despliegue::po_mailbox(gestion)",
        &relay_observe::metricas::despliegue::po_mailbox(&t.gestion),
        PO,
    );

    // The binary: the same values from the app checkout.
    let inbox = t.inbox.to_string_lossy().into_owned();
    let app = t.app.to_string_lossy().into_owned();
    let (code, out, err) = relay(&t, &["estado", &inbox, "--rol", "tecnica"]);
    assert_eq!(code, 0, "relay estado: {err}");
    check(
        "relay estado inbox --rol tecnica (cwd app)",
        out.lines().next().unwrap_or_default().trim_end_matches(':'),
        TEC,
    );
    let (code, out, err) = relay(&t, &["estado", &inbox, "--rol", "po"]);
    assert_eq!(code, 0, "relay estado: {err}");
    check(
        "relay estado inbox --rol po (cwd app)",
        out.lines().next().unwrap_or_default().trim_end_matches(':'),
        PO,
    );
    let (code, _out, err) = relay(
        &t,
        &[
            "inbox",
            "send",
            &inbox,
            "--from",
            "dev-x",
            "--to",
            "PO",
            "[encargo] hola",
        ],
    );
    assert_eq!(code, 0, "relay inbox send: {err}");
    check(
        &format!("relay inbox send --to PO → filas en {PO}.md"),
        &filas(&t.inbox.join(format!("{PO}.md"))).to_string(),
        "1",
    );
    let mut escritos: Vec<String> = std::fs::read_dir(&t.inbox)
        .expect("inbox")
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".md"))
        .collect();
    escritos.sort();
    check(
        "relay inbox send --to PO → único buzón escrito",
        &escritos.join(","),
        &format!("{PO}.md"),
    );
    let (code, out, err) = relay(&t, &["config", "gate-values", &app]);
    assert_eq!(code, 0, "relay config gate-values: {err}");
    let gate: Value = serde_json::from_str(&out).unwrap_or(Value::Null);
    check(
        "relay config gate-values app .po",
        gate.get("po").and_then(Value::as_str).unwrap_or_default(),
        PO,
    );
    let (code, _out, err) = relay(
        &t,
        &[
            "registrar",
            "--rol",
            "po",
            "--harness",
            "opencode",
            "--sesion",
            SESION,
            ".",
        ],
    );
    assert_eq!(code, 0, "relay registrar: {err}");
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&t.inbox));
    let filas_sesion = relay_log::sesiones_todas(base.as_ref(), &t.gestion);
    let registrada = filas_sesion
        .iter()
        .find(|f| f.get("sesion").and_then(Value::as_str) == Some(SESION))
        .and_then(|f| f.get("buzon"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    check(
        "relay registrar --rol po → buzon de la sesión",
        registrada,
        PO,
    );

    assert!(
        malos.is_empty(),
        "consumers still resolving the historic mailbox:\n{}",
        malos.join("\n")
    );
}
