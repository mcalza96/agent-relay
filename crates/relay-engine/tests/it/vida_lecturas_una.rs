//! One read of the life sources answers as the per-request reads do: the
//! machine quota walks the whole launch log over a single [`Lecturas`]
//! instead of re-reading the gate queue for every entry (2026-12-09: a
//! launcher tick held a core for a minute).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine_base::vida::Estado;
use relay_engine_base::vida_lecturas::{en_cola, en_gate, firmado, Lecturas};
use serde_json::json;

#[test]
fn one_read_answers_like_the_per_request_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path();
    let root = gestion.join("inbox");
    let cola = root.join(".lanzar");
    std::fs::create_dir_all(&cola).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::write(cola.join("P1.json"), r#"{"id":"P1","ticket":"T1"}"#).unwrap();
    std::fs::write(cola.join("P2.json.blocked"), r#"{"id":"P2","ticket":"T2"}"#).unwrap();
    std::fs::write(cola.join("P3.json.discarded"), r#"{"id":"P3"}"#).unwrap();
    std::fs::write(cola.join("P4.delivery"), r#"{"id":"P4"}"#).unwrap();
    std::fs::write(
        gestion.join(".sesiones/gate-cola.jsonl"),
        concat!(
            r#"{"id":"G-1","seq":1,"tipo":"entrega","estado":"corriendo","ticket":"T5","request_id":"P5"}"#,
            "\n",
            r#"{"id":"G-2","seq":2,"tipo":"entrega","estado":"ok","ticket":"T6","request_id":"P6"}"#,
            "\n",
        ),
    )
    .unwrap();
    std::fs::write(
        gestion.join(".sesiones/aprobaciones.jsonl"),
        concat!(
            r#"{"pr":7,"por":"tecnica"}"#,
            "\n",
            r#"{"pr":8,"por":"dev"}"#,
            "\n"
        ),
    )
    .unwrap();

    let leido = Lecturas::leer(&root);
    let casos: [(Option<&str>, Option<&str>); 8] = [
        (Some("P1"), None),
        (Some("P2"), None),
        (Some("P3"), None),
        (Some("P4"), None),
        (Some("P5"), None),
        (Some("P6"), None),
        (None, Some("T2")),
        (None, Some("T5")),
    ];
    for (pid, ticket) in casos {
        assert_eq!(
            leido.en_cola(pid, ticket),
            en_cola(&root, pid, ticket),
            "{pid:?} {ticket:?}"
        );
        assert_eq!(
            leido.en_gate(pid, ticket),
            en_gate(gestion, pid, ticket),
            "{pid:?} {ticket:?}"
        );
    }
    assert_eq!(leido.en_cola(Some("P1"), None), Some(Estado::Encolado));
    assert_eq!(leido.en_cola(Some("P2"), None), Some(Estado::Bloqueado));
    assert_eq!(leido.en_cola(Some("P3"), None), Some(Estado::Descartado));
    assert_eq!(leido.en_cola(Some("P4"), None), None);
    assert!(leido.en_gate(Some("P5"), None));
    assert!(!leido.en_gate(Some("P6"), None));
    assert!(!leido.en_gate(None, None));
    for pr in [json!(7), json!(8), json!(9)] {
        assert_eq!(leido.firmado(&pr), firmado(gestion, &pr), "{pr}");
    }
    assert!(leido.firmado(&json!(7)));
    assert!(!leido.firmado(&json!(8)));
}

/// ESTADO-LEE-UNA-VEZ point 1: the index answers what the per-suffix
/// scan answered, with the four suffixes mixed, repeated ids, a base
/// name without an `id` field and ticket-only queries. The gate index
/// splits by `request_id` (with an id) and by ticket (without one) and
/// ignores dead or non-`entrega` rows.
#[test]
fn indice_cola_y_gate_responden_como_el_recorrido() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path();
    let root = gestion.join("inbox");
    let cola = root.join(".lanzar");
    std::fs::create_dir_all(&cola).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    let escribe = |nombre: &str, contenido: &str| {
        std::fs::write(cola.join(nombre), contenido).unwrap();
    };
    // Same id at two suffixes: `.json` wins over `.json.blocked`.
    escribe("ALFA1.json", r#"{"id":"ALFA1","ticket":"TA"}"#);
    escribe("ALFA1.json.blocked", r#"{"id":"ALFA1","ticket":"TA"}"#);
    // `.json.claim` wins over `.json.discarded`.
    escribe("BETA2.json.claim", r#"{"id":"BETA2"}"#);
    escribe("BETA2.json.discarded", r#"{"id":"BETA2"}"#);
    // `.json.blocked` wins over `.json.discarded`.
    escribe("GAMMA3.json.discarded", r#"{"id":"GAMMA3","ticket":"TC"}"#);
    escribe("GAMMA3.json.blocked", r#"{"id":"GAMMA3","ticket":"TC"}"#);
    escribe("DELTA4.json.discarded", r#"{"id":"DELTA4"}"#);
    // Base name with no `id` field: the id query matches the base.
    escribe("EPS5.json.blocked", r#"{}"#);
    // `id` field different from the base name: both answer.
    escribe("ZETA6.json", r#"{"id":"INNER6","ticket":"TZ"}"#);
    std::fs::write(
        gestion.join(".sesiones/gate-cola.jsonl"),
        concat!(
            r#"{"id":"G-1","seq":1,"tipo":"entrega","estado":"corriendo","ticket":"TG1","request_id":"RHO1"}"#,
            "\n",
            r#"{"id":"G-2","seq":2,"tipo":"entrega","estado":"ok","ticket":"TG2","request_id":"RHO2"}"#,
            "\n",
            r#"{"id":"G-3","seq":3,"tipo":"merge","estado":"corriendo","ticket":"TG3","request_id":"RHO3"}"#,
            "\n",
            r#"{"id":"G-4","seq":4,"tipo":"entrega","estado":"encolado","ticket":"TG4"}"#,
            "\n",
        ),
    )
    .unwrap();

    let leido = Lecturas::leer(&root);
    // (pid, ticket, expected cola, expected gate)
    type Caso = (
        Option<&'static str>,
        Option<&'static str>,
        Option<Estado>,
        bool,
    );
    let casos: [Caso; 16] = [
        (Some("ALFA1"), None, Some(Estado::Encolado), false),
        (None, Some("TA"), Some(Estado::Encolado), false),
        (Some("BETA2"), None, Some(Estado::Encolado), false),
        (Some("GAMMA3"), None, Some(Estado::Bloqueado), false),
        (None, Some("TC"), Some(Estado::Bloqueado), false),
        (Some("DELTA4"), None, Some(Estado::Descartado), false),
        // With an id the ticket is ignored (the scan answered by id).
        (Some("DELTA4"), Some("TA"), Some(Estado::Descartado), false),
        (Some("EPS5"), None, Some(Estado::Bloqueado), false),
        (Some("INNER6"), None, Some(Estado::Encolado), false),
        (Some("ZETA6"), None, Some(Estado::Encolado), false),
        (None, Some("TZ"), Some(Estado::Encolado), false),
        (None, None, None, false),
        (Some("RHO1"), None, None, true),
        (None, Some("TG1"), None, true),
        // With an id the gate answers by request_id, not by ticket.
        (Some("RHO1"), Some("TG2"), None, true),
        (Some("RHO2"), Some("TG1"), None, false),
    ];
    for (pid, ticket, cola_esperada, gate_esperado) in casos {
        assert_eq!(
            leido.en_cola(pid, ticket),
            cola_esperada,
            "indice cola {pid:?} {ticket:?}"
        );
        assert_eq!(
            en_cola(&root, pid, ticket),
            cola_esperada,
            "libre cola {pid:?} {ticket:?}"
        );
        assert_eq!(
            leido.en_gate(pid, ticket),
            gate_esperado,
            "indice gate {pid:?} {ticket:?}"
        );
        assert_eq!(
            en_gate(gestion, pid, ticket),
            gate_esperado,
            "libre gate {pid:?} {ticket:?}"
        );
    }
    // A live ticket-only gate row (no request_id) answers only without id;
    // a dead row and a merge row never answer.
    assert!(leido.en_gate(None, Some("TG4")));
    assert!(!leido.en_gate(Some("nadie"), Some("TG4")));
    assert!(!leido.en_gate(Some("RHO2"), None));
    assert!(!leido.en_gate(Some("RHO3"), None));
    assert!(!leido.en_gate(None, Some("TG2")));
}

/// ESTADO-LEE-UNA-VEZ point 3: what is re-read on purpose (the free
/// one-request readers, asked under locks by launch and delivery)
/// still re-reads; only the snapshot stays frozen.
#[test]
fn las_lecturas_libres_releen_y_la_instantanea_no() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path();
    let root = gestion.join("inbox");
    let cola = root.join(".lanzar");
    std::fs::create_dir_all(&cola).unwrap();
    std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
    std::fs::write(cola.join("P1.json"), r#"{"id":"P1"}"#).unwrap();
    std::fs::write(
        gestion.join(".sesiones/gate-cola.jsonl"),
        "{\"id\":\"G-1\",\"seq\":1,\"tipo\":\"entrega\",\"estado\":\"corriendo\",\"ticket\":\"T1\",\"request_id\":\"P1\"}\n",
    )
    .unwrap();

    let leido = Lecturas::leer(&root);
    assert_eq!(leido.en_cola(Some("P1"), None), Some(Estado::Encolado));
    assert!(leido.en_gate(Some("P1"), None));

    std::fs::remove_file(cola.join("P1.json")).unwrap();
    std::fs::write(gestion.join(".sesiones/gate-cola.jsonl"), "").unwrap();

    // The free readers see the new state; the snapshot does not move.
    assert_eq!(en_cola(&root, Some("P1"), None), None);
    assert!(!en_gate(gestion, Some("P1"), None));
    assert_eq!(leido.en_cola(Some("P1"), None), Some(Estado::Encolado));
    assert!(leido.en_gate(Some("P1"), None));
}
