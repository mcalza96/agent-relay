//! RUST-66 step 2: `relay dev_worktree cerrar_tras_merge` (was `close.cerrar_merge_pedido`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{correr, Mundo, ID};
use serde_json::{json, Value};
use std::process::Command;

fn cerrar(m: &Mundo) -> (i32, Value, String) {
    let root = m.root.to_string_lossy();
    let o = Command::new(env!("CARGO_BIN_EXE_relay"))
        .current_dir(&m.app)
        .env("AGENT_RELAY_GESTION", m.root.parent().unwrap())
        .env("AGENT_RELAY_TEST_REPO", "1") // no real consumer is woken
        .env_remove("AGENT_RELAY_BUZON")
        .args(["dev_worktree", "cerrar_tras_merge", &root])
        .args(["--pedido", ID, "--pr", "7", "--sha", &m.tip])
        .output()
        .unwrap();
    let v = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
    let err = String::from_utf8_lossy(&o.stderr).into();
    (o.status.code().unwrap_or(-1), v, err)
}

/// How many times `texto` appears in the mailbox of `buzon`.
fn avisos(m: &Mundo, buzon: &str, texto: &str) -> usize {
    let buzon = std::fs::read_to_string(m.root.join(format!("{buzon}.md")));
    buzon.map_or(0, |b| b.matches(texto).count())
}

fn entregada_en_main(m: &Mundo) {
    let mut recibo = m.entry.clone();
    recibo["status"] = json!("delivered");
    (recibo["commit"], recibo["pr_head"], recibo["pr"]) = (json!(m.tip), json!(m.tip), json!(7));
    std::fs::write(m.ruta(), recibo.to_string()).unwrap();
    let main = format!("{}:main", m.tip);
    correr(&m.app, "git", &["push", "-q", "origin", &main]);
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
}

/// AVISOS-RESULTADO-A-EVENTO: the merge is a result read with `relay
/// estado`, never a message.
#[test]
fn a_merged_request_closes_without_a_message() {
    let m = Mundo::nuevo();
    entregada_en_main(&m);
    let (code, v, err) = cerrar(&m);
    assert_eq!((code, v["status"].as_str()), (0, Some("closed")), "{err}");
    assert!(!m.dir.exists());
    assert_eq!(cerrar(&m).0, 0);
    assert_eq!(avisos(&m, "PM-a", "integrado: PR #7"), 0);
    assert_eq!(avisos(&m, "PO", "integrado: PR #7"), 0);
    let log = m.root.join(".consumidores").join("barrido_maquina.log");
    assert!(!log.exists(), "no post-merge sweep fires (SWEEP-OFF)");
}

/// CAUSAS-Y-DESCARTE: `cerrar` answers Ok over a superseded receipt, and
/// that close announces no «integrado» -- as the already-closed retry
/// never did. The leftover `sin-sincronizar` note must not resurrect it.
#[test]
fn a_superseded_request_closes_without_announcing_integrated() {
    let m = Mundo::nuevo();
    entregada_en_main(&m);
    let mut recibo = m.recibo();
    recibo["status"] = json!("superseded");
    recibo["sin-sincronizar"] = json!("checkout principal quedó atrás");
    std::fs::write(m.ruta(), recibo.to_string()).unwrap();
    let (code, v, err) = cerrar(&m);
    assert_eq!(
        (code, v["status"].as_str()),
        (0, Some("superseded")),
        "{err}"
    );
    assert_eq!(avisos(&m, "PM-a", "integrado: PR #7"), 0);
    assert_eq!(avisos(&m, "PO", "integrado: PR #7"), 0);
}

/// CIERRE-UN-DUENO: `mergear` leaves the pending close to the motor, which
/// owns its one notice: no `[encargo]` without an action, and no
/// `excepcion` written in the motor's name.
#[test]
fn a_failed_close_in_main_stays_pending_without_a_notice() {
    let m = Mundo::nuevo();
    entregada_en_main(&m);
    std::fs::write(m.dir.join("suelto.txt"), "x").unwrap();
    for _ in 0..2 {
        let (code, v, err) = cerrar(&m);
        assert_eq!((code, v["estado"].as_str()), (0, Some("ok")), "{err}");
        assert_eq!(
            (
                v["cierre-pendiente"]["pr"].as_u64(),
                v["cierre-pendiente"]["main"].as_str()
            ),
            (Some(7), Some(m.tip.as_str()))
        );
    }
    let recibo = m.recibo();
    assert_eq!(
        (recibo["status"].as_str(), recibo.get("excepcion")),
        (Some("delivered"), None)
    );
    assert!(recibo["cierre-pendiente"]["motivo"]
        .to_string()
        .contains("suelto.txt"));
    assert_eq!(avisos(&m, "PM-a", "con cierre pendiente"), 0);
}

#[test]
fn a_failed_close_outside_main_is_an_error_that_names_the_close() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    std::fs::write(m.dir.join("suelto.txt"), "x").unwrap();
    let (code, _, err) = cerrar(&m);
    assert!(
        code == 2 && err.contains("merge hecho") && err.contains("--integrado"),
        "{err}"
    );
    assert!(m.recibo().get("cierre-pendiente").is_none());
}

