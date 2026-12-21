//! EMPUJE-ESPERA-PO: a commitment whose object waits on the PO holds no
//! turn for its holder.
//!
//! End to end over the built binary: a holder's open `[bloqueo]` to the PO
//! on the same object, or a pedido standing in `PrAbierta` (the machine
//! state, projected through `registrar_recibo` — its receipt row still
//! reads legacy `delivered`), closes the holder's turn
//! (`por_compromiso` = None) while the commitment stays listed in
//! `compromiso mios`; the PO wait escalates to the PO exactly once, as an
//! `[encargo]` carrying the commitment's object. A `blocked` receipt with
//! neither wait, and a counting state with an open red-merge `[bloqueo]`
//! to the holder, keep today's push to the holder.
#![allow(clippy::expect_used)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

const CUANDO: &str = "2026-12-01 12:00 +0000";

fn temporal(nombre: &str) -> PathBuf {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{nombre}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("inbox")).expect("inbox");
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    std::fs::create_dir_all(dir.join("inbox").join(".relay")).expect("marker");
    std::fs::create_dir_all(dir.join("inbox").join(".agent-relay")).expect("config dir");
    std::fs::write(
        dir.join("inbox").join(".agent-relay/proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-x\"\n",
    )
    .expect("config");
    std::fs::create_dir_all(dir.join("repo")).expect("repo");
    dir
}

fn relay(inbox: &Path, args: &[&str]) -> std::process::Output {
    relay_core::testkit::bin::relay!()
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn enviar(inbox: &Path, para: &str, de: &str, objeto: &str, texto: &str) -> String {
    let root = inbox.to_string_lossy().into_owned();
    let out = relay(
        inbox,
        &[
            "inbox",
            "send",
            root.as_str(),
            "--to",
            para,
            "--from",
            de,
            "--objeto",
            objeto,
            texto,
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// One Stop event closing with a plain report; returns the hook's JSON (Null
/// when it prints nothing).
fn parar(inbox: &Path, repo: &Path) -> serde_json::Value {
    let mut hijo = relay_core::testkit::bin::relay!()
        .args(["turn-end", "--to", "PM-x", "--inbox"])
        .arg(inbox)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("turn-end runs");
    let evento = serde_json::json!({
        "last_assistant_message": "Listo, queda registrar.",
        "stop_hook_active": false,
        "cwd": repo.to_str().expect("cwd"),
    });
    hijo.stdin
        .take()
        .expect("stdin")
        .write_all(evento.to_string().as_bytes())
        .expect("write");
    let out = hijo.wait_with_output().expect("output");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let texto = String::from_utf8_lossy(&out.stdout);
    if texto.trim().is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(texto.trim()).expect("hook json")
    }
}

fn recibo(inbox: &Path, datos: serde_json::Value) {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = datos["id"].as_str().expect("id").to_string();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id, datos.to_string(), "h", ".delivery", CUANDO],
    )
    .expect("recibo");
}

const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// The pedido `T-1--PM-x--1` projected through `registrar_recibo` up to a
/// real `PrAbierta` state (M-4870): pending → lanzado → delivered →
/// verified → the PR document. The stored receipt row keeps the legacy
/// `delivered` status, exactly like the real cases the legacy-status
/// reading mistook for a PO wait; only the pedidos projection tells the
/// machine state apart.
fn pedido_pr_abierta(inbox: &Path) {
    let pedido = "T-1--PM-x--1";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let ruta = inbox
        .join(".lanzar")
        .join(format!("{pedido}.delivery"))
        .to_string_lossy()
        .into_owned();
    let pasos = [
        serde_json::json!({"status": "pending"}),
        serde_json::json!({"status": "lanzado"}),
        serde_json::json!({"status": "delivered"}),
        serde_json::json!({"status": "verified"}),
        serde_json::json!({"status": "delivered", "pr": 1288, "pr_head": HEAD}),
    ];
    for (n, mut doc) in pasos.into_iter().enumerate() {
        doc["ticket"] = serde_json::json!("T-1");
        doc["branch"] = serde_json::json!(format!("dev/{pedido}"));
        doc["base"] = serde_json::json!(COMMIT);
        doc["intento"] = serde_json::json!("I-1");
        doc["session"] = serde_json::json!("ses-1");
        doc["commit"] = serde_json::json!(COMMIT);
        doc["por"] = serde_json::json!("test");
        doc["_ruta"] = serde_json::json!(ruta);
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            &doc,
            "2026-12-12T00:00:00Z",
            "test",
            &format!("r-{n}"),
        )
        .expect("receipt write");
    }
    let proyectado = relay_log::proyeccion::leer(&base, &id)
        .expect("read projection")
        .expect("projection exists");
    assert_eq!(proyectado.estado().nombre(), "PrAbierta");
}

