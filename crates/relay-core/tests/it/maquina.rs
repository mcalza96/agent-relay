#![allow(clippy::expect_used)]
//! Contract table of the order machine, derived from `aplicar`.
//!
//! `maquina::is_allowed` must agree with `transicion::aplicar` on the full
//! matrix (15 states x 17 events x gate green/red = 510 pairs): the probe
//! order built here is independent from the one inside `maquina`, so a
//! mismatch means the probe lost a valid pair (or admits an invalid one).
//! The allowed-pair counts (74 green, 73 red) pin the known contract, and
//! the reachability tests pin it further: every state is reachable from
//! `Alta`, and every non-terminal state reaches a terminal
//! (`Cerrado`/`Descartado`).

use relay_core::maquina;
use relay_core::{
    Actor, ApprovalSource, ArbolId, Estado, Evento, Instante, Intento, IntentoId, NumeroPr, Pedido,
    PedidoId, SesionId, Sha, Ticket,
};

fn pedido_id() -> PedidoId {
    PedidoId::nuevo("P-A").expect("fixed")
}

fn intento_id() -> IntentoId {
    IntentoId::nuevo("I-1").expect("fixed")
}

fn actor() -> Actor {
    Actor::nuevo("pm").expect("fixed")
}

fn at() -> Instante {
    Instante::nuevo("2026-12-02T12:00:00Z").expect("fixed")
}

fn sha() -> Sha {
    Sha::nuevo("ab12cd34").expect("fixed")
}

fn pr() -> NumeroPr {
    NumeroPr::nuevo(7).expect("fixed")
}

fn all_states() -> Vec<Estado> {
    vec![
        Estado::Alta,
        Estado::Encolado,
        Estado::Trabajando,
        Estado::Entregado,
        Estado::EnRevision,
        Estado::PrAbierta {
            pr: Some(pr()),
            head: Some(sha()),
        },
        Estado::Approved { head: Some(sha()) },
        Estado::EnColaMerge,
        Estado::Mergeado,
        Estado::Cerrado,
        Estado::Detenido,
        Estado::Caido,
        Estado::Devuelto,
        Estado::Escalated {
            class: relay_core::EscalationClass::ReviewersDisagree,
        },
        Estado::Descartado,
    ]
}

