//! The Rust dev launcher (RUST-91A-LANZADOR): queue choice, tick log, reap.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::lanzador::elegir::{
    cola_pendiente, modelo_dev, prompt_dev, rechazo_entrega_en_cola, rechazo_harness,
    rechazo_modelo,
};
use serde_json::json;
use std::time::{Duration, SystemTime};

const PUERTO: &str = "LANZAR = \"lanzar\"\nGUARD = \"guard\"\n";

fn adapter(dir: &std::path::Path, nombre: &str, matriz: &str) {
    std::fs::create_dir_all(dir.join(nombre)).unwrap();
    std::fs::write(
        dir.join(nombre).join("adapter.toml"),
        format!("variables_sesion = []\nejecutables = []\n[matriz]\n{matriz}"),
    )
    .unwrap();
}

fn verificado(cap: &str) -> String {
    format!(
        "\"{cap}\" = {{ estado = \"verificado\", fecha = \"2026-11-22\", evidencia = \"ok\" }}\n"
    )
}

fn pendiente(cap: &str, ticket: &str) -> String {
    format!("\"{cap}\" = {{ estado = \"pendiente\", ticket = \"{ticket}\" }}\n")
}

fn project_with_dev_harness(base: &std::path::Path, harness: &str) -> std::path::PathBuf {
    let root = base.join(format!("proj-{harness}"));
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::write(
        root.join(".agent-relay").join("proyecto.toml"),
        format!("[roles.dev]\nharness = \"{harness}\"\n"),
    )
    .unwrap();
    root
}

#[test]
fn the_queue_is_fifo_by_mtime_and_skips_what_is_not_a_pending_request() {
    let d = tempfile::tempdir().unwrap();
    let q = d.path().join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    for (n, edad) in [("b.json", 10), ("a.json", 20), ("c.json.claim", 30)] {
        let p = q.join(n);
        std::fs::write(&p, json!({"id": n}).to_string()).unwrap();
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(edad))
            .unwrap();
    }
    std::fs::write(q.join("roto.json"), "{").unwrap();
    // The launcher's own retry state is not a request: read as one, it
    // sent the PO a launch error for an empty ticket.
    std::fs::write(q.join("reintento.json"), r#"{"espera_s":600.0}"#).unwrap();
    let ids: Vec<_> = cola_pendiente(d.path())
        .iter()
        .map(|c| c.campo("id").unwrap_or("").to_string())
        .collect();
    assert_eq!(ids, ["a.json", "b.json"]);
}

#[test]
fn a_prompt_without_addressee_gets_the_dev_of_its_ticket() {
    assert_eq!(prompt_dev("TO: dev-X\nhaz", "T"), "TO: dev-X\nhaz");
    assert_eq!(prompt_dev("\u{feff}TO:\tPM\n", "T"), "TO:\tPM\n");
    for sin in ["haz", "TO:\n", "TO:  \nx", "TO:x"] {
        assert_eq!(
            prompt_dev(sin, "T"),
            format!("TO: dev-T\n\n{sin}"),
            "{sin:?}"
        );
    }
}

#[test]
fn a_harness_launches_only_with_its_port_and_guard_unless_it_is_the_default() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path();
    adapter(
        a,
        "bueno",
        &format!("{}{}", verificado("lanzar"), verificado("guard")),
    );
    adapter(
        a,
        "singuard",
        &format!("{}{}", verificado("lanzar"), pendiente("guard", "G-1")),
    );
    adapter(
        a,
        "mudo",
        &format!("{}{}", pendiente("lanzar", "L-1"), verificado("guard")),
    );
    let base = tempfile::tempdir().unwrap();
    let dev = project_with_dev_harness(base.path(), "singuard");
    let r = |pedido: Option<&str>, nombre: &str| rechazo_harness(a, PUERTO, pedido, nombre, &dev);
    assert_eq!(r(None, "bueno"), None);
    assert_eq!(
        r(None, "singuard"),
        None,
        "the project default is never refused for guard"
    );
    assert_eq!(
        r(Some("singuard"), "singuard"),
        None,
        "an explicit harness equal to [roles.dev] launches"
    );
    assert_eq!(
        r(Some("bueno2"), "bueno2").unwrap(),
        format!("harness desconocido 'bueno2': sin puerto para 'bueno2' ({}); reencola el pedido sin harness o con uno que tenga puerto", a.join("bueno2").join("adapter.toml").display())
    );
    assert!(r(None, "Malo")
        .unwrap()
        .contains("None: harness invalido 'Malo'"));
    assert!(r(Some("mudo"), "mudo").unwrap().ends_with("'mudo': mudo: su puerto no declara la capacidad lanzar; reencola el pedido sin harness o con uno que tenga puerto"));
    let a2 = tempfile::tempdir().unwrap();
    adapter(
        a2.path(),
        "singuard",
        &format!("{}{}", verificado("lanzar"), pendiente("guard", "G-1")),
    );
    let other = project_with_dev_harness(base.path(), "otro");
    assert_eq!(
        rechazo_harness(a2.path(), PUERTO, Some("singuard"), "singuard", &other).unwrap(),
        "singuard: su puerto no declara la capacidad guard (la cubre G-1); no se lanza sin guard"
    );
}

