//! RUST-70: row edits, derived states and the record brake, from fixtures.
//!
//! The expected strings were captured from the Python being bridged
//! (`/tmp/paridad70.json`): the Rust below must reproduce them byte for
//! byte, and any intentional difference is listed in the report.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_board::pendientes;
use relay_board::status;
use std::collections::BTreeMap;

const CABECERA: &str = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n";
const FILA_TMP1: &str = "| TMP-1 mapeo | solo lectura | — | pending | — | — | 2026-11-01 |\n";
const FILA_TMP2: &str = "| TMP-2 otro | PM-x | DEP-A | in progress | — | — | 2026-11-02 |\n";

fn tablero() -> String {
    format!("{CABECERA}{FILA_TMP1}{FILA_TMP2}")
}

fn planes1(texto: &str, actualizado: &str) -> BTreeMap<String, (String, String)> {
    BTreeMap::from([(
        "TMP-1".to_string(),
        (texto.to_string(), actualizado.to_string()),
    )])
}

// --- estado_de ---

#[test]
fn estado_de_tabla_paridad() {
    let casos: &[(&str, Option<&str>)] = &[
        ("pending 2026-11-25", Some("pending")),
        ("in progress (auto: x) 2026-11-25", Some("in progress")),
        ("reported", Some("reported")),
        (
            "closed (auto: entrega en origin/main) 2026-11-26",
            Some("closed"),
        ),
        ("deferred (espera)", Some("deferred")),
        ("dropped 2026-11-25 (x)", Some("dropped")),
        ("returned 2026-11-26", Some("returned")),
        ("done 2026-11-17", None),
        ("***pending***", Some("pending")),
        ("  closed  ", Some("closed")),
        ("pendingX", None),
        ("in-progress", None),
        ("reportedly", None),
        ("pendiente", None),
    ];
    for (celda, esperado) in casos {
        assert_eq!(
            status::estado_de(celda).as_deref(),
            *esperado,
            "celda {celda:?}"
        );
    }
}

// --- celdas ---

#[test]
fn celdas_parte_en_pipas_sin_escapar() {
    let fila = "| ALTA-2 Duda \\| certeza | PM-tests | ALTA-1 | pending 2026-11-25 | — | epic-x/tickets/ALTA-2.md | 2026-11-25 |";
    assert_eq!(
        status::celdas(fila).expect("parse"),
        vec![
            "ALTA-2 Duda \\| certeza",
            "PM-tests",
            "ALTA-1",
            "pending 2026-11-25",
            "—",
            "epic-x/tickets/ALTA-2.md",
            "2026-11-25",
        ]
    );
}

#[test]
fn celdas_rechaza_lo_que_no_es_fila() {
    assert_eq!(status::celdas("no es fila"), None);
    assert_eq!(status::celdas(""), None);
    assert_eq!(status::celdas("# STATUS · epic-x"), None);
}

// --- citas ---

#[test]
fn citas_formas_y_negativos() {
    assert_eq!(
        status::citas("x [decisión-dueño] M-1097 y"),
        vec!["[decisión-dueño] M-1097".to_string()]
    );
    assert_eq!(
        status::citas("[DECISION-DUENO] M-3"),
        vec!["[DECISION-DUENO] M-3".to_string()]
    );
    assert_eq!(
        status::citas("[DECISIÓN-DUEÑO] M-3"),
        vec!["[DECISIÓN-DUEÑO] M-3".to_string()]
    );
    assert_eq!(
        status::citas("ver decisiones/cierre.md ya"),
        vec!["decisiones/cierre.md".to_string()]
    );
    assert!(status::citas("sin citas aquí").is_empty());
    assert!(status::citas("M-1097 suelto no cita").is_empty());
    assert!(status::citas("decisiones/ sin ruta no cita").is_empty());
}

// --- texto_auto ---

#[test]
fn texto_auto_paridad() {
    assert_eq!(
        status::texto_auto(
            "closed",
            "entrega en origin/main",
            "2026-11-26",
            "in progress"
        )
        .expect("ok"),
        "closed (auto: entrega en origin/main) 2026-11-26"
    );
    assert_eq!(
        status::texto_auto(
            "pending",
            "sin pedido vivo ni entrega en main",
            "2026-11-29",
            "deferred 2026-11-28 (espera GATE-SIMPLE [decisión-dueño] M-1097)"
        )
        .expect("ok"),
        "pending (auto: sin pedido vivo ni entrega en main) 2026-11-29 [decisión-dueño] M-1097"
    );
    // The citation already in the text is not repeated.
    assert_eq!(
        status::texto_auto(
            "closed",
            "entrega en origin/main [decisión-dueño] M-1097",
            "2026-11-26",
            "in progress [decisión-dueño] M-1097"
        )
        .expect("ok"),
        "closed (auto: entrega en origin/main [decisión-dueño] M-1097) 2026-11-26"
    );
    assert_eq!(
        status::texto_auto("closed", "a|b", "2026-11-26", "x").expect("ok"),
        "closed (auto: a\\|b) 2026-11-26"
    );
    assert_eq!(
        status::texto_auto("closed", &"x".repeat(190), "2026-11-26", "in progress")
            .expect_err("overflow"),
        status::Error::Rechazo(
            "la celda de estado quedaría en 216 caracteres (máximo 200); la historia va al reporte del ticket"
                .to_string()
        )
    );
}

