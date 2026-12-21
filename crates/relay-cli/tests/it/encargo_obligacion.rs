//! EVENTOS-T1e, OBLIGATIONS-ONE-STORE: a request for action stays open until
//! answered with `--re M-NNN` (or its object moves); the ack never closes it.
//!
//! End to end over the built binary (both the native `send` and the Python
//! bridge payload end in `cmd/inbox.rs`, the single writer).
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Output;

const CUANDO: &str = "2026-12-08 15:04 +0000";

/// Provisions the mailbox marker and the role mailboxes this suite names:
/// the name of a mailbox decides nothing.
fn prepara(inbox: &Path) {
    std::fs::create_dir_all(inbox.join(".relay")).expect("mailbox marker");
    std::fs::create_dir_all(inbox.join(".agent-relay")).expect("config dir");
    std::fs::write(
        inbox.join(".agent-relay/proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-x\"\n[roles.pm-a]\nbuzon = \"PM-a\"\n\
         [roles.pm-y]\nbuzon = \"PM-y\"\n[roles.pm-z]\nbuzon = \"PM-z\"\n",
    )
    .expect("config");
}

fn relay(inbox: &Path, args: &[&str]) -> Output {
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    prepara(inbox);
    relay_core::testkit::bin::relay!()
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn send(inbox: &Path, from: &str, to: &str, text: &str, re: Option<&str>) -> Output {
    let root = inbox.to_string_lossy().into_owned();
    let mut args = vec![
        "inbox",
        "send",
        root.as_str(),
        "--to",
        to,
        "--from",
        from,
        text,
    ];
    if let Some(id) = re {
        args.extend(["--re", id]);
    }
    relay(inbox, &args)
}

fn id_of(out: &Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn abiertos(inbox: &Path) -> Vec<(String, String)> {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .into_iter()
        .map(|e| (e.para, e.id))
        .collect()
}

fn mensajes(inbox: &Path, buzon: &str) -> usize {
    relay_notify::mailbox::Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .len()
}

#[test]
fn an_encargo_stays_open_after_the_ack_and_closes_only_with_re() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let root = inbox.to_string_lossy().into_owned();

    let id = id_of(&send(
        inbox,
        "claude",
        "PM-x",
        "[encargo] registra la PR del pedido",
        None,
    ));
    assert_eq!(abiertos(inbox), vec![("PM-x".to_string(), id.clone())]);

    // The ack says it was read; the obligation stays open.
    let ack = relay(inbox, &["inbox", "ack", root.as_str(), "PM-x", id.as_str()]);
    assert!(
        ack.status.success(),
        "{}",
        String::from_utf8_lossy(&ack.stderr)
    );
    assert_eq!(abiertos(inbox), vec![("PM-x".to_string(), id.clone())]);

    // A message without --re is delivered but does not close it (a
    // [bloqueo] opens its own obligation, owed by its addressee).
    let bloqueo = id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[bloqueo] falta rebase",
        None,
    ));
    assert_eq!(
        abiertos(inbox),
        vec![
            ("PM-x".to_string(), id.clone()),
            ("claude".to_string(), bloqueo.clone())
        ]
    );

    // --re with the answer closes it.
    id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[respuesta] registrada",
        Some(&id),
    ));
    assert_eq!(abiertos(inbox), vec![("claude".to_string(), bloqueo)]);
}

#[test]
fn every_request_for_action_opens_one_and_a_dev_implies_its_ticket() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let bloqueo = id_of(&send(
        inbox,
        "dev-RESOURCES-CACHE",
        "PM-x",
        "[bloqueo] falta un archivo",
        None,
    ));
    let pregunta = id_of(&send(inbox, "PM-x", "claude", "[decisión] ¿A o B?", None));
    // The PO's [decisión] to a PM is a directive: it opens nothing.
    id_of(&send(inbox, "claude", "PM-x", "[decisión] hazlo así", None));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let filas: Vec<_> = relay_log::compromiso::abiertos(&base)
        .expect("rows")
        .into_iter()
        .map(|e| (e.para, e.id, e.objeto))
        .collect();
    assert_eq!(
        filas,
        vec![
            (
                "PM-x".to_string(),
                bloqueo,
                Some("ticket:RESOURCES-CACHE".to_string())
            ),
            ("claude".to_string(), pregunta, None),
        ]
    );
}

