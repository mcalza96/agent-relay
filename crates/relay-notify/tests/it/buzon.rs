//! RUST-30 criteria on fixtures: parity with Python, monotonic IDs and
//! dedup by key. Nothing touches real data; everything runs in a `tempdir`.
#![allow(clippy::expect_used)]

use relay_notify::format::normalize;
use relay_notify::mailbox::token_delivered;
use relay_notify::{check, AckEstado, Key, Mailbox, SendRequest};
use std::collections::HashSet;
use std::env;
use std::path::Path;
use std::process::Command;

const WHEN: &str = "2026-12-04 10:00 +0000";

fn tempdir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(name)
        .tempdir()
        .expect("test tempdir")
}

fn send_message(mailbox: &Mailbox, sender: &str, text: &str, ticket: &str) -> String {
    mailbox
        .send(&SendRequest {
            sender,
            text,
            when: WHEN,
            ticket,
            event: None,
        })
        .expect("send request")
        .id
}

/// Capture of `messaging.store.send/read/ack` on the fixture mailbox.
#[test]
fn parity_send_read_ack() {
    let dir = tempdir("avisos-paridad-");
    let root = dir.path();
    let mailbox = Mailbox::new(root, "PM-rust").expect("mailbox");

    assert_eq!(
        send_message(&mailbox, "dev-A", "[encargo] haz la cosa", "T1"),
        "M-1"
    );
    assert_eq!(
        send_message(&mailbox, "dev-B", "[aviso] listo el informe", "T2"),
        "M-2"
    );
    insta::assert_snapshot!(
        "archivo_tras_send",
        std::fs::read_to_string(mailbox.path()).expect("file")
    );

    let redacted = |text: String| text.replace(&root.display().to_string(), "<ROOT>");
    insta::assert_snapshot!(
        "leer_no_leidos",
        redacted(mailbox.read(false).expect("read"))
    );
    insta::assert_snapshot!(
        "leer_todos",
        redacted(mailbox.read(true).expect("read all"))
    );

    let id1 = vec!["M-1".to_string()];
    assert_eq!(
        mailbox.ack(&id1, WHEN, "PM-rust").expect("ack"),
        vec![("M-1".to_string(), AckEstado::Ok)]
    );
    insta::assert_snapshot!(
        "archivo_tras_ack",
        std::fs::read_to_string(mailbox.path()).expect("file")
    );
    insta::assert_snapshot!(
        "leer_tras_ack",
        redacted(mailbox.read(false).expect("read"))
    );
    assert_eq!(
        mailbox
            .ack(&["M-404".to_string()], WHEN, "PM-rust")
            .expect("ack"),
        vec![("M-404".to_string(), AckEstado::NoExiste)]
    );
}

