//! EVENTOS-T1e + COMPROMISO C1: a quiet `[encargo]` reminds its holder after
//! one term, escalates to the technical role after two and to the owner
//! after four, each once per quiet stretch; its outcome closes it.
#![allow(clippy::expect_used)]

use relay_avisos::compromiso::{abre, paso, Paso, Situacion, PLAZO_SECS};
use relay_avisos::drenar::{pasar, BoardRow, Ejecutor};
use relay_core::epoch_of;
use relay_notify::mailbox::Mailbox;

const ABIERTA: &str = "2026-12-08 15:04 +0000";

/// Config with the given role mailboxes: only these count as managed.
fn cfg_de_roles(pares: &[(&str, &str)]) -> relay_config::ProyectoConfig {
    let mut cfg = relay_config::ProyectoConfig::vacia();
    for (rol, buzon) in pares {
        cfg.roles.insert(
            (*rol).to_string(),
            relay_config::roles::RolEntrada {
                buzon: Some((*buzon).to_string()),
                ..Default::default()
            },
        );
    }
    cfg
}

#[derive(Default)]
struct Tecnica(std::cell::RefCell<Vec<String>>);

impl Ejecutor for Tecnica {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, buzon: &str) {
        self.0.borrow_mut().push(buzon.to_string());
    }
}

/// The PO and the technical role share `claude`; the owner's mailbox is
/// `dueno`, distinct from both.
#[derive(Default)]
struct PoYDueno(std::cell::RefCell<Vec<String>>);

impl Ejecutor for PoYDueno {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn dueno(&self) -> Option<String> {
        Some("dueno".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, buzon: &str) {
        self.0.borrow_mut().push(buzon.to_string());
    }
}

/// Config whose PO mailbox is `claude`, with a PM role beside it.
fn cfg_con_po_claude() -> relay_config::ProyectoConfig {
    cfg_de_roles(&[("po", "claude"), ("pm-rust", "PM-rust")])
}

fn textos(inbox: &std::path::Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

/// A delivery at `head` that opens PR 7 there, through the live path: the
/// typed events the object feed reads, never a raw `recibo.escrito` row. A
/// bare delivery names no PR, so the walk opens it for the feed to see.
fn entregar(inbox: &std::path::Path, pedido: &str, head: &str) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let cuerpo = |status: &str, commit: &str| {
        serde_json::json!({
            "ticket": "T", "branch": format!("dev/{pedido}"),
            "base": BASE, "intento": "I-1", "session": "ses-1",
            "status": status, "commit": commit, "por": "test",
            "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
        })
    };
    let mut n = 0;
    let mut escribe = |datos: &serde_json::Value| {
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            datos,
            "2026-12-12T00:00:00Z",
            "test",
            &format!("a-{n}"),
        )
        .expect("receipt write");
        n += 1;
    };
    escribe(&cuerpo("pending", BASE));
    escribe(&cuerpo("lanzado", BASE));
    escribe(&cuerpo("en_gate", head));
    escribe(&cuerpo("verified", head));
    let mut d = cuerpo("registrado", head);
    d["pr"] = serde_json::json!(7);
    d["pr_head"] = serde_json::json!(head);
    d["pr_repo"] = serde_json::json!("owner/app");
    escribe(&d);
}

const DEF: &str = "dddddddddddddddddddddddddddddddddddddddd";

/// Walk `pedido` to an open PR at `head` through the live path: a bare
/// delivery names no PR, so the walk opens it for the feed to see.
fn abrir_pr_feed(inbox: &std::path::Path, pedido: &str, ticket: &str, pr: u64, head: &str) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let cuerpo = |status: &str, commit: &str| {
        serde_json::json!({
            "ticket": ticket, "branch": format!("dev/{pedido}"),
            "base": BASE, "intento": "I-1", "session": "ses-1",
            "status": status, "commit": commit, "por": "test",
            "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
        })
    };
    let mut n = 0;
    let mut escribe = |datos: &serde_json::Value| {
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            datos,
            "2026-12-12T00:00:00Z",
            "test",
            &format!("b-{n}"),
        )
        .expect("receipt write");
        n += 1;
    };
    escribe(&cuerpo("pending", BASE));
    escribe(&cuerpo("lanzado", BASE));
    escribe(&cuerpo("en_gate", head));
    escribe(&cuerpo("verified", head));
    let mut d = cuerpo("registrado", head);
    d["pr"] = serde_json::json!(pr);
    d["pr_head"] = serde_json::json!(head);
    d["pr_repo"] = serde_json::json!("owner/app");
    escribe(&d);
}

#[test]
fn the_term_decides_reminder_then_escalation() {
    let t0 = epoch_of(ABIERTA).expect("epoch");
    assert_eq!(paso(t0, t0 + PLAZO_SECS - 1, PLAZO_SECS), Paso::Nada);
    assert_eq!(paso(t0, t0 + PLAZO_SECS, PLAZO_SECS), Paso::Recordar);
    assert_eq!(paso(t0, t0 + 2 * PLAZO_SECS, PLAZO_SECS), Paso::Escalar);
    // COMPROMISO C3: the project's term moves the whole ladder.
    assert_eq!(paso(t0, t0 + 59, 60), Paso::Nada);
    assert_eq!(paso(t0, t0 + 60, 60), Paso::Recordar);
    let cfg = cfg_de_roles(&[("pm-rust", "PM-rust")]);
    assert!(abre("[encargo] x", "claude", "PM-rust", false, &cfg));
    assert!(!abre("[encargo] x", "registrar-pr", "PM-rust", false, &cfg));
    assert!(!abre("[encargo] x", "claude", "claude", false, &cfg));
    assert!(!abre("[aviso] x", "claude", "PM-rust", false, &cfg));
    // S1: a system [encargo] opens one only with a declared object.
    assert!(abre("[encargo] x", "lanzador", "PM-rust", true, &cfg));
    assert!(!abre("[aviso] x", "lanzador", "PM-rust", true, &cfg));
    assert!(!abre("[encargo] x", "lanzador", "claude", true, &cfg));
}

/// ENCARGO-ENTRE-PO-COMPROMISO 1: a person's `[encargo]` to the PO
/// mailbox opens a commitment with or without `--objeto`.
#[test]
fn a_person_encargo_to_the_po_opens_with_or_without_objeto() {
    let cfg = cfg_con_po_claude();
    assert!(abre("[encargo] x", "PO-otro", "claude", false, &cfg));
    assert!(abre("[encargo] x", "PO-otro", "claude", true, &cfg));
    assert!(abre("[encargo] x", "dev-T", "claude", false, &cfg));
}

