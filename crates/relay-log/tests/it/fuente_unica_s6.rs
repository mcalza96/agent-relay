//! FUENTE-UNICA-S6: signatures, sessions and launches answer from
//! `eventos.db` — the three legacy files are write-dead.
//!
//! Locks the new readers: `firmas` (native `Firmada` events
//! plus the `aprobaciones.jsonl` backfill), `sesiones` (the `sesiones`
//! table plus the `registro.jsonl` backfill) and `lanzamientos` (receipts
//! carrying a `session`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{PedidoId, Sha};
use relay_log::{conectar, importar, importar_recibo, ruta_db};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fmt::Debug;
use std::path::Path;

const ID: &str = "S6--PM-test--001";
const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn valor<T, E: Debug>(resultado: Result<T, E>) -> T {
    match resultado {
        Ok(valor) => valor,
        Err(error) => panic!("failed: {error:?}"),
    }
}

fn recibo(status: &str) -> Value {
    let mut datos = json!({
        "id": ID, "ticket": "S6", "branch": "dev/S6", "base": HEAD,
        "session": "ses-s6", "status": status, "commit": HEAD,
        "por": "dev-test",
    });
    if status == "delivered" {
        datos["pr"] = json!(7);
        datos["pr_head"] = json!(HEAD);
    }
    datos
}

fn escribir(base: &mut Connection, raiz: &Path, datos: &Value) -> Value {
    let id = valor(PedidoId::nuevo(ID));
    let n: i64 = valor(base.query_row("SELECT COUNT(*) FROM eventos", [], |f| f.get(0)));
    valor(importar_recibo(
        base,
        raiz,
        &id,
        datos,
        "2026-12-10T00:00:00Z",
        "dev-test",
        &format!("test#{n}"),
    ))
}

fn firmada(harness: Option<&str>, sesion: Option<&str>, nota: Option<&str>) -> Evento {
    Evento::Firmada {
        pedido: valor(PedidoId::nuevo(ID)),
        head: valor(Sha::nuevo(HEAD)),
        actor: valor(Actor::nuevo("po")),
        en: valor(Instante::nuevo("2026-12-10T00:00:01Z")),
        harness: harness.map(str::to_string),
        sesion: sesion.map(str::to_string),
        nota: nota.map(str::to_string),
    }
}

/// IDENTIDAD-AGENTE (b): a relaunched session is registered under the same
/// token, and the token finds every provider id of its lineage.
#[test]
fn session_token_survives_a_relaunch() {
    let temporal = valor(tempfile::tempdir());
    let base = valor(conectar(&ruta_db(temporal.path())));
    for sid in ["ses_1", "ses_2"] {
        valor(relay_log::sesiones::registrar(
            &base,
            "dev-T",
            "h",
            Some("dev-T"),
            "claude",
            sid,
            "2026-12-19T00:00:00Z",
        ));
        valor(relay_log::sesiones::vincular_token(
            &base, sid, "dev-T", "tok-1",
        ));
    }
    let filas = valor(relay_log::sesiones::por_token(&base, "tok-1"));
    let ids: Vec<&str> = filas
        .iter()
        .filter_map(|f| f.get("sesion").and_then(Value::as_str))
        .collect();
    assert_eq!(ids, ["ses_1", "ses_2"]);
    // Un token ajeno no encuentra el buzón.
    assert!(valor(relay_log::sesiones::por_token(&base, "tok-2")).is_empty());
}

/// A native signature lands in `firmas` with its signer identity and PR.
#[test]
fn native_signature_answers_with_signer_and_pr() {
    let temporal = valor(tempfile::tempdir());
    let mut base = valor(conectar(&ruta_db(temporal.path())));
    // History staging needs no membership mark: `importar_recibo` seeds the
    // legacy order through the shortest-path derivation.
    let primero = recibo("pending");
    escribir(&mut base, temporal.path(), &primero);
    escribir(&mut base, temporal.path(), &recibo("lanzado"));
    escribir(&mut base, temporal.path(), &recibo("delivered"));
    valor(relay_log::registrar(
        &mut base,
        &firmada(Some("opencode"), Some("ses-s6"), Some("ok")),
        "test-firma#1",
        None,
    ));
    let firmas = valor(relay_log::firmas(&base));
    assert_eq!(firmas.len(), 1);
    assert_eq!(firmas[0].get("pr").and_then(Value::as_i64), Some(7));
    assert_eq!(firmas[0].get("sha").and_then(Value::as_str), Some(HEAD));
    assert_eq!(firmas[0].get("por").and_then(Value::as_str), Some("po"));
    assert_eq!(
        firmas[0].get("harness").and_then(Value::as_str),
        Some("opencode")
    );
    assert_eq!(
        firmas[0].get("sesion").and_then(Value::as_str),
        Some("ses-s6")
    );
    assert_eq!(firmas[0].get("nota").and_then(Value::as_str), Some("ok"));
}

