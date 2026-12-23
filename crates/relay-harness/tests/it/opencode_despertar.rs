//! The opencode wake transport over the real store with the fake service:
//! delivery, resume, the static no-timers lock and the role model the wake
//! puts the session on (DESPERTAR-MODELO).

#![allow(clippy::unwrap_used, clippy::expect_used)]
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

/// A free session takes the notice through `session.prompt`; a busy or
/// unknown one never reaches the service, and a refused call reads as unsent
/// so the round retries.
#[test]
fn the_notice_goes_out_only_to_a_free_session() {
    let (_dir, db) = tienda();
    let tienda = Opencode::en(&db);
    let mut api = ServicioFalso::nuevo();
    for (sesion, sale) in [
        ("ses-ocupada", false),
        ("ses-nadie", false),
        ("ses-libre", true),
    ] {
        assert_eq!(
            despertar_opencode::entregar(&tienda, &mut api, sesion, "hola"),
            sale,
            "{sesion}"
        );
    }
    assert_eq!(
        api.llamadas(),
        &[("session.prompt".to_string(), Some("ses-libre".to_string()))]
    );
    for error in ["API error: usage limit reached", "connection refused"] {
        let mut caida = ServicioFalso::nuevo().con_error("session.prompt", error);
        assert!(
            !despertar_opencode::entregar(&tienda, &mut caida, "ses-libre", "hola"),
            "{error}"
        );
    }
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
