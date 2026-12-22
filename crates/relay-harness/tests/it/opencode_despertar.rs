//! The opencode wake transport: expiry and delivery (RUST-91B).
//!
//! One test per criterion: the expiry/delivery contract over the
//! real store with the fake service (parity P1–P7, D1–D4 in the R1
//! report), the static no-timers lock from the 2026-12-08 re-spec, and the
//! role model the wake puts the session on (DESPERTAR-MODELO).

#![allow(clippy::unwrap_used, clippy::expect_used)]
use relay_core::evento::Instante;
use relay_core::testkit::FakeClock;
use relay_harness::despertar_opencode;
use relay_harness::sesion::Opencode;
use relay_harness::testkit::ServicioFalso;
use rusqlite::Connection;

/// Store with one free and one busy session, like the parity fixture.
fn tienda() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let c = Connection::open(&db).unwrap();
    c.execute_batch(
        "create table session_v2 (id text primary key, parent_id text, title text, \
          directory text, time_archived integer, time_busy integer, time_idle integer, \
          time_created integer, time_updated integer); \
          create table session_message (id integer primary key, session_id text, type text, \
          time_created integer, time_updated integer, data text);",
    )
    .unwrap();
    for (sid, busy, idle) in [
        ("ses-libre", None, None),
        ("ses-ocupada", Some(30), Some(20)),
    ] {
        let busy: Option<i64> = busy;
        let idle: Option<i64> = idle;
        c.execute(
            "insert into session_v2 (id, time_busy, time_idle) values (?1, ?2, ?3)",
            rusqlite::params![sid, busy, idle],
        )
        .unwrap();
    }
    (dir, db)
}

fn instante(valor: &str) -> Instante {
    Instante::nuevo(valor).unwrap()
}

/// Expired notices never reach the service; a fresh one to the same
/// session still goes out, so the round never stays blocked.
#[test]
fn el_aviso_caducado_no_sale_y_el_vigente_si() {
    let (_dir, db) = tienda();
    let tienda = Opencode::en(&db);
    let reloj = FakeClock("2026-12-09T12:00:00Z");
    let mut api = ServicioFalso::nuevo();

    // Expired (and exactly at the deadline): unsent, service untouched.
    assert!(!despertar_opencode::despertar(
        &tienda,
        &mut api,
        &reloj,
        "ses-libre",
        "hola",
        &instante("2026-12-09T11:59:59Z"),
    ));
    assert!(!despertar_opencode::despertar(
        &tienda,
        &mut api,
        &reloj,
        "ses-libre",
        "hola",
        &instante("2026-12-09T12:00:00Z"),
    ));
    assert!(api.llamadas().is_empty());

    // Fresh and free (P3): out through `session.prompt`, queued.
    assert!(despertar_opencode::despertar(
        &tienda,
        &mut api,
        &reloj,
        "ses-libre",
        "hola",
        &instante("2026-12-09T12:05:00Z"),
    ));
    assert!(api
        .llamadas()
        .contains(&("session.prompt".to_string(), Some("ses-libre".to_string()))));

    // Busy (P4) and unknown (P5): unsent, no new service call.
    let antes = api.llamadas().len();
    assert!(!despertar_opencode::despertar(
        &tienda,
        &mut api,
        &reloj,
        "ses-ocupada",
        "hola",
        &instante("2026-12-09T12:05:00Z"),
    ));
    assert!(!despertar_opencode::despertar(
        &tienda,
        &mut api,
        &reloj,
        "ses-nadie",
        "hola",
        &instante("2026-12-09T12:05:00Z"),
    ));
    assert_eq!(api.llamadas().len(), antes);

    // Quota (P6) and service errors (P7): unsent, the round retries.
    let mut cuota =
        ServicioFalso::nuevo().con_error("session.prompt", "API error: usage limit reached");
    assert!(!despertar_opencode::despertar(
        &tienda,
        &mut cuota,
        &reloj,
        "ses-libre",
        "hola",
        &instante("2026-12-09T12:05:00Z"),
    ));
    let mut caida = ServicioFalso::nuevo().con_error("session.prompt", "connection refused");
    assert!(!despertar_opencode::despertar(
        &tienda,
        &mut caida,
        &reloj,
        "ses-libre",
        "hola",
        &instante("2026-12-09T12:05:00Z"),
    ));
}

/// DEV-NO-CIERRA-ESPERANDO: the resume queues into the same session even when
/// it is busy (its own background command holds the turn), and is refused
/// when the store does not keep the session.
#[test]
fn la_reanudacion_encola_en_la_sesion_ocupada_y_rechaza_la_muerta() {
    let (_dir, db) = tienda();
    let tienda = Opencode::en(&db);
    let mut api = ServicioFalso::nuevo();
    assert!(despertar_opencode::reanudar(
        &tienda,
        &mut api,
        "ses-ocupada",
        "sigue"
    ));
    assert_eq!(
        api.llamadas(),
        &[(
            "session.prompt".to_string(),
            Some("ses-ocupada".to_string())
        )]
    );
    assert!(!despertar_opencode::reanudar(
        &tienda,
        &mut api,
        "ses-nadie",
        "sigue"
    ));
    assert_eq!(api.llamadas().len(), 1);
}

/// The transport decides nothing on its own: no timers in the module.
#[test]
fn el_transporte_no_trae_temporizadores() {
    let fuente = include_str!("../../src/despertar_opencode.rs");
    for palabra in ["sleep", "loop", "interval"] {
        assert!(
            !fuente.contains(palabra),
            "temporizador en el transporte: {palabra}"
        );
    }
}

/// DESPERTAR-MODELO: the role's model rules the session. A session already
/// on it is left alone; another one is switched; a refused switch is an
/// error the caller logs, never a lost notice.
#[test]
fn el_despertar_fija_el_modelo_del_rol_solo_si_cambia() {
    let (_dir, db) = tienda();
    let c = Connection::open(&db).unwrap();
    c.execute_batch(
        "alter table session_v2 add column model text; \
         update session_v2 set model = '{\"id\":\"muse-ember-1.1-free\",\"providerID\":\"opencode-go\"}' \
           where id = 'ses-libre'; \
         update session_v2 set model = '{\"id\":\"muse-spark-1.3-contributor\",\"providerID\":\"opencode-go\",\"variant\":\"medium\"}' \
           where id = 'ses-ocupada';",
    )
    .unwrap();
    let tienda = Opencode::en(&db);
    assert_eq!(
        tienda.modelo("ses-ocupada").as_deref(),
        Some("opencode-go/muse-spark-1.3-contributor")
    );
    let ember = "opencode-go/muse-ember-1.1-free";
    let mut api = ServicioFalso::nuevo();

    assert_eq!(
        despertar_opencode::fijar_modelo(&tienda, &mut api, "ses-libre", ember),
        Ok(false)
    );
    assert!(
        api.llamadas().is_empty(),
        "switched a session already on it"
    );
    assert_eq!(
        despertar_opencode::fijar_modelo(&tienda, &mut api, "ses-ocupada", ember),
        Ok(true)
    );
    assert_eq!(
        api.llamadas(),
        &[(
            "session.switchModel".to_string(),
            Some("ses-ocupada".to_string())
        )]
    );
    assert!(
        despertar_opencode::fijar_modelo(&tienda, &mut api, "ses-libre", "sin-proveedor").is_err()
    );

    let mut caida = ServicioFalso::nuevo().con_error("session.switchModel", "quota");
    assert!(despertar_opencode::fijar_modelo(&tienda, &mut caida, "ses-ocupada", ember).is_err());
}
