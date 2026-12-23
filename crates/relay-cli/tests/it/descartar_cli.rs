//! RUST-66 step 2 (MD-4): `relay dev_worktree descartar --pedido` over a real
//! repository. Replaces the Python tests that drove `close.descartar`,
//! `_descartar_pendiente` and `delivery.abort` with doubles
//! (`test_retirar_sin_entrega`, `test_lanzar_base_al_dia::AbortarPreEntregaTest`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "descartar_mundo/mod.rs"]
mod descartar_mundo;

use descartar_mundo::{correr, desmarcar, en_cola, Mundo, ID};
use serde_json::json;

/// Was `DescartarPendienteTest`: a never-launched request leaves the queue
/// as `.json.discarded` with its reason; idempotent; blocked too; nothing
/// registered fails as before; the reason is required.
#[test]
fn a_pending_or_blocked_request_is_discarded_from_the_queue() {
    let m = Mundo::nuevo();
    let id = "T-9--PM-a--001";
    let pendiente = en_cola(&m, &format!("{id}.json"), "pending");
    let (code, v, err) = m.descartar(id, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (
            v["status"].as_str(),
            v["causa"].as_str(),
            v["motivo"].as_str()
        ),
        (Some("discarded"), Some("bug-flujo"), Some("bug-flujo"))
    );
    assert!(!pendiente.exists());
    // FUENTE-UNICA-R4: the marker lands as the row suffix, not a file.
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let sufijo: String = base
        .query_row(
            "SELECT sufijo FROM recibos WHERE id = ?1",
            rusqlite::params![id],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(sufijo, ".json.discarded");
    let (code, v, err) = m.descartar(id, "rojo-dev");
    assert_eq!((code, v["causa"].as_str()), (0, Some("bug-flujo")), "{err}");

    let otro = Mundo::nuevo();
    let bloqueado = en_cola(&otro, &format!("{id}.json.blocked"), "blocked");
    let (code, v, err) = otro.descartar(id, "choque-pr");
    assert_eq!(
        (code, v["status"].as_str(), v["causa"].as_str()),
        (0, Some("discarded"), Some("choque-pr")),
        "{err}"
    );
    assert!(!bloqueado.exists());

    let (code, _, err) = otro.descartar("T-8--PM-a--001", "premisa-falsa");
    assert_eq!(code, 2);
    assert!(
        err.contains("pedido sin lanzamiento único registrado"),
        "{err}"
    );
    let (code, _, err) = otro.descartar(id, "  ");
    assert_eq!(code, 2);
    assert!(err.contains("usage: relay dev_worktree descartar"), "{err}");
}

/// A never-launched request with a stub receipt still leaves the receipt
/// terminal with the cause in the same step: the pending path shares the
/// single discard function with `Stuck`.
#[test]
fn a_pending_request_with_a_stub_receipt_leaves_it_terminal() {
    let m = Mundo::nuevo();
    let id = "T-9--PM-a--001";
    let pendiente = en_cola(&m, &format!("{id}.json"), "pending");
    std::fs::write(
        m.root.join(".lanzar").join(format!("{id}.delivery")),
        json!({"id": id, "ticket": "T-9", "status": "encolado"}).to_string(),
    )
    .unwrap();
    let (code, _, err) = m.descartar(id, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert!(!pendiente.exists());
    // FUENTE-UNICA-R4: the terminal receipt lives in the table now.
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let recibo: serde_json::Value = relay_log::mostrar_recibo(&base, &m.root, &pid)
        .unwrap()
        .expect("terminal receipt row");
    // The projected row carries the canonical spelling (R4: table, not file).
    assert_eq!(recibo["status"], "discarded");
    assert_eq!(recibo["causa"], "bug-flujo");
    // Idempotent: a second discard keeps the first cause.
    let (code, v, err) = m.descartar(id, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["causa"], "bug-flujo");
}

/// Was `DescartarSinReciboTest` and `AbortarPreEntregaTest`: without a
/// delivery the worktree and branch are retired and the receipt is written
/// `descartado` with the launch identity; idempotent; a launched stub
/// without commit is retired the same way.
#[test]
fn without_a_delivery_the_worktree_goes_and_the_local_branch_stays() {
    let m = Mundo::nuevo();
    let (code, v, err) = m.descartar(ID, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert!(
        !m.dir.exists() && m.rama(),
        "a local-only tip keeps its branch"
    );
    assert_eq!(
        v["ramas_conservadas"],
        json!([format!("refs/heads/dev/{ID}")])
    );
    let recibo = m.recibo();
    assert_eq!(recibo["status"], "descartado");
    assert_eq!(recibo["causa"], "rojo-dev");
    assert_eq!(recibo["motivo"], "rojo-dev");
    for k in ["project", "branch", "base", "directory", "session"] {
        assert_eq!(recibo[k], m.entry[k], "{k}");
    }
    let (code, v, err) = m.descartar(ID, "bug-flujo");
    assert_eq!((code, v["causa"].as_str()), (0, Some("rojo-dev")), "{err}");

    let stub = Mundo::nuevo();
    let mut lanzado = stub.entry.clone();
    lanzado["status"] = json!("lanzado");
    std::fs::write(stub.ruta(), lanzado.to_string()).unwrap();
    let (code, _, err) = stub.descartar(ID, "alcance-partido");
    assert_eq!(code, 0, "{err}");
    assert_eq!(stub.recibo()["status"], "descartado");
    assert_eq!(stub.recibo()["causa"], "alcance-partido");
    assert!(
        !stub.dir.exists() && stub.rama(),
        "a local-only tip keeps its branch"
    );
}

/// Was `test_con_sesion_ocupada_se_rechaza_sin_tocar_nada` and
/// `test_abortar_con_dev_activo_rechaza_sin_retirar`: a session not seen as
/// over refuses and keeps everything.
#[test]
fn an_unobserved_session_refuses_and_keeps_the_worktree() {
    let m = Mundo::nuevo();
    desmarcar(&m.root);
    let (code, _, err) = m.descartar(ID, "premisa-falsa");
    assert_eq!(code, 2);
    assert!(err.contains("terminada/idle"), "{err}");
    assert!(m.dir.exists() && m.rama() && !m.ruta().exists());
}

/// Was `test_abortar_sin_worktree_rechaza`. DESCARTAR-IDEMPOTENTE: a
/// request whose worktree is already gone (a descartar killed halfway) and
/// whose dev is idle is retired, not refused; its branch stays.
#[test]
fn without_a_worktree_an_idle_request_is_retired() {
    let m = Mundo::nuevo();
    let d = m.dir.to_string_lossy().to_string();
    correr(&m.app, "git", &["worktree", "remove", "--force", &d]);
    let (code, v, err) = m.descartar(ID, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert_eq!(m.recibo()["status"], "descartado");
    assert_eq!(m.recibo()["causa"], "bug-flujo");
    assert!(m.rama(), "the branch is kept");
}

/// No harness answers in these fixtures: every session reads dead.
struct SinHarness;
impl relay_engine::lanzador::encolar::Puerto for SinHarness {
    fn corriendo(&self, _entry: &serde_json::Value) -> Option<bool> {
        Some(false)
    }
    fn estado(&self, _sid: &str) -> Option<&'static str> {
        Some("muerta")
    }
    fn turno_ok(&self, _sid: &str) -> bool {
        false
    }
}

/// ENCOLADO-HUERFANO: an `encolado` stub whose worktree was never created
/// (or is gone) has no dev to stop and nothing to retire: the discard
/// terminalizes it through the receipt writer and frees the ticket.
#[test]
fn an_encolado_stub_without_a_worktree_is_discarded() {
    let m = Mundo::nuevo();
    let d = m.dir.to_string_lossy().to_string();
    correr(&m.app, "git", &["worktree", "remove", "--force", &d]);
    // La fila real de la evidencia: `.delivery` en la tabla, sin sesión.
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', '2026-12-08T00:00:00Z')",
        rusqlite::params![
            ID,
            json!({"id": ID, "ticket": "TK-1", "status": "encolado"}).to_string()
        ],
    )
    .unwrap();
    drop(base);
    let puerto = SinHarness;
    assert_eq!(
        relay_engine::lanzador::encolar::abierto_sin(&m.root, "TK-1", false, &puerto, None),
        Some(ID.to_string()),
        "el pedido encolado retiene el ticket"
    );
    let (code, v, err) = m.descartar(ID, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        v["status"].as_str().map(relay_log::consultas::normalizar),
        Some("discarded")
    );
    assert_eq!(
        m.recibo()["status"]
            .as_str()
            .map(relay_log::consultas::normalizar),
        Some("discarded")
    );
    assert_eq!(
        relay_engine::lanzador::encolar::abierto_sin(&m.root, "TK-1", false, &puerto, None),
        None,
        "tras el descarte el ticket se puede lanzar de nuevo"
    );
    // La máquina de estados lo movió por evento, no por edición del recibo.
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let eventos: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND tipo = 'Descartado'",
            rusqlite::params![ID],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(eventos, 1, "el descarte queda como evento Descartado");
}

/// Was `test_con_recibo_no_delega_en_abort` and
/// `DescartarReciboConCommitTest`: a delivered commit is retired over its tip
/// and the receipt moves to `descartado`, keeping its commit.
#[test]
fn a_delivery_is_retired_over_its_commit() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let (code, v, err) = m.descartar(ID, "choque-pr");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert!(
        !m.dir.exists() && m.rama(),
        "a local-only tip keeps its branch"
    );
    assert_eq!(
        v["ramas_conservadas"],
        json!([format!("refs/heads/dev/{ID}")])
    );
    let recibo = m.recibo();
    assert_eq!(
        (recibo["commit"].as_str(), recibo["causa"].as_str()),
        (Some(m.tip.as_str()), Some("choque-pr"))
    );

    let sup = Mundo::nuevo();
    sup.entregar("superseded");
    let (code, _, err) = sup.descartar(ID, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert_eq!(sup.recibo()["status"], "descartado");
    assert_eq!(sup.recibo()["causa"], "rojo-dev");

    let verde = Mundo::nuevo();
    verde.entregar("en_gate");
    let (code, _, err) = verde.descartar(ID, "bug-flujo");
    assert_eq!(
        code, 0,
        "an en_gate receipt with no live gate row retires: {err}"
    );
    assert_eq!(verde.recibo()["status"], "descartado");
    assert_eq!(verde.recibo()["causa"], "bug-flujo");
}

/// DESCARTAR-SIN-PROJECT: a legacy minimal `delivered` receipt (no identity
/// beyond `{commit,id,status,ticket,sin_project}`) discards without a
/// worktree: no git resolve, no idle demand and no in-main block; a repeat
/// is idempotent. A receipt naming no directory terminalizes without
/// retiring the launch worktree that still exists.
#[test]
fn a_legacy_minimal_receipt_without_a_worktree_is_discarded() {
    let minimo = |m: &Mundo| {
        std::fs::write(
            m.ruta(),
            json!({"commit": m.tip, "id": ID, "status": "delivered", "ticket": "TK-1",
                   "sin_project": {"avisado_ts": 1_700_000_000.0}})
            .to_string(),
        )
        .unwrap();
    };
    let m = Mundo::nuevo();
    desmarcar(&m.root);
    let d = m.dir.to_string_lossy().to_string();
    correr(&m.app, "git", &["worktree", "remove", "--force", &d]);
    let main = format!("{}:refs/heads/main", m.tip);
    correr(&m.app, "git", &["push", "-q", "origin", &main]);
    correr(&m.app, "git", &["fetch", "-q", "origin"]);
    minimo(&m);
    let (code, v, err) = m.descartar(ID, "premisa-falsa");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (v["status"].as_str(), v["causa"].as_str()),
        (Some("descartado"), Some("premisa-falsa"))
    );
    let recibo = m.recibo();
    assert_eq!(
        (
            recibo["status"].as_str(),
            recibo["causa"].as_str(),
            recibo["commit"].as_str()
        ),
        (
            Some("descartado"),
            Some("premisa-falsa"),
            Some(m.tip.as_str())
        )
    );
    let (code, v, err) = m.descartar(ID, "rojo-dev");
    assert_eq!(
        (code, v["causa"].as_str()),
        (0, Some("premisa-falsa")),
        "{err}"
    );

    let kept = Mundo::nuevo();
    desmarcar(&kept.root);
    minimo(&kept);
    let (code, _, err) = kept.descartar(ID, "premisa-falsa");
    assert_eq!(code, 0, "{err}");
    assert_eq!(kept.recibo()["causa"], "premisa-falsa");
    assert!(
        kept.dir.exists(),
        "no remains are retired on the legacy route"
    );
}

/// A closed delivery is terminal: `descartar` over it is a no-op that
/// returns its receipt and retires the remains (CAUSAS-Y-DESCARTE
/// 19:00/19:30). Verified and foreign deliveries still refuse (was
/// `DescartarReciboConCommitTest`).
#[test]
fn closed_verified_or_integrated_deliveries_are_refused() {
    let m = Mundo::nuevo();
    m.entregar("closed");
    let (code, v, err) = m.descartar(ID, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        v["status"], "closed",
        "the closed receipt is untouched: {v}"
    );
    assert_eq!(m.recibo()["status"], "closed");
    assert!(!m.dir.exists(), "the repeated discard retires the remains");
    let mut verificado = m.recibo();
    verificado["status"] = json!("verified");
    verificado["verified"] = json!(m.tip);
    std::fs::write(m.ruta(), verificado.to_string()).unwrap();
    let (code, _, err) = m.descartar(ID, "rojo-dev");
    assert!(
        code == 2 && err.contains("termina el cierre con cerrar --pedido"),
        "{err}"
    );

    let ajena = Mundo::nuevo();
    ajena.entregar("delivered");
    let mut otra = ajena.recibo();
    otra["branch"] = json!("dev/otra");
    std::fs::write(ajena.ruta(), otra.to_string()).unwrap();
    let (code, _, err) = ajena.descartar(ID, "rojo-dev");
    assert!(
        code == 2 && err.contains("la entrega no corresponde al lanzamiento"),
        "{err}"
    );
    assert_eq!(ajena.recibo(), otra);

    let integrado = Mundo::nuevo();
    integrado.entregar("delivered");
    let main = format!("{}:refs/heads/main", integrado.tip);
    correr(&integrado.app, "git", &["push", "-q", "origin", &main]);
    correr(&integrado.app, "git", &["fetch", "-q", "origin"]);
    let (code, _, err) = integrado.descartar(ID, "rojo-dev");
    assert!(
        code == 2 && err.contains("ya está integrado en main: usa cerrar"),
        "{err}"
    );
    assert!(integrado.dir.exists());
}

/// DISCO-SUPERSEDED: a refused discard (live session) still frees the
/// declared build dirs and keeps the rest of the worktree. Without
/// `[resources]` the refusal keeps everything, as before; absolute and
/// `..` declarations never leave the worktree.
#[test]
fn a_refused_discard_still_frees_declared_build_dirs() {
    let m = Mundo::nuevo();
    desmarcar(&m.root);
    std::fs::create_dir_all(m.app.join(".agent-relay")).unwrap();
    std::fs::write(
        m.app.join(".agent-relay").join("proyecto.toml"),
        "[resources]\nbuild_dirs = [\"target\"]\n",
    )
    .unwrap();
    std::fs::create_dir_all(m.dir.join("target")).unwrap();
    std::fs::write(m.dir.join("target").join("blob.o"), b"output").unwrap();
    std::fs::write(m.dir.join("kept.rs"), b"tracked").unwrap();
    let (code, _, err) = m.descartar(ID, "premisa-falsa");
    assert_eq!(code, 2);
    assert!(err.contains("terminada/idle"), "{err}");
    assert!(
        !m.dir.join("target").exists(),
        "build output goes even when the worktree is kept"
    );
    assert!(m.dir.join("kept.rs").is_file(), "tracked files stay");
    assert!(m.dir.exists(), "the worktree itself stays");

    // Without `[resources]` the same refusal still frees the fixed `target/`,
    // keeping code and worktree (DESCARTE-LIBERA-TARGET).
    let intacto = Mundo::nuevo();
    desmarcar(&intacto.root);
    std::fs::create_dir_all(intacto.dir.join("target")).unwrap();
    std::fs::write(intacto.dir.join("target").join("blob.o"), b"output").unwrap();
    std::fs::write(intacto.dir.join("kept.rs"), b"tracked").unwrap();
    let (code, _, err) = intacto.descartar(ID, "rojo-dev");
    assert_eq!(code, 2, "{err}");
    assert!(
        !intacto.dir.join("target").exists(),
        "the fixed target goes even with nothing declared"
    );
    assert!(intacto.dir.join("kept.rs").is_file(), "tracked files stay");
    assert!(intacto.dir.exists(), "the worktree itself stays");

    // Absolute and `..` declarations never leave the worktree; other
    // undeclared output stays, but the fixed `target/` still goes.
    let escapes = Mundo::nuevo();
    desmarcar(&escapes.root);
    std::fs::create_dir_all(escapes.app.join(".agent-relay")).unwrap();
    std::fs::write(
        escapes.app.join(".agent-relay").join("proyecto.toml"),
        "[resources]\nbuild_dirs = [\"/abs\", \"../outside-sibling\"]\n",
    )
    .unwrap();
    let sibling = escapes.dir.parent().unwrap().join("outside-sibling");
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::create_dir_all(escapes.dir.join("target")).unwrap();
    std::fs::create_dir_all(escapes.dir.join("dist")).unwrap();
    let (code, _, err) = escapes.descartar(ID, "rojo-dev");
    assert_eq!(code, 2, "{err}");
    assert!(sibling.is_dir(), "outside the worktree stays");
    assert!(
        !escapes.dir.join("target").exists(),
        "the fixed target goes even when undeclared"
    );
    assert!(
        escapes.dir.join("dist").is_dir(),
        "other undeclared output stays"
    );
}

/// C6 (REQUEST-STATES-CLEAN): the discard is already logged
/// (`.json.discarded`) but the receipt is not terminal: the event wins, the
/// receipt is projected to `discarded` and the retry is idempotent.
#[test]
fn un_descartado_logueado_proyecta_el_recibo_no_terminal() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let rancio =
        json!({"id": ID, "status": "pending", "motivo": "premisa-falsa", "causa": "premisa-falsa"});
    std::fs::write(
        m.root.join(".lanzar").join(format!("{ID}.json.discarded")),
        rancio.to_string(),
    )
    .unwrap();
    let (code, v, err) = m.descartar(ID, "premisa-falsa");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert_eq!(v["causa"], "premisa-falsa");
    assert_eq!(m.recibo()["status"], "descartado");
    let (code, v, err) = m.descartar(ID, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert_eq!(v["causa"], "premisa-falsa");
}

/// FUENTE-UNICA-R2: a pending discard goes through the receipt writer, so
/// the marker is projected to the table in the same step: the `recibos`
/// row votes discarded (same normalized state as the marker file) and the
/// legacy spelling stays byte-identical.
#[test]
fn a_pending_discard_projects_the_marker_to_the_table() {
    let m = Mundo::nuevo();
    let id = "T-9--PM-a--001";
    let _ = en_cola(&m, &format!("{id}.json"), "pending");
    let (code, v, err) = m.descartar(id, "premisa-falsa");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "discarded");
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let fila = relay_log::consultas::estado_fila(&base, id);
    assert!(
        fila.as_deref().is_some_and(relay_log::consultas::es_final),
        "{fila:?}"
    );
    // FUENTE-UNICA-R4: no `.json.discarded` file any more; the marker row
    // keeps the discarded suffix, status and cause in the table.
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let fila_recibo = relay_log::mostrar_recibo(&base, &m.root, &pid)
        .unwrap()
        .expect("marker receipt row");
    assert_eq!(
        (
            fila_recibo["status"].as_str(),
            fila_recibo["motivo"].as_str()
        ),
        (Some("discarded"), Some("premisa-falsa"))
    );
    let sufijo: String = base
        .query_row(
            "SELECT sufijo FROM recibos WHERE id = ?1",
            rusqlite::params![id],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(sufijo, ".json.discarded");
}

/// M-93319 (TURNO): discarding a launched request writes the terminal state
/// to the `recibos` table and `consultas::vivos` no longer lists it. The
/// table votes, never the file: a stale `lanzado` row kept pushing TURNO.
#[test]
fn a_launched_discard_goes_terminal_in_the_table_and_leaves_vivos() {
    let m = Mundo::nuevo();
    // Launched stub: live `.delivery` without commit (the TURNO shape).
    let mut stub = m.entry.clone();
    stub["status"] = json!("lanzado");
    stub["ticket"] = json!("TK-1");
    std::fs::write(m.ruta(), stub.to_string()).unwrap();
    // The table vote is `lanzado` too: the stale row TURNO kept pushing on.
    let db = relay_log::ruta_db(&m.root);
    {
        let base = relay_log::conectar(&db).unwrap();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', '2026-12-01T00:00:00Z')
             ON CONFLICT(id) DO UPDATE SET datos = excluded.datos, ts = excluded.ts",
            rusqlite::params![ID, stub.to_string()],
        )
        .unwrap();
        assert_eq!(
            relay_log::consultas::estado_fila(&base, ID).as_deref(),
            Some("lanzado")
        );
        assert!(relay_log::vivos(&base).unwrap().contains(&ID.to_string()));
    }
    let (code, _, err) = m.descartar(ID, "rojo-dev");
    assert_eq!(code, 0, "{err}");
    assert_eq!(m.recibo()["status"], "descartado");
    let base = relay_log::conectar(&db).unwrap();
    let estado = relay_log::consultas::estado_fila(&base, ID);
    assert!(
        estado
            .as_deref()
            .is_some_and(relay_log::consultas::es_final),
        "{estado:?}"
    );
    assert!(
        !relay_log::vivos(&base).unwrap().contains(&ID.to_string()),
        "sigue en vivos"
    );
}

