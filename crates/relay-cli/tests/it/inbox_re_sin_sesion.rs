//! RESPONDER-REMITENTE-SIN-SESION: un mensaje aceptado que abre obligación
//! debe poder responderse con `--re` aunque el remitente no tenga sesión
//! registrada (la respuesta se escribe en su buzón y cierra la obligación);
//! sin `--re` el mismo destino sigue rechazado, y un remitente sin buzón
//! donde escribir no abre obligación.
//!
//! End to end sobre el binario construido, como `encargo_obligacion`.
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Output;

const CUANDO: &str = "2026-12-13 16:04 +0000";
const SIN_SESION: &str = "PO-mcview";

fn relay(inbox: &Path, args: &[&str]) -> Output {
    relay_core::testkit::bin::relay!()
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn send(inbox: &Path, from: &str, to: &str, text: &str, re: Option<&str>) -> Output {
    let root = inbox.to_string_lossy().into_owned();
    let mut args = vec![
        "inbox",
        "send",
        root.as_str(),
        "--to",
        to,
        "--from",
        from,
        text,
    ];
    if let Some(id) = re {
        args.extend(["--re", id]);
    }
    relay(inbox, &args)
}

fn id_of(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn abiertos(inbox: &Path) -> Vec<(String, String)> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .into_iter()
        .map(|e| (e.para, e.id))
        .collect()
}

fn mensajes(inbox: &Path, buzon: &str) -> usize {
    relay_notify::mailbox::Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .len()
}

/// Inbox con registro no vacío (`claude` con sesión): `PO-mcview` queda
/// sin sesión registrada ni rol válido como destino.
fn mundo() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(tmp.path().join(".relay")).expect("mailbox marker");
    std::fs::create_dir_all(tmp.path().join(".agent-relay")).expect("config dir");
    std::fs::write(
        tmp.path().join(".agent-relay/proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-x\"\n",
    )
    .expect("config");
    std::fs::write(
        tmp.path().join(".pm-sessions.json"),
        r#"{"claude": {"id": "ses_claude", "harness": "opencode"}}"#,
    )
    .expect("registro de sesiones");
    tmp
}

#[test]
fn responder_a_un_remitente_sin_sesion_cierra_la_obligacion() {
    let tmp = mundo();
    let inbox = tmp.path();

    // El remitente sin sesión abre la obligación al escribir a `claude`.
    let id = id_of(&send(
        inbox,
        SIN_SESION,
        "claude",
        "[bloqueo] falta un dato",
        None,
    ));
    assert_eq!(abiertos(inbox), vec![("claude".to_string(), id.clone())]);

    // La respuesta con `--re` al remitente sin sesión se acepta, queda en
    // su buzón y cierra la obligación.
    id_of(&send(
        inbox,
        "claude",
        SIN_SESION,
        "[respuesta] dato cargado",
        Some(&id),
    ));
    assert!(
        abiertos(inbox).is_empty(),
        "la obligación sigue abierta: {:?}",
        abiertos(inbox)
    );
    assert_eq!(mensajes(inbox, SIN_SESION), 1, "la respuesta no llegó");
    assert!(
        inbox.join(format!("{SIN_SESION}.md")).is_file(),
        "la respuesta no quedó escrita en el buzón del remitente"
    );
}

#[test]
fn sin_re_el_destino_sin_sesion_sigue_rechazado() {
    let tmp = mundo();
    let inbox = tmp.path();

    let id = id_of(&send(
        inbox,
        SIN_SESION,
        "claude",
        "[bloqueo] falta un dato",
        None,
    ));
    let esperado = format!("destino '{SIN_SESION}' sin sesión registrada ni rol válido");

    // Sin `--re`, el mismo destino se rechaza con el mensaje de hoy.
    let out = send(
        inbox,
        "claude",
        SIN_SESION,
        "[respuesta] dato cargado",
        None,
    );
    assert!(!out.status.success(), "sin --re el destino fue aceptado");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&esperado),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Una `--re` que no nombra la obligación abierta tampoco abre la
    // excepción (fail-closed): mismo rechazo, nada escrito.
    let out = send(
        inbox,
        "claude",
        SIN_SESION,
        "[respuesta] dato cargado",
        Some("M-9999"),
    );
    assert!(!out.status.success(), "--re inexistente fue aceptado");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&esperado),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    assert!(!inbox.join(format!("{SIN_SESION}.md")).exists());
    assert_eq!(mensajes(inbox, SIN_SESION), 0);
    assert_eq!(abiertos(inbox), vec![("claude".to_string(), id)]);
}

#[test]
fn sin_buzon_posible_el_envio_no_abre_obligacion() {
    let tmp = mundo();
    let inbox = tmp.path();
    let root: PathBuf = inbox.to_path_buf();

    // `gate-cola` es un remitente de sistema: nadie puede escribirle una
    // respuesta, así que su envío se entrega pero no abre obligación.
    let id = id_of(&relay(
        inbox,
        &[
            "inbox",
            "send",
            root.to_string_lossy().as_ref(),
            "--to",
            "PM-x",
            "--from",
            "gate-cola",
            "--objeto",
            "pr:1288",
            "[encargo] registra la PR",
        ],
    ));
    assert!(id.starts_with("M-"), "{id}");
    assert_eq!(mensajes(inbox, "PM-x"), 1, "el envío no se entregó");
    assert!(
        abiertos(inbox).is_empty(),
        "se abrió una obligación sin buzón donde responderla: {:?}",
        abiertos(inbox)
    );
}