// --- escribir_celda(s): criterion 2, the rest stays byte-identical ---

#[test]
fn escribir_celda_solo_toca_su_fila() {
    let antes = tablero();
    let despues = status::escribir_celda(&antes, "TMP-1", "deferred 2026-11-17 (x)", "2026-11-17")
        .expect("ok");
    let lineas_antes: Vec<&str> = antes.split('\n').collect();
    let lineas_despues: Vec<&str> = despues.split('\n').collect();
    assert_eq!(lineas_antes.len(), lineas_despues.len());
    for (i, (a, d)) in lineas_antes.iter().zip(lineas_despues.iter()).enumerate() {
        if i == 2 {
            assert_eq!(
                *d,
                "| TMP-1 mapeo | solo lectura | — | deferred 2026-11-17 (x) | — | — | 2026-11-17 |"
            );
        } else {
            assert_eq!(a, d, "la fila {i} no se toca");
        }
    }
}

#[test]
fn escribir_celdas_casos_paridad() {
    let antes = tablero();
    assert_eq!(
        status::escribir_celdas(&antes, &planes1("deferred 2026-11-17 (x)", "2026-11-17"))
            .expect("ok"),
        antes.replacen(
            "| TMP-1 mapeo | solo lectura | — | pending | — | — | 2026-11-01 |",
            "| TMP-1 mapeo | solo lectura | — | deferred 2026-11-17 (x) | — | — | 2026-11-17 |",
            1
        )
    );
    assert_eq!(
        status::escribir_celdas(
            &antes,
            &BTreeMap::from([("TMP-9".to_string(), ("x".to_string(), "y".to_string()))])
        )
        .expect_err("falta"),
        status::Error::Cambio
    );
    // STATUS-NO-PISA: a 5-column table has no Updated cell to touch.
    let cinco = "| Ticket | Fase | Título | Estado | Depende de |\n|---|---|---|---|---|\n| P-1 | 3 | algo | reported | P-0 |\n";
    assert_eq!(
        status::escribir_celdas(
            cinco,
            &BTreeMap::from([(
                "P-1".to_string(),
                ("closed (auto: m) 2026-11-26".to_string(), "2026-11-26".to_string())
            )])
        )
        .expect("ok"),
        "| Ticket | Fase | Título | Estado | Depende de |\n|---|---|---|---|---|\n| P-1 | 3 | algo | closed (auto: m) 2026-11-26 | P-0 |\n"
    );
}

#[test]
fn escribir_columna_conserva_el_relleno() {
    let antes = tablero();
    assert_eq!(
        status::escribir_columna(&antes, "TMP-1", 2, "DEP-B").expect("ok"),
        antes.replacen(
            "| TMP-1 mapeo | solo lectura | — |",
            "| TMP-1 mapeo | solo lectura | DEP-B |",
            1
        )
    );
    assert_eq!(
        status::escribir_columna(&antes, "TMP-2", 1, "PM-rust").expect("ok"),
        antes.replacen("| TMP-2 otro | PM-x |", "| TMP-2 otro | PM-rust |", 1)
    );
    assert_eq!(
        status::escribir_columna(&antes, "TMP-9", 1, "x").expect_err("falta"),
        status::Error::Cambio
    );
    // Odd padding survives the column write (DEPENDE regression #987).
    let rara =
        "|  DEP-B  b  |  PM-otro  |  —  |  pending 2026-11-26  |  —  |  x  |  2026-11-26  |\n";
    let escrita = status::escribir_columna(rara, "DEP-B", 2, "DEP-C").expect("ok");
    assert!(
        escrita.starts_with("|  DEP-B  b  |  PM-otro  |  DEP-C  |"),
        "{escrita}"
    );
}

// --- deps / pm / alta ---

#[test]
fn deps_tabla_paridad() {
    let casos: &[(&str, Result<Vec<&str>, &str>)] = &[
        ("A,B", Err("T-1: «A» no es un ID de ticket válido")),
        ("—", Ok(vec![])),
        ("-", Ok(vec![])),
        ("", Ok(vec![])),
        ("DEP-A,DEP-A,DEP-B", Ok(vec!["DEP-A", "DEP-B"])),
        ("DEP-A,DEP-B", Ok(vec!["DEP-A", "DEP-B"])),
        ("abc", Err("T-1: «abc» no es un ID de ticket válido")),
        (
            "DEP-A,DEP-FANTASMA-mal?",
            Err("T-1: «DEP-FANTASMA-mal?» no es un ID de ticket válido"),
        ),
        ("DEP-A,DEP-A", Ok(vec!["DEP-A"])),
    ];
    for (deps, esperado) in casos {
        let real: Result<Vec<String>, String> =
            status::deps_de_argumento("T-1", deps).map_err(|e| e.to_string());
        let esperado: Result<Vec<String>, String> = esperado
            .clone()
            .map(|v| v.iter().map(|s| (*s).to_string()).collect())
            .map_err(str::to_string);
        assert_eq!(real, esperado, "deps {deps:?}");
    }
    assert_eq!(
        status::deps_de_argumento("T-1", "DEP-B,T-1").expect_err("ciclo"),
        status::Error::Rechazo("T-1: ciclo directo: no puede depender de sí mismo".to_string())
    );
}

