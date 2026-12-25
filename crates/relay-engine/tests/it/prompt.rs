//! PROMPT-SIN-LISTO: the dev prompt carries no hand-sent `[listo]`.
//!
//! `dev_worktree entregar` notifies the PM on accept, so the launcher must
//! not append a `Tell the PM: relay inbox send ... "[listo] ..."` step: the
//! mailbox rejects a hand-sent `[listo]` from a `dev-*` sender (EXIT:1).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine_base::lanzador::prompt::{armar, Contexto};
use std::path::Path;

fn contexto<'a>(gestion: &'a str, directorio: &'a str) -> Contexto<'a> {
    Contexto {
        id: "P1",
        ticket: "T",
        pm: "PM-a",
        root: "/g/inbox",
        project: "/repo",
        gestion,
        directorio,
        rama: "dev/P1",
        base: "abc",
        helper: "dw.py",
        area: None,
        puntos: None,
        resultados: None,
        maqueta: None,
        solo_lectura: None,
        report_path: None,
        report_is_filled: false,
        mapas: None,
        dudas: 0,
        devoluciones: &[],
    }
}

fn prompt_sin_cierre() -> String {
    let d = tempfile::tempdir().unwrap();
    let g = d.path().join("g");
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    let (gs, wt) = (
        g.to_str().unwrap().to_string(),
        d.path().join("wt").to_str().unwrap().to_string(),
    );
    // Leak the tempdir paths: `armar` only needs the strings.
    let gs: &'static str = Box::leak(gs.into_boxed_str());
    let wt: &'static str = Box::leak(wt.into_boxed_str());
    let _guarda = d.keep();
    armar("TO: dev-T\n\nhaz T\n", &contexto(gs, wt))
}

/// A prompt with no closing step gains no notice step: no `[listo]`, no
/// `inbox send --to <PM>` (today `armar` appends both).
#[test]
fn armar_without_a_close_step_adds_no_listo_and_no_inbox_send_to_the_pm() {
    let p = prompt_sin_cierre();
    assert!(!p.contains("[listo]"), "{p}");
    assert!(!p.contains("inbox send --to PM-a"), "{p}");
    assert!(
        p.contains("entregar /g/inbox --pedido P1 --commit $(git -C ")
            && !p.contains("--commit <SHA>"),
        "the last step stays `entregar` with the exact runnable line, which notifies: {p}"
    );
}

/// TURNOS-AGRUPADOS: the launch prompt asks the dev to batch independent
/// work in one turn, with parallel calls where the harness allows it (one
/// short paragraph, harness-neutral wording, never a rejection rule).
#[test]
fn armar_pide_agrupar_el_trabajo_por_turnos() {
    let p = prompt_sin_cierre();
    assert!(
        p.contains("Agrupa tu trabajo por turnos:"),
        "the batching paragraph is missing: {p}"
    );
    assert!(
        p.contains("con llamadas en paralelo donde el harness lo permita"),
        "the batching paragraph must stay harness-neutral: {p}"
    );
}

/// Double-quoted `[label] ...` payloads on the prompt's `inbox send` lines.
fn inbox_send_payloads(prompt: &str) -> Vec<String> {
    let mut out = Vec::new();
    for linea in prompt.lines().filter(|l| l.contains("inbox send")) {
        let mut resto = linea;
        while let Some(ini) = resto.find('"') {
            let tras = &resto[ini + 1..];
            if let Some(fin) = tras.find('"') {
                let citado = &tras[..fin];
                if citado.starts_with('[') {
                    out.push(citado.to_string());
                }
                resto = &tras[fin + 1..];
            } else {
                break;
            }
        }
    }
    out
}

/// Every `inbox send` command the prompt contains passes the label check
/// that `inbox send` applies to a `dev-*` sender: each payload is sent
/// through the real mailbox guard, which rejects a hand-sent `[listo]`.
#[test]
fn every_inbox_send_in_the_prompt_passes_the_mailbox_guard_for_a_dev_sender() {
    use relay_notify::{Mailbox, SendRequest};
    let p = prompt_sin_cierre();
    let root = tempfile::tempdir().unwrap();
    let buzon = Mailbox::new(root.path(), "PM-a").expect("mailbox");
    for (i, texto) in inbox_send_payloads(&p).iter().enumerate() {
        let envio = buzon.send(&SendRequest {
            sender: "dev-T",
            text: texto,
            when: "2026-12-04 10:00 +0000",
            ticket: &format!("T-{i}"),
            event: None,
        });
        assert!(
            envio.is_ok(),
            "the prompt's {texto:?} is refused: {envio:?}"
        );
    }
}

/// The ticket's point list reaches the dev: `puntos_para_prompt` extracts
/// the points from the ticket file and `armar` hands them to the dev with
/// the `## Criterios` table it must fill.
#[test]
fn the_ticket_point_list_reaches_the_dev_with_the_table_it_must_fill() {
    use relay_engine::delivery_check::puntos_para_prompt;
    let d = tempfile::tempdir().unwrap();
    let g = d.path().join("g");
    let epic = g.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::write(
        epic.join("tickets/T.md"),
        "# T · demo\n\n## Qué hacer\n\n1. **First thing.** Do foo.\n\n## Criterio de cierre\n\n- Foo is covered.\n",
    )
    .unwrap();
    let (gs, wt) = (
        g.to_str().unwrap().to_string(),
        d.path().join("wt").to_str().unwrap().to_string(),
    );
    let puntos = puntos_para_prompt(Path::new(&gs), "T").expect("points");
    assert!(puntos.contains("- 1: "), "{puntos}");
    assert!(puntos.contains("- C1: "), "{puntos}");
    // Leak the tempdir paths: `armar` only needs the strings.
    let gs: &'static str = Box::leak(gs.into_boxed_str());
    let wt: &'static str = Box::leak(wt.into_boxed_str());
    let _guarda = d.keep();
    let mut c = contexto(gs, wt);
    c.puntos = Some(Box::leak(puntos.into_boxed_str()));
    let p = armar("TO: dev-T\n\nhaz T\n", &c);
    assert!(p.contains("## Criterios que debes cubrir"), "{p}");
    assert!(p.contains("- 1: "), "{p}");
    assert!(p.contains("- C1: "), "{p}");
    assert!(p.contains("## Criterios"), "{p}");
}