/// The `aprobaciones.jsonl` backfill feeds the same rows.
#[test]
fn signature_backfill_answers_with_signer() {
    let temporal = valor(tempfile::tempdir());
    let raiz = temporal.path().join("g").join("inbox");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    let gestion = raiz.parent().unwrap();
    valor(std::fs::create_dir_all(gestion.join(".sesiones")));
    valor(std::fs::write(
        raiz.join(".lanzar").join(format!("{ID}.delivery")),
        serde_json::to_string(&recibo("delivered")).unwrap(),
    ));
    valor(std::fs::write(
        gestion.join(".sesiones").join("aprobaciones.jsonl"),
        format!(
            "{}\n",
            json!({
                "pr": 7, "sha": HEAD, "por": "po",
                "fecha": "2026-12-10T00:00:00Z",
                "harness": "opencode", "sesion": "ses-s6", "nota": "ok",
            })
        ),
    ));
    let ruta = ruta_db(&raiz);
    let mut base = valor(conectar(&ruta));
    valor(importar(&mut base, &raiz));
    let firmas = valor(relay_log::firmas(&base));
    // Two provenances: the state-derived row (signer unknown, rebuilt from
    // the receipt) and the recorded file row. Readers use any/set semantics
    // over both (`resumen_pr` already did); the recorded row carries the
    // signer identity.
    let registrada = firmas
        .iter()
        .find(|f| f.get("sesion").and_then(Value::as_str) == Some("ses-s6"))
        .expect("recorded row");
    assert_eq!(registrada.get("pr").and_then(Value::as_i64), Some(7));
    assert_eq!(
        registrada.get("harness").and_then(Value::as_str),
        Some("opencode")
    );
    assert_eq!(registrada.get("nota").and_then(Value::as_str), Some("ok"));
}

/// The session writer upserts by (`sesion`, `rol`); the reader answers
/// legacy-shaped rows.
#[test]
fn session_registry_round_trips() {
    let temporal = valor(tempfile::tempdir());
    let base = valor(conectar(&ruta_db(temporal.path())));
    valor(relay_log::sesiones::registrar(
        &base,
        "dev",
        "abc",
        None,
        "opencode",
        "ses-1",
        "2026-12-10T00:00:00Z",
    ));
    valor(relay_log::sesiones::registrar(
        &base,
        "dev",
        "def",
        None,
        "opencode",
        "ses-1",
        "2026-12-10T00:01:00Z",
    ));
    let filas = valor(relay_log::sesiones(&base));
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].get("rol").and_then(Value::as_str), Some("dev"));
    assert_eq!(filas[0].get("hash").and_then(Value::as_str), Some("def"));
    assert_eq!(
        filas[0].get("harness").and_then(Value::as_str),
        Some("opencode")
    );
    assert_eq!(
        filas[0].get("sesion").and_then(Value::as_str),
        Some("ses-1")
    );
}

/// A mailbox session holds one identity: registering it under another role
/// retires the row of the old role, so `relay quien` resolves the mailbox it
/// is registered for now (a PO session moved from `po` to `tecnica` kept
/// answering `PO` and its wake plugin watched a mailbox nobody wrote to).
#[test]
fn a_mailbox_session_registered_under_a_new_role_drops_the_old_one() {
    let temporal = valor(tempfile::tempdir());
    let base = valor(conectar(&ruta_db(temporal.path())));
    valor(relay_log::sesiones::registrar(
        &base,
        "po",
        "abc",
        Some("PO"),
        "claude",
        "ses-1",
        "2026-12-19T12:00:00Z",
    ));
    valor(relay_log::sesiones::registrar(
        &base,
        "tecnica",
        "abc",
        Some("claude"),
        "claude",
        "ses-1",
        "2026-12-19T13:00:00Z",
    ));
    let filas = valor(relay_log::sesiones(&base));
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].get("rol").and_then(Value::as_str), Some("tecnica"));
    assert_eq!(
        filas[0].get("buzon").and_then(Value::as_str),
        Some("claude")
    );
}

