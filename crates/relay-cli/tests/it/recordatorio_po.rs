//! The system reminder prints a copy-paste `inbox send` command: it must
//! name the resolved PO mailbox (never a literal `PO.md` nobody reads) and
//! the printed command must be accepted as is, including `--re` to the
//! system-sent `M` it reminds.

use std::path::{Path, PathBuf};
use std::process::Command;

use relay_avisos::siguiente::{hechos_de, siguiente, texto};

fn relay(args: &[&str]) -> (i32, String, String) {
    let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_relay")));
    cmd.args(args);
    // The native send wakes the addressee; the suite never launches anything.
    cmd.env("SCRUM_TEST_REPO", "1");
    match cmd.output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

fn rows(inbox: &Path, mailbox: &str) -> usize {
    std::fs::read_to_string(inbox.join(format!("{mailbox}.md")))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.trim_start().starts_with("| M-"))
        .count()
}

fn split_argv(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for c in cmd.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
            }
            ' ' if !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[test]
fn the_printed_system_reminder_is_sendable_as_is() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join(".git")).expect("git");
    std::fs::create_dir_all(dir.path().join(".agent-relay")).expect("config dir");
    std::fs::write(
        dir.path().join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"claude\"\n",
    )
    .expect("config");
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-9",
        "mergear",
        "2026-12-08 15:04 +0000",
        Some("pr:owner/app#7@abc"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    drop(base);

    let fila = relay_log::conectar(&relay_log::ruta_db(&inbox))
        .and_then(|b| relay_log::compromiso::obtener(&b, "PM-x", "M-9"))
        .expect("row")
        .expect("open row");
    let po = relay_config::buzon_de_rol_en(&inbox, "po").unwrap_or_else(|| "PO".to_string());
    assert_eq!(po, "claude", "the fixture declares po=claude");
    let texto = texto(
        &siguiente(fila.objeto.as_deref(), &hechos_de(&fila)),
        &fila,
        &inbox.to_string_lossy(),
        &po,
    );
    assert!(texto.contains("--to claude"), "{texto}");
    assert!(!texto.contains("--to PO "), "{texto}");

    let cmd = texto
        .split('`')
        .find(|s| s.contains("relay inbox send"))
        .expect("the reminder prints its send command");
    let argv = split_argv(cmd);
    let pos = argv.iter().position(|a| a == "send").expect("send argv");
    // `relay <argv after "relay">`: ["inbox", "send", <root>, ...].
    let mut full: Vec<String> = vec!["inbox".to_string()];
    full.extend(argv[pos..].iter().cloned());
    let refs: Vec<&str> = full.iter().map(String::as_str).collect();
    assert!(refs.contains(&"--re"), "{cmd}");
    let (code, _, err) = relay(&refs);
    assert_eq!(code, 0, "{cmd}: {err}");
    assert_eq!(rows(&inbox, "claude"), 1, "the blocker reached the PO");
    assert_eq!(rows(&inbox, "PO"), 0, "nothing left in an unread PO.md");
}
