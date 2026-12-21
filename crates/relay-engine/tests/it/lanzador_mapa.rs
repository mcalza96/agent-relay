//! `[mapa] alta` (ALTA-MAPA): the registration map of the `[mapa]` table
//! runs over the files its own commands discover, cut to `max_chars`, and
//! measures the attempt. The dev prompt carries no static map section:
//! mid-session the exploration query (`[mapa] consulta`) is the one map.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::MapaCfg;
use relay_engine_base::lanzador::mapa;
use std::path::Path;
use std::time::{Duration, Instant};

/// `[mapa]` from TOML text, `None` when it does not parse.
fn config_toml_texto(linea: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    let texto = format!("[mapa]\n{linea}max_chars = {max_chars}\ntimeout_s = {timeout_s}\n");
    relay_config::proyecto::desde_texto(&texto, Path::new("proyecto.toml"))
        .ok()
        .and_then(|c| c.mapa)
}

/// `[mapa]` with `alta` in TOML.
fn config_alta(alta: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    config_toml_texto(&format!("alta = {alta}\n"), max_chars, timeout_s)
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

/// Proyecto con dos archivos reales, para que el alta los descubra.
fn proyecto_con_dos_archivos() -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/a.rs"), "a\n").unwrap();
    std::fs::write(d.path().join("src/b.rs"), "b\n").unwrap();
    let proyecto = d.path().to_str().unwrap().to_string();
    (d, proyecto)
}

#[test]
fn a_200kb_output_finishes_before_the_timeout_cut_to_max_chars_with_notice() {
    let (_d, proyecto) = proyecto_con_archivo();
    let linea = "MAPA-GRANDE-0123456789\n";
    let mut todo = String::new();
    while todo.len() <= 200 * 1024 {
        todo.push_str(linea);
    }
    std::fs::write(Path::new(&proyecto).join("grande.txt"), &todo).unwrap();
    // El primero descubre el archivo; el segundo vuelca 200KB: los pipes se
    // drenan, el tope recorta con aviso y nada espera al timeout.
    let cfg = config_toml_texto(
        "alta = [\"echo grande.txt\", \"cat grande.txt\"]\n",
        4000,
        10,
    );
    let total = "grande.txt\n".chars().count() + todo.trim().chars().count();
    let inicio = Instant::now();
    let (seccion, medicion) = mapa::generar_alta(cfg.as_ref(), "titulo t", &proyecto);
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
    let (_, aviso) = cuerpo.rsplit_once('\n').unwrap_or(("", &cuerpo));
    assert!(
        aviso.starts_with("[mapa truncado: ") && aviso.ends_with(" caracteres]"),
        "the notice is the last line: {cuerpo}"
    );
    assert_eq!(medicion.truncado, Some(total));
    assert_eq!(medicion.chars, cuerpo.chars().count());
    assert_eq!(medicion.motivo, None);
    assert!(
        inicio.elapsed() < Duration::from_secs(10),
        "200KB ends well before the timeout"
    );
}

#[cfg(unix)]
#[test]
fn placeholders_travel_as_arguments_never_through_a_shell() {
    // Un doble que imprime cada argv recibido entre corchetes, uno por
    // línea: así se ve si un valor con espacios viajó partido.
    let d = tempfile::tempdir().unwrap();
    let proyecto = d.path().join("repo con espacio");
    std::fs::create_dir_all(proyecto.join("src")).unwrap();
    std::fs::write(proyecto.join("src/a.rs"), "a\n").unwrap();
    let proyecto = proyecto.to_str().unwrap().to_string();
    let guion = d.path().join("argv.sh");
    std::fs::write(
        &guion,
        "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]\\n' \"$a\"; done\n",
    )
    .unwrap();
    relay_core::fs::make_executable(&guion).unwrap();
    let cfg = config_toml_texto(
        &format!(
            "alta = [\"{} {{titulo}} {{worktree}} {{proyecto}} {{files}}\", \
             \"echo src/a.rs\"]\n",
            guion.display()
        ),
        4000,
        10,
    );
    let (seccion, _) = mapa::generar_alta(cfg.as_ref(), "a; rm -rf $(x) `y`", &proyecto);
    let cuerpo = seccion.expect("the double always prints");
    let lineas: Vec<&str> = cuerpo.lines().collect();
    let ruta = format!("[{proyecto}]");
    assert!(
        lineas.contains(&"[a; rm -rf $(x) `y`]"),
        "the title travels literally, not executed: {cuerpo}"
    );
    assert_eq!(
        lineas.iter().filter(|l| **l == ruta.as_str()).count(),
        2,
        "worktree and proyecto travel as one value each: {cuerpo}"
    );
    assert!(
        lineas.contains(&"[]"),
        "sin salida previa no hay archivos descubiertos: {cuerpo}"
    );
}

#[test]
fn max_archivos_uno_deja_solo_el_primero_en_el_alta() {
    let (_d, proyecto) = proyecto_con_dos_archivos();
    let cfg = config_toml_texto(
        "alta = [\"echo src/a.rs src/b.rs\", \"echo BLOQUE {file}\"]\nmax_archivos = 1\n",
        4000,
        10,
    );
    let (seccion, medicion) = mapa::generar_alta(cfg.as_ref(), "titulo t", &proyecto);
    assert_eq!(
        seccion.unwrap_or_default(),
        "src/a.rs src/b.rs\nBLOQUE src/a.rs",
        "max_archivos = 1 deja solo el primero"
    );
    assert_eq!(medicion.archivos, 1, "solo el primero cuenta");
}
