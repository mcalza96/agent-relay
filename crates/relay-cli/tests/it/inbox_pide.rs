//! `relay inbox send --pide <tipo>` in the native binary (PIDE-NATIVO): the
//! sender names only the type, with no `--to`; the type resolves the mailbox
//! holding `autoriza:<tipo>` and, with none, the owner's assistant
//! (fail-closed). `candados-ok` without `--reemplazo` goes to the owner;
//! with it, the replacements travel in the message.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

fn relay(args: &[&str]) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args);
    // The native send wakes the addressee; the suite never launches anything.
    cmd.env("AGENT_RELAY_TEST_REPO", "1");
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn rows(inbox: &Path, mailbox: &str) -> Vec<String> {
    std::fs::read_to_string(inbox.join(format!("{mailbox}.md")))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.trim_start().starts_with("| M-"))
        .map(str::to_string)
        .collect()
}

fn mailbox_text(inbox: &Path, mailbox: &str) -> String {
    std::fs::read_to_string(inbox.join(format!("{mailbox}.md"))).unwrap_or_default()
}

/// Like [`gestion`] but the `po` role shares the `claude` mailbox with
/// `tecnica`: the authorizer is the PO box itself.
fn gestion_po_compartido(acciones_tecnica: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let (dir, inbox) = gestion(acciones_tecnica);
    let acciones: Vec<String> = acciones_tecnica
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect();
    let toml = format!(
        "asistente_dueno = \"asistente\"\n[roles.po]\nbuzon = \"claude\"\n[roles.tecnica]\nbuzon = \"claude\"\nacciones = [{}]\n",
        acciones.join(", ")
    );
    std::fs::write(dir.path().join(".agent-relay/proyecto.toml"), toml).expect("config");
    (dir, inbox)
}

/// A gestion whose `tecnica` role (mailbox `claude`) holds the given
/// `autoriza:*` actions, and whose owner assistant is `asistente`.
fn gestion(acciones_tecnica: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join(".git")).expect("git dir");
    std::fs::create_dir_all(dir.path().join(".agent-relay")).expect("config dir");
    let acciones: Vec<String> = acciones_tecnica
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect();
    let toml = format!(
        "asistente_dueno = \"asistente\"\n[roles.tecnica]\nbuzon = \"claude\"\nacciones = [{}]\n",
        acciones.join(", ")
    );
    std::fs::write(dir.path().join(".agent-relay/proyecto.toml"), toml).expect("config");
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox dir");
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(inbox.join(".relay")).expect("mailbox marker");
    (dir, inbox)
}

fn pide(inbox: &Path, extra: &[&str]) -> (i32, String, String) {
    let root = inbox.to_string_lossy().into_owned();
    let mut args = vec!["inbox", "send", root.as_str(), "--from", "PM-x", "--pide"];
    args.extend(extra.iter().copied());
    relay(&args)
}