#[test]
fn validar_pm_y_fila_alta() {
    assert_eq!(
        status::validar_pm("T-1", "rust").expect_err("mal pm"),
        status::Error::Rechazo("T-1: PM inválido 'rust' (se espera PM-<nombre>)".to_string())
    );
    status::validar_pm("T-1", "PM-rust").expect("ok");
    assert_eq!(
        status::fila_alta(
            "ALTA-1",
            "Mapeo de filas",
            "PM-tests",
            "—",
            Some("2026-11-25"),
            "2026-11-25",
            "epic-x/tickets/ALTA-1.md"
        )
        .expect("ok"),
        "| ALTA-1 Mapeo de filas | PM-tests | — | pending 2026-11-25 | — | epic-x/tickets/ALTA-1.md | 2026-11-25 |"
    );
    assert_eq!(
        status::fila_alta("ALTA-5", "A | B", "PM-t", "—", Some("2026-11-25"), "x", "r")
            .expect_err("pipe"),
        status::Error::Rechazo(
            "ALTA-5: el título tiene un | sin escapar; escríbelo como \\|".to_string()
        )
    );
    assert_eq!(
        status::fila_alta("ALTA-5", "t", "PM-t", "—", Some("x"), "x", "r").expect("escapado ok"),
        status::fila_alta("ALTA-5", "t", "PM-t", "—", Some("x"), "x", "r").expect("idempotente")
    );
}

// --- decidir (marcar / reactivar) ---

fn celdas_de(fila_estado: &str) -> Vec<String> {
    vec![
        "TMP-1 t".to_string(),
        "pm".to_string(),
        "—".to_string(),
        fila_estado.to_string(),
        "—".to_string(),
        "—".to_string(),
        "2026-11-01".to_string(),
    ]
}

#[test]
fn decidir_paridad() {
    let d = status::decidir(
        "T-1",
        &celdas_de("pending 2026-11-25"),
        "deferred",
        Some("lo pide el PO"),
        Some("2026-11-29"),
        "2026-11-29 10:00:00 -0300",
        "marcar",
    )
    .expect("ok");
    assert_eq!(d.texto, "deferred 2026-11-29 (lo pide el PO)");
    assert_eq!(d.actualizado, "2026-11-29");
    assert_eq!(d.anterior, "pending");

    // Dropped keeps the owner's citation inside the parens.
    let d = status::decidir(
        "T-1",
        &celdas_de("pending 2026-11-25 [decisión-dueño] M-5"),
        "dropped",
        Some("ya cubierto"),
        Some("2026-11-17"),
        "2026-11-17 10:00:00 -0300",
        "marcar",
    )
    .expect("ok");
    assert_eq!(
        d.texto,
        "dropped 2026-11-17 (ya cubierto [decisión-dueño] M-5)"
    );

    // Reactivar writes the derived state with the reason.
    let d = status::decidir(
        "T-1",
        &celdas_de("deferred 2026-11-28 (espera X)"),
        "pending",
        Some("reactivado: GATE-SIMPLE cerrado"),
        Some("2026-11-29"),
        "2026-11-29 10:00:00 -0300",
        "reactivar",
    )
    .expect("ok");
    assert_eq!(
        d.texto,
        "pending 2026-11-29 (reactivado: GATE-SIMPLE cerrado)"
    );

    // Reactivar only leaves deferred.
    assert_eq!(
        status::decidir(
            "T-1",
            &celdas_de("pending 2026-11-25"),
            "pending",
            Some("reactivado: x"),
            Some("2026-11-29"),
            "2026-11-29 10:00:00 -0300",
            "reactivar"
        )
        .expect_err("no sale de pending"),
        status::Error::Rechazo(
            "T-1: reactivar solo sale de deferred (la fila está en «pending»)".to_string()
        )
    );
    // Reactivar from returned is rejected the same way.
    assert_eq!(
        status::decidir(
            "T-1",
            &celdas_de("returned 2026-11-25 (revisión devuelta)"),
            "pending",
            Some("reactivado: x"),
            Some("2026-11-29"),
            "2026-11-29 10:00:00 -0300",
            "reactivar"
        )
        .expect_err("no sale de returned"),
        status::Error::Rechazo(
            "T-1: reactivar solo sale de deferred (la fila está en «returned»)".to_string()
        )
    );
    // A dropped row is final: no hand decision rewrites it.
    assert_eq!(
        status::decidir(
            "T-1",
            &celdas_de("dropped 2026-11-25 (lo cubre OTRO)"),
            "deferred",
            Some("otra vez"),
            Some("2026-11-29"),
            "2026-11-29 10:00:00 -0300",
            "marcar"
        )
        .expect_err("dropped es final"),
        status::Error::Rechazo(
            "T-1: dropped es final (los derivados se recalculan, no se escriben)".to_string()
        )
    );
    // A row outside the flow is not moved by hand.
    assert_eq!(
        status::decidir(
            "T-1",
            &celdas_de("done 2026-11-17"),
            "deferred",
            None,
            Some("2026-11-29"),
            "2026-11-29 10:00:00 -0300",
            "marcar"
        )
        .expect_err("fuera del flujo"),
        status::Error::Rechazo(
            "T-1: la fila dice «done 2026-11-17», fuera del flujo; corrígela a mano a uno de: in progress, reported, deferred, returned, pending, dropped, closed".to_string()
        )
    );
    // Without a note the manual cell is bare: no trailing parens.
    let d = status::decidir(
        "T-1",
        &celdas_de("pending 2026-11-23"),
        "deferred",
        None,
        Some("2026-11-24"),
        "2026-11-24 10:00:00 -0300",
        "marcar",
    )
    .expect("ok");
    assert_eq!(d.texto, "deferred 2026-11-24");
    assert_eq!(d.actualizado, "2026-11-24");
    assert_eq!(d.anterior, "pending");
    // A `decisiones/` citation from the row survives the hand decision.
    let d = status::decidir(
        "T-1",
        &celdas_de("pending 2026-11-23 (ver decisiones/plan-x.md)"),
        "deferred",
        None,
        Some("2026-11-24"),
        "2026-11-24 10:00:00 -0300",
        "marcar",
    )
    .expect("ok");
    assert_eq!(d.texto, "deferred 2026-11-24 (decisiones/plan-x.md)");
    // M-1 in the row and M-10 in the note are different citations: both stay.
    let d = status::decidir(
        "T-1",
        &celdas_de("pending 2026-11-23 ([decisión-dueño] M-1)"),
        "deferred",
        Some("[decisión-dueño] M-10"),
        Some("2026-11-24"),
        "2026-11-24 10:00:00 -0300",
        "marcar",
    )
    .expect("ok");
    assert_eq!(
        d.texto,
        "deferred 2026-11-24 ([decisión-dueño] M-10 [decisión-dueño] M-1)"
    );
    // A citation repeated in the note is not duplicated (CIT-DUP parity).
    let d = status::decidir(
        "T-1",
        &celdas_de("pending 2026-11-23 ([decisión-dueño] M-7)"),
        "deferred",
        Some("[decisión-dueño] M-7 avanza"),
        Some("2026-11-24"),
        "2026-11-24 10:00:00 -0300",
        "marcar",
    )
    .expect("ok");
    assert_eq!(d.texto, "deferred 2026-11-24 ([decisión-dueño] M-7 avanza)");
}