/// 2026-12-10 (M-11150): `--detener` routed to the Python harness, whose
/// opencode adapter was retired, so no live dev could be discarded. It is
/// native now: a claude-harness dev is stopped through the one factory door
/// and the discard proceeds only with proof of exit.
#[cfg(unix)]
#[test]
fn detener_is_native_and_discards_a_stopped_dev() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let path = con_claude(&m, "[]");
    let (code, v, err) = m.cli_con_path(
        &[
            "descartar",
            "--pedido",
            ID,
            "--causa",
            "premisa-falsa",
            "--detener",
        ],
        Some(&path),
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert_eq!(m.recibo()["detencion"], json!("detenido"), "{}", m.recibo());
    let argv = m.root.parent().unwrap().join("bin-claude").join("argv.log");
    assert_eq!(
        std::fs::read_to_string(argv).unwrap().trim(),
        "stop ses-1",
        "the stop went through the harness door"
    );
    assert!(
        !m.dir.exists() && m.rama(),
        "a local-only tip keeps its branch"
    );
}

/// Punto 12: `detener` corta la sesión y conserva la entrega intacta; el
/// recibo solo gana el estado de detención.
#[cfg(unix)]
#[test]
fn detener_keeps_the_delivery() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let path = con_claude(&m, "[]");
    let (code, v, err) = m.cli_con_path(&["detener", "--pedido", ID], Some(&path));
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["detencion"], json!("detenido"));
    let recibo = m.recibo();
    assert_eq!(recibo["status"], json!("delivered"), "{recibo}");
    assert_eq!(recibo["commit"], json!(m.tip), "{recibo}");
    assert_eq!(recibo["detencion"], json!("detenido"), "{recibo}");
}