/// ENCARGO-ENTRE-PO-COMPROMISO 2: a system sender's `[encargo]` to the PO
/// opens nothing, object or not (the historical assertion is kept in
/// `the_term_decides_reminder_then_escalation`).
#[test]
fn a_system_encargo_to_the_po_opens_nothing() {
    let cfg = cfg_con_po_claude();
    assert!(!abre("[encargo] x", "lanzador", "claude", true, &cfg));
    assert!(!abre("[encargo] x", "lanzador", "claude", false, &cfg));
    assert!(!abre("[encargo] x", "motor", "claude", true, &cfg));
    assert!(!abre("[encargo] x", "motor", "claude", false, &cfg));
    // A system sender to a non-PO role mailbox still opens with an object.
    assert!(abre("[encargo] x", "lanzador", "PM-rust", true, &cfg));
}

/// ENCARGO-ENTRE-PO-COMPROMISO 3: oneself opens nothing; a differently
/// named sender (another project's PO) is not oneself.
#[test]
fn a_message_to_oneself_opens_nothing() {
    let cfg = cfg_con_po_claude();
    assert!(!abre("[encargo] x", "claude", "claude", false, &cfg));
    assert!(!abre("[encargo] x", "claude", "claude", true, &cfg));
    assert!(!abre("[bloqueo] x", "claude", "claude", false, &cfg));
    assert!(abre("[encargo] x", "PO-otro", "claude", false, &cfg));
}

/// ENCARGO-ENTRE-PO-COMPROMISO 5: `[bloqueo]` and `[decisión]` keep their
/// rules, PO included on both sides.
#[test]
fn bloqueo_and_decision_rules_are_unchanged() {
    let cfg = cfg_con_po_claude();
    // A person's [bloqueo] opens, a system's does not, to any mailbox.
    assert!(abre("[bloqueo] x", "PO-otro", "claude", false, &cfg));
    assert!(abre("[bloqueo] x", "claude", "PM-rust", false, &cfg));
    assert!(!abre("[bloqueo] x", "motor", "claude", false, &cfg));
    assert!(!abre("[bloqueo] x", "motor", "claude", true, &cfg));
    // A PM's [decisión] to the PO is a question and opens; the PO's to a
    // PM is a directive and opens nothing.
    assert!(abre("[decisión] ¿A o B?", "PM-rust", "claude", false, &cfg));
    assert!(abre("[decision] A o B", "PM-rust", "claude", false, &cfg));
    assert!(!abre("[decisión] hazlo", "claude", "PM-rust", false, &cfg));
}

/// ENCARGO-ENTRE-PO-COMPROMISO 4: a quiet commitment held by the PO
/// reminds the PO once, then escalates to the owner once — never a
/// `[bloqueo]` escalation to the PO itself or to a PM.
#[test]
fn a_quiet_po_commitment_reminds_the_po_then_escalates_to_the_owner_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ejecutor = PoYDueno::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "claude",
        "M-7",
        "PO-otro",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| {
        pasar(&base, inbox, t, &ejecutor, &|_: &str| false).expect("pass");
    };

    pasa(t0 + PLAZO_SECS);
    let po = textos(inbox, "claude");
    assert_eq!(po.len(), 1, "one reminder to the PO: {po:?}");
    assert!(po[0].starts_with("[encargo] M-7 de PO-otro"), "{}", po[0]);
    assert!(textos(inbox, "dueno").is_empty(), "owner heard at one term");

    pasa(t0 + 2 * PLAZO_SECS);
    let dueno = textos(inbox, "dueno");
    assert_eq!(dueno.len(), 1, "one owner escalation: {dueno:?}");
    assert!(dueno[0].starts_with("[al-dueño]"), "{}", dueno[0]);
    assert!(
        dueno[0].contains("claude no respondió M-7 de PO-otro"),
        "{}",
        dueno[0]
    );
    let po = textos(inbox, "claude");
    assert_eq!(
        po.len(),
        1,
        "escalated to the PO itself a second time: {po:?}"
    );
    assert!(
        po.iter().all(|t| !t.starts_with("[bloqueo]")),
        "a PM-style escalation landed on the PO: {po:?}"
    );

    pasa(t0 + 4 * PLAZO_SECS);
    pasa(t0 + 5 * PLAZO_SECS);
    assert_eq!(textos(inbox, "dueno").len(), 1, "owner escalation repeated");
    assert_eq!(textos(inbox, "claude").len(), 1, "PO reminder repeated");
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1,
        "the PO commitment stays open until answered"
    );
}

#[test]
fn an_unanswered_encargo_reminds_then_escalates_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "claude",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-8",
        "claude",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    relay_log::compromiso::cerrar(&base, "PM-x", "M-8", "respuesta M-9 en claude", ABIERTA)
        .expect("close");
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + PLAZO_SECS - 60, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(textos(inbox, "PM-x").is_empty(), "reminded inside the term");

    pasar(&base, inbox, t0 + PLAZO_SECS, &tecnica, &|_: &str| false).expect("pass");
    pasar(&base, inbox, t0 + PLAZO_SECS + 60, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "one reminder, never repeated: {pm:?}");
    assert_eq!(
        tecnica.0.borrow().as_slice(),
        ["PM-x"],
        "the reminder wakes its PM, once"
    );
    assert!(pm[0].starts_with("[encargo] M-7 de claude"), "{}", pm[0]);
    assert!(pm[0].contains("--re M-7"), "{}", pm[0]);
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated after one term"
    );

    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    pasar(&base, inbox, t0 + 3 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    let tecnica = textos(inbox, "claude");
    assert_eq!(
        tecnica.len(),
        1,
        "one escalation, never repeated: {tecnica:?}"
    );
    assert!(
        tecnica[0].starts_with("[bloqueo] PM-x no respondió M-7"),
        "{}",
        tecnica[0]
    );
    assert_eq!(textos(inbox, "PM-x").len(), 1);
    assert!(
        !textos(inbox, "PM-x").concat().contains("M-8"),
        "the answered encargo was reminded"
    );
}