/// The `registro.jsonl` backfill feeds the same table.
#[test]
fn session_backfill_answers_registry_rows() {
    let temporal = valor(tempfile::tempdir());
    let raiz = temporal.path().join("g").join("inbox");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    let gestion = raiz.parent().unwrap();
    valor(std::fs::create_dir_all(gestion.join(".sesiones")));
    valor(std::fs::write(
        gestion.join(".sesiones").join("registro.jsonl"),
        format!(
            "{}\n{}\n",
            json!({"rol": "dev", "hash": "abc", "buzon": Value::Null,
                  "harness": "opencode", "sesion": "ses-1"}),
            json!({"sesion": "ses-huerfana"}),
        ),
    ));
    let ruta = ruta_db(&raiz);
    let mut base = valor(conectar(&ruta));
    let informe = valor(importar(&mut base, &raiz));
    assert_eq!(informe.sin_mapear.len(), 1);
    let filas = valor(relay_log::sesiones(&base));
    assert_eq!(filas.len(), 1);
    assert_eq!(
        filas[0].get("sesion").and_then(Value::as_str),
        Some("ses-1")
    );
}

/// Launch records are the receipts carrying a `session`.
#[test]
fn launch_records_are_receipts_with_session() {
    let temporal = valor(tempfile::tempdir());
    let mut base = valor(conectar(&ruta_db(temporal.path())));
    escribir(&mut base, temporal.path(), &recibo("lanzado"));
    let lanz = valor(relay_log::lanzamientos(&base));
    assert_eq!(lanz.len(), 1);
    assert_eq!(lanz[0].get("id").and_then(Value::as_str), Some(ID));
    assert_eq!(
        lanz[0].get("session").and_then(Value::as_str),
        Some("ses-s6")
    );
}

/// A writer-created base holds only the rows it projected: the union keeps
/// the frozen log line's static fields and overlays the table row per key,
/// so a delivered receipt that never copied them still answers whole.
#[test]
fn union_launch_records_merge_file_and_table_per_id() {
    let temporal = valor(tempfile::tempdir());
    let raiz = temporal.path().join("g").join("inbox");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    valor(std::fs::write(
        raiz.join(".lanzar").join("log"),
        format!(
            "{}\n",
            json!({
                "id": ID, "ticket": "S6", "project": "/app",
                "branch": "dev/S6", "directory": "/wt",
                "session": "ses-s6", "harness": "sin-lector", "pm": "PM-x",
            })
        ),
    ));
    let mut base = valor(conectar(&ruta_db(&raiz)));
    escribir(
        &mut base,
        &raiz,
        &json!({
            "id": ID, "ticket": "S6", "session": "ses-s6",
            "status": "delivered", "commit": HEAD,
        }),
    );
    let todos = relay_log::lanzamientos_todos(
        relay_log::connect_if_present(&ruta_db(&raiz)).as_ref(),
        &raiz,
    );
    assert_eq!(todos.len(), 1);
    assert_eq!(
        todos[0].get("directory").and_then(Value::as_str),
        Some("/wt")
    );
    assert_eq!(
        todos[0].get("harness").and_then(Value::as_str),
        Some("sin-lector")
    );
    assert_eq!(
        todos[0].get("status").and_then(Value::as_str),
        Some("delivered")
    );
    assert_eq!(todos[0].get("commit").and_then(Value::as_str), Some(HEAD));
}

/// File-only records fill the gaps of a partial table instead of vanishing
/// under it.
#[test]
fn union_launch_records_keep_file_only_ids() {
    let temporal = valor(tempfile::tempdir());
    let raiz = temporal.path().join("g").join("inbox");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    let otro = "OTRO--PM-t--002";
    valor(std::fs::write(
        raiz.join(".lanzar").join("log"),
        format!(
            "{}\n{}\n",
            json!({"id": ID, "ticket": "S6", "session": "ses-s6"}),
            json!({"id": otro, "ticket": "T-2", "session": "ses-2"}),
        ),
    ));
    let mut base = valor(conectar(&ruta_db(&raiz)));
    escribir(
        &mut base,
        &raiz,
        &json!({
            "id": ID, "ticket": "S6", "session": "ses-s6", "status": "lanzado",
        }),
    );
    let todos = relay_log::lanzamientos_todos(
        relay_log::connect_if_present(&ruta_db(&raiz)).as_ref(),
        &raiz,
    );
    assert_eq!(todos.len(), 2);
    assert_eq!(todos[0].get("id").and_then(Value::as_str), Some(ID));
    assert_eq!(
        todos[0].get("status").and_then(Value::as_str),
        Some("lanzado")
    );
    assert_eq!(todos[1].get("id").and_then(Value::as_str), Some(otro));
    assert_eq!(
        todos[1].get("session").and_then(Value::as_str),
        Some("ses-2")
    );
    assert!(todos[1].get("status").is_none());
}