/// PATH with a fake claude that logs `stop` and answers `agents --json`
/// with `agentes`; the launch record names the claude harness.
#[cfg(unix)]
fn con_claude(m: &Mundo, agentes: &str) -> String {
    let mut entry = m.entry.clone();
    entry["harness"] = json!("claude");
    std::fs::write(m.root.join(".lanzar").join("log"), format!("{entry}\n")).unwrap();
    let bin = m.root.parent().unwrap().join("bin-claude");
    std::fs::create_dir_all(&bin).unwrap();
    let log = bin.join("argv.log");
    let ruta = bin.join("claude");
    std::fs::write(
        &ruta,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"stop\" ]; then echo \"$@\" >> '{}'; fi\n\
             if [ \"$1\" = \"agents\" ]; then printf '%s' '{agentes}'; fi\n",
            log.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    path
}

/// A session still listed after `stop` is `SinPrueba`: the receipt records
/// `detencion_incierta`, the worktree and slot stay taken, and the command
/// fails instead of reporting a discard it did not do.
#[cfg(unix)]
#[test]
fn an_unproven_stop_is_detencion_incierta_and_keeps_everything() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let path = con_claude(&m, r#"[{"id":"ses-1","sessionId":"ses-1"}]"#);
    let (code, _, err) = m.cli_con_path(
        &[
            "descartar",
            "--pedido",
            ID,
            "--causa",
            "premisa-falsa",
            "--detener",
        ],
        Some(&path),
    );
    assert_eq!(code, 2, "no false success: {err}");
    assert!(err.contains("detención sin prueba"), "{err}");
    let recibo = m.recibo();
    assert_eq!(recibo["detencion"], json!("detencion_incierta"), "{recibo}");
    assert!(
        recibo["detencion_razon"]
            .as_str()
            .is_some_and(|r| r.contains("sigue")),
        "{recibo}"
    );
    assert_ne!(recibo["status"], json!("descartado"), "{recibo}");
    assert!(m.dir.exists(), "the worktree is not released silently");
}

/// The exact usage refusing `descartar` without a closed cause.
const DISCARD_USAGE: &str = "usage: relay dev_worktree descartar <root> --pedido ID --causa {rojo-dev|alcance-partido|sin-sesion|sin-avance|bug-flujo|choque-pr|premisa-falsa|revision-alcance|revision-calidad}";

#[test]
fn without_a_cause_descartar_refuses_with_the_exact_usage() {
    let m = Mundo::nuevo();
    let (code, _, err) = m.cli(&["descartar", "--pedido", ID]);
    assert_eq!(code, 2);
    assert_eq!(err.trim(), DISCARD_USAGE, "{err}");
}

#[test]
fn with_a_free_text_cause_descartar_refuses_with_the_exact_usage() {
    let m = Mundo::nuevo();
    for raw in ["ya no", "Rojo-dev", ""] {
        let (code, _, err) = m.cli(&["descartar", "--pedido", ID, "--causa", raw]);
        assert_eq!(code, 2, "{raw:?}");
        assert_eq!(err.trim(), DISCARD_USAGE, "{raw:?}: {err}");
    }
    assert!(m.dir.exists(), "a refused discard touches nothing");
}

#[test]
fn the_cause_lands_in_the_transition_event() {
    let m = Mundo::nuevo();
    m.entregar("delivered");
    let (code, _, err) = m.descartar(ID, "choque-pr");
    assert_eq!(code, 0, "{err}");
    assert_eq!(m.recibo()["causa"], "choque-pr");
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    // CONS-MAQUINA: the cause rides as the typed `Descartado` event's
    // motivo (no `recibo.escrito` mirror any more).
    let events: Vec<String> = base
        .prepare("SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = 'Descartado'")
        .unwrap()
        .query_map([ID], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        events
            .iter()
            .any(|d| d.contains("\"motivo\":\"choque-pr\"")),
        "the cause lands in the transition event: {events:?}"
    );
}

/// DESCARTE-LIBERA-TARGET: a successful discard reports the freed bytes in
/// the JSON output; without `target/` it reports zero and never fails.
#[test]
fn a_successful_discard_reports_the_freed_target_bytes() {
    let m = Mundo::nuevo();
    std::fs::create_dir_all(m.dir.join("target")).unwrap();
    std::fs::write(m.dir.join("target").join("blob.o"), vec![0u8; 1234]).unwrap();
    let (code, v, err) = m.descartar(ID, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert!(
        v["target_liberado"].as_u64().is_some_and(|n| n >= 1234),
        "{v}"
    );
    assert_eq!(m.recibo()["target_liberado"], v["target_liberado"]);
    assert!(!m.dir.exists(), "the worktree still retires as before");

    let otro = Mundo::nuevo();
    let (code, v, err) = otro.descartar(ID, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["target_liberado"], json!(0), "no target, no failure");
}

/// A receipt left without launch entry nor queue stage (its launch log aged
/// out) is terminalized, not returned unchanged as if discarded (12-12:
/// RUST-70-STATUS …14919 stuck `en_gate` since 12-06).
#[test]
fn an_orphan_receipt_without_launch_or_queue_is_terminalized() {
    let m = Mundo::nuevo();
    let id = "T-9--PM-a--001";
    std::fs::write(
        m.root.join(".lanzar").join(format!("{id}.delivery")),
        json!({"id": id, "ticket": "T-9", "status": "en_gate"}).to_string(),
    )
    .unwrap();
    let (code, v, err) = m.descartar(id, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        (
            v["status"].as_str().map(relay_log::consultas::normalizar),
            v["causa"].as_str()
        ),
        (Some("discarded"), Some("bug-flujo"))
    );
    let (code, v, err) = m.descartar(id, "rojo-dev");
    assert_eq!((code, v["causa"].as_str()), (0, Some("bug-flujo")), "{err}");
}

/// A receipt in `estado` registering PR `pr`, both as the live file and as
/// the table row the discard and the PR's live set read.
#[cfg(unix)]
fn entregar_pr(m: &Mundo, estado: &str, pr: u64) {
    let mut recibo = m.entry.clone();
    recibo["status"] = json!(estado);
    recibo["commit"] = json!(m.tip);
    recibo["pr"] = json!(pr);
    recibo["pr_head"] = json!(m.tip);
    recibo["pr_repo"] = json!("owner/app");
    std::fs::write(m.ruta(), recibo.to_string()).unwrap();
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts)
         VALUES(?1, ?2, 'h', '.delivery', '2026-12-01T00:00:00Z')
         ON CONFLICT(id) DO UPDATE SET datos = excluded.datos",
        rusqlite::params![ID, recibo.to_string()],
    )
    .unwrap();
}