#[test]
fn an_encargo_whose_object_moved_closes_instead_of_reminding() {
    const HEAD5: &str = "abcdef0123456789abcdef0123456789abcdef01";
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "claude",
        ABIERTA,
        Some("pr:5"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    // The PR opens at a new head through the live path (typed events only):
    // the delivery names the PR by opening it, so the feed sees PR 5.
    abrir_pr_feed(inbox, "T--1", "T", 5, HEAD5);
    let t0 = epoch_of(ABIERTA).expect("epoch");

    let reporte = pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "reminded a fulfilled encargo"
    );
    // The live walk leaves its own result notice for the PO role; what must
    // never arrive is an escalation for an encargo that just closed.
    assert!(
        textos(inbox, "claude")
            .iter()
            .all(|t| !t.contains("[bloqueo]")),
        "escalated a fulfilled encargo: {:?}",
        textos(inbox, "claude")
    );
    assert!(relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .is_empty());
    // COMPROMISO-UNO-POR-OBJETO: the write that registered the new head
    // closed it, so the pass has nothing left to close.
    assert_eq!(
        cierre_de(&base, "PM-x", "pr:5"),
        Some(format!("pr 5 registrada en {}", &HEAD5[..12])),
    );
    assert!(
        !reporte
            .lineas
            .iter()
            .any(|l| l.starts_with("compromiso M-7")),
        "{:?}",
        reporte.lineas
    );
}

#[test]
fn a_system_bloqueo_opens_nothing_and_reminds_nobody() {
    // M-8237/M-8291: a `[bloqueo]` from `relay` opened an obligation nobody
    // could answer (`inbox send --to relay` is refused), so the "sigue
    // abierto" reminder fired forever.
    for de in ["relay", "lanzables", "motor"] {
        let cfg = cfg_de_roles(&[("pm-x", "PM-x")]);
        assert!(!abre("[bloqueo] x", de, "PM-x", false, &cfg), "{de}");
        assert!(!abre("[bloqueo] x", de, "PM-x", true, &cfg), "{de}");
        assert!(!abre("[encargo] x", de, "PM-x", false, &cfg), "{de}");
    }
    // A real sender still opens one.
    assert!(abre(
        "[bloqueo] x",
        "dev-T",
        "PM-x",
        false,
        &cfg_de_roles(&[])
    ));

    // A legacy row from a system sender goes silent: no reminder, no
    // escalation, even past both terms.
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "relay",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    pasar(&base, inbox, t0 + 3 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "reminded a system bloqueo"
    );
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated a system bloqueo"
    );
    assert!(
        tecnica.0.borrow().is_empty(),
        "woke anyone over a system bloqueo"
    );
    // ...and it closes: no event can ever fulfil it (M-8237 stayed open a week).
    assert!(
        !relay_log::compromiso::obtener(&base, "PM-x", "M-7")
            .expect("abierto")
            .is_some(),
        "a system row without an object stayed open"
    );
}

/// A ticket reader whose answer the test sets.
struct Ticket(std::cell::RefCell<Situacion>);

impl Ejecutor for Ticket {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
    fn situacion_ticket(&self, _: &str) -> Situacion {
        self.0.borrow().clone()
    }
}

/// Walk `pedido` to working state through the live path (typed events
/// only): the launch and the session start the ticket's progress.
fn trabajar(inbox: &std::path::Path, pedido: &str, ticket: &str) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let cuerpo = |status: &str| {
        serde_json::json!({
            "ticket": ticket, "branch": format!("dev/{pedido}"),
            "base": BASE, "intento": "I-1", "session": "ses-1",
            "status": status, "commit": BASE, "por": "test",
            "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
        })
    };
    for (k, status) in ["pending", "lanzado"].iter().enumerate() {
        relay_log::registrar_recibo(
            &mut base,
            inbox,
            &id,
            &cuerpo(status),
            "2026-12-12T00:00:00Z",
            "test",
            &format!("c-{k}"),
        )
        .expect("receipt write");
    }
}

/// End the working attempt without delivering, through the live path: the
/// fall is progress on the ticket.
fn caer(inbox: &std::path::Path, pedido: &str, ticket: &str) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let datos = serde_json::json!({
        "ticket": ticket, "branch": format!("dev/{pedido}"),
        "base": BASE, "intento": "I-1", "session": "ses-1",
        "status": "sin_entrega", "commit": BASE, "motivo": "infra", "por": "test",
        "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
    });
    relay_log::registrar_recibo(
        &mut base,
        inbox,
        &id,
        &datos,
        "2026-12-12T00:00:00Z",
        "test",
        "c-2",
    )
    .expect("receipt write");
}

#[test]
fn a_ticket_commitment_climbs_the_ladder_until_its_outcome() {
    // PY-CUT-GATE (12-10): the system's commitment closed when the ticket
    // launched; the dev ended without delivering and nobody owed it again.
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ticket = Ticket(std::cell::RefCell::new(Situacion::Fuera));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-9",
        "lanzador",
        ABIERTA,
        Some("ticket:T"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| pasar(&base, inbox, t, &ticket, &|_: &str| true).expect("pass");

    // A dev works on it: the holder's clock waits, whatever the time.
    trabajar(inbox, "T--PM-x--1", "T");
    pasa(t0 + 60);
    pasa(t0 + 5 * PLAZO_SECS);
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "pushed while a dev worked"
    );

    // The dev ends without delivering: progress, then nobody works on it.
    caer(inbox, "T--PM-x--1", "T");
    *ticket.0.borrow_mut() = Situacion::Espera;
    let fin = t0 + 6 * PLAZO_SECS;
    pasa(fin);
    let e = &relay_log::compromiso::abiertos(&base).expect("rows")[0];
    assert!(
        e.progreso_ts.is_some(),
        "the end of the attempt is progress"
    );
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    pasa(quieto + PLAZO_SECS);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "{pm:?}");
    assert!(pm[0].contains("el ticket T sigue sin integrarse"), "{pm:?}");
    assert!(textos(inbox, "claude").is_empty());

    pasa(quieto + 2 * PLAZO_SECS);
    let tecnica = textos(inbox, "claude");
    assert_eq!(tecnica.len(), 1, "{tecnica:?}");
    assert!(
        tecnica[0].contains("PM-x no mueve el ticket T"),
        "{tecnica:?}"
    );

    pasa(quieto + 4 * PLAZO_SECS);
    pasa(quieto + 9 * PLAZO_SECS);
    let tecnica = textos(inbox, "claude");
    assert_eq!(tecnica.len(), 2, "one owner escalation, once: {tecnica:?}");
    assert!(tecnica[1].starts_with("[al-dueño]"), "{tecnica:?}");
    assert_eq!(
        textos(inbox, "PM-x").len(),
        1,
        "the holder got one push per stretch"
    );

    // A requester that is gone does not close a ticket commitment; the
    // outcome does.
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1
    );
    *ticket.0.borrow_mut() = Situacion::Hecho("dropped".to_string());
    let reporte = pasa(quieto + 10 * PLAZO_SECS);
    assert!(relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .is_empty());
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l == "compromiso M-9 de PM-x: ticket T dropped"),
        "{:?}",
        reporte.lineas
    );
}

