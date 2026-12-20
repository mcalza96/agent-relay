//! One code map per launch (LANZADOR-MAPA): the `[mapa]` command output
//! lands as `## Mapa del código` after the ticket, cut to `max_chars`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::MapaCfg;
use relay_engine_base::lanzador::{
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
        helper: "dw.py",
        mapa,
        area: None,
        puntos: None,
        solo_lectura: None,
        devoluciones: &[],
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

/// `[mapa]` con `alta` en TOML: `comando` existe para que la tabla sea
/// la de siempre, aunque el alta no lo usa.
fn config_alta(alta: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    config_toml_texto(
        &format!("comando = \"true\"\nalta = {alta}\n"),
        max_chars,
        timeout_s,
    )
}

/// Proyecto con un archivo real, para que el stdout del alta lo descubra.
fn proyecto_con_archivo() -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/a.rs"), "a\n").unwrap();
    let proyecto = d.path().to_str().unwrap().to_string();
    (d, proyecto)
}

#[test]
fn the_stub_output_lands_after_the_ticket_cut_to_max_chars_with_notice() {
    let d = tempfile::tempdir().unwrap();
    let g = d.path().join("g");
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    let (gs, wt) = (
        g.to_str().unwrap().to_string(),
        d.path().join("wt").to_str().unwrap().to_string(),
    );
    let ticket = "# T\n\n## Files\n\n- `src/a.rs`\n";
    let salida = "MAPA-UNICO-12345 resto";
    let total = salida.chars().count();
    let cfg = config("echo MAPA-UNICO-12345 resto", 10, 10);
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", &wt, "");
    let cuerpo = seccion.expect("the stub prints, so the map is included");
    // Un tope de 10 ni siquiera cabe el aviso: el cuerpo es solo el cierre.
    assert_eq!(
        cuerpo,
        format!("\n[mapa truncado: 0 de {total} caracteres]"),
        "{cuerpo}"
    );
    assert_eq!(medicion.truncado, Some(total));
    assert_eq!(medicion.chars, cuerpo.chars().count());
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
    assert!(
        p.contains("[mapa truncado: ") && !p.contains("resto"),
        "{p}"
    );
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
fn a_200kb_output_finishes_before_the_timeout_cut_to_max_chars_with_notice() {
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
    // `correr` recorta los bordes: el total sin cortar es el archivo sin
    // el salto final.
    let total = todo.trim().chars().count();
    let inicio = Instant::now();
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", "", "");
    let cuerpo = seccion.expect("the pipes drain, so 200KB arrives before the timeout");
    assert!(
        cuerpo.chars().count() <= 4000,
        "the map fits max_chars: {} chars",
        cuerpo.chars().count()
    );
    assert!(
        cuerpo.contains("[mapa truncado: "),
        "the cut closes with a notice: {cuerpo}"
    );
    let (cabeza, aviso) = cuerpo.rsplit_once('\n').unwrap_or(("", &cuerpo));
    assert!(
        aviso.starts_with("[mapa truncado: ") && aviso.ends_with(" caracteres]"),
        "the notice is the last line: {cuerpo}"
    );
    assert!(
        todo.starts_with(cabeza),
        "the cut keeps the head of the output"
    );
    assert_eq!(medicion.truncado, Some(total));
    assert_eq!(medicion.chars, cuerpo.chars().count());
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "cat");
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
fn lista_de_dos_comandos_respeta_el_tope_total_de_max_chars_con_aviso() {
    let cfg = config_lista(
        "[\"echo AAAAAAAAAAAAAAAAAAAA\", \"echo BBBBBBBBBBBBBBBBBBBB\"]",
        10,
        10,
    );
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "");
    assert!(seccion.is_some(), "la lista existe: {seccion:?}");
    let cuerpo = seccion.unwrap_or_default();
    // 20 + 2 + 20 = 42 sobre un tope de 10: ni el aviso cabe entero.
    assert_eq!(cuerpo, "\n[mapa truncado: 0 de 42 caracteres]", "{cuerpo}");
    assert_eq!(medicion.truncado, Some(42));
    assert_eq!(medicion.chars, cuerpo.chars().count());
    assert_eq!(medicion.motivo, None);
}