/// The panel's mailbox read creates no files: listing plus the cold live
/// rows neither imports the legacy files nor creates the database.
#[test]
fn la_lectura_del_panel_no_crea_archivos() {
    let dir = tempdir("avisos-panel-frio-");
    let root = dir.path();
    // Legacy rows on disk, never imported: the listing still names the
    // mailbox, and the cold read stays empty without touching the store.
    std::fs::write(
        root.join("PM-rust.md"),
        "# Inbox of PM-rust\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | dev-A | 2026-12-04 10:00 +0000 | [aviso] viejo | unread |\n",
    )
    .expect("fixture");
    let antes: Vec<String> = std::fs::read_dir(root)
        .expect("read dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    let nombres = relay_notify::mailbox::mailboxes(root).expect("mailboxes");
    assert!(nombres.contains(&"PM-rust".to_string()), "{nombres:?}");
    let buzon = Mailbox::new(root, "PM-rust").expect("mailbox");
    assert!(buzon.messages_frias().expect("cold rows").is_empty());
    let despues: Vec<String> = std::fs::read_dir(root)
        .expect("read dir")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(antes, despues, "the panel read created files");
    assert!(
        !root.join(".relay").exists() && !root.join("eventos.db").exists(),
        "no database was created"
    );
    // The importing read still picks the legacy row up on first touch.
    assert_eq!(buzon.messages().expect("rows").len(), 1);
}

/// Capture of `messaging.mailbox.check` on a mailbox with a duplicate, an
/// unreadable date and an old notice.
#[test]
fn parity_check() {
    let dir = tempdir("avisos-check-");
    let root = dir.path();
    std::fs::write(
        root.join("PM-rust.md"),
        "# Inbox of PM-rust\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | dev-A | 2026-12-04 10:00 +0000 | [encargo] viejo | unread |\n\
         | M-1 | dev-B | 2026-12-04 10:00 +0000 | [aviso] duplicado | unread |\n\
         | M-2 | dev-C | no-es-fecha | [aviso] mala fecha | unread |\n\
         | M-3 | dev-D | 2026-12-04 10:00 +0000 | [aviso] leido | 2026-12-04 11:00 +0000 |\n",
    )
    .expect("fixture");
    insta::assert_snapshot!(
        "check_cuatro_horas",
        check(root, 4.0, "2026-12-04 12:00 +0000", None)
            .expect("check")
            .join("\n")
    );
    insta::assert_snapshot!(
        "check_una_hora",
        check(root, 1.0, "2026-12-04 12:00 +0000", None)
            .expect("check")
            .join("\n")
    );
}

#[test]
fn resend_same_key_keeps_one_row() {
    let dir = tempdir("avisos-dedup-");
    let root = dir.path();
    // FUENTE-UNICA-S7: a pre-cut inbox (its legacy `.md` row plus its
    // `<pm>.avisos.db` key) keeps the stable id after the cut: the first
    // send below resolves the imported key instead of writing a new row.
    std::fs::write(
        root.join("PM-rust.md"),
        "# Inbox of PM-rust\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | dev-A | 2026-12-04 10:00 +0000 | [aviso] informe listo | unread |\n",
    )
    .expect("legacy mailbox");
    seed_legacy_outbox(root);
    let mailbox = Mailbox::new(root, "PM-rust").expect("mailbox");
    let request = SendRequest {
        sender: "dev-A",
        text: "[aviso] informe listo",
        when: WHEN,
        ticket: "RUST-30",
        event: None,
    };
    let legacy = mailbox.send(&request).expect("legacy resend");
    assert!(legacy.duplicated);
    assert_eq!(legacy.id, "M-1");
    assert_eq!(mailbox.messages().expect("messages").len(), 1);
    assert!(!root.join(".relay").join("PM-rust.avisos.db").exists());
    let other = SendRequest {
        sender: "dev-A",
        text: "[aviso] other informe",
        ..request
    };
    let second = mailbox.send(&other).expect("other");
    assert!(!second.duplicated);
    assert_eq!(second.id, "M-2");
    assert_eq!(mailbox.messages().expect("messages").len(), 2);
}

/// A pre-cut `<pm>.avisos.db` holding the idempotence key of the legacy
/// row above (FUENTE-UNICA-S7 migration: the file moves into `eventos.db`
/// on first send, then is cut).
fn seed_legacy_outbox(root: &Path) {
    let relay = root.join(".relay");
    std::fs::create_dir_all(&relay).expect("relay dir");
    let legacy = rusqlite::Connection::open(relay.join("PM-rust.avisos.db")).expect("legacy db");
    legacy
        .execute_batch(
            "CREATE TABLE outbox(id INTEGER PRIMARY KEY AUTOINCREMENT,
               key TEXT NOT NULL UNIQUE, ticket TEXT NOT NULL,
               event TEXT NOT NULL, recipient TEXT NOT NULL);",
        )
        .expect("legacy schema");
    let key = Key {
        ticket: "RUST-30".to_string(),
        event: "[aviso] informe listo".to_string(),
        recipient: "PM-rust".to_string(),
    };
    legacy
        .execute(
            "INSERT INTO outbox(key, ticket, event, recipient) VALUES(?1, ?2, ?3, ?4)",
            rusqlite::params![key.text(), key.ticket, key.event, key.recipient],
        )
        .expect("legacy key");
}

/// Regression: each mailbox keeps its own M-NNN sequence, as Python did.
#[test]
fn ids_are_per_mailbox() {
    let dir = tempdir("avisos-per-mailbox-");
    let root = dir.path();
    let a = Mailbox::new(root, "PM-a").expect("mailbox a");
    let b = Mailbox::new(root, "PM-b").expect("mailbox b");
    assert_eq!(send_message(&a, "dev-A", "[aviso] first a", "T1"), "M-1");
    assert_eq!(send_message(&b, "dev-A", "[aviso] first b", "T2"), "M-1");
    assert_eq!(send_message(&b, "dev-A", "[aviso] second b", "T3"), "M-2");
}