#[test]
fn a_system_pr_obligation_reminds_and_still_closes_on_its_fact() {
    // PR-AVISO-OBLIGACION: a system notice that opens an obligation on a
    // `pr:...` object reminds and escalates through the same machine; the
    // fact still closes it first. Any other system row (no object, or a
    // non-PR object such as `ticket:...`, covered above) stays silent.
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-9",
        "mergear",
        ABIERTA,
        Some("pr:owner/app#7@abc"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasar(&base, inbox, t0 + PLAZO_SECS, &tecnica, &|_: &str| false).expect("pass");
    let pm = textos(inbox, "PM-x");
    assert_eq!(
        pm.len(),
        1,
        "the PM is reminded of the system PR obligation: {pm:?}"
    );
    assert!(
        !pm[0].contains("--to mergear"),
        "the reminder names a refused reply: {}",
        pm[0]
    );
    assert!(pm[0].contains("[bloqueo]"), "{}", pm[0]);
    assert!(pm[0].contains("--to claude"), "{}", pm[0]);
    assert!(!pm[0].contains("--to PO "), "{}", pm[0]);
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1
    );

    // A delivery at a new head closes it on the next pass: the fact still
    // comes first. The delivery walks the live path (typed events only).
    entregar(inbox, "T--PM-x--1", DEF);
    pasar(&base, inbox, t0 + 2 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .is_empty());
    // The live walk leaves its own result notice for the PO role; what must
    // never arrive is an escalation for an obligation that just closed.
    assert!(
        textos(inbox, "claude")
            .iter()
            .all(|t| !t.contains("[bloqueo]")),
        "escalated a fulfilled obligation: {:?}",
        textos(inbox, "claude")
    );
}

#[test]
fn the_pass_closes_a_green_gate_test_commitment_without_a_message() {
    // M-18433 end to end: the drain pass closes the system `gate-test:`
    // row on the green verdict and sends nobody anything — no reply, no
    // reminder.
    use serde_json::json;
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-9",
        "gate-cola",
        ABIERTA,
        Some("gate-test:demo:m::wobbly"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    relay_log::gate::registrar(
        &mut base,
        &json!({
            "inicio": "2026-12-12T00:00:00Z",
            "proyecto": "demo",
            "tree": "tree-b",
            "sha": "tree-b",
            "etapa": "mergear",
            "resultado": "ok",
            "pruebas": [{"id": "m::wobbly", "seconds": 1.0, "status": "passed", "flaky": false}],
            "fallos": [],
        }),
    )
    .expect("gate row");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let reporte = pasar(
        &base,
        inbox,
        t0 + 3 * PLAZO_SECS,
        &Tecnica::default(),
        &|_: &str| false,
    )
    .expect("pass");
    assert!(
        relay_log::compromiso::abiertos(&base)
            .expect("rows")
            .is_empty(),
        "the green verdict closed it"
    );
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l.contains("verde en el gate")),
        "{:?}",
        reporte.lineas
    );
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "no reply asked, no message sent"
    );
}

#[test]
fn the_pass_lines_name_the_mailbox_to_wake() {
    use relay_avisos::terminados;
    assert_eq!(
        terminados::avisado("PM-x ses_1 dev T-1: aviso lanzador"),
        Some("PM-x")
    );
    assert_eq!(terminados::avisado("PM-x ses_1 dev T-1: otra cosa"), None);
}

/// Executor with `n_arriba = 1`: the first counted push already climbs.
struct ArribaUnaVez;

impl Ejecutor for ArribaUnaVez {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
    fn compromiso(&self) -> relay_avisos::compromiso::Compromiso {
        relay_avisos::compromiso::Compromiso {
            plazo_secs: PLAZO_SECS,
            n_dev: 2,
            n_arriba: 1,
        }
    }
}

/// Criterion 3: the same fingerprint (object + action + state) pushed
/// `n_arriba` times with no progress climbs one rung — once. With
/// `n_arriba = 1` the climb fires at the first term, where the time
/// ladder alone would only remind.
#[test]
fn same_fingerprint_n_arriba_times_climbs_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "claude",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| pasar(&base, inbox, t, &ArribaUnaVez, &|_: &str| false).expect("pass");

    pasa(t0 + PLAZO_SECS);
    assert_eq!(textos(inbox, "PM-x").len(), 1, "the holder was pushed");
    assert_eq!(
        textos(inbox, "claude").len(),
        1,
        "the fingerprint climbed to the technical role at the first term"
    );
    let fila = &relay_log::compromiso::abiertos(&base).expect("rows")[0];
    assert_eq!(fila.huella_n, 0, "the count restarted after climbing");
    assert!(fila.huella.is_none(), "the fingerprint restarted");

    // Later terms repeat the same fingerprint: the climb already fired
    // once per stretch (its rung key dedups), so nothing new arrives.
    pasa(t0 + 2 * PLAZO_SECS);
    pasa(t0 + 3 * PLAZO_SECS);
    assert_eq!(textos(inbox, "PM-x").len(), 1, "the holder was re-pushed");
    assert_eq!(
        textos(inbox, "claude").len(),
        1,
        "the same fingerprint did not climb twice"
    );
}

/// Executor whose board rows the test sets (COMPROMISO-C2).
struct Tablero(std::cell::RefCell<Vec<BoardRow>>);

impl Ejecutor for Tablero {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, _: &str) {}
    fn board_rows(&self) -> Vec<BoardRow> {
        self.0.borrow().clone()
    }
}

fn board_row(ticket: &str, holder: Option<&str>, state: &str) -> BoardRow {
    BoardRow {
        ticket: ticket.to_string(),
        holder: holder.map(str::to_string),
        state: state.to_string(),
        waiting: false,
        motivo: None,
    }
}