#[test]
fn validar_marcar_paridad() {
    for derivado in status::DERIVADOS {
        assert_eq!(
            status::validar_marcar("TMP-1", derivado, None).expect_err("derivado"),
            status::Error::Rechazo(format!(
                "TMP-1: {derivado} se deriva de los recibos y de main; no se escribe a mano"
            ))
        );
    }
    assert_eq!(
        status::validar_marcar("TMP-1", "done", None).expect_err("vocabulario"),
        status::Error::Rechazo(
            "«done» no es un estado a mano; usa uno de: deferred, dropped, returned (pending, in progress, reported, closed se derivan)".to_string()
        )
    );
    assert_eq!(
        status::validar_marcar("TMP-1", "dropped", Some("  ")).expect_err("sin nota"),
        status::Error::Rechazo("TMP-1: dropped exige --nota con el porqué".to_string())
    );
}

// --- candidatas / revisar ---

#[test]
fn candidatas_respeta_cabecera_y_raras() {
    let contenido = format!(
        "{CABECERA}| T-1 t | pm | — | pending | — | — | 2026-11-01 |\n| T-2 t | pm | — | pending | — | — | 2026-11-01 |\n"
    );
    let got = status::candidatas(&contenido);
    assert_eq!(
        got.iter().map(|c| c.ticket.as_str()).collect::<Vec<_>>(),
        vec!["T-1", "T-2"]
    );
    // Another column layout without a state header: no row qualifies.
    let rara = "| ticket | lane | state | depende | report | updated |\n|---|---|---|---|---|---|\n| Q-1 algo | RET | reported | Q-0 | r | 2026-10-28 |\n";
    assert!(status::candidatas(rara).is_empty());
}

#[test]
fn revisar_paridad() {
    let contenido = format!(
        "{CABECERA}| T-1 t | pm | — | done 2026-11-17 | — | — | 2026-11-01 |\n| T-2 t | pm | — | pending 2026-11-17 | — | — | 2026-11-01 |\n"
    );
    assert_eq!(
        status::revisar("g/epic-x/STATUS.md", &contenido),
        vec!["g/epic-x/STATUS.md:3: T-1 t: la fila dice «done 2026-11-17», fuera del flujo (usa uno de: in progress, reported, deferred, returned, pending, dropped, closed)"]
    );
}

// --- derivar ---

fn hechos(celda: &str, entregas: Vec<status::Entrega>, hay_vivos: bool) -> status::Hechos {
    status::Hechos {
        celda: celda.to_string(),
        entregas,
        hay_vivos,
        trailer_cerrado: Some(false),
        pr_cerrado: Some(false),
        ..status::Hechos::default()
    }
}