/// No base: the union is the frozen rows, like every legacy reader.
#[test]
fn union_launch_records_without_base_read_the_file() {
    let temporal = valor(tempfile::tempdir());
    let raiz = temporal.path().join("g").join("inbox");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    valor(std::fs::write(
        raiz.join(".lanzar").join("log"),
        format!("{}\n", json!({"id": ID, "session": "ses-s6"})),
    ));
    assert!(!ruta_db(&raiz).is_file());
    let todos = relay_log::lanzamientos_todos(None, &raiz);
    assert_eq!(todos.len(), 1);
    assert_eq!(
        todos[0].get("session").and_then(Value::as_str),
        Some("ses-s6")
    );
}

/// Same signature on file and in the base counts once; a file-only row
/// added after the import still surfaces.
#[test]
fn union_signatures_dedupe_and_fill_gaps() {
    let temporal = valor(tempfile::tempdir());
    let raiz = temporal.path().join("g").join("inbox");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    let gestion = raiz.parent().unwrap();
    valor(std::fs::create_dir_all(gestion.join(".sesiones")));
    let fila = |pr: i64, por: &str| {
        json!({"pr": pr, "sha": HEAD, "por": por, "fecha": "2026-12-10T00:00:00Z"}).to_string()
    };
    valor(std::fs::write(
        raiz.join(".lanzar").join(format!("{ID}.delivery")),
        serde_json::to_string(&recibo("delivered")).unwrap(),
    ));
    valor(std::fs::write(
        gestion.join(".sesiones").join("aprobaciones.jsonl"),
        format!("{}\n", fila(7, "po")),
    ));
    let ruta = ruta_db(&raiz);
    let mut base = valor(conectar(&ruta));
    valor(importar(&mut base, &raiz));
    let base_tras_importar = relay_log::connect_if_present(&ruta_db(&raiz)).expect("base");
    let antes = relay_log::firmas_todas(Some(&base_tras_importar), gestion);
    // The recorded row is one row, not two (no file+event double).
    assert_eq!(
        antes
            .iter()
            .filter(|f| f.get("por").and_then(Value::as_str) == Some("po"))
            .count(),
        1
    );
    // A signature filed after the import fills the gap.
    valor(std::fs::write(
        gestion.join(".sesiones").join("aprobaciones.jsonl"),
        format!("{}\n{}\n", fila(7, "po"), fila(7, "tecnica")),
    ));
    let base_tras_importar = relay_log::connect_if_present(&ruta_db(&raiz)).expect("base");
    let despues = relay_log::firmas_todas(Some(&base_tras_importar), gestion);
    assert!(
        despues
            .iter()
            .any(|f| f.get("por").and_then(Value::as_str) == Some("tecnica")),
        "{despues:?}"
    );
}

/// Same session on file and in the base counts once; a file-only row added
/// after the import still surfaces.
#[test]
fn union_sessions_dedupe_and_fill_gaps() {
    let temporal = valor(tempfile::tempdir());
    let raiz = temporal.path().join("g").join("inbox");
    valor(std::fs::create_dir_all(raiz.join(".lanzar")));
    let gestion = raiz.parent().unwrap();
    valor(std::fs::create_dir_all(gestion.join(".sesiones")));
    let fila = |sesion: &str| json!({"rol": "dev", "sesion": sesion}).to_string();
    valor(std::fs::write(
        gestion.join(".sesiones").join("registro.jsonl"),
        format!("{}\n", fila("ses-1")),
    ));
    let ruta = ruta_db(&raiz);
    let mut base = valor(conectar(&ruta));
    valor(importar(&mut base, &raiz));
    let base_tras_importar = relay_log::connect_if_present(&ruta_db(&raiz)).expect("base");
    let antes = relay_log::sesiones_todas(Some(&base_tras_importar), gestion);
    assert_eq!(antes.len(), 1);
    valor(std::fs::write(
        gestion.join(".sesiones").join("registro.jsonl"),
        format!("{}\n{}\n", fila("ses-1"), fila("ses-2")),
    ));
    let base_tras_importar = relay_log::connect_if_present(&ruta_db(&raiz)).expect("base");
    let despues = relay_log::sesiones_todas(Some(&base_tras_importar), gestion);
    assert_eq!(despues.len(), 2);
    assert!(
        despues
            .iter()
            .any(|f| f.get("sesion").and_then(Value::as_str) == Some("ses-2")),
        "{despues:?}"
    );
}