fn cierre_de(base: &rusqlite::Connection, para: &str, objeto: &str) -> Option<String> {
    base.query_row(
        "SELECT cierre FROM compromiso WHERE para = ?1 AND objeto = ?2 ORDER BY rowid DESC LIMIT 1",
        rusqlite::params![para, objeto],
        |f| f.get(0),
    )
    .expect("row")
}

/// COMPROMISO-C2 criterion 1: a STATUS row with a PM and `pending`
/// ensures a `ticket:` commitment for that PM (asked by the board);
/// dropped closes it; reassigning the row moves it.
#[test]
fn board_rows_ensure_reassign_and_close_ticket_commitments() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let board = Tablero(std::cell::RefCell::new(vec![board_row(
        "T-1",
        Some("PM-x"),
        "pending",
    )]));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| pasar(&base, inbox, t, &board, &|_: &str| false).expect("pass");

    pasa(t0);
    let rows = relay_log::compromiso::abiertas_de(&base, "PM-x").expect("rows");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].objeto.as_deref(), Some("ticket:T-1"));
    assert_eq!(rows[0].de, "tablero");

    // A second pass ensures the same commitment, never a twin.
    pasa(t0 + 60);
    assert_eq!(
        relay_log::compromiso::abiertas_de(&base, "PM-x")
            .expect("rows")
            .len(),
        1
    );

    // Reassigning the row moves the commitment.
    *board.0.borrow_mut() = vec![board_row("T-1", Some("PM-y"), "pending")];
    pasa(t0 + 120);
    assert!(
        relay_log::compromiso::abiertas_de(&base, "PM-x")
            .expect("rows")
            .is_empty(),
        "the previous holder still owes the ticket"
    );
    assert_eq!(
        cierre_de(&base, "PM-x", "ticket:T-1").as_deref(),
        Some("reasignado")
    );
    let rows = relay_log::compromiso::abiertas_de(&base, "PM-y").expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].de, "tablero");

    // Dropped closes the board's commitment.
    *board.0.borrow_mut() = vec![board_row("T-1", Some("PM-y"), "dropped")];
    pasa(t0 + 180);
    assert!(relay_log::compromiso::abiertas_de(&base, "PM-y")
        .expect("rows")
        .is_empty());
    assert_eq!(
        cierre_de(&base, "PM-y", "ticket:T-1").as_deref(),
        Some("dropped")
    );

    // Reactivating inside the same pass stamp reopens under a fresh key
    // instead of colliding with the closed row.
    *board.0.borrow_mut() = vec![board_row("T-1", Some("PM-y"), "pending")];
    pasa(t0 + 180);
    assert_eq!(
        relay_log::compromiso::abiertas_de(&base, "PM-y")
            .expect("rows")
            .len(),
        1
    );
}

/// COMPROMISO-C2 criterion 5 (real case M-16139): a ticket waiting on an
/// open dependency neither pushes nor escalates; once the dependency
/// enters and a fresh fact overwrites the wait, the ladder resumes.
#[test]
fn a_ticket_waiting_on_an_open_dependency_neither_pushes_nor_escalates() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let esperando = relay_avisos::siguiente::Hechos {
        stuck: Some(relay_avisos::siguiente::Stuck::WaitingDependency(
            "FUENTE-UNICA-R4".to_string(),
        )),
        ..Default::default()
    };
    relay_avisos::compromiso::asegurar_compromiso(
        &base,
        &relay_avisos::compromiso::EnsureRequest {
            holder: "PM-rust",
            message_id: "M-9",
            sender: "tablero",
            when: ABIERTA,
            object: "ticket:CONS-MAQUINA",
            origin: "tablero",
            facts: &esperando,
        },
    )
    .expect("ensure");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    // Four quiet terms would reach the owner escalation without the wait.
    pasar(&base, inbox, t0 + PLAZO_SECS, &tecnica, &|_: &str| false).expect("pass");
    pasar(&base, inbox, t0 + 4 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(
        textos(inbox, "PM-rust").is_empty(),
        "pushed a holder whose ticket waits on a dependency"
    );
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated a ticket waiting on a dependency"
    );
    assert_eq!(
        relay_log::compromiso::abiertos(&base).expect("rows").len(),
        1
    );

    // The dependency entered main: the launchable fact overwrites the
    // wait and the holder is pushed again.
    let lanzable = relay_avisos::siguiente::Hechos {
        stuck: Some(relay_avisos::siguiente::Stuck::Launchable),
        ..Default::default()
    };
    relay_avisos::compromiso::asegurar_compromiso(
        &base,
        &relay_avisos::compromiso::EnsureRequest {
            holder: "PM-rust",
            message_id: "",
            sender: "lanzables",
            when: ABIERTA,
            object: "ticket:CONS-MAQUINA",
            origin: "",
            facts: &lanzable,
        },
    )
    .expect("merge");
    pasar(&base, inbox, t0 + 5 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    let pm = textos(inbox, "PM-rust");
    assert_eq!(pm.len(), 1, "the push did not resume: {pm:?}");
    assert!(pm[0].contains("está lanzable"), "{pm:?}");
}

#[test]
fn a_system_notice_carries_the_class_that_wakes_its_reader() {
    use relay_avisos::ruteo::{despierta, marcado};
    assert!(despierta(&marcado("[encargo] M-1 sigue abierto"), "motor"));
    assert!(despierta(&marcado("[bloqueo] vencida"), "motor"));
    assert!(!despierta(&marcado("[aviso] pedido P: x"), "motor"));
    assert!(!despierta("[encargo] M-1 sigue abierto", "motor"));
    assert_eq!(marcado("[x] y {clase:estado}"), "[x] y {clase:estado}");
}

/// A row waiting on something its PM cannot move (an open dependency)
/// owes no board commitment: an open one closes «en espera» and none
/// opens until the wait ends (12-12: FUENTE-UNICA-S7 behind S6).
#[test]
fn a_waiting_board_row_closes_and_opens_no_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let board = Tablero(std::cell::RefCell::new(vec![board_row(
        "T-1",
        Some("PM-x"),
        "pending",
    )]));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| pasar(&base, inbox, t, &board, &|_: &str| false).expect("pass");

    pasa(t0);
    assert_eq!(
        relay_log::compromiso::abiertas_de(&base, "PM-x")
            .expect("rows")
            .len(),
        1
    );
    board.0.borrow_mut()[0].waiting = true;
    pasa(t0 + 60);
    assert!(relay_log::compromiso::abiertas_de(&base, "PM-x")
        .expect("rows")
        .is_empty());
    assert_eq!(
        cierre_de(&base, "PM-x", "ticket:T-1").as_deref(),
        Some("en espera")
    );
    pasa(t0 + 120);
    assert!(relay_log::compromiso::abiertas_de(&base, "PM-x")
        .expect("rows")
        .is_empty());
    // The wait ends: the board owes the ticket again.
    board.0.borrow_mut()[0].waiting = false;
    pasa(t0 + 180);
    assert_eq!(
        relay_log::compromiso::abiertas_de(&base, "PM-x")
            .expect("rows")
            .len(),
        1
    );
}