#[test]
fn respuesta_que_cita_la_copia_cierra_el_original() {
    // M-2924: bloqueo del dev a su PM con copia BLOQUEO-AL-DECISOR al
    // decisor (la que produce routing.py con `(orig <buzon> <M-NNN>)`); el
    // dueño responde citando la copia. Sin el fix el original sigue abierto
    // y el check escala de más; con él no queda nada abierto.
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let orig = id_of(&send(
        inbox,
        "dev-X",
        "PM-a",
        "[bloqueo] sin candados-ok: ¿autorizas?",
        None,
    ));
    let copia_texto = format!(
        "[bloqueo] sin candados-ok: ¿autorizas? (copia BLOQUEO-AL-DECISOR): \
         claude · autoriza:candados-ok (orig PM-a {orig})"
    );
    let copia = id_of(&send(inbox, "dev-X", "claude", &copia_texto, None));
    assert_eq!(abiertos(inbox).len(), 2);

    id_of(&send(
        inbox,
        "claude",
        "PM-a",
        &format!("[respuesta] {copia} autorizado"),
        Some(&copia),
    ));
    assert!(
        abiertos(inbox).is_empty(),
        "citar la copia deja el original abierto: {:?}",
        abiertos(inbox)
    );
}

#[test]
fn respuesta_que_cita_el_original_cierra_la_copia() {
    // Viceversa: el PM responde citando el original y la copia al decisor
    // también cierra (sin objeto declarado para poder responder a no-PM).
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let orig = id_of(&send(
        inbox,
        "PM-z",
        "PM-a",
        "[bloqueo] sin candados-ok: ¿autorizas?",
        None,
    ));
    let copia_texto = format!(
        "[bloqueo] sin candados-ok: ¿autorizas? (copia BLOQUEO-AL-DECISOR): \
         claude · autoriza:candados-ok (orig PM-a {orig})"
    );
    id_of(&send(inbox, "PM-z", "claude", &copia_texto, None));
    assert_eq!(abiertos(inbox).len(), 2);

    id_of(&send(
        inbox,
        "PM-a",
        "claude",
        &format!("[respuesta] {orig} autorizado"),
        Some(&orig),
    ));
    assert!(
        abiertos(inbox).is_empty(),
        "citar el original deja la copia abierta: {:?}",
        abiertos(inbox)
    );
}

#[test]
fn re_naming_no_open_encargo_fails_before_writing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let id = id_of(&send(inbox, "claude", "PM-x", "[encargo] revisa", None));
    let antes = mensajes(inbox, "claude");

    // Someone else cannot close PM-x's encargo, and an unknown id fails.
    for (from, re) in [("PM-y", id.as_str()), ("PM-x", "M-9999")] {
        let out = send(inbox, from, "claude", "[respuesta] hecho", Some(re));
        assert!(!out.status.success(), "--re {re} from {from} was accepted");
        assert!(String::from_utf8_lossy(&out.stderr).contains("no open obligation"));
    }
    assert_eq!(
        mensajes(inbox, "claude"),
        antes,
        "a rejected --re wrote a message"
    );
    assert_eq!(abiertos(inbox).len(), 1);
}

#[test]
fn only_an_encargo_from_a_person_to_a_pm_opens_one() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    // A system sender ("no se responde"), a non-PM addressee, another label.
    id_of(&send(
        inbox,
        "gate-cola",
        "PM-x",
        "[encargo] G-1 ok {clase:resultado}",
        None,
    ));
    id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[encargo] firma la PR",
        None,
    ));
    id_of(&send(inbox, "claude", "PM-x", "[aviso] main avanzó", None));
    assert!(abiertos(inbox).is_empty());
}