#[test]
fn the_role_model_is_the_single_source_even_with_an_explicit_harness() {
    assert_eq!(
        modelo_dev(None, Some("opencode-go/rol"), Some("legacy"), "opencode").as_deref(),
        Some("opencode-go/rol")
    );
    assert_eq!(
        modelo_dev(Some("pedido"), Some("rol"), Some("legacy"), "opencode").as_deref(),
        Some("pedido")
    );
    assert_eq!(
        modelo_dev(None, None, Some("legacy"), "claude").as_deref(),
        Some("legacy")
    );
    assert_eq!(modelo_dev(None, None, Some("legacy"), "opencode"), None);
}

#[test]
fn an_offered_model_is_never_refused_and_an_unknown_one_never_blocks() {
    let ruta = std::path::Path::new("/app/.agent-relay/proyecto.toml");
    assert_eq!(
        rechazo_modelo("opencode", Some("opencode-go/x"), Some(ruta), Some(true)),
        None
    );
    assert_eq!(
        rechazo_modelo("opencode", Some("opencode-go/x"), Some(ruta), None),
        None,
        "a harness that cannot answer never blocks"
    );
    let e = rechazo_modelo("opencode", Some("opencode-go/x"), Some(ruta), Some(false)).unwrap();
    assert!(e.contains("opencode-go/x"), "{e}");
    assert!(e.contains("/app/.agent-relay/proyecto.toml"), "{e}");
    assert!(e.contains("no disponible"), "{e}");
    assert_eq!(
        rechazo_modelo("opencode", None, Some(ruta), Some(false)),
        None
    );
}

#[test]
fn grok_launches_only_after_its_port_verifies_lanzar_and_guard() {
    let real = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let base = tempfile::tempdir().unwrap();
    let otro = project_with_dev_harness(base.path(), "otro");
    // The real grok mark verifies lanzar and guard (GROK-ENSAYO): it launches.
    assert_eq!(
        rechazo_harness(&real, PUERTO, Some("grok"), "grok", &otro),
        None
    );
    // With lanzar and guard verified the same request launches.
    let con_puerto = tempfile::tempdir().unwrap();
    adapter(
        con_puerto.path(),
        "grok",
        &format!("{}{}", verificado("lanzar"), verificado("guard")),
    );
    assert_eq!(
        rechazo_harness(con_puerto.path(), PUERTO, Some("grok"), "grok", &otro),
        None
    );
    // A verified launch without guard is still refused, naming the ticket.
    let sin_guard = tempfile::tempdir().unwrap();
    adapter(
        sin_guard.path(),
        "grok",
        &format!(
            "{}{}",
            verificado("lanzar"),
            pendiente("guard", "GROK-ENSAYO")
        ),
    );
    assert_eq!(
        rechazo_harness(sin_guard.path(), PUERTO, Some("grok"), "grok", &otro).unwrap(),
        "grok: su puerto no declara la capacidad guard (la cubre GROK-ENSAYO); no se lanza sin guard"
    );
}