#[test]
fn candados_ok_with_replacements_goes_to_the_authorizer_with_the_recipe() {
    let (_dir, inbox) = gestion(&["autoriza:candados-ok", "autoriza:sin-rojo"]);
    let (code, out, err) = pide(
        &inbox,
        &[
            "candados-ok",
            "--ticket",
            "AX-3",
            "--head",
            "abc123",
            "--reemplazo",
            "tests/test_a.py::assert 1 == 1",
            "--reemplazo",
            "tests/test_b.py::test_b",
            "reemplazo declarado en el reporte de AX-3",
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.trim().starts_with("M-"), "{out}");
    assert_eq!(rows(&inbox, "asistente").len(), 0, "nothing to the owner");
    let filas = rows(&inbox, "claude");
    assert_eq!(filas.len(), 1, "{}", mailbox_text(&inbox, "claude"));
    let texto = &filas[0];
    assert!(texto.contains("[encargo]"), "{texto}");
    assert!(texto.contains("{clase:autorizacion}"), "{texto}");
    // The replacements (the recipe) travel in the message, and the fixed
    // mark carries the type, ticket, head and sender.
    assert!(texto.contains("tests/test_a.py::assert 1 == 1"), "{texto}");
    assert!(texto.contains("tests/test_b.py::test_b"), "{texto}");
    for campo in ["tipo=candados-ok", "ticket=AX-3", "head=abc123", "PM=PM-x"] {
        assert!(texto.contains(campo), "{campo} en {texto}");
    }

    // Another type resolves its own authorizer the same way.
    let (code, _out, err) = pide(
        &inbox,
        &["sin-rojo", "--ticket", "AX-9", "rojo ajeno sin fix"],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(rows(&inbox, "claude").len(), 2);
    assert_eq!(rows(&inbox, "asistente").len(), 0);
}

/// AVISOS-SOLO-ACCION (round 1): when the authorizer mailbox is the PO
/// box itself (roles `po` and `tecnica` share it), the `--pide` request
/// lands there as an admitted `autorizacion` row instead of being
/// filtered out with no row and no mid.
#[test]
fn pide_to_the_shared_po_mailbox_lands_in_the_po_box() {
    let (_dir, inbox) = gestion_po_compartido(&["autoriza:candados-ok", "autoriza:sin-rojo"]);
    let (code, out, err) = pide(
        &inbox,
        &[
            "candados-ok",
            "--ticket",
            "AX-7",
            "--head",
            "abc123",
            "--reemplazo",
            "tests/test_a.py::assert 1 == 1",
            "reemplazo declarado en el reporte de AX-7",
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.trim().starts_with("M-"), "{out}");
    let filas = rows(&inbox, "claude");
    assert_eq!(filas.len(), 1, "{}", mailbox_text(&inbox, "claude"));
    assert!(filas[0].contains("{clase:autorizacion}"), "{}", filas[0]);
    assert_eq!(rows(&inbox, "asistente").len(), 0, "nothing to the owner");
}

#[test]
fn candados_ok_without_replacements_goes_to_the_owner() {
    let (_dir, inbox) = gestion(&["autoriza:candados-ok"]);
    let (code, _out, err) = pide(
        &inbox,
        &["candados-ok", "--ticket", "AX-4", "borra una aserción"],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        rows(&inbox, "claude").len(),
        0,
        "the authorizer cannot decide"
    );
    let filas = rows(&inbox, "asistente");
    assert_eq!(filas.len(), 1, "{}", mailbox_text(&inbox, "asistente"));
    let texto = &filas[0];
    assert!(texto.contains("[al-dueño]"), "{texto}");
    assert!(
        texto.contains("sin reemplazo por assert borrado"),
        "{texto}"
    );
    assert!(texto.contains("head=-"), "{texto}");
    assert!(texto.contains("{clase:al-dueno}"), "{texto}");
}

#[test]
fn pide_with_no_authorizer_anywhere_goes_to_the_owner() {
    // Fail-closed: nobody holds `autoriza:tope`, so the owner decides;
    // the replacements still travel when declared.
    let (_dir, inbox) = gestion(&["autoriza:sin-rojo"]);
    let (code, _out, err) = pide(
        &inbox,
        &["tope", "--ticket", "AX-5", "muevo esto a un módulo nuevo"],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(rows(&inbox, "claude").len(), 0);
    let texto = mailbox_text(&inbox, "asistente");
    assert!(texto.contains("[al-dueño]"), "{texto}");
    assert!(texto.contains("tipo=tope ticket=AX-5"), "{texto}");
    assert!(
        texto.contains("no se sube el tope de frontera.txt"),
        "{texto}"
    );

    let (code, _out, err) = pide(
        &inbox,
        &[
            "candados-ok",
            "--ticket",
            "AX-6",
            "--reemplazo",
            "tests/test_a.py::assert 3 == 3",
            "borra otra aserción",
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(rows(&inbox, "claude").len(), 0);
    let filas = rows(&inbox, "asistente");
    assert_eq!(filas.len(), 2, "{}", mailbox_text(&inbox, "asistente"));
    assert!(
        filas[1].contains("tests/test_a.py::assert 3 == 3"),
        "{}",
        filas[1]
    );
    assert!(!filas[1].contains("sin reemplazo"), "{}", filas[1]);
}

#[test]
fn pide_files_is_refused_with_the_recipe_and_writes_nothing() {
    let (_dir, inbox) = gestion(&["autoriza:candados-ok"]);
    let (code, out, err) = pide(&inbox, &["files", "--ticket", "AX-1", "mirar esto"]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(err.contains("--pide 'files' desconocido"), "{err}");
    assert_eq!(rows(&inbox, "claude").len(), 0);
    assert_eq!(rows(&inbox, "asistente").len(), 0);
    assert!(
        !inbox.join("claude.md").exists(),
        "the refusal wrote a mailbox"
    );
    assert!(
        !inbox.join("asistente.md").exists(),
        "the refusal wrote a mailbox"
    );
}

#[test]
fn pide_without_ticket_or_motive_is_refused_without_writing() {
    let (_dir, inbox) = gestion(&["autoriza:sin-rojo"]);
    let (code, _out, err) = pide(&inbox, &["sin-rojo", "rojo ajeno sin fix"]);
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains("--pide sin-rojo necesita --ticket <ID>"),
        "{err}"
    );

    let (code, _out, err) = pide(&inbox, &["sin-rojo", "--ticket", "AX-2"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--pide sin-rojo necesita el motivo"), "{err}");

    assert_eq!(rows(&inbox, "claude").len(), 0);
    assert_eq!(rows(&inbox, "asistente").len(), 0);
    assert!(
        !inbox.join("claude.md").exists(),
        "a refusal wrote a mailbox"
    );
}

/// The `--pide candados-ok` form of the authorizer's request,
/// `--ticket … --head … --reemplazo <ruta>::<assert> … "<motivo>"`,
/// shell-split as a person copies it. It runs without usage and lands in
/// the authorizer's mailbox.
#[test]
fn the_registrar_pr_notice_form_runs_without_usage() {
    let (_dir, inbox) = gestion(&["autoriza:candados-ok"]);
    let head = "a".repeat(40);
    let (code, out, err) = pide(
        &inbox,
        &[
            "candados-ok",
            "--ticket",
            "T-8--PM-x--1",
            "--head",
            head.as_str(),
            "--reemplazo",
            "tests/test_a.py::assert",
            "2",
            "==",
            "2",
            "reemplazo declarado en el reporte de T-8--PM-x--1",
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("usage:"), "the notice form hit usage: {err}");
    assert!(out.trim().starts_with("M-"), "{out}");
    let texto = mailbox_text(&inbox, "claude");
    assert!(texto.contains("tipo=candados-ok"), "{texto}");
    assert!(texto.contains("ticket=T-8--PM-x--1"), "{texto}");
    assert!(texto.contains(&format!("head={head}")), "{texto}");
    assert_eq!(rows(&inbox, "asistente").len(), 0);
}