/// CAUSAS-Y-DESCARTE: one discard policy for both entry points. A
/// `delivered` request that is the current owner of an open PR is
/// discarded with its real cause, and the PR close queues as the terminal
/// effect `cerrar-pr` for the engine to run on the forge — never a refusal
/// asking the PM to close the PR by hand first.
#[cfg(unix)]
#[test]
fn a_delivered_owner_of_an_open_pr_is_discarded_and_its_close_is_queued() {
    let args = ["descartar", "--pedido", ID, "--causa", "choque-pr"];
    let m = Mundo::nuevo();
    entregar_pr(&m, "delivered", 7);
    let (code, v, err) = m.cli_con_path(&args, Some(&m.gh_path("OPEN")));
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
    assert_eq!(m.recibo()["status"], "descartado");
    assert!(!m.dir.exists(), "the discard retires the worktree");
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let cierres: i64 = base
        .query_row(
            "SELECT COUNT(*) FROM outbox WHERE destinatario = 'cerrar-pr' AND entregado_ts IS NULL",
            [],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(cierres, 1, "the PR close waits in the outbox");

    let sup = Mundo::nuevo();
    entregar_pr(&sup, "superseded", 7);
    let (code, _, err) = sup.cli_con_path(&args, Some(&sup.gh_path("OPEN")));
    assert_eq!(code, 0, "{err}");

    let cerrada = Mundo::nuevo();
    entregar_pr(&cerrada, "delivered", 7);
    let (code, v, err) = cerrada.cli_con_path(&args, Some(&cerrada.gh_path("CLOSED")));
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["status"], "descartado");
}