#[test]
fn a_ticket_with_a_live_delivery_in_the_gate_queue_is_not_relaunched() {
    let gate = [
        json!({"id": "G-1", "tipo": "entrega", "ticket": "T", "estado": "hecho"}),
        json!({"id": "G-2", "tipo": "merge", "ticket": "T", "estado": "encolado"}),
        json!({"id": "G-3", "tipo": "entrega", "ticket": "T", "estado": "corriendo"}),
    ];
    assert_eq!(
        rechazo_entrega_en_cola(Some("T"), &gate).unwrap(),
        "en cola, no reintentes: T tiene la entrega G-3 esperando en la cola del gate (corriendo); espera a que termine antes de relanzar"
    );
    assert_eq!(rechazo_entrega_en_cola(Some("U"), &gate), None);
    assert_eq!(rechazo_entrega_en_cola(None, &gate), None);
}

#[test]
fn a_full_quota_is_logged_once_per_count_and_again_after_room() {
    use relay_engine_base::cupo::Tipo;
    use relay_engine_base::lanzador::tick::{cupo_libre, cupo_lleno, TICK_LOG};
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    let l = cupo_lleno(r, Tipo::Dev, 4, 1, 4, Some("disco bajo 20 GB")).unwrap();
    assert!(
        l.ends_with(" tick omitido: cupo lleno devs 4/4; 1 en desconocido: disco bajo 20 GB"),
        "{l}"
    );
    assert_eq!(
        cupo_lleno(r, Tipo::Dev, 4, 1, 4, Some("disco bajo 20 GB")),
        None
    );
    assert!(cupo_lleno(r, Tipo::Dev, 3, 0, 4, None)
        .unwrap()
        .ends_with("cupo lleno devs 3/4; 0 en desconocido"));
    // The review lane has its own signature: a full round does not silence
    // the dev refusal.
    assert!(cupo_lleno(r, Tipo::Revisor, 3, 0, 3, None)
        .unwrap()
        .ends_with("cupo lleno revisores 3/3; 0 en desconocido"));
    cupo_libre(r, Tipo::Dev);
    assert!(cupo_lleno(r, Tipo::Dev, 3, 0, 4, None).is_some());
    assert_eq!(
        cupo_lleno(r, Tipo::Revisor, 3, 0, 3, None),
        None,
        "the review lane kept its signature"
    );
    let log = std::fs::read_to_string(r.join(".lanzar").join(TICK_LOG)).unwrap();
    assert_eq!(
        log.lines()
            .filter(|x| x.contains("tick omitido: cupo lleno"))
            .count(),
        4
    );
}

/// COLA-QUIETA-CON-MOTIVO punto 3: the same signature (pedidos +
/// motivos) is written once per episode; a changed motivo writes again,
/// and a launch (`cola_activa`) re-arms the same signature.
#[test]
fn una_cola_quieta_se_anota_una_vez_por_firma() {
    use relay_engine_base::lanzador::tick::{cola_activa, cola_quieta, Omitido, TICK_LOG};
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    let omitidos = vec![Omitido::new("P0", "predecesor abierto")];
    let l = cola_quieta(r, &omitidos).unwrap();
    assert!(
        l.ends_with(" tick omitido: cola quieta: P0: predecesor abierto"),
        "{l}"
    );
    assert_eq!(cola_quieta(r, &omitidos), None, "same firma: one line");
    let otro = vec![Omitido::new("P0", "pausa: nadie lanza")];
    assert!(cola_quieta(r, &otro).is_some(), "a distinct motivo writes");
    cola_activa(r);
    assert!(
        cola_quieta(r, &otro).is_some(),
        "after a launch the same firma writes again"
    );
    assert_eq!(cola_quieta(r, &[]), None, "nothing skipped: no line");
    let log = std::fs::read_to_string(r.join(".lanzar").join(TICK_LOG)).unwrap();
    assert_eq!(
        log.lines()
            .filter(|x| x.contains("tick omitido: cola quieta:"))
            .count(),
        3
    );
}