fn deriva(ticket: &str, hechos: &status::Hechos) -> String {
    let r = status::derivar(ticket, hechos);
    assert!(!r.falta_cierre, "hechos completos en el test");
    r.derivado.expect("derivado")
}

fn entrega(en_main: bool, pr: bool) -> status::Entrega {
    status::Entrega {
        en_main,
        tiene_pr: pr,
        revision_veredicto: None,
        revision_commit: None,
        commit: Some("a".repeat(40)),
    }
}

#[test]
fn derivar_matriz() {
    // Manual states stand.
    assert_eq!(
        deriva("T", &hechos("deferred (x)", vec![], false)),
        "deferred"
    );
    assert_eq!(
        deriva("T", &hechos("dropped (x)", vec![], false)),
        "dropped"
    );
    // Manual states stand even with an integrated delivery (T-8/T-9 parity).
    assert_eq!(
        deriva(
            "T-8",
            &hechos("deferred (espera dueño)", vec![entrega(true, false)], false)
        ),
        "deferred"
    );
    assert_eq!(
        deriva(
            "T-9",
            &hechos(
                "dropped 2026-11-25 (lo cubre OTRO)",
                vec![entrega(true, false)],
                false
            )
        ),
        "dropped"
    );
    // A live launch wins over any delivery.
    assert_eq!(
        deriva("T", &hechos("pending", vec![entrega(true, false)], true)),
        "in progress"
    );
    // Open PR without main: reported; without PR: in progress.
    assert_eq!(
        deriva("T", &hechos("pending", vec![entrega(false, true)], false)),
        "reported"
    );
    assert_eq!(
        deriva("T", &hechos("pending", vec![entrega(false, false)], false)),
        "in progress"
    );
    // Integrated delivery closes a ticket with no declared parts.
    assert_eq!(
        deriva("T", &hechos("pending", vec![entrega(true, false)], false)),
        "closed"
    );
    // Trailer or recorded close closes without receipts.
    for (trailer, pr) in [(true, false), (false, true)] {
        let mut h = hechos("pending", vec![], false);
        h.trailer_cerrado = Some(trailer);
        h.pr_cerrado = Some(pr);
        assert_eq!(deriva("T", &h), "closed");
    }
    // The forge facts gate the trailer branch: without them there is no call.
    let h = status::Hechos {
        celda: "pending".to_string(),
        ..status::Hechos::default()
    };
    let r = status::derivar("T", &h);
    assert!(r.falta_cierre);
    assert_eq!(r.derivado, None);
    assert_eq!(r.escrito.as_deref(), Some("pending"));
    // Migration grace: a written closed/reported without receipts stands.
    assert_eq!(deriva("T", &hechos("closed", vec![], false)), "closed");
    assert_eq!(deriva("T", &hechos("reported", vec![], false)), "reported");
    // …but a written in progress without life falls back to pending.
    assert_eq!(
        deriva("T", &hechos("in progress", vec![], false)),
        "pending"
    );
    // Nothing anywhere: pending.
    assert_eq!(deriva("T", &hechos("pending", vec![], false)), "pending");
}

#[test]
fn derivar_returned_y_su_caducidad() {
    let devuelta = || status::Entrega {
        en_main: false,
        tiene_pr: true,
        revision_veredicto: Some("devuelve".to_string()),
        revision_commit: Some("a".repeat(40)),
        commit: Some("a".repeat(40)),
    };
    // Current `devuelve` review on the delivered commit: returned.
    let h = hechos("pending", vec![devuelta()], false);
    assert_eq!(deriva("R-1", &h), "returned");
    // Integrated delivery beats the review.
    let mut h = hechos("pending", vec![devuelta()], false);
    h.entregas[0].en_main = true;
    assert_eq!(deriva("R-5", &h), "closed");
    // The mark expires with a later launch or an integrated delivery.
    let h = status::Hechos {
        lanzamientos: vec![
            status::Lanzamiento {
                ticket: "T-3".to_string(),
                ts: "2026-11-26T10:00:00-03:00".to_string(),
            },
            status::Lanzamiento {
                ticket: "T-3".to_string(),
                ts: "2026-11-25T09:00:00-03:00".to_string(),
            },
        ],
        ..hechos("returned 2026-11-25", vec![entrega(false, false)], false)
    };
    assert_eq!(deriva("T-3", &h), "in progress");
    // Same mark with a registered PR on the later delivery: reported.
    let mut h = h.clone();
    h.entregas = vec![entrega(false, true)];
    assert_eq!(deriva("T-3", &h), "reported");
    let h = hechos("returned 2026-11-26", vec![devuelta()], false);
    assert!(!status::pedido_posterior(&h.celda, "T-3", &h.lanzamientos));
    assert_eq!(deriva("T-3", &h), "returned");
    // The mark sticks when the only launch predates it (same delivery, no review).
    let h = status::Hechos {
        lanzamientos: vec![status::Lanzamiento {
            ticket: "T-2".to_string(),
            ts: "2026-11-25T09:00:00-03:00".to_string(),
        }],
        ..hechos("returned 2026-11-26", vec![entrega(false, true)], false)
    };
    assert!(!status::pedido_posterior(&h.celda, "T-2", &h.lanzamientos));
    assert_eq!(deriva("T-2", &h), "returned");
    // No comparable date on the mark: an integrated delivery still wins.
    let h = status::Hechos {
        lanzamientos: vec![status::Lanzamiento {
            ticket: "T-5".to_string(),
            ts: "2026-11-25T09:00:00-03:00".to_string(),
        }],
        ..hechos("returned (espera dueño)", vec![entrega(true, false)], false)
    };
    assert!(!status::pedido_posterior(&h.celda, "T-5", &h.lanzamientos));
    assert_eq!(deriva("T-5", &h), "closed");
    // No comparable date and nothing in main: the mark stands.
    let h = status::Hechos {
        lanzamientos: vec![status::Lanzamiento {
            ticket: "T-6".to_string(),
            ts: "2026-11-27T09:00:00-03:00".to_string(),
        }],
        ..hechos(
            "returned (espera dueño)",
            vec![entrega(false, false)],
            false,
        )
    };
    assert!(!status::pedido_posterior(&h.celda, "T-6", &h.lanzamientos));
    assert_eq!(deriva("T-6", &h), "returned");
    // A bare returned mark with no delivery and no launch stands.
    let h = hechos("returned 2026-11-26", vec![], false);
    assert_eq!(deriva("T-7", &h), "returned");
    // An `ok` review is ignored: delivery without PR stays in progress.
    let h = hechos(
        "in progress 2026-11-28",
        vec![status::Entrega {
            revision_veredicto: Some("ok".to_string()),
            revision_commit: Some("a".repeat(40)),
            commit: Some("a".repeat(40)),
            ..entrega(false, false)
        }],
        false,
    );
    assert_eq!(deriva("R-3", &h), "in progress");
    // A `devuelve` review on another commit is ignored too.
    let h = hechos(
        "in progress 2026-11-28",
        vec![status::Entrega {
            revision_veredicto: Some("devuelve".to_string()),
            revision_commit: Some("0".repeat(40)),
            commit: Some("a".repeat(40)),
            ..entrega(false, false)
        }],
        false,
    );
    assert_eq!(deriva("R-4", &h), "in progress");
}