/// A queued request whose stopped state is spelled «bloqueado» (the
/// Spanish writer) discards like «blocked» (12-12: NR-ENGINE-DESPERTAR
/// stuck: descartar said only pending/blocked, relanzar said queued).
#[test]
fn a_bloqueado_request_is_discarded_like_blocked() {
    let m = Mundo::nuevo();
    let id = "T-9--PM-a--001";
    let bloqueado = en_cola(&m, &format!("{id}.json.blocked"), "bloqueado");
    let (code, v, err) = m.descartar(id, "bug-flujo");
    assert_eq!(
        (code, v["status"].as_str()),
        (0, Some("discarded")),
        "{err}"
    );
    assert!(!bloqueado.exists());
}

/// CAUSA-DERIVADA (a): un dev cortado por el vigía se descarta con causa
/// `vigia`, derivada del registro del vigía, y el texto del PM queda de nota.
#[test]
fn a_watcher_cut_derives_the_vigia_cause() {
    let m = Mundo::nuevo();
    let mut recibo = m.entry.clone();
    recibo["status"] = json!("lanzado");
    std::fs::write(m.ruta(), recibo.to_string()).unwrap();
    std::fs::write(
        m.root.join(".vigilante-turnos.log"),
        json!({"sid": "ses-1", "accion": "corte", "detalle": "interrumpido por el vigía"})
            .to_string()
            + "\n",
    )
    .unwrap();
    let (code, v, err) = m.descartar(ID, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["causa"], "vigia", "{v}");
    assert_eq!(v["nota"], "bug-flujo", "{v}");
}

/// CAUSA-DERIVADA (c): el texto de error del proveedor en el recibo deriva
/// `proveedor`, no el `bug-flujo` que tipea el PM.
#[test]
fn a_provider_error_derives_the_proveedor_cause() {
    let m = Mundo::nuevo();
    let mut recibo = m.entry.clone();
    recibo["status"] = json!("lanzado");
    recibo["motivo"] = json!("Timed out waiting for response");
    std::fs::write(m.ruta(), recibo.to_string()).unwrap();
    let (code, v, err) = m.descartar(ID, "bug-flujo");
    assert_eq!(code, 0, "{err}");
    assert_eq!(v["causa"], "proveedor", "{v}");
    assert_eq!(v["nota"], "bug-flujo", "{v}");
}