/// The red-merge alarm owed by the holder on `ticket:T-1`, merged into its
/// open row the way `alarma_merge_rojo` ensures it (`origin: alarma`).
fn merge_rojo_al_titular(inbox: &Path, mid: &str) {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let hechos = relay_avisos::siguiente::Hechos {
        alarm: Some(
            "[bloqueo] #1288 merge rojo · 1 tests · relay gate_cola estado T-1--PM-x--1"
                .to_string(),
        ),
        ..Default::default()
    };
    relay_avisos::compromiso::asegurar_compromiso(
        &base,
        &relay_avisos::compromiso::EnsureRequest {
            holder: "PM-x",
            message_id: mid,
            sender: "mergear",
            when: CUANDO,
            object: "ticket:T-1",
            origin: "alarma",
            facts: &hechos,
        },
    )
    .expect("merge alarm");
}

fn textos_en(inbox: &Path, buzon: &str, prefijo: &str) -> Vec<String> {
    relay_notify::Mailbox::new(inbox, buzon)
        .and_then(|b| b.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .filter(|t| t.starts_with(prefijo))
        .collect()
}

#[test]
fn un_bloqueo_abierto_al_po_suelta_el_turno_del_titular() {
    let dir = temporal("espera-po-bloqueo");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    enviar(
        &inbox,
        "PM-x",
        "claude",
        "ticket:T-1",
        "[encargo] registra la T-1",
    );
    enviar(
        &inbox,
        "PO",
        "PM-x",
        "ticket:T-1",
        "[bloqueo] T-1 espera el merge del PO",
    );

    assert_eq!(parar(&inbox, &repo), serde_json::Value::Null);

    // The compromiso stays listed in `compromiso mios`, as waiting on the PO.
    let root = inbox.to_string_lossy().into_owned();
    let out = relay(
        &inbox,
        &["compromiso", "mios", root.as_str(), "--buzon", "PM-x"],
    );
    let mios = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && mios.contains("ticket:T-1") && mios.contains("espera al PO"),
        "{} {mios}",
        String::from_utf8_lossy(&out.stderr)
    );
    // No second aviso to the PO: its `[bloqueo]` already stands open.
    assert!(textos_en(&inbox, "PO", "[encargo]").is_empty());
}

#[test]
fn una_pr_registrada_esperando_firma_escala_una_sola_vez_al_po() {
    let dir = temporal("espera-po-pr");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    enviar(
        &inbox,
        "PM-x",
        "claude",
        "ticket:T-1",
        "[encargo] registra la T-1",
    );
    pedido_pr_abierta(&inbox);

    assert_eq!(parar(&inbox, &repo), serde_json::Value::Null);
    let encargos = textos_en(&inbox, "PO", "[encargo]");
    assert_eq!(encargos.len(), 1, "{encargos:?}");
    assert!(
        encargos[0].contains("--objeto ticket:T-1"),
        "{}",
        encargos[0]
    );

    // Repeating the turn-end never sends a second aviso while it stands open.
    assert_eq!(parar(&inbox, &repo), serde_json::Value::Null);
    assert_eq!(textos_en(&inbox, "PO", "[encargo]").len(), 1);
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    assert!(
        relay_log::compromiso::abierta_en(&base, "PO", "ticket:T-1")
            .expect("row")
            .is_some(),
        "the PO owes the same object"
    );
}

#[test]
fn un_blocked_sin_espera_al_po_empuja_como_hoy() {
    let dir = temporal("espera-po-blocked");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    enviar(
        &inbox,
        "PM-x",
        "claude",
        "ticket:T-1",
        "[encargo] registra la T-1",
    );
    recibo(
        &inbox,
        serde_json::json!({"id": "T-1--PM-x--1", "ticket": "T-1", "status": "blocked"}),
    );

    let r = parar(&inbox, &repo);
    assert_eq!(r["decision"], "block", "{r}");
    assert!(
        r["reason"]
            .as_str()
            .is_some_and(|s| s.contains("[compromiso abierto]")),
        "{r}"
    );
    assert!(textos_en(&inbox, "PO", "[encargo]").is_empty());
}

#[test]
fn un_merge_rojo_abierto_al_titular_empuja_al_pm_aunque_la_maquina_cuente() {
    let dir = temporal("espera-po-merge-rojo");
    let (inbox, repo) = (dir.join("inbox"), dir.join("repo"));
    let mid = enviar(
        &inbox,
        "PM-x",
        "claude",
        "ticket:T-1",
        "[encargo] registra la T-1",
    );
    // The machine state counts (`PrAbierta`) …
    pedido_pr_abierta(&inbox);
    // … but the red merge already stands open to the holder on this
    // object: the rework is the PM's, never a wait on the PO (M-4870).
    merge_rojo_al_titular(&inbox, &mid);

    let r = parar(&inbox, &repo);
    assert_eq!(r["decision"], "block", "{r}");
    assert!(
        r["reason"]
            .as_str()
            .is_some_and(|s| s.contains("[compromiso abierto]")),
        "{r}"
    );
    assert!(textos_en(&inbox, "PO", "[encargo]").is_empty());
}