#[test]
fn objeto_is_checked_before_writing_and_kept_on_the_obligation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let root = inbox.to_string_lossy().into_owned();
    let con_objeto = |to: &str, text: &str, objeto: &str| {
        relay(
            inbox,
            &[
                "inbox",
                "send",
                root.as_str(),
                "--to",
                to,
                "--from",
                "claude",
                "--objeto",
                objeto,
                text,
            ],
        )
    };
    // A malformed object, or an object on a message that opens nothing.
    for (to, text, objeto) in [
        ("PM-x", "[encargo] registra", "pr:12a"),
        ("PM-x", "[encargo] registra", "issue:3"),
        ("PM-x", "[aviso] registrada", "pr:12"),
        ("claude", "[encargo] registra", "pr:12"),
    ] {
        let out = con_objeto(to, text, objeto);
        assert!(!out.status.success(), "--objeto {objeto} to {to} accepted");
        assert!(String::from_utf8_lossy(&out.stderr).contains("--objeto"));
    }
    assert_eq!(mensajes(inbox, "PM-x") + mensajes(inbox, "claude"), 0);

    id_of(&con_objeto("PM-x", "[encargo] registra la R3", "pr:1288"));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].objeto.as_deref(), Some("pr:1288"));
}

#[test]
fn respuesta_al_po_sobre_encargo_con_objeto_se_acepta() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let root = inbox.to_string_lossy().into_owned();
    let con_objeto = |texto: &str, objeto: &str| {
        relay(
            inbox,
            &[
                "inbox",
                "send",
                root.as_str(),
                "--to",
                "PM-x",
                "--from",
                "claude",
                "--objeto",
                objeto,
                texto,
            ],
        )
    };
    let con = id_of(&con_objeto("[encargo] registra la R3", "pr:1288"));
    let sin = id_of(&send(
        inbox,
        "claude",
        "PM-x",
        "[encargo] revisa el texto",
        None,
    ));
    let antes = mensajes(inbox, "claude");

    // Con objeto: el destinatario responde con --re igual que sin objeto
    // (RE-ENCARGO-CON-OBJETO); la respuesta cierra ese mensaje.
    id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[respuesta] registrada",
        Some(&con),
    ));
    assert_eq!(
        mensajes(inbox, "claude"),
        antes + 1,
        "la respuesta no llegó"
    );
    assert_eq!(abiertos(inbox), vec![("PM-x".to_string(), sin.clone())]);

    // Sin objeto: la respuesta también cierra.
    id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[respuesta] revisado",
        Some(&sin),
    ));
    assert!(abiertos(inbox).is_empty());
}

#[test]
fn a_bloqueo_from_relay_leaves_no_obligation_and_stays_unanswerable() {
    // M-8237/M-8291: a `[bloqueo]` from `relay` opened an obligation nobody
    // could close, so the "sigue abierto" reminder fired forever.
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let id = id_of(&send(
        inbox,
        "relay",
        "PM-x",
        "[bloqueo] skill atrasada",
        None,
    ));
    assert!(abiertos(inbox).is_empty(), "relay bloqueo opened {id}");

    // Answering it stays refused: `relay` takes no mail.
    let out = send(inbox, "PM-x", "relay", "[respuesta] hecho", None);
    assert!(!out.status.success(), "--to relay was accepted");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("remitente de sistema"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn retract_cierra_solo_el_encargo_propio() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let root = inbox.to_string_lossy().into_owned();
    let a = id_of(&send(inbox, "claude", "PM-x", "[encargo] A", None));
    let b = id_of(&send(inbox, "claude", "PM-x", "[encargo] B", None));
    let retract = |id: &str, from: &str, motivo: &str| {
        relay(
            inbox,
            &[
                "inbox",
                "retract",
                root.as_str(),
                id,
                "--from",
                from,
                motivo,
            ],
        )
    };

    // Otro remitente no retira lo ajeno; un id desconocido tampoco.
    for (id, from) in [(b.as_str(), "PM-y"), ("M-9999", "claude")] {
        let out = retract(id, from, "me equivoqué");
        assert!(!out.status.success(), "retract {id} de {from} aceptado");
    }
    assert_eq!(abiertos(inbox).len(), 2);

    // El propio remitente sí retira, sin escribir en ningún buzón.
    let out = retract(&a, "claude", "me equivoqué de pedido");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(abiertos(inbox).len(), 1);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let cierre: String = base
        .query_row(
            "SELECT cierre FROM compromiso WHERE para = 'PM-x' AND id = ?1",
            [a.as_str()],
            |f| f.get(0),
        )
        .expect("cierre");
    assert_eq!(cierre, "retirado: me equivoqué de pedido");
    assert_eq!(mensajes(inbox, "PM-x"), 2);
    assert_eq!(mensajes(inbox, "claude"), 0);

    // Retirar dos veces falla: ya está cerrado.
    let out = retract(&a, "claude", "otra vez");
    assert!(!out.status.success(), "doble retract aceptado");
}

#[test]
fn only_an_unread_answer_that_closed_an_obligation_is_a_closer() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let root = inbox.to_string_lossy().into_owned();
    let encargo = id_of(&send(inbox, "claude", "PM-x", "[encargo] lanza A", None));

    let cierra = id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[respuesta] A lanzado",
        Some(&encargo),
    ));
    id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[bloqueo] B sin línea",
        None,
    ));
    id_of(&send(inbox, "PM-x", "claude", "[respuesta] suelta", None));

    let closers = |inbox: &Path| {
        let out = relay(
            inbox,
            &["inbox", "read", root.as_str(), "claude", "--closers"],
        );
        id_of(&out)
    };
    // Only the answer that closed the obligation is skipped by a wake-up.
    assert_eq!(closers(inbox), cierra);

    // Once acked it is no longer pending at all.
    let ack = relay(
        inbox,
        &["inbox", "ack", root.as_str(), "claude", cierra.as_str()],
    );
    assert!(ack.status.success());
    assert_eq!(closers(inbox), "");
}