#[test]
fn siguiente_parte_ordena_las_entregas() {
    let declaradas = vec![
        ("p1".to_string(), vec![]),
        ("p2".to_string(), vec!["OTRO-CERRADO".to_string()]),
    ];
    assert_eq!(
        status::siguiente_parte(&declaradas, 0, true),
        (Some("p1".to_string()), true, Vec::<String>::new())
    );
    assert_eq!(
        status::siguiente_parte(&declaradas, 1, false),
        (
            Some("p2".to_string()),
            false,
            vec!["OTRO-CERRADO".to_string()]
        )
    );
    assert_eq!(
        status::siguiente_parte(&declaradas, 2, true),
        (None, true, Vec::<String>::new())
    );
    assert_eq!(
        status::siguiente_parte(&[], 0, true),
        (None, true, Vec::<String>::new())
    );
    // Same shape with no deps anywhere: the index still picks the next part.
    let lisas = vec![
        ("p1".to_string(), Vec::<String>::new()),
        ("p2".to_string(), Vec::<String>::new()),
    ];
    assert_eq!(
        status::siguiente_parte(&lisas, 1, false),
        (Some("p2".to_string()), false, Vec::<String>::new())
    );
}

// --- freno ---

fn lado(mensaje: &str, pasajero: bool) -> status::FalloLado {
    status::FalloLado {
        pasajero,
        mensaje: mensaje.to_string(),
    }
}

#[test]
fn veredicto_paridad() {
    let base = "ESTADO-SIN-RETROCESO: comparados=1 retrocedidos=0";
    assert_eq!(
        status::veredicto(Some(&lado("derivación falló con 1: main roto", false)), None, base, &[], ""),
        (
            "error".to_string(),
            "ESTADO-SIN-RETROCESO-ERROR (infraestructura): main no deriva: derivación falló con 1: main roto".to_string()
        )
    );
    assert_eq!(
        status::veredicto(
            None,
            Some(&lado("derivación falló con 1: SyntaxError", false)),
            base,
            &[],
            ""
        ),
        (
            "rojo".to_string(),
            "ESTADO-SIN-RETROCESO: el head no deriva: derivación falló con 1: SyntaxError"
                .to_string()
        )
    );
    assert_eq!(
        status::veredicto(
            Some(&lado("Command '['git', 'archive']' returned non-zero exit status 128.", true)),
            None,
            base,
            &[],
            ""
        ),
        (
            "error".to_string(),
            "ESTADO-SIN-RETROCESO: sin veredicto (main: Command '['git', 'archive']' returned non-zero exit status 128.)"
                .to_string()
        )
    );
    let nota_retro = "ESTADO-SIN-RETROCESO: comparados=1 retrocedidos=1 (T-1)";
    assert_eq!(
        status::veredicto(None, None, nota_retro, &["T-1".to_string()], ""),
        (
            "rojo".to_string(),
            format!("{nota_retro}: repite con --estado-ok del PO")
        )
    );
    assert_eq!(
        status::veredicto(None, None, nota_retro, &["T-1".to_string()], "PO"),
        ("ok".to_string(), nota_retro.to_string())
    );
    // Both sides fail: both causes are named.
    assert_eq!(
        status::veredicto(
            Some(&lado("CAUSA-MAIN", false)),
            Some(&lado("CAUSA-HEAD", false)),
            base,
            &[],
            ""
        ),
        (
            "error".to_string(),
            "ESTADO-SIN-RETROCESO-ERROR (infraestructura): main no deriva: CAUSA-MAIN; head tampoco: CAUSA-HEAD"
                .to_string()
        )
    );
}

