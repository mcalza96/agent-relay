//! REQUEST-STATES-CLEAN R2: canonical vocabulary and old-spelling readers.
//!
//! One test per touched behaviour: the alias map, the terminal check, the
//! table vote and `vivos` over both spellings. Additive only: no existing
//! assertion is modified.

#![allow(clippy::unwrap_used)]

use relay_core::{Estado, Evento};
use relay_log::{conectar, consultas, ruta_db, vivos};
use serde_json::json;

#[test]
fn normalizar_une_cada_grafia_vieja_con_la_canonica() {
    assert_eq!(consultas::normalizar("descartado"), "discarded");
    assert_eq!(consultas::normalizar("discarded"), "discarded");
    assert_eq!(consultas::normalizar("dropped"), "discarded");
    assert_eq!(consultas::normalizar("bloqueado"), "blocked");
    assert_eq!(consultas::normalizar("blocked"), "blocked");
    assert_eq!(consultas::normalizar("cerrado"), "closed");
    assert_eq!(consultas::normalizar("closed"), "closed");
}

#[test]
fn normalizar_deja_pasar_lo_desconocido_sin_inventar() {
    for estado in [
        "encolado",
        "lanzado",
        "launching",
        "en_gate",
        "sin_entrega",
        "delivered",
    ] {
        assert_eq!(consultas::normalizar(estado), estado, "{estado}");
    }
}

#[test]
fn es_final_cubre_ambas_grafias_y_nada_mas() {
    for estado in [
        "closed",
        "cerrado",
        "discarded",
        "descartado",
        "dropped",
        "superseded",
    ] {
        assert!(consultas::es_final(estado), "{estado}");
    }
    for estado in [
        "encolado",
        "lanzado",
        "delivered",
        "en_gate",
        "blocked",
        "bloqueado",
        // `Mergeado` no es terminal: el recibo fusionado aún converge a
        // `Cerrado` (su grafía inglesa `integrated` tampoco cuenta).
        "integrated",
        "mergeado",
        "integrado",
        "",
    ] {
        assert!(!consultas::es_final(estado), "{estado}");
    }
}

#[test]
fn los_estados_finales_viven_en_un_solo_lugar() {
    // Las grafías canónicas de `Estado::es_terminal` (relay-core); el
    // veredicto lo da `es_final` sobre ese método, no esta lista.
    assert_eq!(
        consultas::FINALES_CANONICOS,
        ["closed", "superseded", "discarded"]
    );
}

/// TERMINAL-UNA-LISTA: cada estado del enum trae el mismo veredicto en
/// las tres consultas — `Estado::es_terminal` (relay-core),
/// `consultas::es_final` sobre su grafía de recibo (`estado_legacy`) y
/// la aceptación del cierre histórico en la transición.
#[test]
fn cada_estado_del_enum_trae_el_mismo_veredicto_en_las_tres_consultas() {
    use relay_core::{Actor, EscalationClass, Instante, PedidoId};
    let todos = [
        Estado::Alta,
        Estado::Encolado,
        Estado::Trabajando,
        Estado::Entregado,
        Estado::EnRevision,
        Estado::PrAbierta {
            pr: None,
            head: None,
        },
        Estado::Approved { head: None },
        Estado::EnColaMerge,
        Estado::Mergeado,
        Estado::Cerrado,
        Estado::Detenido,
        Estado::Caido,
        Estado::Devuelto,
        Estado::Escalated {
            class: EscalationClass::ReviewersDisagree,
        },
        Estado::Descartado,
    ];
    assert_eq!(todos.len(), 15, "un estado por variante del enum");
    let mut terminales = 0;
    for estado in &todos {
        let en_core = estado.es_terminal();
        let en_log = consultas::es_final(relay_log::proyectar_recibo::estado_legacy(estado));
        let cierre = Evento::CierreHistorico {
            pedido: PedidoId::nuevo("P-1").unwrap(),
            estado: estado.clone(),
            motivo: "cierre".to_string(),
            actor: Actor::nuevo("test").unwrap(),
            en: Instante::nuevo("2026-12-21T00:00:00Z").unwrap(),
        };
        let en_transicion = relay_core::maquina::is_allowed(&Estado::Encolado, &cierre);
        assert_eq!(
            en_core,
            en_log,
            "{} en consultas::es_final",
            estado.nombre()
        );
        assert_eq!(
            en_core,
            en_transicion,
            "{} en el cierre histórico",
            estado.nombre()
        );
        terminales += usize::from(en_core);
    }
    assert_eq!(terminales, 3, "Cerrado, Devuelto y Descartado, nada más");
}

/// Databases hold `CierreHistorico` events written before its command was
/// retired: a stored one still parses and closes a live projection.
#[test]
fn a_stored_historic_close_still_reads_and_closes() {
    let temporal = tempfile::tempdir().unwrap();
    let mut base = conectar(&ruta_db(temporal.path())).unwrap();
    base.execute(
        "INSERT INTO pedidos(id, datos, ts) VALUES('P-1', ?1, '2026-12-01T00:00:00Z')",
        [json!({"id": "P-1", "ticket": "X1", "rama": "dev/x", "pr": null, "intentos": [], "estado": "Trabajando"}).to_string()],
    )
    .unwrap();
    let stored = r#"{"CierreHistorico":{"pedido":"P-1","estado":"Cerrado","motivo":"m","actor":"reconcile","en":"2026-12-23T02:34:04Z"}}"#;
    let evento: Evento = serde_json::from_str(stored).unwrap();
    relay_log::registrar(&mut base, &evento, "request-reconcile/P-1#1", None).unwrap();
    let pedido = relay_log::leer(&base, evento.pedido()).unwrap().unwrap();
    assert_eq!(pedido.estado(), &Estado::Cerrado);
}

fn base_con_estados(estados: &[(&str, &str)]) -> (tempfile::TempDir, rusqlite::Connection) {
    let temporal = tempfile::tempdir().unwrap();
    let base = conectar(&ruta_db(temporal.path())).unwrap();
    for (id, estado) in estados {
        let datos = json!({"id": id, "status": estado});
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                id,
                datos.to_string(),
                "h",
                ".delivery",
                "2026-12-09T00:00:00Z"
            ],
        )
        .unwrap();
    }
    (temporal, base)
}

#[test]
fn vivos_excluye_el_final_en_cualquiera_de_sus_grafias() {
    let (_tmp, base) = base_con_estados(&[
        ("a", "delivered"),
        ("b", "descartado"),
        ("c", "discarded"),
        ("d", "cerrado"),
        ("e", "blocked"),
        ("f", "dropped"),
    ]);
    assert_eq!(
        vivos(&base).unwrap(),
        vec!["a".to_string(), "e".to_string()]
    );
}

#[test]
fn estado_fila_lee_la_tabla_sin_pasar_por_el_archivo() {
    let (_tmp, base) = base_con_estados(&[("a", "descartado")]);
    assert_eq!(
        consultas::estado_fila(&base, "a").as_deref(),
        Some("descartado")
    );
    assert_eq!(consultas::estado_fila(&base, "ausente"), None);
}