/// A ticket whose request is already integrated (a `closed` receipt in the
/// projection) owes nothing, even while its written STATUS cell still
/// reads `in progress` (12-12: NR-ENGINE-MUERTOS asked again after merge).
#[test]
fn an_integrated_ticket_with_a_stale_cell_owes_no_board_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let board = Tablero(std::cell::RefCell::new(vec![board_row(
        "T-1",
        Some("PM-x"),
        "in progress",
    )]));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| pasar(&base, inbox, t, &board, &|_: &str| false).expect("pass");

    pasa(t0);
    assert_eq!(
        relay_log::compromiso::abiertas_de(&base, "PM-x")
            .expect("rows")
            .len(),
        1
    );
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES ('T-1--PM-x--1', '{\"status\":\"closed\"}', 'h', '.delivery', 't')",
        [],
    )
    .expect("receipt");
    pasa(t0 + 60);
    assert!(relay_log::compromiso::abiertas_de(&base, "PM-x")
        .expect("rows")
        .is_empty());
    assert_eq!(
        cierre_de(&base, "PM-x", "ticket:T-1").as_deref(),
        Some("closed")
    );
}

/// A ticket waiting on others owes nothing to anyone: nobody is pushed on
/// it (12-12: «S7 waits on S6» kept the PO owing S7), while the silent
/// dependency fact stays as the ticket's one row.
#[test]
fn a_waiting_ticket_keeps_only_its_silent_dependency_commitment() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let board = Tablero(std::cell::RefCell::new(vec![board_row(
        "T-1",
        Some("PM-x"),
        "pending",
    )]));
    board.0.borrow_mut()[0].waiting = true;
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    relay_log::compromiso::abrir(
        &base,
        "claude",
        "M-1",
        "PM-x",
        ABIERTA,
        Some("ticket:T-1"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("bloqueo");
    let hechos_dep = relay_avisos::siguiente::Hechos {
        stuck: Some(relay_avisos::siguiente::Stuck::WaitingDependency(
            "T-0".to_string(),
        )),
        ..Default::default()
    };
    relay_avisos::compromiso::asegurar_compromiso(
        &base,
        &relay_avisos::compromiso::EnsureRequest {
            holder: "PM-x",
            message_id: "espera-dep:T-1",
            sender: "claude",
            when: ABIERTA,
            object: "ticket:T-1",
            origin: "espera-dep",
            facts: &hechos_dep,
        },
    )
    .expect("dep");

    pasar(&base, inbox, t0 + 60, &board, &|_: &str| false).expect("pass");
    // COMPROMISO-UNO-POR-OBJETO: the dependency fact merged into the one
    // row on the ticket (the PM ranks below the role holding it), so the
    // ticket's single commitment is the silent dependency wait: it stays,
    // and nobody is pushed.
    let abiertas = relay_log::compromiso::abiertas_objeto(&base, "ticket:T-1").expect("rows");
    assert_eq!(abiertas.len(), 1, "one row on the ticket: {abiertas:?}");
    assert!(
        matches!(
            relay_avisos::siguiente::hechos_de(&abiertas[0]).stuck,
            Some(relay_avisos::siguiente::Stuck::WaitingDependency(_))
        ),
        "the dependency fact row must stay: {abiertas:?}"
    );
    assert!(
        textos(inbox, "claude").is_empty(),
        "pushed a waiting ticket"
    );
}

/// An ended row (deferred, closed, dropped) leaves nothing owed on its
/// ticket by anyone: a question and a dependency wait on it close too, not
/// only the board's own row (12-16: a deferred seed kept PM-rust's
/// `espera-dep` open for days; a closed ticket kept a question to the PO).
#[test]
fn an_ended_board_row_closes_every_commitment_on_its_ticket() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let board = Tablero(std::cell::RefCell::new(vec![
        board_row("T-1", Some("PM-x"), "deferred"),
        board_row("T-2", Some("PM-x"), "closed"),
        board_row("T-3", Some("PM-x"), "pending"),
    ]));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    for (para, id, de, objeto) in [
        ("PM-x", "espera-dep:T-1", "claude", "ticket:T-1"),
        ("claude", "M-1", "PM-x", "ticket:T-2"),
        ("claude", "M-3", "PM-x", "ticket:T-3"),
    ] {
        relay_log::compromiso::abrir(
            &base,
            para,
            id,
            de,
            ABIERTA,
            Some(objeto),
            relay_log::compromiso::PLAZO_SECS,
        )
        .expect("open");
    }
    let t0 = epoch_of(ABIERTA).expect("epoch");
    pasar(&base, inbox, t0 + 60, &board, &|_: &str| false).expect("pass");

    assert_eq!(
        cierre_de(&base, "PM-x", "ticket:T-1").as_deref(),
        Some("deferred")
    );
    assert_eq!(
        cierre_de(&base, "claude", "ticket:T-2").as_deref(),
        Some("closed")
    );
    // A live row keeps the question on it open.
    assert!(relay_log::compromiso::obtener(&base, "claude", "M-3")
        .expect("abierto")
        .is_some());
}

/// MOTOR-TIEMPO-DATOS: the term is data. A commitment whose stored
/// `vence_ts` is still ahead is not read by the pass, however old it looks.
#[test]
fn a_commitment_not_yet_due_is_not_read_by_the_pass() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "claude",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    base.execute(
        "UPDATE compromiso SET vence_ts = ?1",
        [t0 + 100 * PLAZO_SECS],
    )
    .expect("push the due time");
    assert!(relay_log::compromiso::vencidos(&base, t0 + 10 * PLAZO_SECS)
        .expect("due")
        .is_empty());
    pasar(&base, inbox, t0 + 10 * PLAZO_SECS, &tecnica, &|_: &str| {
        false
    })
    .expect("pass");
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "read a commitment not due"
    );
}