/// Regression: a row with the actor stamp is parseable, acked and preserved.
#[test]
fn stamped_rows_survive_parse_and_ack() {
    let dir = tempdir("avisos-stamped-");
    let root = dir.path();
    std::fs::write(
        root.join("PM-rust.md"),
        "# Inbox of PM-rust\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | dev-A | 2026-12-04 10:00 +0000 | [aviso] stamped | unread | actor=PM-rust |\n",
    )
    .expect("fixture");
    let mailbox = Mailbox::new(root, "PM-rust").expect("mailbox");
    assert_eq!(
        mailbox
            .ack(&["M-1".to_string()], WHEN, "actor=PM-rust")
            .expect("ack"),
        vec![("M-1".to_string(), AckEstado::Ok)]
    );
    let messages = mailbox.messages().expect("messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].ack_by, "actor=PM-rust");
    assert!(!messages[0].unread());
}

/// Regression: an already-escaped pipe must not be escaped a second time.
#[test]
fn escaped_pipes_are_not_double_escaped() {
    let raw = "[aviso] a | b";
    let once = normalize(raw);
    assert_eq!(once, "[aviso] a \\| b");
    assert_eq!(normalize(&once), once);
    let dir = tempdir("avisos-pipes-");
    let mailbox = Mailbox::new(dir.path(), "PM-rust").expect("mailbox");
    send_message(&mailbox, "dev-A", &once, "T1");
    let file = std::fs::read_to_string(mailbox.path()).expect("file");
    assert!(file.contains(&format!("| {once} |")), "{file}");
}

/// Regression: `PM-rust-2` is a different mailbox, not a prefix of `PM-rust`.
#[test]
fn archived_suffix_names_an_exact_mailbox() {
    let dir = tempdir("avisos-archived-");
    let root = dir.path();
    let archived = root.join("archivo");
    std::fs::create_dir(&archived).expect("archivo");
    std::fs::write(
        archived.join("PM-rust-2-2026-10.md"),
        "| M-50 | dev-A | 2026-12-04 10:00 +0000 | [aviso] old | 2026-12-04 10:00 +0000 |\n",
    )
    .expect("fixture");
    let a = Mailbox::new(root, "PM-rust").expect("mailbox a");
    let b = Mailbox::new(root, "PM-rust-2").expect("mailbox b");
    assert_eq!(send_message(&a, "dev-A", "[aviso] first a", "T1"), "M-1");
    assert_eq!(send_message(&b, "dev-A", "[aviso] first b", "T2"), "M-51");
}

/// Port of the former Python PR-watch `_already_delivered` /
/// `_aviso_pr_ya_emitido`: the PO
/// mailbox (live or archived) answers alone; `any_mailbox` also reads the others.
#[test]
fn token_delivered_po_archived_and_any_mailbox() {
    let dir = tempdir("avisos-token-");
    let root = dir.path();
    assert!(!token_delivered(root, "PO", "pr/7@abc", false).expect("empty"));
    let other = Mailbox::new(root, "PM-rust").expect("mailbox");
    send_message(&other, "pr-watch", "[decisión] PR #7 pr/7@abc", "T7");
    assert!(!token_delivered(root, "PO", "pr/7@abc", false).expect("po only"));
    assert!(token_delivered(root, "PO", "pr/7@abc", true).expect("any"));
    let archived = root.join("archivo");
    std::fs::create_dir(&archived).expect("archivo");
    std::fs::write(
        archived.join("PO-2026-11.md"),
        "| M-9 | pr-watch | 2026-11-04 10:00 +0000 | [decisión] PR #8 pr/8@def | unread |\n",
    )
    .expect("fixture");
    std::fs::write(
        archived.join("PO-x-2026-11.md"),
        "| M-9 | pr-watch | 2026-11-04 10:00 +0000 | [decisión] PR #9 pr/9@aaa | unread |\n",
    )
    .expect("fixture");
    assert!(token_delivered(root, "PO", "pr/8@def", false).expect("archived"));
    assert!(!token_delivered(root, "PO", "pr/9@aaa", false).expect("other po archive"));
    let po = Mailbox::new(root, "PO").expect("po");
    send_message(&po, "pr-watch", "[decisión] PR #10 pr/10@bbb", "T10");
    assert!(token_delivered(root, "PO", "pr/10@bbb", false).expect("live po"));
}

/// Regression (ACK-POR-GENERACION): `ack` answers per id — one line each,
/// one bad id never aborts the rest — and an already-read or unknown id
/// never reports `ok`.
#[test]
fn ack_answers_every_id_one_by_one() {
    let dir = tempdir("avisos-ack-uno-por-uno-");
    let mailbox = Mailbox::new(dir.path(), "PM-x").expect("mailbox");
    send_message(&mailbox, "dev-A", "[aviso] a", "T1");
    send_message(&mailbox, "dev-B", "[aviso] b", "T2");
    mailbox
        .ack(&["M-1".to_string()], WHEN, "PM-x")
        .expect("first ack");
    assert_eq!(
        mailbox
            .ack(
                &["M-1".to_string(), "M-404".to_string(), "M-2".to_string(),],
                WHEN,
                "PM-x"
            )
            .expect("ack"),
        vec![
            ("M-1".to_string(), AckEstado::YaLeido),
            ("M-404".to_string(), AckEstado::NoExiste),
            ("M-2".to_string(), AckEstado::Ok),
        ]
    );
    let rows = mailbox.messages().expect("messages");
    assert!(rows.iter().all(|m| !m.unread()), "{rows:?}");
}

/// Regression (ACK-POR-GENERACION): an old generation acked and archived
/// does not swallow the ack of the live row with the same id. The legacy
/// files below mirror portafolio `buzon:PO` M-187..M-196: the archived
/// 2026-11-03 row is read, the live 2026-11-04 row is unread.
#[test]
fn ack_marks_the_live_row_when_an_old_generation_was_acked() {
    let dir = tempdir("avisos-ack-generacion-");
    let root = dir.path();
    std::fs::write(
        root.join("PO.md"),
        "# Inbox of PO\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n\
         | M-1 | PM-nucleo | 2026-11-04 10:16 -0300 | [encargo] nuevo | unread |\n",
    )
    .expect("live fixture");
    std::fs::create_dir(root.join("archivo")).expect("archivo");
    std::fs::write(
        root.join("archivo").join("PO-2026-11.md"),
        "| M-1 | Director-entrega | 2026-11-03 15:19 -0300 | [decisión] vieja | 2026-11-03 16:00 -0300 |\n",
    )
    .expect("archived fixture");
    let mailbox = Mailbox::new(root, "PO").expect("mailbox");
    assert_eq!(
        mailbox.ack(&["M-1".to_string()], WHEN, "PO").expect("ack"),
        vec![("M-1".to_string(), AckEstado::Ok)]
    );
    let rows = mailbox.messages().expect("messages");
    assert_eq!(
        rows.len(),
        2,
        "both generations fold; nothing is archived away"
    );
    let nuevo = rows
        .iter()
        .find(|m| m.text == "[encargo] nuevo")
        .expect("live row");
    assert!(!nuevo.unread(), "{rows:?}");
    let viejo = rows
        .iter()
        .find(|m| m.text == "[decisión] vieja")
        .expect("archived generation");
    assert!(!viejo.unread(), "the archived generation is read");
}
#[test]
fn worker_sends() {
    let Ok(root) = env::var("RELAY_MAILBOX_WORKER_ROOT") else {
        return;
    };
    let n: usize = env::var("RELAY_MAILBOX_WORKER_N")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let prefix = env::var("RELAY_MAILBOX_WORKER_PRE").unwrap_or_default();
    let mailbox = Mailbox::new(Path::new(&root), "PM-rust").expect("worker mailbox");
    for i in 0..n {
        let text = format!("[aviso] {prefix}-{i}");
        send_message(&mailbox, "dev-A", &text, "RUST-30");
    }
}

#[test]
fn concurrent_sends_two_processes() {
    let dir = tempdir("avisos-concurrencia-");
    let root = dir.path().to_string_lossy().to_string();
    // The workers run at once: `.status()` in the loop ran them one after
    // the other, so the test never exercised concurrent senders
    // (TESTS-LENTOS). Two processes are enough for the cross-process race
    // on the lock; more only add binary launches (BUZON-INCREMENTAL).
    let workers: Vec<_> = (0..2)
        .map(|process| {
            Command::new(env::current_exe().expect("test binary"))
                .args(["--exact", "buzon::worker_sends", "--nocapture"])
                .env("RELAY_MAILBOX_WORKER_ROOT", &root)
                .env("RELAY_MAILBOX_WORKER_PRE", format!("p{process}"))
                .env("RELAY_MAILBOX_WORKER_N", "50")
                .spawn()
                .expect("worker")
        })
        .collect();
    for (process, mut worker) in workers.into_iter().enumerate() {
        let status = worker.wait().expect("worker exits");
        assert!(status.success(), "worker {process} failed");
    }
    let mailbox = Mailbox::new(dir.path(), "PM-rust").expect("mailbox");
    let messages = mailbox.messages().expect("messages");
    assert_eq!(messages.len(), 100);
    let numbers: Vec<i64> = messages
        .iter()
        .filter_map(|m| m.id[2..].parse().ok())
        .collect();
    assert_eq!(numbers.len(), 100);
    assert_eq!(numbers.iter().copied().collect::<HashSet<_>>().len(), 100);
    assert!(
        numbers.windows(2).all(|pair| pair[0] < pair[1]),
        "IDs not increasing"
    );
}

/// Bug 2 (PY-REFS-RESIDUO): the mailbox notice names the retired
/// `inbox.py ack`. It must print `relay inbox ack`, in the header and in
/// the read output, with no `.py` remnant.
#[test]
fn mailbox_notice_names_relay_inbox_ack() {
    let dir = tempdir("avisos-aviso-");
    let mailbox = Mailbox::new(dir.path(), "PM-rust").expect("mailbox");
    send_message(&mailbox, "dev-A", "[aviso] listo", "T1");
    let archivo = std::fs::read_to_string(mailbox.path()).expect("archivo");
    assert!(archivo.contains("`relay inbox ack`"), "{archivo}");
    assert!(!archivo.contains(".py"), "{archivo}");
    let texto = mailbox.read(false).expect("leer");
    assert!(texto.contains("relay inbox ack"), "{texto}");
    assert!(!texto.contains(".py"), "{texto}");
}

/// A text that already held `\|` is stored as `\\|`: the pipe is still
/// escaped (`store.py::CELL` splits only on a pipe without a backslash
/// before it), so the row parses and can be acked.
#[test]
fn escaped_backslash_before_pipe_stays_in_the_cell() {
    let row = "| M-7 | PM-x | 2026-12-08 17:55 -0300 | a \\\\| b \\| c | unread |\n";
    let msgs = relay_notify::format::parse(row);
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].text, "a \\\\| b \\| c");
    assert!(msgs[0].unread());
}