#[test]
fn silenciosos_lists_only_an_unread_system_notice_whose_class_does_not_wake() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let root = inbox.to_string_lossy().into_owned();

    let silencioso = id_of(&send(
        inbox,
        "motor",
        "claude",
        "[aviso] pedido X: PrAbierta para po {clase:resultado}",
        None,
    ));
    id_of(&send(
        inbox,
        "motor",
        "claude",
        "[encargo] firma el pedido {clase:firma}",
        None,
    ));
    id_of(&send(
        inbox,
        "PM-x",
        "claude",
        "[aviso] pedido X: PrAbierta para po {clase:resultado}",
        None,
    ));

    let silenciosos = |inbox: &Path| {
        let out = relay(
            inbox,
            &["inbox", "read", root.as_str(), "claude", "--silenciosos"],
        );
        id_of(&out)
    };
    // Only the system notice whose class does not wake is silent; a PM
    // message never is, even with the same class mark.
    assert_eq!(silenciosos(inbox), silencioso);

    // Once acked it is no longer silent either: it is simply read.
    let ack = relay(
        inbox,
        &["inbox", "ack", root.as_str(), "claude", silencioso.as_str()],
    );
    assert!(ack.status.success());
    assert_eq!(silenciosos(inbox), "");
}

/// ENCARGO-OBJETO-CERRABLE: a gestion whose `epic-*/STATUS.md` holds the
/// given `(ticket, state)` rows, with ticket files under
/// `epic-test/tickets/`; `mothers` declares `(child, mother)` links through
/// `**Madre:** `<route>``. The send target is the provisioned `inbox/`
/// (RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes).
fn prepare_gestion(base: &Path, filas: &[(&str, &str)], mothers: &[(&str, &str)]) -> PathBuf {
    let gestion = base.join("gestion");
    let epica = gestion.join("epic-test");
    let tickets = epica.join("tickets");
    std::fs::create_dir_all(&tickets).expect("tickets");
    std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
    std::fs::create_dir_all(gestion.join("inbox").join(".relay")).expect("marker");
    let mut texto = String::from(
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n",
    );
    for (id, estado) in filas {
        texto.push_str(&format!(
            "| {id} titulo | PM-x | — | {estado} | — | — | 2026-12-10 |\n"
        ));
    }
    std::fs::write(epica.join("STATUS.md"), texto).expect("status");
    let mut todos: Vec<String> = filas.iter().map(|(id, _)| (*id).to_string()).collect();
    for (hijo, _) in mothers {
        if !todos.iter().any(|t| t == hijo) {
            todos.push((*hijo).to_string());
        }
    }
    for id in &todos {
        let madre = mothers.iter().find(|(h, _)| h == id).map(|(_, m)| *m);
        let linea = madre.map_or_else(String::new, |m| {
            format!(" · **Madre:** `epic-test/tickets/{m}.md`")
        });
        let contenido = format!("# {id} titulo\n\nclase: bug\n\n**Épica:** epic-test{linea}\n");
        std::fs::write(tickets.join(format!("{id}.md")), contenido).expect("ticket");
    }
    gestion
}

