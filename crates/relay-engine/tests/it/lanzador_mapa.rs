//! One code map per launch (LANZADOR-MAPA): the `[mapa]` command output
//! lands as `## Mapa del código` after the ticket, cut to `max_chars`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::MapaCfg;
use relay_engine::lanzador::{
    mapa,
    prompt::{armar, Contexto},
};
use std::path::Path;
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

/// `[mapa]` from TOML text, `None` when it does not parse (on `main` a
/// list `comando` does not parse, so the list tests below fail by
/// assertion on the missing map, not by a compile/import error). A
/// single string is the pre-list shape, so `config` compiles on `main`
/// too.
fn config_toml_texto(linea: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    let texto = format!("[mapa]\n{linea}max_chars = {max_chars}\ntimeout_s = {timeout_s}\n");
    relay_config::proyecto::desde_texto(&texto, Path::new("proyecto.toml"))
        .ok()
        .and_then(|c| c.mapa)
}

fn config(comando: &str, max_chars: u64, timeout_s: u64) -> MapaCfg {
    config_toml_texto(&format!("comando = \"{comando}\"\n"), max_chars, timeout_s)
        .expect("la config de prueba parsea")
}

fn config_lista(comando: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    config_toml_texto(&format!("comando = {comando}\n"), max_chars, timeout_s)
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

#[test]
fn lista_con_file_corre_una_vez_por_archivo_existente_en_orden_y_omite_el_inexistente_con_motivo() {
    let d = tempfile::tempdir().unwrap();
    let wt = d.path().join("wt");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    std::fs::write(wt.join("src/a.rs"), "a\n").unwrap();
    std::fs::write(wt.join("src/b.rs"), "b\n").unwrap();
    let ticket = "# T\n\n## Files\n\n- `src/a.rs`\n- `src/no-existe.rs`\n- `src/b.rs`\n";
    let cfg = config_lista("[\"echo BLOQUE {file}\"]", 4000, 10);
    let wt = wt.to_str().unwrap();
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", wt, "", ticket);
    assert!(
        seccion.is_some(),
        "con dos Files existentes el mapa de la lista existe: {seccion:?}"
    );
    let cuerpo = seccion.unwrap_or_default();
    assert_eq!(
        cuerpo, "BLOQUE src/a.rs\n\nBLOQUE src/b.rs",
        "un bloque por archivo existente, en orden de Files: {cuerpo}"
    );
    assert_eq!(
        medicion.motivo,
        Some("sin-archivos"),
        "el archivo inexistente se omite con motivo"
    );
    assert_eq!(medicion.proveedor, "echo");
    assert_eq!(medicion.chars, cuerpo.chars().count());
}

#[test]
fn lista_de_dos_comandos_respeta_el_tope_total_de_max_chars() {
    let cfg = config_lista(
        "[\"echo AAAAAAAAAAAAAAAAAAAA\", \"echo BBBBBBBBBBBBBBBBBBBB\"]",
        10,
        10,
    );
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "", "# T\n");
    assert!(seccion.is_some(), "la lista existe: {seccion:?}");
    let cuerpo = seccion.unwrap_or_default();
    assert_eq!(
        cuerpo.chars().count(),
        10,
        "max_chars cubre el total: {cuerpo}"
    );
    assert_eq!(medicion.chars, 10);
}

#[test]
fn si_el_primer_comando_de_la_lista_falla_el_segundo_igual_aparece() {
    let cfg = config_lista(
        "[\"relay-no-existe-xyz {titulo}\", \"echo SEGUNDO {titulo}\"]",
        4000,
        10,
    );
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "", "# T\n");
    assert!(
        seccion.is_some(),
        "fail-open por comando: el segundo aparece pese al primero roto: {seccion:?}"
    );
    let cuerpo = seccion.unwrap_or_default();
    assert!(cuerpo.contains("SEGUNDO titulo t"), "{cuerpo}");
    assert_eq!(medicion.motivo, Some("sin-programa"));
    assert_eq!(medicion.proveedor, "relay-no-existe-xyz,echo");
}

#[test]
fn timeout_es_total_en_la_lista_el_segundo_se_omite_con_motivo() {
    let cfg = config_lista("[\"echo PRIMERO\", \"sleep 3\"]", 4000, 1);
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "", "# T\n");
    assert!(
        seccion.as_deref().is_some_and(|c| c.contains("PRIMERO")),
        "el primer bloque aparece: {seccion:?}"
    );
    assert_eq!(medicion.motivo, Some("timeout"));
    assert!(
        medicion.ms < 2500,
        "el segundo comando no pasa el tope total: {} ms",
        medicion.ms
    );
}

#[test]
fn un_string_solo_conserva_la_salida_identica_a_hoy() {
    let cfg = config("echo MAPA-UNICO-12345 resto", 4000, 10);
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", "", "", "# T\n");
    let cuerpo = seccion.expect("un string solo se comporta como hoy");
    assert_eq!(cuerpo, "MAPA-UNICO-12345 resto", "{cuerpo}");
    assert_eq!(medicion.chars, cuerpo.chars().count());
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "echo");
}