/// Characterization (FUENTE-UNICA-S3): the `reemplazar` note rewrites the
/// unread row and stamps it read, byte-identical to the old file rewrite
/// (no actor stamp: the old rewrite left `ack_by` empty).
#[test]
fn rewrite_unread_applies_the_reemplazar_note() {
    let dir = tempdir("avisos-nota-");
    let root = dir.path();
    let mailbox = Mailbox::new(root, "PM-x").expect("mailbox");
    send_message(&mailbox, "dev-A", "[aviso] a", "T1");
    assert!(mailbox
        .rewrite_unread("M-1", Some(("2026-12-08 10:01 +0000", "")), |texto| {
            format!("{texto} (sistema: reemplazado por M-2)")
        })
        .expect("rewrite"));
    // A second rewrite of the now-read row changes nothing.
    assert!(!mailbox
        .rewrite_unread("M-1", Some(("2026-12-08 10:02 +0000", "")), |texto| {
            format!("{texto} x")
        })
        .expect("rewrite"));
    // Unknown ids change nothing.
    assert!(!mailbox
        .rewrite_unread("M-99", None, |texto| texto.to_string())
        .expect("rewrite"));
    assert_eq!(
        std::fs::read_to_string(root.join("PM-x.md")).expect("live view"),
        "# Inbox of PM-x\n\
         \n\
         Messages to PM-x. Read the unread ones, act, then `relay inbox ack`. Never edit other rows.\n\
         \n\
         | Id | From | Sent | Message | Read |\n\
         |---|---|---|---|---|\n\
         | M-1 | dev-A | 2026-12-04 10:00 +0000 | [aviso] a (sistema: reemplazado por M-2) | 2026-12-08 10:01 +0000 |\n"
    );
}

