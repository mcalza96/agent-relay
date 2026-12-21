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