fn send_objeto(gestion: &Path, objeto: &str) -> Output {
    let root = gestion.to_string_lossy().into_owned();
    relay(
        gestion,
        &[
            "inbox",
            "send",
            root.as_str(),
            "--to",
            "PM-x",
            "--from",
            "claude",
            "--objeto",
            objeto,
            "[encargo] haz X",
        ],
    )
}

#[test]
fn mother_object_is_refused_and_names_children() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = prepare_gestion(
        tmp.path(),
        &[
            ("MADRE", "pending"),
            ("MADRE-A", "pending"),
            ("MADRE-B", "pending"),
        ],
        &[("MADRE-A", "MADRE"), ("MADRE-B", "MADRE")],
    );
    let buzon = gestion.join("inbox");

    let out = send_objeto(&gestion, "ticket:MADRE");
    assert!(!out.status.success(), "mother was accepted");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains("madre"), "missing madre: {err}");
    assert!(err.contains("MADRE-A"), "missing MADRE-A: {err}");
    assert!(err.contains("MADRE-B"), "missing MADRE-B: {err}");
    assert_eq!(mensajes(&buzon, "PM-x"), 0, "refusal wrote a message");
    assert!(abiertos(&buzon).is_empty(), "refusal opened an obligation");
}

#[test]
fn prefix_children_without_madre_link_are_not_mothers() {
    // M-93334: the `X-` prefix alone gave 7 false positives
    // (GATE-MOTIVO vs GATE-MOTIVO-OCUPADO, PY-CUT-GATE vs PY-CUT-GATE-R1,
    // OBSERVA vs OBSERVA-TABLA). Without `**Madre:**` the ticket passes.
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = prepare_gestion(
        tmp.path(),
        &[
            ("GATE-MOTIVO", "pending"),
            ("GATE-MOTIVO-OCUPADO", "pending"),
        ],
        &[],
    );
    let buzon = gestion.join("inbox");

    let out = send_objeto(&gestion, "ticket:GATE-MOTIVO");
    let id = id_of(&out);
    let base = relay_log::conectar(&relay_log::ruta_db(&buzon)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].id, id);
    assert_eq!(filas[0].objeto.as_deref(), Some("ticket:GATE-MOTIVO"));
}

#[test]
fn object_without_row_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = prepare_gestion(tmp.path(), &[("OTRO", "pending")], &[]);
    let buzon = gestion.join("inbox");

    let out = send_objeto(&gestion, "ticket:INEXISTENTE");
    assert!(!out.status.success(), "rowless object was accepted");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("sin fila"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(mensajes(&buzon, "PM-x"), 0, "refusal wrote a message");
    assert!(abiertos(&buzon).is_empty(), "refusal opened an obligation");
}

#[test]
fn dropped_or_closed_object_is_refused() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = prepare_gestion(
        tmp.path(),
        &[
            ("VIEJO", "dropped"),
            ("HECHO", "closed (auto: abc en main)"),
        ],
        &[],
    );
    let buzon = gestion.join("inbox");

    for ticket in ["VIEJO", "HECHO"] {
        let out = send_objeto(&gestion, &format!("ticket:{ticket}"));
        assert!(!out.status.success(), "{ticket} was accepted");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("--objeto"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(mensajes(&buzon, "PM-x"), 0, "refusal wrote a message");
    assert!(abiertos(&buzon).is_empty(), "refusal opened an obligation");
}

#[test]
fn pending_child_object_passes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = prepare_gestion(
        tmp.path(),
        &[("MADRE", "pending"), ("MADRE-A", "pending")],
        &[("MADRE-A", "MADRE")],
    );
    let buzon = gestion.join("inbox");

    let out = send_objeto(&gestion, "ticket:MADRE-A");
    let id = id_of(&out);
    let base = relay_log::conectar(&relay_log::ruta_db(&buzon)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].id, id);
    assert_eq!(filas[0].objeto.as_deref(), Some("ticket:MADRE-A"));
}