#[test]
fn nota_revision_paridad() {
    assert_eq!(
        status::nota_revision(2, None, &[], ""),
        "ESTADO-SIN-RETROCESO: comparados=2 retrocedidos=0"
    );
    assert_eq!(
        status::nota_revision(
            3,
            Some("main no trae comando"),
            &["T-1".to_string(), "T-2".to_string()],
            "PO-ok"
        ),
        "ESTADO-SIN-RETROCESO: comparados=3 retrocedidos=2 omitido=main no trae comando (T-1, T-2) estado-ok=PO-ok"
    );
}

// --- pendientes ---

#[test]
fn pendientes_lineas_y_recorta() {
    assert_eq!(
        pendientes::lineas_oportunidades(&[], &[]),
        vec!["oportunidades: ninguna".to_string()]
    );
    assert_eq!(
        pendientes::lineas_oportunidades(
            &[
                ("lanzable: T-1 (epic-x, scripts/a.py). Comando: x".to_string(), "T-1".to_string()),
                (
                    "sin archivos declarados: T-2 (epic-x) no trae `## Files`, no es lanzable. Accion: y"
                        .to_string(),
                    "T-2".to_string()
                ),
            ],
            &[vec!["quieta-1".to_string(), "e".to_string(), "f".to_string()]]
        ),
        vec![
            "oportunidad: lanzable: T-1 (epic-x, scripts/a.py). Comando: x".to_string(),
            "oportunidad: sin archivos declarados: T-2 (epic-x) no trae `## Files`, no es lanzable. Accion: y"
                .to_string(),
            "oportunidad: quieta-1".to_string(),
        ]
    );
    assert_eq!(pendientes::recorta("a\nb\nc", 2048), "a\nb\nc");
    assert_eq!(pendientes::recorta("abc\ndef\nghi", 10), "… y 3 m");
}

#[test]
fn pendientes_recorta_no_pasa_de_2kb() {
    let largo = (0..200)
        .map(|i| format!("línea {i} con texto de relleno para gastar bytes áéí"))
        .collect::<Vec<_>>()
        .join("\n");
    let texto = format!("x\n{largo}");
    let cortado = pendientes::recorta(&texto, 2048);
    assert!(cortado.len() <= 2048, "{}", cortado.len());
    assert!(cortado.ends_with("`relay pendientes`"));
    assert!(cortado.starts_with("x\n"));
}

#[test]
fn pendientes_cola_gates_paridad() {
    assert_eq!(
        pendientes::cola_gates(&[], false, 0.0),
        vec!["cola-gates: sin gestión".to_string()]
    );
    assert_eq!(
        pendientes::cola_gates(&[], true, 0.0),
        vec!["cola-gates: vacia".to_string()]
    );
    let pedidos = vec![
        pendientes::PedidoCola {
            id: "G-2".to_string(),
            tipo: "merge".to_string(),
            clase: Some("bug".to_string()),
            quien: Some("PM-a".to_string()),
            estado: "corriendo".to_string(),
            encolado_ts: Some(1000.0),
            encolado: Some("ayer".to_string()),
            pr: Some(7),
            ticket: Some("T-1".to_string()),
            seq: Some(2),
        },
        pendientes::PedidoCola {
            id: "G-1".to_string(),
            tipo: "entrega".to_string(),
            quien: Some("PM-b".to_string()),
            estado: "encolado".to_string(),
            encolado_ts: Some(990.0),
            encolado: Some("ayer".to_string()),
            ticket: Some("T-2".to_string()),
            seq: Some(1),
            ..pendientes::PedidoCola::default()
        },
    ];
    assert_eq!(
        pendientes::cola_gates(&pedidos, true, 1_795_705_200.0),
        vec![
            "cola-gates: 1 en espera, 1 corriendo".to_string(),
            "  G-2 merge PR#7 T-1 bug PM-a: lugar 1 de 2, corriendo 1795704200 s (desde ayer)"
                .to_string(),
            "  G-1 entrega T-2 PM-b: lugar 2 de 2, encolado 1795704210 s (desde ayer)".to_string(),
        ]
    );
}