fn all_events(verde: bool) -> Vec<Evento> {
    let (p, a, t) = (pedido_id(), actor(), at());
    vec![
        Evento::Lanzado {
            pedido: p.clone(),
            intento: intento_id(),
            base: sha(),
            rama: "dev/a".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Arrancado {
            pedido: p.clone(),
            intento: intento_id(),
            sesion: relay_core::SesionId::nuevo("ses_1").expect("fixed"),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Entregado {
            pedido: p.clone(),
            intento: intento_id(),
            head: sha(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::ARevision {
            pedido: p.clone(),
            arbol: ArbolId::nuevo("beef0102").expect("fixed"),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::PrAbierta {
            pedido: p.clone(),
            pr: pr(),
            head: sha(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Approved {
            pedido: p.clone(),
            head: sha(),
            source: ApprovalSource::Pm,
            actor: a.clone(),
            en: t.clone(),
            harness: None,
            sesion: None,
            nota: None,
            sin_revisores: None,
        },
        Evento::EncoladaMerge {
            pedido: p.clone(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Mergeada {
            pedido: p.clone(),
            actor: a.clone(),
            en: t.clone(),
            nota: None,
        },
        Evento::Cerrado {
            pedido: p.clone(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Detenido {
            pedido: p.clone(),
            motivo: "alto".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Caido {
            pedido: p.clone(),
            intento: intento_id(),
            motivo: "boom".to_string(),
            actor: a.clone(),
            en: t.clone(),
            causa: None,
        },
        Evento::Devuelto {
            pedido: p.clone(),
            motivo: "revisa".to_string(),
            actor: a.clone(),
            en: t.clone(),
            cause: None,
        },
        Evento::Descartado {
            pedido: p.clone(),
            motivo: "fuera".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Reintentado {
            pedido: p.clone(),
            intento: IntentoId::nuevo("I-2").expect("fixed"),
            base: sha(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::CierreHistorico {
            pedido: p.clone(),
            estado: Estado::Devuelto,
            motivo: "cierre".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::GateTerminado {
            pedido: p.clone(),
            head: sha(),
            verde,
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Escalated {
            pedido: p,
            class: relay_core::EscalationClass::ReviewersDisagree,
            detail: "lentes en desacuerdo".to_string(),
            actor: a,
            en: t,
        },
    ]
}

/// Probe order in `state`, built independently from the one inside
/// `maquina`: instead of synthesising a probe, replay the canonical event
/// path from `Alta` so the order is one `aplicar` really produces. The
/// fixtures share ids on purpose (`I-1` everywhere, PR 7, one `head`), so
/// every state-valid pair finds the attempt/PR/head it needs; the
/// `Reintentado` fixture carries a fresh `I-2` because a retry always
/// brings a new attempt.
fn probe(state: &Estado, _event: &Evento) -> Pedido {
    fn ev(i: usize) -> Evento {
        all_events(false)[i].clone()
    }
    fn go(pedido: &Pedido, i: usize) -> Pedido {
        relay_core::aplicar(pedido, &ev(i))
            .expect("canonical path")
            .nuevo_pedido()
            .clone()
    }
    fn fresh() -> Pedido {
        Pedido::nuevo(
            pedido_id(),
            Ticket::nuevo("T-A").expect("fixed"),
            "dev/a".to_string(),
        )
    }
    let encolado = go(&fresh(), 0);
    let trabajando = go(&encolado, 1);
    let entregado = go(&trabajando, 2);
    let en_revision = go(&entregado, 3);
    let p_abierta = go(&en_revision, 4);
    let firmada = go(&p_abierta, 5);
    let en_cola_merge = go(&firmada, 6);
    let mergeado = go(&en_cola_merge, 7);
    match state {
        Estado::Alta => fresh(),
        Estado::Encolado => encolado,
        Estado::Trabajando => trabajando,
        Estado::Entregado => entregado,
        Estado::EnRevision => en_revision,
        Estado::PrAbierta { .. } => p_abierta,
        Estado::Approved { .. } => firmada,
        Estado::EnColaMerge => en_cola_merge,
        Estado::Mergeado => mergeado,
        Estado::Cerrado => go(&mergeado, 8),
        Estado::Detenido => go(&encolado, 9),
        Estado::Caido => go(&encolado, 10),
        Estado::Devuelto => go(&entregado, 11),
        Estado::Escalated { .. } => go(&p_abierta, 16),
        Estado::Descartado => go(&fresh(), 12),
    }
}

/// Successor states of `state`: where `aplicar` lands for each event that
/// the probe accepts (both gate verdicts).
fn successors(state: &Estado) -> Vec<Estado> {
    let mut out = vec![];
    for verde in [false, true] {
        for event in all_events(verde) {
            if let Ok(done) = relay_core::aplicar(&probe(state, &event), &event) {
                let next = done.nuevo_pedido().estado().clone();
                if !out.contains(&next) {
                    out.push(next);
                }
            }
        }
    }
    out
}

#[test]
fn is_allowed_matches_aplicar_on_the_full_matrix() {
    let states = all_states();
    assert_eq!(states.len(), 15, "one fixture per state");
    let mut pairs = 0;
    for verde in [false, true] {
        let events = all_events(verde);
        assert_eq!(events.len(), 17, "one fixture per event");
        let mut allowed = 0;
        for state in &states {
            for event in &events {
                pairs += 1;
                let expected = relay_core::aplicar(&probe(state, event), event).is_ok();
                assert_eq!(
                    maquina::is_allowed(state, event),
                    expected,
                    "divergence at {} + {} (gate verde={verde})",
                    maquina::state_name(state),
                    maquina::event_name(event),
                );
                allowed += usize::from(expected);
            }
        }
        // Known contract: green gate opens Mergeado, red does not; the rest
        // of the table is identical. DEVUELVE-CANCELA-MERGE adds the
        // `Devuelto` → `Mergeada` repair to both; RECONCILE-NO-REVIVE adds
        // the `CierreHistorico` column; MERGE-REENCOLAR-MISMO-HEAD adds the
        // `Devuelto` → `EncoladaMerge` requeue to both;
        // REUBICAR-TRAS-ROJO-MERGE adds `Devuelto` → `PrAbierta` to both;
        // EVENTO-APROBADA adds the pre-PR `Approved` in `Entregado` and
        // `EnRevision` to both.
        assert_eq!(allowed, if verde { 74 } else { 73 }, "gate verde={verde}");
    }
    assert_eq!(pairs, 510, "15 states x 17 events x green/red");
}

#[test]
fn every_state_is_reachable_from_alta() {
    let mut seen = vec![Estado::Alta];
    let mut queue = vec![Estado::Alta];
    while let Some(state) = queue.pop() {
        for next in successors(&state) {
            if !seen.contains(&next) {
                queue.push(next.clone());
                seen.push(next);
            }
        }
    }
    for state in all_states() {
        assert!(
            seen.contains(&state),
            "unreachable from Alta: {}",
            maquina::state_name(&state)
        );
    }
}

// MERGE-REENCOLAR-MISMO-HEAD: un `Devuelto` reencola el mismo head
// (`EncoladaMerge` → `EnColaMerge`); la revisión sigue sin vía de vuelta
// (`Devuelto` en `Devuelto` se rechaza) y la firma no revive (`Firmada`
// en `Devuelto` se rechaza: el head ya está firmado).
#[test]
fn devuelto_reencola_el_mismo_head_y_nada_mas() {
    let devuelto = probe(&Estado::Devuelto, &all_events(false)[6]);
    let reencolada = all_events(false)[6].clone();
    let hecho = relay_core::aplicar(&devuelto, &reencolada).expect("reencola");
    assert_eq!(hecho.nuevo_pedido().estado(), &Estado::EnColaMerge);
    assert!(maquina::is_allowed(&Estado::Devuelto, &reencolada));

    let devuelve = all_events(false)[11].clone();
    assert!(
        relay_core::aplicar(&devuelto, &devuelve).is_err(),
        "revisar devuelve sigue devolviendo como hoy: sin vía de vuelta"
    );
    let firma = all_events(false)[5].clone();
    assert!(
        relay_core::aplicar(&devuelto, &firma).is_err(),
        "sin firma nueva sobre un Devuelto"
    );
}

/// The delivery gate's red returns a first delivery, still `Trabajando`; a
/// review never returns an attempt that has not delivered.
#[test]
fn only_the_gate_red_returns_a_working_attempt() {
    use relay_core::evento::ReturnCause;
    let con = |causa: Option<ReturnCause>| {
        let mut e = all_events(false)[11].clone();
        if let Evento::Devuelto { cause, .. } = &mut e {
            *cause = causa;
        }
        relay_core::aplicar(&probe(&Estado::Trabajando, &e), &e)
            .map(|t| t.nuevo_pedido().estado().clone())
    };
    assert_eq!(con(Some(ReturnCause::MergeRed)), Ok(Estado::Devuelto));
    for causa in [
        None,
        Some(ReturnCause::Review),
        Some(ReturnCause::Supervisor),
        Some(ReturnCause::Conflict),
    ] {
        assert!(con(causa).is_err(), "{causa:?}");
    }
}

// REUBICAR-TRAS-ROJO-MERGE: un `Devuelto` reabre la misma PR con un head
// nuevo (`PrAbierta`); la firma del head viejo no vuelve.
#[test]
fn devuelto_reabre_la_pr_con_head_nuevo() {
    let abrir = all_events(false)
        .into_iter()
        .find(|e| matches!(e, Evento::PrAbierta { .. }))
        .expect("PrAbierta en el catálogo");
    let devuelto = probe(&Estado::Devuelto, &abrir);
    let hecho = relay_core::aplicar(&devuelto, &abrir).expect("reabre la PR");
    assert!(matches!(
        hecho.nuevo_pedido().estado(),
        Estado::PrAbierta { .. }
    ));
    assert!(maquina::is_allowed(&Estado::Devuelto, &abrir));
}

#[test]
fn caido_entregado_por_gate_verde_llega_a_entregado() {
    let entregado = all_events(false)
        .into_iter()
        .find(|e| matches!(e, Evento::Entregado { .. }))
        .expect("Entregado en el catálogo");
    let caido = probe(&Estado::Caido, &entregado);
    let hecho = relay_core::aplicar(&caido, &entregado).expect("vuelve a Entregado");
    assert!(matches!(hecho.nuevo_pedido().estado(), Estado::Entregado));
    assert!(maquina::is_allowed(&Estado::Caido, &entregado));
}

/// `Pedido::agregar_intento` conserva el orden de nacimiento, la base fijada
/// por cada intento y la sesión atada al arrancar (I1).
#[test]
fn agregar_intento_conserva_orden_y_base() {
    let mut pedido = Pedido::nuevo(
        pedido_id(),
        Ticket::nuevo("T-INT").expect("fixed"),
        "dev/int".to_string(),
    );
    let primera_base = Sha::nuevo("ab12cd34").expect("fixed");
    let segunda_base = Sha::nuevo("cd34ef56").expect("fixed");
    let sesion = SesionId::nuevo("s-1").expect("fixed");
    pedido.agregar_intento(Intento::nuevo(intento_id(), primera_base.clone(), None));
    pedido.agregar_intento(Intento::nuevo(
        IntentoId::nuevo("I-2").expect("fixed"),
        segunda_base.clone(),
        Some(sesion.clone()),
    ));

    let intentos = pedido.intentos();
    assert_eq!(
        intentos.iter().map(|i| i.id().as_str()).collect::<Vec<_>>(),
        ["I-1", "I-2"],
        "el orden de nacimiento se conserva"
    );
    assert_eq!(intentos[0].base(), &primera_base, "la base no se hereda");
    assert_eq!(intentos[1].base(), &segunda_base);
    assert_eq!(intentos[0].sesion(), None, "anunciado aún sin sesión");
    assert_eq!(intentos[1].sesion(), Some(&sesion), "la sesión queda atada");
}

#[test]
fn every_open_state_reaches_a_terminal() {
    let terminal = [Estado::Cerrado, Estado::Descartado];
    for start in all_states() {
        if terminal.contains(&start) {
            continue;
        }
        let mut seen = vec![start.clone()];
        let mut queue = vec![start.clone()];
        let mut reaches_terminal = false;
        while let Some(state) = queue.pop() {
            for next in successors(&state) {
                if terminal.contains(&next) {
                    reaches_terminal = true;
                    break;
                }
                if !seen.contains(&next) {
                    queue.push(next.clone());
                    seen.push(next);
                }
            }
        }
        assert!(
            reaches_terminal,
            "no path to Cerrado/Descartado from {}",
            maquina::state_name(&start)
        );
    }
}

// `docs/MAQUINA.md` is byte-identical to what `relay maquina` generates.
//
// The contract table lives in `relay_core::maquina` only; the committed doc
// is a rendering of it. These tests pin the gate criterion: the file the
// repo carries must match `render_doc` exactly, cover every state and event,
// and carry the writer rule. A new state or event fails here until the
// catalog in `maquina.rs` covers it.

fn all_state_names() -> Vec<&'static str> {
    vec![
        "Alta",
        "Encolado",
        "Trabajando",
        "Entregado",
        "EnRevision",
        "PrAbierta",
        "Approved",
        "EnColaMerge",
        "Mergeado",
        "Cerrado",
        "Detenido",
        "Caido",
        "Devuelto",
        "Escalated",
        "Descartado",
    ]
}

fn all_event_names() -> Vec<&'static str> {
    vec![
        "Lanzado",
        "Arrancado",
        "Entregado",
        "ARevision",
        "PrAbierta",
        "Approved",
        "EncoladaMerge",
        "Mergeada",
        "Cerrado",
        "Detenido",
        "Caido",
        "Devuelto",
        "Descartado",
        "Reintentado",
        "CierreHistorico",
        "GateTerminado",
        "Escalated",
    ]
}

fn committed_doc() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(maquina::DOC_PATH);
    std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("read {}", path.display()))
}

#[test]
fn generated_doc_matches_the_committed_file() {
    let rendered = maquina::render_doc().expect("fixed fixtures render");
    assert_eq!(rendered, committed_doc(), "run `relay maquina`");
}

#[test]
fn doc_covers_every_state_and_event() {
    let doc = committed_doc();
    assert_eq!(all_state_names().len(), 15, "one fixture per state");
    assert_eq!(all_event_names().len(), 17, "one fixture per event");
    for state in all_state_names() {
        assert!(
            doc.contains(&format!("| {state} |")),
            "table has no row for {state}"
        );
    }
    for event in all_event_names() {
        assert!(
            doc.contains(&format!("| {event} |")) || doc.contains(&format!("- {event}\n")),
            "doc names no {event}"
        );
    }
}

#[test]
fn doc_states_the_writer_rule() {
    let doc = committed_doc();
    assert!(
        doc.contains(maquina::SINGLE_WRITER_CRATE),
        "doc names the single writer"
    );
    assert!(
        doc.contains(maquina::EVENT_STORE_FILE),
        "doc names the event store"
    );
    assert!(
        doc.contains("crates/relay-core/src/maquina.rs"),
        "doc points at the table"
    );
}

#[test]
fn doc_is_clean_text() {
    let doc = committed_doc();
    assert!(doc.ends_with('\n'), "ends with one newline");
    assert!(!doc.ends_with("\n\n"), "no trailing blank line");
    for (i, line) in doc.lines().enumerate() {
        assert!(
            !line.ends_with(' ') && !line.ends_with('\t'),
            "line {} has trailing whitespace",
            i + 1
        );
    }
    let again = maquina::render_doc().expect("render is deterministic");
    assert_eq!(again, doc, "render is deterministic");
}

#[test]
fn prompt_section_states_the_writer_rule_and_table_home() {
    let section = maquina::prompt_section().expect("fixed fixtures render");
    assert!(!section.contains('\n'), "one short paragraph");
    for state in all_state_names() {
        assert!(section.contains(state), "section names {state}");
    }
    assert!(
        section.contains(maquina::SINGLE_WRITER_CRATE),
        "section names the single writer"
    );
    assert!(
        section.contains(maquina::EVENT_STORE_FILE),
        "section names the event store"
    );
    assert!(
        section.contains("crates/relay-core/src/maquina.rs"),
        "section points at the table"
    );
    assert!(
        section.contains(maquina::DOC_PATH),
        "section points at the contract doc"
    );
}

// MAQUINA-CONTRATO-C: the shared pure check behind `registrar-pr` and the
// gate. The section heading is `## Transiciones`; a mapping line is
// `- <change> -> <State> -> <Event>` (backticks and `→` welcome), and every
// named transition must exist in the catalog and be allowed by `is_allowed`.

#[test]
fn report_transitions_requires_the_section() {
    let sin = "# T-1\n\n## Decisiones fuera del ticket\n\nNinguna.\n";
    assert_eq!(
        maquina::report_transitions(sin),
        Err(maquina::TransitionsError::MissingSection)
    );
    // A mention in prose is not the heading.
    let mencionado = "la sección ## Transiciones va abajo\n";
    assert_eq!(
        maquina::report_transitions(mencionado),
        Err(maquina::TransitionsError::MissingSection)
    );
}

#[test]
fn report_transitions_requires_a_mapping() {
    let vacia = "# T-1\n\n## Transiciones\n\n- todavia sin mapeos\n";
    assert_eq!(
        maquina::report_transitions(vacia),
        Err(maquina::TransitionsError::EmptySection)
    );
    let mal = "# T-1\n\n## Transiciones\n\n- cambio -> PrAbierta\n";
    assert_eq!(
        maquina::report_transitions(mal),
        Err(maquina::TransitionsError::MalformedMapping(
            "- cambio -> PrAbierta".to_string()
        ))
    );
}

#[test]
fn report_transitions_rejects_names_outside_the_catalog() {
    let estado = "# T-1\n\n## Transiciones\n\n- cambio -> Nope -> PrAbierta\n";
    assert_eq!(
        maquina::report_transitions(estado),
        Err(maquina::TransitionsError::UnknownTransition(
            "Nope".to_string()
        ))
    );
    let evento = "# T-1\n\n## Transiciones\n\n- cambio -> EnRevision -> Nope\n";
    assert_eq!(
        maquina::report_transitions(evento),
        Err(maquina::TransitionsError::UnknownTransition(
            "Nope".to_string()
        ))
    );
}

#[test]
fn report_transitions_rejects_a_pair_the_machine_forbids() {
    let texto = "# T-1\n\n## Transiciones\n\n- cambio -> Alta -> PrAbierta\n";
    assert_eq!(
        maquina::report_transitions(texto),
        Err(maquina::TransitionsError::NotAllowedTransition {
            state: "Alta".to_string(),
            event: "PrAbierta".to_string(),
        })
    );
}

#[test]
fn report_transitions_accepts_catalog_mappings_until_the_next_section() {
    let texto = "# T-1\n\n## Transiciones\n\n\
                 - registrar-pr -> EnRevision -> PrAbierta\n\
                 - gate entrega -> `Entregado -> ARevision`\n\
                 - gate merge -> Approved → EncoladaMerge\n\
                 - registrar-pr otra vez -> EnRevision -> PrAbierta\n\
                 \n## Otros\n\n\
                 - fuera -> Nope -> Nope\n";
    assert_eq!(
        maquina::report_transitions(texto),
        Ok(vec![
            maquina::NamedTransition {
                state: "EnRevision".to_string(),
                event: "PrAbierta".to_string(),
            },
            maquina::NamedTransition {
                state: "Entregado".to_string(),
                event: "ARevision".to_string(),
            },
            maquina::NamedTransition {
                state: "Approved".to_string(),
                event: "EncoladaMerge".to_string(),
            },
        ])
    );
}

// MAQUINA-CONTRATO-C R2 (M-4329): the Spanish refusal text exists exactly
// once, rendered here next to `TransitionsError`; `registrar-pr`
// validation and the gate queue both forward this rendering (their own
// tests pin the same substrings at each layer). `shown` names the report
// path when the caller has one.

#[test]
fn transitions_error_renders_the_one_spanish_refusal() {
    use maquina::TransitionsError;
    let formato = "escribe al menos un mapeo `- <cambio> -> <Estado> -> <Evento>` \
                   con transiciones de `docs/MAQUINA.md`";
    // Validation layer: no path known.
    assert_eq!(
        TransitionsError::MissingSection.render_refusal_es(None),
        format!("el reporte no trae la sección `## Transiciones`: {formato}")
    );
    assert_eq!(
        TransitionsError::UnknownTransition("Nope".to_string()).render_refusal_es(None),
        "la sección `## Transiciones` nombra «Nope», que no está en el \
         catálogo de la máquina (`docs/MAQUINA.md`)"
    );
    // Gate layer: the report path is named.
    let shown = Some("epic/reports/T-1.md");
    assert_eq!(
        TransitionsError::MissingSection.render_refusal_es(shown),
        format!("el reporte epic/reports/T-1.md no trae la sección `## Transiciones`: {formato}")
    );
    assert_eq!(
        TransitionsError::EmptySection.render_refusal_es(shown),
        format!(
            "la sección `## Transiciones` del reporte epic/reports/T-1.md no trae \
             ningún mapeo cambio→transición: {formato}"
        )
    );
    assert_eq!(
        TransitionsError::MalformedMapping("- cambio -> PrAbierta".to_string())
            .render_refusal_es(shown),
        format!(
            "el mapeo «- cambio -> PrAbierta» de `## Transiciones` del reporte \
             epic/reports/T-1.md no se entiende: {formato}"
        )
    );
    assert_eq!(
        TransitionsError::UnknownTransition("Nope".to_string()).render_refusal_es(shown),
        "la sección `## Transiciones` del reporte epic/reports/T-1.md nombra \
         «Nope», que no está en el catálogo de la máquina (`docs/MAQUINA.md`)"
    );
    assert_eq!(
        TransitionsError::NotAllowedTransition {
            state: "Alta".to_string(),
            event: "PrAbierta".to_string(),
        }
        .render_refusal_es(shown),
        "la sección `## Transiciones` del reporte epic/reports/T-1.md nombra la \
         transición Alta -> PrAbierta, que la máquina no permite (`docs/MAQUINA.md`)"
    );
}

// TRANSICIONES-DEL-COMMIT: el reporte se valida contra la máquina del commit
// entregado, no contra el catálogo compilado. El catálogo sale del texto de
// `docs/MAQUINA.md` (matriz `| state | <Evento>… |` con `x` / `-`) y la
// validación es la misma función con un catálogo dado.
// RECONCILE-NO-REVIVE sumó `CierreHistorico` al catálogo compilado, así que
// el evento solo-del-commit de estos tests es `CierreDelCommit` (ficticio).

const COMMIT_MAQUINA: &str = "\
# MAQUINA - order state-machine contract\n\
\n\
| state | Lanzado | CierreDelCommit |\n\
| --- | --- | --- |\n\
| Alta | x | x |\n\
| EnRevision | - | x |\n";

#[test]
fn report_against_the_commit_catalog_passes_with_a_commit_only_event() {
    let texto = "# T-1\n\n## Transiciones\n\n- entrega -> Alta -> CierreDelCommit\n";
    assert_eq!(
        maquina::report_transitions_with_maquina(texto, COMMIT_MAQUINA),
        Ok(vec![maquina::NamedTransition {
            state: "Alta".to_string(),
            event: "CierreDelCommit".to_string(),
        }])
    );
}

#[test]
fn the_same_report_against_the_compiled_catalog_is_unknown() {
    let texto = "# T-1\n\n## Transiciones\n\n- entrega -> Alta -> CierreDelCommit\n";
    assert_eq!(
        maquina::report_transitions(texto),
        Err(maquina::TransitionsError::UnknownTransition(
            "CierreDelCommit".to_string()
        ))
    );
}

#[test]
fn a_dash_cell_of_the_commit_matrix_is_not_allowed() {
    let texto = "# T-1\n\n## Transiciones\n\n- cambio -> EnRevision -> Lanzado\n";
    assert_eq!(
        maquina::report_transitions_with_maquina(texto, COMMIT_MAQUINA),
        Err(maquina::TransitionsError::NotAllowedTransition {
            state: "EnRevision".to_string(),
            event: "Lanzado".to_string(),
        })
    );
}

#[test]
fn an_unparseable_commit_maquina_fails_closed_saying_why() {
    let texto = "# T-1\n\n## Transiciones\n\n- entrega -> Alta -> CierreDelCommit\n";
    let sin_matriz = "# MAQUINA\n\nsin tabla\n";
    let Err(maquina::TransitionsError::BadCatalog(motivo)) =
        maquina::report_transitions_with_maquina(texto, sin_matriz)
    else {
        panic!("sin matriz se rechaza");
    };
    assert!(motivo.contains("matriz"), "{motivo}");
    assert!(
        maquina::TransitionsError::BadCatalog(motivo.clone())
            .render_refusal_es(None)
            .contains(&motivo),
        "el rechazo cita el porqué"
    );
    let mala_celda = "\
| state | Lanzado |\n\
| --- | --- |\n\
| Alta | ? |\n";
    let Err(maquina::TransitionsError::BadCatalog(motivo)) =
        maquina::report_transitions_with_maquina(texto, mala_celda)
    else {
        panic!("celda inválida se rechaza");
    };
    assert!(motivo.contains("Alta"), "{motivo}");
    assert!(
        motivo.contains('?') || motivo.contains("usa `x` o `-`"),
        "{motivo}"
    );
}

// RECONCILE-NO-REVIVE: el cierre histórico converge una proyección viva
// al final que el recibo ya dice, sin revivir el pedido. Los caminos
// vivos siguen sin llegar a `Devuelto` desde la cola (EVENTOS-TERMINALES:
// el previo encolado no se mueve), así que el cierre tiene su propio
// evento y `Devuelto` desde `Encolado` sigue rechazado.
fn cierre_hacia(estado: Estado) -> Evento {
    Evento::CierreHistorico {
        pedido: pedido_id(),
        estado,
        motivo: "cierre".to_string(),
        actor: actor(),
        en: at(),
    }
}

fn devuelto() -> Evento {
    Evento::Devuelto {
        pedido: pedido_id(),
        motivo: "revisa".to_string(),
        actor: actor(),
        en: at(),
        cause: None,
    }
}

#[test]
fn cierre_historico_lleva_la_proyeccion_viva_al_final_del_recibo() {
    for estado in [
        Estado::Encolado,
        Estado::Trabajando,
        Estado::Entregado,
        Estado::Detenido,
    ] {
        for destino in [Estado::Cerrado, Estado::Devuelto, Estado::Descartado] {
            let pedido = probe(&estado, &cierre_hacia(destino.clone()));
            let hecho = cierre_hacia(destino.clone());
            let paso = relay_core::aplicar(&pedido, &hecho).expect("cierre histórico");
            assert_eq!(paso.nuevo_pedido().estado(), &destino);
        }
    }
}

#[test]
fn cierre_historico_no_reescribe_ni_inventa() {
    // Desde un final: ni siquiera hacia otro final.
    for estado in [Estado::Cerrado, Estado::Devuelto, Estado::Descartado] {
        assert!(relay_core::aplicar(
            &probe(&estado, &cierre_hacia(Estado::Cerrado)),
            &cierre_hacia(Estado::Cerrado),
        )
        .is_err());
    }
    // Desde `Alta`: sin proyección no hay qué cerrar.
    assert!(relay_core::aplicar(
        &probe(&Estado::Alta, &cierre_hacia(Estado::Devuelto)),
        &cierre_hacia(Estado::Devuelto),
    )
    .is_err());
    // Hacia un vivo: el cierre solo cierra.
    assert!(relay_core::aplicar(
        &probe(&Estado::Encolado, &cierre_hacia(Estado::Encolado)),
        &cierre_hacia(Estado::Encolado),
    )
    .is_err());
    // El camino vivo sigue sin llegar a `Devuelto` desde la cola.
    assert!(relay_core::aplicar(&probe(&Estado::Encolado, &devuelto()), &devuelto()).is_err());
}