#[test]
fn pr_object_passes_unchanged() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let root = inbox.to_string_lossy().into_owned();
    let out = relay(
        inbox,
        &[
            "inbox",
            "send",
            root.as_str(),
            "--to",
            "PM-x",
            "--from",
            "claude",
            "--objeto",
            "pr:42@abc123",
            "[encargo] registra la R42",
        ],
    );
    let id = id_of(&out);
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].id, id);
    assert_eq!(filas[0].objeto.as_deref(), Some("pr:42@abc123"));
}

/// Criterion 4: a `[bloqueo]` naming `#NNNN` without `--objeto` is
/// refused before writing, with the fix text; declaring `--objeto pr:N`
/// goes through and closes on the PR outcome.
#[test]
fn bloqueo_naming_a_pr_without_objeto_is_refused_with_the_fix() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();

    let out = send(
        inbox,
        "claude",
        "PM-x",
        "[bloqueo] el merge de #1555 está roto",
        None,
    );
    assert!(
        !out.status.success(),
        "a #NNNN bloqueo without --objeto was accepted"
    );
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(err.contains("--objeto pr:1555"), "missing fix text: {err}");
    assert_eq!(mensajes(inbox, "PM-x"), 0, "the refusal wrote a message");
    assert!(
        abiertos(inbox).is_empty(),
        "the refusal opened an obligation"
    );

    let root = inbox.to_string_lossy().into_owned();
    let id = id_of(&relay(
        inbox,
        &[
            "inbox",
            "send",
            root.as_str(),
            "--to",
            "PM-x",
            "--from",
            "claude",
            "--objeto",
            "pr:1555",
            "[bloqueo] el merge de #1555 está roto",
        ],
    ));
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].id, id);
    assert_eq!(filas[0].objeto.as_deref(), Some("pr:1555"));
}

/// A `[bloqueo]` naming an existing ticket must declare `--objeto
/// ticket:<ID>`; naming an unknown ticket is not evidence and passes.
#[test]
fn bloqueo_naming_an_existing_ticket_without_objeto_is_refused_with_the_fix() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = prepare_gestion(tmp.path(), &[("COMPROMISO-C4", "pending")], &[]);
    let buzon = gestion.join("inbox");

    let out = send(
        &buzon,
        "claude",
        "PM-x",
        "[bloqueo] COMPROMISO-C4 no avanza",
        None,
    );
    assert!(
        !out.status.success(),
        "an existing-ticket bloqueo without --objeto was accepted"
    );
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        err.contains("--objeto ticket:COMPROMISO-C4"),
        "missing fix text: {err}"
    );
    assert_eq!(mensajes(&buzon, "PM-x"), 0, "the refusal wrote a message");
    assert!(
        abiertos(&buzon).is_empty(),
        "the refusal opened an obligation"
    );

    // An unknown name is not an existing ticket: the bloqueo goes through
    // as a plain question (no object).
    id_of(&send(
        &buzon,
        "claude",
        "PM-x",
        "[bloqueo] NOEXISTE-9 no avanza",
        None,
    ));
    assert_eq!(mensajes(&buzon, "PM-x"), 1);
}

/// A `[bloqueo]` that opens no commitment (to its own sender) owes no
/// object: requiring --objeto there contradicted the refusal of --objeto on
/// a message that opens nothing, so neither form could be sent.
#[test]
fn bloqueo_to_its_own_sender_naming_a_ticket_needs_no_objeto() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = prepare_gestion(tmp.path(), &[("COMPROMISO-C4", "pending")], &[]);
    let buzon = gestion.join("inbox");
    id_of(&send(
        &buzon,
        "claude",
        "claude",
        "[bloqueo] COMPROMISO-C4 encargado a su PM",
        None,
    ));
    assert_eq!(mensajes(&buzon, "claude"), 1);
    assert!(
        abiertos(&buzon).is_empty(),
        "a self bloqueo opened an obligation"
    );
}

// OBLIGACION-DEV-TERMINADO (R4): `--re` to a terminated dev closes the
// obligation without delivering; to a live dev it delivers like before.
// Moved here from `obligacion_dev_terminado.rs` (one binary per crate).
// `id_of` and `mensajes` above are reused as-is; the opencode store is
// seeded here, outside `src/`, so `relay-cli` keeps a single writer
// (`relay-log`) for the event store (`single_writer`).