/// CAUSA-DESCARTE-SEPARADA: the one note primitive both the replacement and
/// the resolved order call: appends the note to the unread row and stamps it
/// read; a row already read never changes.
#[test]
fn anotar_no_leido_is_the_one_note_primitive() {
    let dir = tempdir("avisos-anotar-");
    let root = dir.path();
    let mailbox = Mailbox::new(root, "PM-x").expect("mailbox");
    send_message(&mailbox, "dev-A", "[aviso] a", "T1");
    assert!(mailbox
        .anotar_no_leido(
            "M-1",
            "sistema: pedido ya no está detenido",
            "2026-12-08 10:01 +0000"
        )
        .expect("note"));
    let rows = mailbox.messages().expect("messages");
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].unread());
    assert_eq!(
        rows[0].text,
        "[aviso] a (sistema: pedido ya no está detenido)"
    );
    assert!(!mailbox
        .anotar_no_leido("M-1", "otra", "2026-12-08 10:02 +0000")
        .expect("note"));
}

/// Characterization (FUENTE-UNICA-S3): the grouped-fact suffix appends to
/// the unread row and leaves it unread.
#[test]
fn rewrite_unread_suffix_keeps_the_row_unread() {
    let dir = tempdir("avisos-sufijo-");
    let root = dir.path();
    let mailbox = Mailbox::new(root, "PM-x").expect("mailbox");
    send_message(&mailbox, "dev-A", "[aviso] a", "T1");
    assert!(mailbox
        .rewrite_unread("M-1", None, |texto| {
            format!("{texto} · [aviso] b {{clase:x}}")
        })
        .expect("rewrite"));
    let rows = mailbox.messages().expect("messages");
    assert_eq!(rows.len(), 1);
    assert!(rows[0].unread());
    assert_eq!(rows[0].text, "[aviso] a · [aviso] b {clase:x}");
}