#[test]
fn a_dev_that_died_without_reporting_is_reaped_once() {
    use relay_engine_entrega::lanzador::reap::{muertos, Muerto};
    assert!(
        relay_avisos::ruteo::po_allows(Muerto::CLASE),
        "a death lands in the PO box"
    );
    let d = tempfile::tempdir().unwrap();
    let q = d.path().join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let lineas = [
        json!({"id": "P1", "ticket": "T1", "pm": "PM-a", "session": "s1"}),
        json!({"id": "P2", "ticket": "T2", "pm": "PM-a", "session": "s2"}),
        json!({"id": "P3", "ticket": "T3", "pm": "PM-b"}),
    ];
    let log: String = lineas.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(q.join("log"), format!("{log}no json\n")).unwrap();
    let fallida = |s: &str| (s == "s2").then(|| "boom".to_string());
    let m = muertos(d.path(), &fallida);
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].aviso(), "[bloqueo] T2 dev s2 murió sin reportar: boom");
    assert_eq!((m[0].id.as_str(), m[0].ticket.as_str()), ("P2", "T2"));
    assert!(
        muertos(d.path(), &fallida).is_empty(),
        "a death is reported once"
    );
}

#[test]
fn a_delivered_discarded_or_reviewer_receipt_is_not_reaped() {
    use relay_engine_entrega::lanzador::reap::muertos;
    let d = tempfile::tempdir().unwrap();
    let q = d.path().join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let lineas = [
        // Delivered: its session ended interrupted after the delivery.
        json!({"id": "P1", "ticket": "T1", "pm": "PM-a", "session": "s1", "status": "delivered"}),
        // Discarded by `descartar --detener`: the discard already reported it.
        json!({"id": "P2", "ticket": "T2", "pm": "PM-a", "session": "s2", "status": "discarded"}),
        // A review round's receipt: a reviewer death is not a dev notice.
        json!({"id": "P3", "ticket": "T3", "pm": "PM-a", "session": "s3", "rol": "revisor", "status": "lanzado"}),
        // Still working: the real death is still reported.
        json!({"id": "P4", "ticket": "T4", "pm": "PM-b", "session": "s4", "status": "lanzado"}),
    ];
    let log: String = lineas.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(q.join("log"), log).unwrap();
    let m = muertos(d.path(), &|_: &str| Some("boom".to_string()));
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].sesion, "s4");
    assert_eq!(m[0].ticket, "T4");
}

/// Writes a minimal harness store whose `sesion` ended in a failed idle
/// turn (the same shape the harness tests use), so the real tick's
/// `ultimo_fallo` probe answers for it.
fn tienda_con_fallo(base: &std::path::Path, sesion: &str) -> relay_harness::sesion::Opencode {
    let path = base.join("opencode.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
         directory text, time_archived integer, time_busy integer, time_idle integer);\
         create table session_message (session_id text, type text, data text, time_created integer);",
    )
    .unwrap();
    db.execute(
        "insert into session_v2 (id, time_busy, time_idle) values (?1, 20, 20)",
        rusqlite::params![sesion],
    )
    .unwrap();
    db.execute(
        "insert into session_message values (?1, 'idle', ?2, 20)",
        rusqlite::params![sesion, r#"{"outcome":"failed","error":{"message":"boom"}}"#],
    )
    .unwrap();
    relay_harness::sesion::Opencode::en(&path)
}

/// Runs the real tick's reap over one launch record and returns the
/// dead-letter mailbox contents: the supervisor box declared in
/// `proyecto.toml`, plus the boxes a stale `pm` would have named.
fn reap_y_buzones(linea: serde_json::Value) -> (Vec<String>, Vec<String>, Vec<String>) {
    use relay_engine::lanzador::uno::Tick;
    use relay_engine_motor::lanzador::tick_real::TickReal;
    use relay_git::arbol::GitCli;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
    std::fs::write(
        root.join(".agent-relay/proyecto.toml"),
        "[roles.po]\nbuzon = \"PO\"\n",
    )
    .unwrap();
    std::fs::write(root.join(".lanzar/log"), format!("{linea}\n")).unwrap();
    let sesion = linea["session"].as_str().unwrap().to_string();
    let git = GitCli;
    let mut t = TickReal {
        root: &root,
        gestion: d.path().to_path_buf(),
        project: None,
        relay: None,
        git: &git,
        tienda: Some(tienda_con_fallo(d.path(), &sesion)),
        candado: None,
        candado_maquina: None,
        candado_ms: 0,
    };
    Tick::reap(&mut t);
    let textos = |buzon: &str| {
        relay_notify::mailbox::Mailbox::new(&root, buzon)
            .unwrap()
            .messages()
            .unwrap()
            .into_iter()
            .map(|m| m.text)
            .collect::<Vec<_>>()
    };
    (textos("PO"), textos("None"), textos("PM-retirado"))
}

