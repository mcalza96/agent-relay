//! RE-ENCARGO-CON-OBJETO: un `[encargo]` con `--objeto` abre la obligación
//! por objeto (el motor la cierra cuando el objeto avanza), pero el
//! destinatario responde con `--re M-NNN`: la respuesta se enlaza a ese
//! mensaje y cierra la obligación de ese mensaje, sin tocar el compromiso
//! por objeto mientras el objeto siga abierto. Un tercero no puede abrir
//! esa resolución: su `--re` se rechaza sin escribir nada.
#![allow(clippy::expect_used)]

use std::path::Path;
use std::process::Output;

const CUANDO: &str = "2026-12-13 15:04 +0000";

fn relay(inbox: &Path, args: &[&str]) -> Output {
    relay_core::testkit::bin::relay!()
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn send(inbox: &Path, from: &str, to: &str, text: &str, extra: &[&str]) -> Output {
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(inbox.join(".relay")).expect("mailbox marker");
    std::fs::create_dir_all(inbox.join(".agent-relay")).expect("config dir");
    std::fs::write(
        inbox.join(".agent-relay/proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-x\"\n[roles.pm-y]\nbuzon = \"PM-y\"\n",
    )
    .expect("config");
    let root = inbox.to_string_lossy().into_owned();
    let mut args = vec!["inbox", "send", root.as_str(), "--to", to, "--from", from];
    args.extend(extra.iter().copied());
    args.push(text);
    relay(inbox, &args)
}

/// Id of a send that must succeed; the failure message names the step.
fn id_de(out: &Output, que: &str) -> String {
    assert!(
        out.status.success(),
        "{que}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `(para, id, objeto)` of every open obligation, oldest first.
fn filas(inbox: &Path) -> Vec<(String, String, Option<String>)> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .into_iter()
        .map(|e| (e.para, e.id, e.objeto))
        .collect()
}

fn mensajes(inbox: &Path, buzon: &str) -> usize {
    relay_notify::mailbox::Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .len()
}

/// Recorded `cierre` of the (possibly closed) row `para`/`id`: the reply
/// linkage (`respuesta <reply> en <buzon>`).
fn cierre_de(inbox: &Path, para: &str, id: &str) -> Option<String> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    base.query_row(
        "SELECT cierre FROM compromiso WHERE para = ?1 AND id = ?2",
        rusqlite::params![para, id],
        |f| f.get::<_, Option<String>>(0),
    )
    .expect("cierre row")
}

fn dos_encargos(inbox: &Path, objeto: &str) -> (String, String) {
    let primero = id_de(
        &send(
            inbox,
            "claude",
            "PM-x",
            "[encargo] primer encargo",
            &["--objeto", objeto],
        ),
        "primer encargo con objeto",
    );
    let segundo = id_de(
        &send(
            inbox,
            "claude",
            "PM-x",
            "[encargo] segundo encargo",
            &["--objeto", objeto],
        ),
        "segundo encargo con objeto",
    );
    (primero, segundo)
}

#[test]
fn re_del_destinatario_a_encargo_ticket_con_objeto_cierra_solo_ese_mensaje() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let (primero, segundo) = dos_encargos(inbox, "ticket:RE-OBJETO-1");

    // El compromiso por objeto es uno solo por titular; el segundo mensaje
    // tiene su propia obligación (sin objeto) para poder cerrarla con --re.
    assert_eq!(
        filas(inbox),
        vec![
            (
                "PM-x".to_string(),
                primero.clone(),
                Some("ticket:RE-OBJETO-1".to_string())
            ),
            ("PM-x".to_string(), segundo.clone(), None),
        ]
    );

    let out = send(
        inbox,
        "PM-x",
        "claude",
        "[respuesta] segundo encargo en curso",
        &["--re", segundo.as_str()],
    );
    assert!(
        out.status.success(),
        "--re del destinatario al segundo encargo rechazado: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let respuesta = String::from_utf8_lossy(&out.stdout).trim().to_string();

    assert_eq!(mensajes(inbox, "claude"), 1, "la respuesta no se entregó");
    assert_eq!(
        cierre_de(inbox, "PM-x", &segundo).as_deref(),
        Some(format!("respuesta {respuesta} en claude").as_str()),
        "la respuesta no quedó enlazada al mensaje respondido"
    );
    // El compromiso por objeto sigue abierto y sin tocar (ni progreso).
    assert_eq!(
        filas(inbox),
        vec![(
            "PM-x".to_string(),
            primero.clone(),
            Some("ticket:RE-OBJETO-1".to_string())
        )]
    );
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let objeto = relay_log::compromiso::obtener(&base, "PM-x", &primero)
        .expect("objeto row")
        .expect("objeto row open");
    assert_eq!(
        objeto.progreso_ts, None,
        "responder un mensaje movió el compromiso por objeto"
    );
}

#[test]
fn re_del_destinatario_a_encargo_pr_con_objeto_cierra_solo_ese_mensaje() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let (primero, segundo) = dos_encargos(inbox, "pr:1288");
    assert_eq!(
        filas(inbox),
        vec![
            (
                "PM-x".to_string(),
                primero.clone(),
                Some("pr:1288".to_string())
            ),
            (
                "PM-x".to_string(),
                segundo.clone(),
                Some("pr:1288".to_string())
            ),
        ]
    );

    let out = send(
        inbox,
        "PM-x",
        "claude",
        "[respuesta] segundo encargo registrado",
        &["--re", segundo.as_str()],
    );
    assert!(
        out.status.success(),
        "--re del destinatario al encargo con objeto pr: rechazado: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let respuesta = String::from_utf8_lossy(&out.stdout).trim().to_string();

    assert_eq!(mensajes(inbox, "claude"), 1, "la respuesta no se entregó");
    assert_eq!(
        cierre_de(inbox, "PM-x", &segundo).as_deref(),
        Some(format!("respuesta {respuesta} en claude").as_str()),
        "la respuesta no quedó enlazada al mensaje respondido"
    );
    assert_eq!(
        filas(inbox),
        vec![("PM-x".to_string(), primero, Some("pr:1288".to_string()))],
        "responder el segundo mensaje cerró también el otro compromiso"
    );
}

#[test]
fn re_de_un_tercero_sigue_rechazado() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let (_, segundo) = dos_encargos(inbox, "ticket:RE-OBJETO-1");
    let antes = filas(inbox);

    // Un tercero no es el destinatario del encargo: no puede cerrarlo.
    let out = send(
        inbox,
        "PM-y",
        "claude",
        "[respuesta] intento ajeno",
        &["--re", segundo.as_str()],
    );
    assert!(
        !out.status.success(),
        "--re de un tercero al encargo con objeto fue aceptado"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no open obligation"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Ni el destinatario con un id que no existe.
    let out = send(
        inbox,
        "PM-x",
        "claude",
        "[respuesta] id inexistente",
        &["--re", "M-9999"],
    );
    assert!(
        !out.status.success(),
        "--re a un id inexistente fue aceptado"
    );

    assert_eq!(mensajes(inbox, "claude"), 0, "un rechazo escribió mensajes");
    assert_eq!(filas(inbox), antes, "un rechazo movió las obligaciones");
}
