//! `relay wake --pm … --adoptar` across harnesses, over the binary: the
//! bound card carries the harness of the adopted session, never the one of
//! the session it replaces, so the adopted session can sign.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

const VIEJA: &str = "0b6f2c1e-claude";
const NUEVA: &str = "ses_nueva";

struct Mundo {
    _tmp: tempfile::TempDir,
    inbox: PathBuf,
    db: PathBuf,
}

/// An app checkout, its gestion with `ficha` as the PO card, and an opencode
/// store where [`NUEVA`] lives in the checkout and has read the PO mailbox.
fn mundo(ficha: &Value) -> Mundo {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let app = base.join("app");
    let inbox = base.join("app-gestion").join("inbox");
    std::fs::create_dir_all(app.join(".git")).unwrap();
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(inbox.join(".relay")).unwrap();
    std::fs::write(
        app.join(".agent-relay/local.toml"),
        "gestion = \"../app-gestion\"\n",
    )
    .unwrap();
    std::fs::write(
        inbox.join(".pm-sessions.json"),
        json!({ "PO": ficha }).to_string(),
    )
    .unwrap();
    let ruta = base.join("opencode.db");
    let db = rusqlite::Connection::open(&ruta).unwrap();
    db.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_created integer); \
         create table session_message (id text, session_id text, type text, \
         time_created integer, data text);",
    )
    .unwrap();
    db.execute(
        "insert into session_v2 values (?1, null, '', ?2, null, 1)",
        [NUEVA, app.to_str().unwrap()],
    )
    .unwrap();
    let lee = format!("relay inbox read '{}' PO", inbox.display());
    let data = json!({"content": [{"type": "tool", "state": {"input": {"command": lee}}}]});
    db.execute(
        "insert into session_message values ('m', ?1, 'assistant', 1, ?2)",
        [NUEVA, &data.to_string()],
    )
    .unwrap();
    Mundo {
        _tmp: tmp,
        inbox,
        db: ruta,
    }
}

fn wake_pm(m: &Mundo, args: &[&str]) -> Output {
    relay_core::testkit::bin::relay!()
        .args(["wake", "--pm"])
        .arg(&m.inbox)
        .args(args)
        .env("OPENCODE_DB", &m.db)
        .env_remove("AGENT_RELAY_BUZON")
        .env_remove("AGENT_RELAY_AGENTE")
        .env_remove("AGENT_RELAY_GESTION")
        .env_remove("GESTION")
        .output()
        .unwrap()
}

fn ficha(inbox: &Path) -> Value {
    let texto = std::fs::read_to_string(inbox.join(".pm-sessions.json")).unwrap();
    serde_json::from_str::<Value>(&texto).unwrap()["PO"].clone()
}

#[test]
fn adopting_over_another_harness_binds_the_adopted_one() {
    for previo in ["claude", "grok"] {
        let m = mundo(&json!({"harness": previo, "id": VIEJA, "token": "tok-1"}));
        let out = wake_pm(&m, &["PO", "--adoptar", NUEVA, "--reemplazar", VIEJA]);
        assert!(out.status.success(), "{previo}: {out:?}");
        let f = ficha(&m.inbox);
        assert_eq!(f["id"], NUEVA, "{previo}");
        assert_eq!(f["harness"], "opencode", "{previo}");
        assert_eq!(f["token"], "tok-1", "{previo}");
    }
}

/// The card an earlier version left with the replaced harness.
#[test]
fn adopting_the_bound_session_again_repairs_its_harness() {
    let m = mundo(&json!({"harness": "claude", "id": NUEVA, "token": "tok-1"}));
    let out = wake_pm(&m, &["PO", "--adoptar", NUEVA]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(ficha(&m.inbox)["harness"], "opencode");
}

#[test]
fn a_mailbox_without_session_says_how_to_assign_one() {
    let m = mundo(&Value::Null);
    std::fs::remove_file(m.inbox.join(".pm-sessions.json")).unwrap();
    let out = wake_pm(&m, &["PO"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("relay registrar --rol"), "{out:?}");
}