/// AVISO-DEV-MUERTO 1: a dead dev with no `pm` (and one whose record
/// still carries a retired PM's) reaches the supervisor through the
/// real send, never a mailbox named «None» or the retired PM.
#[test]
fn un_dev_muerto_sin_pm_o_con_pm_retirado_avisa_al_supervisor() {
    for linea in [
        json!({"id": "P1", "ticket": "T1", "session": "s1", "status": "lanzado"}),
        json!({"id": "P1", "ticket": "T1", "pm": "PM-retirado", "session": "s1", "status": "lanzado"}),
    ] {
        let (supervisor, ninguno, retirado) = reap_y_buzones(linea);
        assert_eq!(supervisor.len(), 1, "supervisor: {supervisor:?}");
        assert!(
            supervisor[0].contains("[bloqueo] T1 dev s1 murió sin reportar: boom"),
            "{}",
            supervisor[0]
        );
        assert!(ninguno.is_empty(), "buzón None: {ninguno:?}");
        assert!(retirado.is_empty(), "PM retirado: {retirado:?}");
    }
}

/// AVISO-DEV-MUERTO 2: without a ticket the notice names the order id;
/// no absent datum is written as «None».
#[test]
fn sin_ticket_el_aviso_nombra_el_id_del_encargo() {
    use relay_engine_entrega::lanzador::reap::muertos;
    let d = tempfile::tempdir().unwrap();
    let q = d.path().join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    std::fs::write(
        q.join("log"),
        format!(
            "{}\n",
            json!({"id": "P9", "session": "s9", "status": "lanzado"})
        ),
    )
    .unwrap();
    let m = muertos(d.path(), &|_: &str| Some("boom".to_string()));
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].ticket, "P9");
    assert_eq!(m[0].aviso(), "[bloqueo] P9 dev s9 murió sin reportar: boom");
    assert!(!m[0].aviso().contains("None"), "{}", m[0].aviso());
}