fn relay_db(inbox: &Path, db: &Path, args: &[&str]) -> Output {
    // RUTA-NO-ES-BUZON: the entry chokepoint only accepts mailboxes, so the
    // fixture provisions the marker the writer would create on first send.
    prepara(inbox);
    relay_core::testkit::bin::relay!()
        .args(args)
        .env("RELAY_INBOX_CUANDO", CUANDO)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env("OPENCODE_DB", db)
        .env_remove("RELAY_INBOX")
        .output()
        .expect("relay runs")
}

fn send_db(inbox: &Path, db: &Path, from: &str, to: &str, text: &str, re: Option<&str>) -> Output {
    let root = inbox.to_string_lossy().into_owned();
    let mut args = vec![
        "inbox",
        "send",
        root.as_str(),
        "--to",
        to,
        "--from",
        from,
        text,
    ];
    if let Some(id) = re {
        args.extend(["--re", id]);
    }
    relay_db(inbox, db, &args)
}

/// Temp opencode store with `ses_viva_cli` busy. The title avoids `dev ` so
/// no live-process check orphans the session.
fn busy_store() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = tmp.path().join("opencode.db");
    let base = rusqlite::Connection::open(&db).expect("opencode db");
    base.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
         time_busy INTEGER, time_idle INTEGER, title TEXT)",
    )
    .expect("schema");
    base.execute(
        "INSERT INTO session_v2 (id, time_archived, time_busy, time_idle, title) \
         VALUES ('ses_viva_cli', NULL, 200, 100, 'PM-x')",
        [],
    )
    .expect("row");
    (tmp, db)
}

fn lanzamiento(inbox: &Path, id: &str, sesion: &str, estado: &str, ticket: &str) {
    use std::io::Write;
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).expect("lanzar");
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("log"))
        .expect("log");
    writeln!(
        log,
        r#"{{"id": "{id}", "session": "{sesion}", "status": "{estado}", "ticket": "{ticket}"}}"#,
    )
    .expect("line");
}

fn abierta(inbox: &Path, id: &str) -> bool {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::obtener(&base, "PM-x", id)
        .expect("row")
        .is_some()
}

#[test]
fn re_to_a_terminated_dev_closes_without_delivering() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    // No launch record behind dev-T1 and no store to read: nothing can answer.
    let missing = inbox.join("no-opencode.db");

    let id = id_of(&send_db(
        inbox,
        &missing,
        "dev-T1",
        "PM-x",
        "[encargo] revisa el diff",
        None,
    ));
    assert!(abierta(inbox, &id), "the encargo opens an obligation");

    let out = send_db(
        inbox,
        &missing,
        "PM-x",
        "dev-T1",
        "[respuesta] listo",
        Some(&id),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("solicitante terminado"), "{stdout}");
    assert!(!abierta(inbox, &id), "the obligation stays open");
    assert_eq!(mensajes(inbox, "PM-x"), 1, "only the encargo was delivered");
    assert!(
        !inbox.join("dev-T1.md").exists(),
        "a message reached a terminated dev"
    );
}

#[test]
fn re_to_a_live_dev_delivers_like_before() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let (_store, db) = busy_store();
    lanzamiento(inbox, "P9", "ses_viva_cli", "lanzado", "VIVO");

    let id = id_of(&send_db(
        inbox,
        &db,
        "dev-VIVO",
        "PM-x",
        "[encargo] revisa el diff",
        None,
    ));
    assert!(abierta(inbox, &id), "the encargo opens an obligation");

    // A `[respuesta]` label would hit the ENCARGO-OBJETO rule (a ticket
    // object closes on its launch/delivery event, never on a reply), so the
    // live reply below uses another allowed label: it takes the normal
    // deliver+close path.
    let out = send_db(
        inbox,
        &db,
        "PM-x",
        "dev-VIVO",
        "[reporte] avance listo",
        Some(&id),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("solicitante terminado"),
        "a live dev keeps the normal reply path: {stdout}"
    );
    assert_eq!(
        mensajes(inbox, "dev-VIVO"),
        1,
        "the reply reaches the live dev"
    );
    assert!(!abierta(inbox, &id), "the answered obligation closes");
}