/// With a fake clock the push leaves exactly at the stored due time.
#[test]
fn the_push_leaves_exactly_at_the_due_time() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "claude",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let vence = t0 + PLAZO_SECS;
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&base, i64::MAX)
            .expect("due")
            .map(|(v, _)| v),
        Some(vence)
    );
    assert!(relay_log::compromiso::vencidos(&base, vence - 1)
        .expect("due")
        .is_empty());
    let v = relay_log::compromiso::vencidos(&base, vence).expect("due");
    assert_eq!((v[0].para.as_str(), v[0].id.as_str()), ("PM-x", "M-7"));
    pasar(&base, inbox, vence - 1, &tecnica, &|_: &str| false).expect("pass");
    assert!(textos(inbox, "PM-x").is_empty(), "pushed before it was due");
    pasar(&base, inbox, vence, &tecnica, &|_: &str| false).expect("pass");
    assert_eq!(textos(inbox, "PM-x").len(), 1, "no push at the due time");
}

/// The migration fills `vence_ts` for the open commitments of an old base.
#[test]
fn migration_fills_the_due_time_of_open_commitments() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-7",
        "claude",
        ABIERTA,
        None,
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
    base.execute("UPDATE compromiso SET vence_ts = NULL", [])
        .expect("simulate an old row");
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&base, i64::MAX).expect("due"),
        None
    );
    drop(base);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("reopen");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&base, i64::MAX)
            .expect("due")
            .map(|(v, _)| v),
        Some(t0 + PLAZO_SECS)
    );
}

/// A double whose project configures its own term.
struct ConPlazo(i64, Tecnica);

impl Ejecutor for ConPlazo {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        self.1.buzon_de_rol(rol)
    }
    fn publicar_estado(&self, a: &str, b: &str, c: bool) -> Result<(), String> {
        self.1.publicar_estado(a, b, c)
    }
    fn libre_gb(&self, p: &std::path::Path) -> f64 {
        self.1.libre_gb(p)
    }
    fn despertar(&self, buzon: &str) {
        self.1.despertar(buzon)
    }
    fn compromiso(&self) -> relay_avisos::compromiso::Compromiso {
        relay_avisos::compromiso::Compromiso {
            plazo_secs: self.0,
            ..Default::default()
        }
    }
}

fn abiertas_vencidas(base: &rusqlite::Connection, ahora: i64) -> i64 {
    base.query_row(
        "SELECT COUNT(*) FROM compromiso WHERE cerrada_ts IS NULL \
         AND vence_ts IS NOT NULL AND vence_ts <= ?1",
        [ahora],
        |r| r.get(0),
    )
    .expect("count")
}

/// One source for the term: a configured term other than 30 minutes sets
/// the due time, and the pass re-arms the row at `now + term`.
#[test]
fn the_due_time_follows_the_configured_term() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ej = ConPlazo(600, Tecnica::default());
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(&base, "PM-x", "M-7", "claude", ABIERTA, None, 600).expect("open");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&base, i64::MAX)
            .expect("due")
            .map(|(v, _)| v),
        Some(t0 + 600)
    );
    pasar(&base, inbox, t0 + 600, &ej, &|_: &str| false).expect("pass");
    assert_eq!(textos(inbox, "PM-x").len(), 1, "no push at the term");
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&base, i64::MAX)
            .expect("due")
            .map(|(v, _)| v),
        Some(t0 + 1200),
        "the next push is one configured term later"
    );
    assert_eq!(abiertas_vencidas(&base, t0 + 600), 0);
}

/// A quiet row that is not yet due by the real term leaves the engine's
/// minimum at its own next instant, so a later row wakes it on time.
#[test]
fn a_quiet_row_does_not_hide_a_later_one() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let ej = ConPlazo(3600, Tecnica::default());
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    // A producer that did not know the configured term armed it at 30 min.
    relay_log::compromiso::abrir(&base, "PM-a", "M-1", "claude", ABIERTA, None, PLAZO_SECS)
        .expect("open a");
    relay_log::compromiso::abrir(
        &base,
        "PM-b",
        "M-2",
        "claude",
        "2026-12-08 15:21 +0000",
        None,
        3600,
    )
    .expect("open b");
    let b_vence = t0 + 17 * 60 + 3600;
    let ahora = t0 + PLAZO_SECS;
    pasar(&base, inbox, ahora, &ej, &|_: &str| false).expect("pass");
    assert!(textos(inbox, "PM-a").is_empty(), "pushed before the term");
    assert_eq!(abiertas_vencidas(&base, ahora), 0, "a row kept a past due");
    assert_eq!(
        relay_log::compromiso::vencido_objeto(&base, i64::MAX)
            .expect("due")
            .map(|(v, _)| v),
        Some(t0 + 3600),
        "the minimum must advance past the quiet row"
    );
    assert!(relay_log::compromiso::vencido_objeto(&base, i64::MAX)
        .expect("due")
        .map(|(v, _)| v)
        .is_some_and(|m| m < b_vence));
    pasar(&base, inbox, t0 + 3600, &ej, &|_: &str| false).expect("pass");
    assert_eq!(textos(inbox, "PM-a").len(), 1, "the first row never woke");
    assert_eq!(abiertas_vencidas(&base, t0 + 3600), 0);
}

fn asegurar(
    base: &rusqlite::Connection,
    holder: &str,
    message_id: &str,
    object: &str,
) -> relay_avisos::compromiso::Asegurado {
    relay_avisos::compromiso::asegurar_compromiso(
        base,
        &relay_avisos::compromiso::EnsureRequest {
            holder,
            message_id,
            sender: "motor",
            when: ABIERTA,
            object,
            origin: "",
            facts: &relay_avisos::siguiente::Hechos::default(),
        },
    )
    .expect("ensure")
}

fn asegurar_arriba(
    base: &rusqlite::Connection,
    holder: &str,
    message_id: &str,
    object: &str,
    arriba: &str,
) -> relay_avisos::compromiso::Asegurado {
    relay_avisos::compromiso::asegurar_para_arriba(
        base,
        &relay_avisos::compromiso::EnsureRequest {
            holder,
            message_id,
            sender: "motor",
            when: ABIERTA,
            object,
            origin: "",
            facts: &relay_avisos::siguiente::Hechos::default(),
        },
        arriba,
    )
    .expect("ensure")
}