/// AVISO-DEV-MUERTO 3: a twin order of the same ticket closed
/// integrated after this one launched silences the notice; a ticket
/// closed before the launch and relaunched still notices.
#[test]
fn gemelo_cerrado_despues_del_lanzamiento_silencia_y_antes_no() {
    use relay_engine_entrega::lanzador::reap::muertos;
    let caso = |cierre_ts: &str| {
        let d = tempfile::tempdir().unwrap();
        let q = d.path().join(".lanzar");
        std::fs::create_dir_all(&q).unwrap();
        let lineas = [
            json!({"id": "P2", "ticket": "T1", "session": "s2", "status": "lanzado", "ts": "2026-12-25T10:00:00Z"}),
            json!({"id": "P1", "ticket": "T1", "session": "s1", "status": "closed", "ts": cierre_ts}),
        ];
        std::fs::write(
            q.join("log"),
            lineas.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap();
        let fallida = |s: &str| (s == "s2").then(|| "boom".to_string());
        muertos(d.path(), &fallida)
    };
    assert!(
        caso("2026-12-25T11:00:00Z").is_empty(),
        "closed after the launch: no notice"
    );
    let m = caso("2026-12-25T09:00:00Z");
    assert_eq!(m.len(), 1, "closed before the launch: relaunch notices");
    assert_eq!(m[0].sesion, "s2");
}

#[test]
fn a_claimed_request_moves_to_claim_and_a_repeated_block_writes_nothing() {
    use relay_engine::lanzador::reserva::{bloquear, reclamar};
    let d = tempfile::tempdir().unwrap();
    let inbox = d.path().join("inbox");
    let q = inbox.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let id = "T1--PM-x--20261208000000-1";
    let base = json!({"id": id, "ticket": "T1", "pm": "PM-x", "status": "pending", "intentos": 2});
    std::fs::write(q.join(format!("{id}.json")), base.to_string()).unwrap();
    let mut c = cola_pendiente(&inbox).remove(0);
    assert!(bloquear(&inbox, &mut c, "sin guard", "2026-12-08T00:00:00Z").unwrap());
    assert!(!bloquear(&inbox, &mut c, "sin guard", "2026-12-08T00:00:01Z").unwrap());
    let ruta = reclamar(&inbox, &mut c, 4242, "2026-12-08T00:00:02Z").unwrap();
    assert_eq!(ruta, q.join(format!("{id}.json.claim")));
    assert!(!q.join(format!("{id}.json")).exists());
    // FUENTE-UNICA-R4: the claim is a row transition; read the row document.
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let v: serde_json::Value = relay_log::mostrar_recibo(&base, &inbox, &pid)
        .unwrap()
        .expect("claim row");
    assert_eq!(
        (
            v["status"].as_str(),
            v["fase"].as_str(),
            v["title"].as_str(),
            v["launcher_pid"].as_u64()
        ),
        (
            Some("launching"),
            Some("reservado"),
            Some("dev T1 [T1--PM-x--20261208000000-1] #2"),
            Some(4242)
        )
    );
    // A refused request is no reservation: `bloquear` clears `fase` so the
    // row never stays a zombie in `fase reservado`.
    assert!(bloquear(&inbox, &mut c, "predecesor abierto", "2026-12-08T00:00:03Z").unwrap());
    let v: serde_json::Value = relay_log::mostrar_recibo(&base, &inbox, &pid)
        .unwrap()
        .expect("blocked row");
    assert_eq!(v["status"], "blocked");
    assert!(v.get("fase").is_none(), "bloquear limpia fase: {v}");
}

#[test]
fn a_past_quota_mark_requeues_only_its_sessions_and_is_cleared() {
    use relay_engine_base::despertar_cuota::marcas;
    use relay_engine_lanzador::lanzador::cuota::reanudar;
    let d = tempfile::tempdir().unwrap();
    let inbox = d.path().join("inbox");
    let q = inbox.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let log = [
        json!({"id": "P1", "ticket": "T1", "pm": "PM-a", "session": "s1", "harness": "opencode"}),
        json!({"id": "P2", "ticket": "T2", "pm": "PM-a", "session": "s2"}),
    ];
    std::fs::write(
        q.join("log"),
        log.iter().map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();
    let marca = json!({"hasta": "2026-12-08T00:00:00+00:00", "sesiones": ["s1"]});
    std::fs::write(inbox.join(".cuota-opencode"), marca.to_string()).unwrap();
    assert_eq!(marcas(&inbox), vec!["opencode".to_string()]);
    let ahora = relay_core::tiempo::parsear_iso("2026-12-08T01:00:00+00:00").unwrap();
    let fuera = reanudar(
        &inbox,
        "opencode",
        ahora,
        "20261208010000",
        "2026-12-08T01:00:00Z",
    );
    assert_eq!(fuera, vec!["P1".to_string()]);
    assert!(marcas(&inbox).is_empty());
    // FUENTE-UNICA-R4: the requeue is a row, not a `.json` file.
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo("T1--20261208010000-cuota-P1").unwrap();
    let v: serde_json::Value = relay_log::mostrar_recibo(&base, &inbox, &pid)
        .unwrap()
        .expect("requeued row");
    assert_eq!(
        (
            v["status"].as_str(),
            v["retry"].as_bool(),
            v["cuota_reencolado"].as_str(),
            v.get("session")
        ),
        (Some("pending"), Some(true), Some("P1"), None)
    );
}

#[test]
fn the_quota_counts_running_unknown_and_claimed_devs_but_not_closed_ones() {
    use relay_engine::lanzador::vivos::vivos_en;
    let d = tempfile::tempdir().unwrap();
    let inbox = d.path().join("inbox");
    let q = inbox.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let log = [
        r#"{"id":"A","ticket":"T","session":"sa","status":"launched"}"#,
        r#"{"id":"B","ticket":"T","session":"sb","status":"launched"}"#,
        r#"{"id":"C","ticket":"T","session":"sc","status":"closed"}"#,
        r#"{"id":"D","ticket":"T","session":"sd","status":"launched"}"#,
    ];
    std::fs::write(q.join("log"), log.join("\n") + "\n").unwrap();
    std::fs::write(q.join("E.json.claim"), r#"{"id":"E","ticket":"T"}"#).unwrap();
    let corriendo = |e: &serde_json::Value| match e["id"].as_str() {
        Some("A") => Some(true),
        Some("B") => None,
        _ => Some(false),
    };
    let ids: Vec<String> = vivos_en(&inbox, &corriendo, None)
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["A", "B", "E"]);
}