#[test]
fn pendientes_oportunidades_compone() {
    let lanz = vec![
        pendientes::Lanzable {
            ticket: "T-1".to_string(),
            pm: "PM-a".to_string(),
            motivo: None,
            linea: None,
            epic: "epic-x".to_string(),
            archivos: vec!["scripts/a.py".to_string()],
            orden_drop: String::new(),
        },
        pendientes::Lanzable {
            ticket: "T-9".to_string(),
            pm: String::new(),
            motivo: Some("cupo lleno".to_string()),
            ..pendientes::Lanzable::default()
        },
    ];
    let firmas = vec![
        pendientes::Firma {
            texto: "espera: PR #42 (T-1) registrado hace 30 min sin merge. Accion: x".to_string(),
            etiqueta: "PR #42".to_string(),
            pm: "PM-a".to_string(),
            objeto: "repo#42".to_string(),
            head: "abc".to_string(),
            omitir: true, // already sent: skipped
        },
        pendientes::Firma {
            texto: "devuelta, esperando corrección".to_string(),
            etiqueta: "PR #43".to_string(),
            objeto: "repo#43".to_string(),
            ..pendientes::Firma::default()
        },
    ];
    let vigilados = vec![pendientes::Vigilado {
        ticket: "T-7".to_string(),
        epic: "epic-x".to_string(),
        hash_actual: "h".to_string(),
        hash_reg: "h".to_string(),
        previo_po: true,
        previo_tecnico: true,
        quieto: 61.4,
        asistente: "PO".to_string(),
    }];
    let trabas = vec![pendientes::Traba {
        ticket: "T-1".to_string(),
        epic: "epic-x".to_string(),
        dep: "D-1".to_string(),
        estados_dep: vec!["closed".to_string()],
        en_tablero: true,
        cerrada: false,
        resto_deps: vec![],
        gestion: "g".to_string(),
        orden_drop: "drop-cmd".to_string(),
    }];
    let got = pendientes::oportunidades("/r", &lanz, &firmas, &vigilados, &trabas);
    assert_eq!(got.items.len(), 4, "{got:?}");
    assert!(got.items[0].0.starts_with("lanzable: T-1 (epic-x, scripts/a.py). Comando: python3 scripts/relay.py inbox lanzar /r --pm PM-a --ticket T-1"));
    assert_eq!(got.rutas[0].categoria, "lanzable");
    assert!(got.items[1].0.starts_with("devuelta, esperando"));
    assert_eq!(got.rutas[1].categoria, "devuelta");
    assert!(got.items[2]
        .0
        .contains("plazo vencido: T-7 (epic-x) quieto hace 61 min"));
    // No traba: the dep states are terminal, so T-1's wait is reported.
    assert!(got
        .items
        .iter()
        .any(|(t, _)| t.starts_with("traba: T-1 (epic-x) espera a D-1 (closed)")));
}

#[test]
fn pendientes_corte_y_plan() {
    assert_eq!(
        pendientes::corte(Some("2026-11-20 10:00 -0300"), "2026-11-26"),
        "2026-11-20 10:00 -0300"
    );
    assert_eq!(
        pendientes::corte(Some("basura"), "2026-11-26"),
        "2026-11-26"
    );
    assert_eq!(pendientes::corte(None, "2026-11-26"), "2026-11-26");
    assert_eq!(
        pendientes::linea_plan("decisiones/p.md", 1, 3, Some("T-2"), "pending"),
        "plan decisiones/p.md: 1/3 en main; sigue T-2 (pending)"
    );
    assert_eq!(
        pendientes::linea_plan("decisiones/p.md", 3, 3, None, ""),
        "plan decisiones/p.md: 3/3 en main; archívalo"
    );
}

// --- snapshot: the regenerated STATUS (criterion 1) ---

#[test]
fn snapshot_status_regenerado() {
    // Fixture: one row per derived state; the bridge gathers the same facts.
    let contenido = format!(
        "{CABECERA}\
         | T-1 t | pm | — | in progress | — | — | 2026-11-26 |\n\
         | T-2 t | pm | — | pending | — | — | 2026-11-26 |\n"
    );
    // Only T-1 differs (`closed` over `in progress`); T-2 stays as written.
    let mut planes = BTreeMap::new();
    let texto = status::texto_auto(
        "closed",
        status::motivo_base("closed").expect("motivo"),
        "2026-11-26",
        "in progress",
    )
    .expect("texto");
    planes.insert(
        "T-1".to_string(),
        (texto, "2026-11-26 12:00:00 -0300".to_string()),
    );
    assert_eq!(
        status::candidatas(&contenido)
            .iter()
            .map(|c| c.ticket.as_str())
            .collect::<Vec<_>>(),
        vec!["T-1", "T-2"]
    );
    let regenerado = status::escribir_celdas(&contenido, &planes).expect("ok");
    insta::assert_snapshot!(regenerado);
}

#[test]
fn guardar_con_antes_viejo_da_cambio() {
    // Replacement: test_status_reactivar.py::test_reactivar_relectura_atomica_rechaza_cambio
    // + test_status_depende.py::test_sin_fila_o_cambio_concurrente_fallan_sin_commitear
    // (la relectura bajo candado detecta que otro movió el STATUS).
    use relay_board::archivo;
    let dir = std::env::temp_dir().join(format!("relay-guardar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ruta = dir.join("STATUS.md");
    std::fs::write(&ruta, "a\n").unwrap();
    let antes = std::fs::read_to_string(&ruta).unwrap();
    std::fs::write(&ruta, "b\n").unwrap();
    let r = archivo::guardar(&ruta, &antes, &["c".to_string()]);
    assert!(
        matches!(r, Err(relay_board::status::Error::Cambio)),
        "fue: {r:?}"
    );
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "b\n");
    let _ = std::fs::remove_dir_all(&dir);
}
