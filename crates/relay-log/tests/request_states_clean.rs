//! REQUEST-STATES-CLEAN R2: canonical vocabulary and old-spelling readers.
//!
//! One test per touched behaviour: the alias map, the terminal check, the
//! table vote and `vivos` over both spellings. Additive only: no existing
//! assertion is modified.

#![allow(clippy::unwrap_used)]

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
        "",
    ] {
        assert!(!consultas::es_final(estado), "{estado}");
    }
}

#[test]
fn el_vocabulario_canonico_vive_en_un_solo_lugar() {
    assert_eq!(
        consultas::ESTADOS,
        [
            "queued",
            "launching",
            "launched",
            "delivered",
            "in_gate",
            "blocked",
            "integrated",
            "superseded",
            "discarded",
            "closed",
        ]
    );
    assert_eq!(
        consultas::FINALES,
        ["closed", "discarded", "superseded", "dropped"]
    );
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
