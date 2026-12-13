//! One code map per launch (LANZADOR-MAPA): the `[mapa]` command output
//! lands as `## Mapa del código` after the ticket, cut to `max_chars`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::MapaCfg;
use relay_engine::lanzador::{
    mapa,
    prompt::{armar, Contexto},
};
use std::time::{Duration, Instant};

fn contexto<'a>(gestion: &'a str, directorio: &'a str, mapa: Option<&'a str>) -> Contexto<'a> {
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
        aviso_pm: "relay inbox send --to PM-a x",
        helper: "dw.py",
        mapa,
        solo_lectura: None,
    }
}

fn config(comando: &str, max_chars: u64, timeout_s: u64) -> MapaCfg {
    MapaCfg {
        comando: comando.to_string(),
        consulta: None,
        racha: 6,
        alta: None,
        duplicados: None,
        preparar: Vec::new(),
        compactacion: None,
        herramientas: Vec::new(),
        alerta_ciegas: None,
        max_chars,
        timeout_s,
    }
}

#[test]
fn the_stub_output_lands_after_the_ticket_cut_to_max_chars() {
    let d = tempfile::tempdir().unwrap();
    let g = d.path().join("g");
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    let (gs, wt) = (
        g.to_str().unwrap().to_string(),
        d.path().join("wt").to_str().unwrap().to_string(),
    );
    let ticket = "# T\n\n## Files\n\n- `src/a.rs`\n";
    let cfg = config("echo MAPA-UNICO-12345 resto", 10, 10);
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", &wt, "", ticket);
    let cuerpo = seccion.expect("the stub prints, so the map is included");
    assert_eq!(cuerpo, "MAPA-UNICO", "{cuerpo}");
    assert_eq!(medicion.chars, 10);
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "echo");
    let p = armar(ticket, &contexto(&gs, &wt, Some(&cuerpo)));
    let (i_ticket, i_mapa, i_entrega) = (
        p.find("## Files").expect("ticket kept"),
        p.find("## Mapa del código").expect("map section added"),
        p.find("Entrega aislada obligatoria")
            .expect("delivery suffix kept"),
    );
    assert!(i_ticket < i_mapa && i_mapa < i_entrega, "{p}");
    assert!(p.contains("MAPA-UNICO") && !p.contains("resto"), "{p}");
}

#[test]
fn a_failing_slow_or_empty_command_leaves_the_prompt_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let g = d.path().join("g");
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    let (gs, wt) = (
        g.to_str().unwrap().to_string(),
        d.path().join("wt").to_str().unwrap().to_string(),
    );
    let ticket = "# T\n\n## Files\n\n- `src/a.rs`\n";
    for comando in ["false", "sleep 30", "true"] {
        let cfg = config(comando, 4000, 1);
        let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", &wt, "", ticket);
        assert_eq!(seccion, None, "{comando} omits the map");
        assert!(medicion.motivo.is_some(), "{comando} names why");
        assert_eq!(
            armar(ticket, &contexto(&gs, &wt, seccion.as_deref())),
            armar(ticket, &contexto(&gs, &wt, None)),
            "{comando} keeps the prompt identical to no [mapa]"
        );
    }
}

#[test]
fn placeholders_travel_as_arguments_never_through_a_shell() {
    let ticket = "# T\n\n## Files\n\n- `src/a b.rs`\n- `src/c.rs`\n";
    let cfg = config(
        "echo [{titulo}] [{worktree}] [{proyecto}] [{files}]",
        4000,
        10,
    );
    let (seccion, _) = mapa::generar(
        Some(&cfg),
        "a; rm -rf $(x) `y`",
        "/tmp/wt con espacio",
        "/repo principal",
        ticket,
    );
    let cuerpo = seccion.expect("echo always prints");
    assert!(
        cuerpo.contains("[a; rm -rf $(x) `y`]"),
        "the title travels literally, not executed: {cuerpo}"
    );
    assert!(
        cuerpo.contains("[/tmp/wt con espacio]"),
        "the worktree travels as one value: {cuerpo}"
    );
    assert!(
        cuerpo.contains("[/repo principal]"),
        "the project checkout travels as one value: {cuerpo}"
    );
    assert!(
        cuerpo.contains("[src/a b.rs src/c.rs]"),
        "files travel space-joined from ## Files: {cuerpo}"
    );
}

#[test]
fn a_200kb_output_finishes_before_the_timeout_cut_to_max_chars() {
    let d = tempfile::tempdir().unwrap();
    let linea = "MAPA-GRANDE-0123456789\n";
    let mut todo = String::new();
    while todo.len() <= 200 * 1024 {
        todo.push_str(linea);
    }
    let grande = d.path().join("grande.txt");
    std::fs::write(&grande, &todo).unwrap();
    let comando = format!("cat {}", grande.to_str().unwrap());
    let cfg = config(&comando, 4000, 10);
    let inicio = Instant::now();
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", "", "", "# T\n");
    let cuerpo = seccion.expect("the pipes drain, so 200KB arrives before the timeout");
    assert_eq!(cuerpo.chars().count(), 4000, "the map is cut to max_chars");
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "cat");
    assert!(
        todo.starts_with(&cuerpo),
        "the cut keeps the head of the output"
    );
    assert!(
        inicio.elapsed() < Duration::from_secs(10),
        "200KB ends well before the timeout"
    );
}
