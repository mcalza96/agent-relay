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

fn config_lista_max(
    comando: &str,
    max_chars: u64,
    timeout_s: u64,
    max_archivos: u64,
) -> Option<MapaCfg> {
    config_toml_texto(
        &format!("comando = {comando}\nmax_archivos = {max_archivos}\n"),
        max_chars,
        timeout_s,
    )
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
    let ticket = "# T\n\ncuerpo sin seccion de archivos\n";
    let cfg = config("echo MAPA-UNICO-12345 resto", 10, 10);
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", &wt, "");
    let cuerpo = seccion.expect("the stub prints, so the map is included");
    assert_eq!(cuerpo, "MAPA-UNICO", "{cuerpo}");
    assert_eq!(medicion.chars, 10);
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "echo");
    let p = armar(ticket, &contexto(&gs, &wt, Some(&cuerpo)));
    let (i_ticket, i_mapa, i_entrega) = (
        p.find("cuerpo sin seccion").expect("ticket kept"),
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
    let ticket = "# T\n\ncuerpo sin seccion de archivos\n";
    for comando in ["false", "sleep 30", "true"] {
        let cfg = config(comando, 4000, 1);
        let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", &wt, "");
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
    // Sin salida previa no hay archivos descubiertos: `{files}` va vacío.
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
        cuerpo.contains("[]"),
        "sin salida previa no hay archivos descubiertos: {cuerpo}"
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
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", "", "");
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
fn stdout_con_dos_lineas_corre_file_para_ambos_sin_files_en_el_prompt() {
    let d = tempfile::tempdir().unwrap();
    let wt = d.path().join("wt");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    std::fs::write(wt.join("src/a.rs"), "a\n").unwrap();
    std::fs::write(wt.join("src/b.rs"), "b\n").unwrap();
    let wt = wt.to_str().unwrap().to_string();
    let cfg = config_lista(
        "[\"echo src/a.rs:3 src/b.rs: f:9\", \"echo BLOQUE {file}\"]",
        4000,
        10,
    );
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", &wt, "");
    let cuerpo = seccion.expect("ambos archivos existen, el mapa existe");
    assert_eq!(
        cuerpo, "src/a.rs:3 src/b.rs: f:9\n\nBLOQUE src/a.rs\n\nBLOQUE src/b.rs",
        "el segundo comando corre una vez por archivo, en orden: {cuerpo}"
    );
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "echo,echo");
    // El prompt no menciona `## Files`: los archivos salen del stdout.
    let ticket = "# T\n\ncuerpo del pedido\n";
    let g = "";
    let p = armar(ticket, &contexto(g, &wt, Some(&cuerpo)));
    assert!(!p.contains("## Files"), "sin seccion Files: {p}");
    assert!(p.contains("## Mapa del código"), "{p}");
}

#[test]
fn inexistente_se_excluye_y_max_archivos_uno_deja_solo_el_primero() {
    let d = tempfile::tempdir().unwrap();
    let wt = d.path().join("wt");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    std::fs::write(wt.join("src/a.rs"), "a\n").unwrap();
    std::fs::write(wt.join("src/b.rs"), "b\n").unwrap();
    let wt = wt.to_str().unwrap().to_string();
    // El fantasma no existe: se excluye sin tumbar el mapa.
    let cfg = config_lista(
        "[\"echo src/a.rs src/no-existe.rs src/b.rs\", \"echo BLOQUE {file}\"]",
        4000,
        10,
    );
    let (seccion, _) = mapa::generar(cfg.as_ref(), "titulo t", &wt, "");
    assert_eq!(
        seccion.unwrap_or_default(),
        "src/a.rs src/no-existe.rs src/b.rs\n\nBLOQUE src/a.rs\n\nBLOQUE src/b.rs",
        "el inexistente se excluye"
    );
    // Con max_archivos = 1 solo corre el primero.
    let cfg = config_lista_max(
        "[\"echo src/a.rs src/b.rs\", \"echo BLOQUE {file}\"]",
        4000,
        10,
        1,
    );
    let (seccion, _) = mapa::generar(cfg.as_ref(), "titulo t", &wt, "");
    assert_eq!(
        seccion.unwrap_or_default(),
        "src/a.rs src/b.rs\n\nBLOQUE src/a.rs",
        "max_archivos = 1 deja solo el primero"
    );
}

#[test]
fn file_sin_descubiertos_se_omite_con_motivo() {
    let d = tempfile::tempdir().unwrap();
    let wt = d.path().join("wt").to_str().unwrap().to_string();
    let cfg = config_lista("[\"echo BLOQUE {file}\"]", 4000, 10);
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", &wt, "");
    assert_eq!(seccion, None, "sin stdout previo no hay archivos");
    assert_eq!(medicion.motivo, Some("sin-archivos"));
}

#[test]
fn archivos_en_salida_reconoce_dos_puntos_y_omite_el_inexistente() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("crates/m")).unwrap();
    std::fs::write(d.path().join("crates/m/x.rs"), "x\n").unwrap();
    let raiz = d.path();
    let vistos = mapa::archivos_en_salida(
        "crates/m/x.rs:15 crates/m/x.rs: sym:29 crates/m/fantasma.rs:3",
        raiz,
    );
    assert_eq!(vistos, vec!["crates/m/x.rs".to_string()]);
}

#[test]
fn lista_de_dos_comandos_respeta_el_tope_total_de_max_chars() {
    let cfg = config_lista(
        "[\"echo AAAAAAAAAAAAAAAAAAAA\", \"echo BBBBBBBBBBBBBBBBBBBB\"]",
        10,
        10,
    );
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "");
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
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "");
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
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "");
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
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", "", "");
    let cuerpo = seccion.expect("un string solo se comporta como hoy");
    assert_eq!(cuerpo, "MAPA-UNICO-12345 resto", "{cuerpo}");
    assert_eq!(medicion.chars, cuerpo.chars().count());
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "echo");
}