/// BUZON-INCREMENTAL: a send appends its row to the view instead of
/// regenerating it, and the appended view is byte-identical to the full
/// regeneration, also across an ack (which still regenerates) and a
/// deleted view (which the next send rebuilds whole).
#[test]
fn appended_view_matches_the_full_regeneration() {
    let dir = tempdir("avisos-incremental-");
    let mailbox = Mailbox::new(dir.path(), "PM-rust").expect("mailbox");
    let regenerada =
        |m: &Mailbox| relay_notify::format::render("PM-rust", &m.messages().expect("messages"));
    let primero = send_message(&mailbox, "dev-A", "[aviso] uno", "T1");
    send_message(&mailbox, "dev-B", "[aviso] dos | con pipe", "T2");
    let vista = std::fs::read_to_string(mailbox.path()).expect("view");
    assert_eq!(vista, regenerada(&mailbox));
    mailbox.ack(&[primero], WHEN, "PM-rust").expect("ack");
    send_message(&mailbox, "dev-A", "[aviso] tres", "T3");
    let vista = std::fs::read_to_string(mailbox.path()).expect("view");
    assert_eq!(vista, regenerada(&mailbox));
    assert_eq!(vista.matches("| unread |").count(), 2, "{vista}");
    std::fs::remove_file(mailbox.path()).expect("rm view");
    send_message(&mailbox, "dev-A", "[aviso] cuatro", "T4");
    let vista = std::fs::read_to_string(mailbox.path()).expect("view");
    assert_eq!(vista, regenerada(&mailbox));
    assert_eq!(mailbox.messages().expect("messages").len(), 4);
}

/// EVENTOS-RETENCION: an archived legacy row imports as read (an ack), never
/// as a new `mensaje.archivado` fact: archiving is gone, retention deletes.
#[test]
fn archived_legacy_rows_import_as_read_without_an_archive_fact() {
    let dir = tempdir("avisos-sin-archivo-");
    let root = dir.path();
    std::fs::create_dir(root.join("archivo")).expect("archivo");
    std::fs::write(
        root.join("archivo").join("PM-x-2026-11.md"),
        "| M-1 | dev-A | 2026-11-04 10:00 +0000 | [aviso] viejo | unread |\n",
    )
    .expect("fixture");
    let mailbox = Mailbox::new(root, "PM-x").expect("mailbox");
    let rows = mailbox.messages().expect("messages");
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].unread(), "an archived legacy row is read");
    let base = relay_log::conectar(&relay_log::ruta_db(root)).expect("db");
    let archivados: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE tipo = 'mensaje.archivado'",
            [],
            |f| f.get(0),
        )
        .expect("count");
    assert_eq!(archivados, 0, "no new archive fact is written");
}

/// GEMELOS-UNO: the board's and the stop's notices read as the system's,
/// like every other automatic sender; a person's never does.
#[test]
fn board_and_stop_notices_are_marked_as_system() {
    use relay_notify::format::system_notice;
    for sender in ["tablero", "detener", "motor"] {
        assert!(!system_notice(sender).is_empty(), "{sender}");
    }
    assert_eq!(system_notice("PM-x"), "");
}