fn abiertas_en(base: &rusqlite::Connection, prefijo: &str) -> Vec<(String, String, String)> {
    relay_log::compromiso::abiertos(base)
        .expect("rows")
        .into_iter()
        .filter_map(|e| {
            let o = e.objeto.clone()?;
            o.starts_with(prefijo).then_some((e.para, e.id, o))
        })
        .collect()
}

/// COMPROMISO-UNO-POR-OBJETO: two producers ensuring the same object for
/// different holders leave one open row (6 objects held twice on 12-19:
/// a dev row plus another producer's row on the same ticket). The ladder decides who
/// holds it: a launch hands it to the dev, a live dev keeps it against
/// any role, and the project's top role (the PO) takes it from a lower
/// one and never loses it back.
#[test]
fn one_open_commitment_per_object_whoever_ensures_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).expect("db");

    asegurar(&base, "PM-x", "tablero:T@1", "ticket:T");
    let dev = asegurar(&base, "dev-T", "T--PM-x--1", "ticket:T");
    assert!(dev.is_new, "the launch hands the ticket to its dev");
    let claude = asegurar(&base, "claude", "M-20038", "ticket:T");
    assert!(!claude.is_new, "a live dev keeps its ticket");
    asegurar(&base, "PM-x", "tablero:T@2", "ticket:T");
    assert_eq!(
        abiertas_en(&base, "ticket:T"),
        vec![(
            "dev-T".to_string(),
            "T--PM-x--1".to_string(),
            "ticket:T".to_string()
        )],
        "one row, held by the dev"
    );

    asegurar(&base, "PM-x", "M-1", "pr:owner/app#7@h1");
    let po = asegurar_arriba(&base, "po", "M-2", "pr:owner/app#7@h1", "po");
    assert!(po.is_new, "the escalation hands the PR to the PO");
    asegurar(&base, "PM-x", "M-3", "pr:owner/app#7@h2");
    assert_eq!(
        abiertas_en(&base, "pr:"),
        vec![(
            "po".to_string(),
            "M-2".to_string(),
            "pr:owner/app#7@h1".to_string()
        )],
        "one row on the PR, held by the PO: the PM never takes it back"
    );
    let nuevo = asegurar(&base, "po", "M-4", "pr:owner/app#7@h2");
    assert!(nuevo.is_new, "the holder's new head moves the row");
    assert_eq!(
        abiertas_en(&base, "pr:"),
        vec![(
            "po".to_string(),
            "M-2".to_string(),
            "pr:owner/app#7@h2".to_string()
        )],
        "the same row follows the head"
    );
    assert_eq!(nuevo.encargo.head.as_deref(), Some("h2"));
}

/// RELANZAR-ACOTADO ronda 1: the top role taking over through
/// `asegurar_para_arriba` outranks even a dev holder — the launch opened
/// the ticket row for its dev and `Caido` does not close it, so an
/// escalation ensured plainly would merge (`is_new = false`) and the PO
/// would never be told. A non-top role still loses to the live dev.
#[test]
fn the_top_role_takes_the_ticket_from_its_dev() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).expect("db");

    asegurar(&base, "dev-T", "T--PM-x--1", "ticket:T");
    let claude = asegurar(&base, "claude", "M-20038", "ticket:T");
    assert!(!claude.is_new, "a live dev keeps its ticket against a role");
    let po = asegurar_arriba(&base, "po", "M-20039", "ticket:T", "po");
    assert!(po.is_new, "the escalation hands the ticket to the PO");
    assert_eq!(po.encargo.para, "po");
    assert_eq!(
        abiertas_en(&base, "ticket:T"),
        vec![(
            "po".to_string(),
            "M-20039".to_string(),
            "ticket:T".to_string()
        )],
        "one row, held by the PO"
    );
    // And the PO never loses it back to the dev's rung by a plain ensure
    // from a role: only a launch (dev holder) takes it again.
    let pm = asegurar(&base, "PM-x", "tablero:T@9", "ticket:T");
    assert!(!pm.is_new, "a PM does not take the ticket from the PO");
}

/// Board row with a launch motive, as `relay lanzables` words it.
fn board_row_motivo(ticket: &str, waiting: bool, motivo: &str) -> BoardRow {
    BoardRow {
        motivo: Some(motivo.to_string()),
        waiting,
        ..board_row(ticket, None, "pending")
    }
}

/// `Escalated` events the log holds.
fn escalados(inbox: &std::path::Path) -> i64 {
    relay_log::conectar(&relay_log::ruta_db(inbox))
        .expect("db")
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE tipo = 'Escalated'",
            [],
            |fila| fila.get(0),
        )
        .expect("count")
}

/// ESTADO-ESCALADO: a motive nobody moves past the term parks the ticket's
/// order as `Escalated{UnclassifiedFailure}`, once.
#[test]
fn an_unclassified_motive_escalates_once() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_pr_feed(inbox, "T-9--PM-x--1", "T-9", 7, DEF);
    let board = Tablero(std::cell::RefCell::new(vec![board_row_motivo(
        "T-9",
        false,
        "T-9 es semilla: detalla el ticket y borra `estado: semilla` antes de lanzar",
    )]));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    let pasa = |t: i64| pasar(&base, inbox, t, &board, &|_: &str| false).expect("pass");

    pasa(t0);
    assert_eq!(escalados(inbox), 0, "escalated on first sight");
    pasa(t0 + PLAZO_SECS - 1);
    assert_eq!(escalados(inbox), 0, "escalated before the term");
    pasa(t0 + PLAZO_SECS);
    assert_eq!(
        escalados(inbox),
        1,
        "the motive did not escalate at the term"
    );
    pasa(t0 + 3 * PLAZO_SECS);
    assert_eq!(escalados(inbox), 1, "the same motive escalated twice");
}

/// ESTADO-ESCALADO: an open dependency is a legitimate wait; past four
/// terms it still escalates nothing.
#[test]
fn a_dependency_past_its_term_never_escalates() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    abrir_pr_feed(inbox, "T-9--PM-x--1", "T-9", 7, DEF);
    let board = Tablero(std::cell::RefCell::new(vec![board_row_motivo(
        "T-9",
        true,
        "dependencia abierta: T-1",
    )]));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let t0 = epoch_of(ABIERTA).expect("epoch");
    for t in [t0, t0 + PLAZO_SECS, t0 + 4 * PLAZO_SECS] {
        pasar(&base, inbox, t, &board, &|_: &str| false).expect("pass");
    }
    assert_eq!(escalados(inbox), 0, "a dependency is a legitimate wait");
}