#[test]
fn lista_bajo_el_tope_no_avisa() {
    let cfg = config_lista(
        "[\"echo AAAAAAAAAAAAAAAAAAAA\", \"echo BBBBBBBBBBBBBBBBBBBB\"]",
        4000,
        10,
    );
    let (seccion, medicion) = mapa::generar(cfg.as_ref(), "titulo t", "", "");
    let cuerpo = seccion.expect("bajo el tope la lista existe");
    assert_eq!(
        cuerpo, "AAAAAAAAAAAAAAAAAAAA\n\nBBBBBBBBBBBBBBBBBBBB",
        "{cuerpo}"
    );
    assert!(
        !cuerpo.contains("[mapa truncado:"),
        "bajo el tope no hay aviso: {cuerpo}"
    );
    assert_eq!(medicion.truncado, None);
    assert_eq!(medicion.chars, 42);
    assert_eq!(medicion.motivo, None);
}

#[test]
fn mapa_sobre_el_tope_cierra_con_aviso_y_mide_truncado() {
    // 150 caracteres sobre un tope de 100: 62 de cuerpo más el aviso.
    let salida = "X".repeat(150);
    let cfg = config(&format!("echo {salida}"), 100, 10);
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", "", "");
    let cuerpo = seccion.expect("el mapa existe aunque pase el tope");
    assert_eq!(
        cuerpo,
        format!("{}\n[mapa truncado: 62 de 150 caracteres]", "X".repeat(62)),
        "{cuerpo}"
    );
    assert_eq!(medicion.truncado, Some(150));
    assert_eq!(medicion.chars, 100);
    assert_eq!(medicion.motivo, None);
    // La medición en el tick.log lleva el total sin cortar.
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(".lanzar")).unwrap();
    mapa::registrar(root.path(), &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(
        tick.contains("mapa proveedor=echo chars=100 truncado=150"),
        "{tick}"
    );
    assert!(!tick.contains("omitido"), "{tick}");
}

#[test]
fn mapa_bajo_el_tope_no_avisa_ni_mide_truncado() {
    let cfg = config("echo CORTO", 4000, 10);
    let (seccion, medicion) = mapa::generar(Some(&cfg), "titulo t", "", "");
    let cuerpo = seccion.expect("bajo el tope el mapa existe");
    assert_eq!(cuerpo, "CORTO", "{cuerpo}");
    assert!(
        !cuerpo.contains("[mapa truncado:"),
        "bajo el tope no hay aviso: {cuerpo}"
    );
    assert_eq!(medicion.truncado, None);
    assert_eq!(medicion.chars, 5);
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(".lanzar")).unwrap();
    mapa::registrar(root.path(), &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(tick.contains("mapa proveedor=echo chars=5 "), "{tick}");
    assert!(!tick.contains("truncado"), "{tick}");
}

#[test]
fn alta_sobre_el_tope_cierra_con_aviso_y_mide_truncado() {
    let (_d, proyecto) = proyecto_con_archivo();
    // 120 + 1 + 8 = 129 caracteres sobre un tope de 100.
    let salida = format!("{} src/a.rs", "Y".repeat(120));
    assert_eq!(salida.chars().count(), 129);
    let cfg = config_alta(&format!("\"echo {salida}\""), 100, 10);
    let (seccion, medicion) = mapa::generar_alta(cfg.as_ref(), "titulo t", &proyecto);
    let cuerpo = seccion.expect("el alta existe aunque pase el tope");
    assert_eq!(
        cuerpo,
        format!("{}\n[mapa truncado: 62 de 129 caracteres]", "Y".repeat(62)),
        "{cuerpo}"
    );
    assert_eq!(medicion.truncado, Some(129));
    assert_eq!(medicion.chars, 100);
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.archivos, 1);
    // `registrar_alta` crea el directorio solo; el tick lleva el total.
    let root = tempfile::tempdir().unwrap();
    mapa::registrar_alta(root.path(), &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(
        tick.contains("mapa-alta proveedor=echo archivos=1 chars=100 truncado=129"),
        "{tick}"
    );
}

#[test]
fn alta_bajo_el_tope_no_avisa_ni_mide_truncado() {
    let (_d, proyecto) = proyecto_con_archivo();
    let cfg = config_alta("\"echo CORTO src/a.rs\"", 4000, 10);
    let (seccion, medicion) = mapa::generar_alta(cfg.as_ref(), "titulo t", &proyecto);
    let cuerpo = seccion.expect("bajo el tope el alta existe");
    assert_eq!(cuerpo, "CORTO src/a.rs", "{cuerpo}");
    assert!(
        !cuerpo.contains("[mapa truncado:"),
        "bajo el tope no hay aviso: {cuerpo}"
    );
    assert_eq!(medicion.truncado, None);
    let root = tempfile::tempdir().unwrap();
    mapa::registrar_alta(root.path(), &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(!tick.contains("truncado"), "{tick}");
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
    assert_eq!(medicion.truncado, None);
    assert!(!cuerpo.contains("[mapa truncado:"), "{cuerpo}");
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.proveedor, "echo");
}