/// AVISOS-SOLO-ACCION (round 1): without a PM, the lagging-checkout
/// `[encargo]` aviso still reaches the PO box as the escalation class,
/// instead of being dropped by the PO filter as a `resultado`.
#[test]
fn without_a_pm_the_lagging_checkout_notice_reaches_the_po_box() {
    let m = Mundo::nuevo();
    let mut entry = m.entry.clone();
    entry["pm"] = json!("");
    std::fs::write(m.root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
    entregada_en_main(&m);
    // The main checkout holds an untracked file the incoming main would
    // create, so the fast-forward refuses and the checkout lags.
    std::fs::write(m.app.join("hecho.txt"), "local\n").unwrap();
    let (code, v, err) = cerrar(&m);
    assert_eq!((code, v["status"].as_str()), (0, Some("closed")), "{err}");
    let po = std::fs::read_to_string(m.root.join("PO.md")).unwrap_or_default();
    assert!(po.contains("sin sincronizar"), "{po}");
    assert!(po.contains("{clase:bloqueo}"), "{po}");
    assert_eq!(avisos(&m, "PM-a", "sin sincronizar"), 0);
}

/// AVISOS-RESULTADO-A-EVENTO: a request without a PM (the PO's own) no
/// longer sends the PO an «integrado» per merge.
#[test]
fn without_a_pm_the_merge_sends_the_po_nothing() {
    let m = Mundo::nuevo();
    let mut entry = m.entry.clone();
    entry["pm"] = json!("");
    std::fs::write(m.root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
    entregada_en_main(&m);
    assert_eq!(cerrar(&m).0, 0);
    assert_eq!(avisos(&m, "PO", "integrado: PR #7"), 0);
}

/// Runs the motor's `relay dev_worktree …` children over the test world.
struct Children<'a>(&'a Mundo, u32);

impl relay_engine_servicio::child_runner::ChildRunner for Children<'_> {
    fn run_pass(
        &mut self,
        argv: &[String],
        _timeout_secs: u64,
    ) -> Result<relay_engine_servicio::child_runner::ChildOutcome, String> {
        self.1 += 1;
        // argv: relay dev_worktree <action> <root> <rest…>
        let mut args = vec![argv[2].as_str()];
        args.extend(argv[4..].iter().map(String::as_str));
        let (code, _, output) = self.0.cli(&args);
        Ok(relay_engine_servicio::child_runner::ChildOutcome {
            code,
            output,
            timed_out: false,
        })
    }
}

/// One reconcile pass of a freshly started motor: its output and how many
/// children it ran.
fn reconcile(m: &Mundo) -> (relay_engine_motor::reconciliar::SalidaPaso, u32) {
    use relay_engine_motor::reconciliar::{MemoriaFallos, Paso, PasoReal};
    let mut children = Children(m, 0);
    let mut memoria = MemoriaFallos::nuevo();
    let salida = PasoReal {
        runner: &mut children,
        relay: "relay".into(),
        memoria: &mut memoria,
        omitidos: 0,
        listadas: None,
    }
    .pasar(&m.root, "app", 1_797_000_000.0, "2026-12-22T00:00:00Z");
    (salida, children.1)
}

/// Leaves the order merged on the machine (projection `Mergeado`) with its
/// receipt on `status`, and its worktree and local branch gone.
fn merged_without_worktree(m: &Mundo, status: &str) {
    let mut recibo = m.entry.clone();
    recibo["status"] = json!("mergeado");
    (recibo["commit"], recibo["pr_head"], recibo["pr"]) = (json!(m.tip), json!(m.tip), json!(7));
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    relay_log::importar_recibo(
        &mut base,
        &m.root,
        &relay_core::ids::PedidoId::nuevo(ID).unwrap(),
        &recibo,
        "2026-12-14T15:01:20Z",
        "PM-a",
        relay_log::Origen::numerado("test"),
    )
    .unwrap();
    base.execute(
        "UPDATE recibos SET datos = json_set(datos, '$.status', ?1) WHERE id = ?2",
        [status, ID],
    )
    .unwrap();
    drop(base);
    let dir = m.dir.to_string_lossy();
    correr(&m.app, "git", &["worktree", "remove", "--force", &dir]);
    correr(&m.app, "git", &["branch", "-D", &format!("dev/{ID}")]);
}

/// CIERRE-MERGEADO: a close cut after the merge leaves the receipt on
/// `mergeado` (or on `verified` with `Mergeada` recorded). One pass finishes
/// it through the same close, without its worktree; the next does nothing.
#[test]
fn a_merged_receipt_left_half_closed_is_closed_by_one_pass() {
    for status in ["mergeado", "verified"] {
        let m = Mundo::nuevo();
        let main = format!("{}:main", m.tip);
        correr(&m.app, "git", &["push", "-q", "origin", &main]);
        correr(&m.app, "git", &["fetch", "-q", "origin"]);
        merged_without_worktree(&m, status);
        let (salida, children) = reconcile(&m);
        assert_eq!(
            (salida.ok, salida.fallidos, children),
            (1, 0, 1),
            "{status}: {:?}",
            salida.fallos
        );
        let recibo = m.recibo();
        assert_eq!(recibo["status"], json!("closed"), "{status}: {recibo}");
        assert_eq!(recibo["verified"], json!(m.tip), "{status}: {recibo}");
        let (salida, children) = reconcile(&m);
        assert_eq!((salida.ok, salida.fallidos, children), (0, 0, 0));
        assert!(salida.avisos.is_empty());
    }
}

/// CIERRE-MERGEADO: a `mergeado` receipt whose commit is not in main stays
/// open and is noticed once, also across motor restarts.
#[test]
fn a_merged_receipt_outside_main_stays_open_with_one_notice() {
    let m = Mundo::nuevo();
    merged_without_worktree(&m, "mergeado");
    let (salida, children) = reconcile(&m);
    assert_eq!(children, 0);
    assert_eq!(salida.avisos.len(), 1, "{:?}", salida.avisos);
    assert_eq!(salida.avisos[0].0, "PM-a");
    assert!(
        salida.avisos[0].3.contains("not in origin/main"),
        "{:?}",
        salida.avisos
    );
    let (salida, children) = reconcile(&m);
    assert_eq!((salida.avisos.len(), children), (0, 0));
    assert_eq!(m.recibo()["status"], json!("mergeado"));
}
