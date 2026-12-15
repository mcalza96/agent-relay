//! ALTA-MAPA: `relay status alta` runs `[mapa] alta` over the files the
//! alta commands themselves name and prints it after the `alta en` line,
//! fail-open.
//!
//! End to end over the built binary: a `{file}` command runs once per
//! file discovered in the earlier commands' stdout, a missing config or
//! program leaves the alta identical, and the total timeout cuts before
//! the second file.
#![allow(clippy::expect_used)]

use relay_engine::lanzador::mapa::{self, EntornoAlta};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// A fake project (sibling of the gestion, declared in its config) and a
/// gestion holding one ticket without any `## Files` section;
/// `en_proyecto` are the files that really exist under the project.
/// `mapa` is the raw `[mapa]` fragment (or empty) for the project config.
fn escenario(mapa: &str, en_proyecto: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let proyecto = tmp.path().join("proyecto");
    let gestion = tmp.path().join("gestion");
    let epica = gestion.join("epic-ejemplo");
    std::fs::create_dir_all(epica.join("tickets")).expect("tickets");
    std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("config dir");
    for f in en_proyecto {
        let ruta = proyecto.join(f);
        std::fs::create_dir_all(ruta.parent().expect("padre")).expect("carpeta");
        std::fs::write(ruta, "// existe\n").expect("archivo");
    }
    std::fs::write(
        epica.join("tickets").join("NUEVO-MAPA.md"),
        "# NUEVO-MAPA\n\ncuerpo sin seccion de archivos\n",
    )
    .expect("ticket");
    std::fs::write(
        epica.join("STATUS.md"),
        "# STATUS · epic-ejemplo\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n",
    )
    .expect("STATUS.md");
    let config = format!(
        "gestion = \"{}\"\n{mapa}",
        gestion
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    );
    std::fs::write(proyecto.join(".agent-relay").join("proyecto.toml"), config)
        .expect("proyecto.toml");
    (tmp, gestion, proyecto)
}

fn mapa_toml(alta: &str, max_chars: u64, timeout_s: u64) -> String {
    format!("[mapa]\ncomando = \"echo lanzamiento\"\nalta = {alta}\nmax_chars = {max_chars}\ntimeout_s = {timeout_s}\n")
}

fn alta(g: &Path) -> std::process::Output {
    Command::new(binario())
        .args([
            "status",
            "alta",
            &g.to_string_lossy(),
            "NUEVO-MAPA",
            "--titulo",
            "Algo",
            "--pm",
            "PM-calidad",
        ])
        .output()
        .expect("el binario relay corre")
}

fn salida_texto(salida: &std::process::Output) -> String {
    String::from_utf8_lossy(&salida.stdout).into_owned()
}

fn tick_log(g: &Path) -> String {
    std::fs::read_to_string(g.join("inbox").join(".lanzar").join("tick.log")).unwrap_or_default()
}

fn tiene_fila(g: &Path) -> bool {
    let texto = std::fs::read_to_string(g.join("epic-ejemplo").join("STATUS.md")).expect("STATUS");
    texto.contains("| NUEVO-MAPA ")
}

#[test]
fn ticket_sin_files_imprime_el_mapa_cuando_el_primero_nombra_archivos() {
    let (_tmp, g, _proyecto) = escenario(
        &mapa_toml(
            "[\"echo src/existe.rs src/fantasma.rs\", \"echo MAPA-ALTA {file}\"]",
            4000,
            10,
        ),
        &["src/existe.rs"],
    );
    let salida = alta(&g);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0: {}",
        String::from_utf8_lossy(&salida.stderr)
    );
    let texto = salida_texto(&salida);
    assert!(
        !texto.contains("## Files"),
        "el ticket no trae seccion de archivos: {texto}"
    );
    assert_eq!(
        texto.matches("MAPA-ALTA").count(),
        1,
        "corre una vez: {texto}"
    );
    assert!(
        texto.contains("MAPA-ALTA src/existe.rs"),
        "con el archivo que existe: {texto}"
    );
    assert!(
        !texto.contains("MAPA-ALTA src/fantasma"),
        "sin el inexistente: {texto}"
    );
    let (i_alta, i_titulo, i_mapa) = (
        texto.find("alta en").expect("línea de alta"),
        texto
            .find("Mapa de los Files: revisa quién los usa fuera de Files y sus gemelos")
            .expect("título del mapa"),
        texto.find("MAPA-ALTA").expect("salida del mapa"),
    );
    assert!(
        i_alta < i_titulo && i_titulo < i_mapa,
        "el mapa va después del alta en: {texto}"
    );
    assert!(tiene_fila(&g), "la fila quedó");
    let tick = tick_log(&g);
    assert!(
        tick.contains("mapa-alta proveedor=echo archivos=1"),
        "medición con archivos: {tick}"
    );
    assert!(
        tick.contains("chars=") && tick.contains("ms="),
        "medición con chars y ms: {tick}"
    );
}

#[test]
fn sin_mapa_alta_o_con_comando_inexistente_el_alta_pasa_identica() {
    // Sin clave `alta` en [mapa].
    let (_tmp, g, _proyecto) = escenario(
        "[mapa]\ncomando = \"echo lanzamiento\"\nmax_chars = 4000\ntimeout_s = 10\n",
        &["src/existe.rs"],
    );
    let salida = alta(&g);
    assert_eq!(salida.status.code(), Some(0), "rc 0 sin alta");
    let texto = salida_texto(&salida);
    assert_eq!(
        texto.lines().count(),
        1,
        "solo la línea de alta, sin texto de mapa: {texto}"
    );
    assert!(texto.contains("alta en"), "la línea de alta: {texto}");
    assert!(tiene_fila(&g), "la fila quedó");
    assert!(
        tick_log(&g).contains("mapa-alta omitido"),
        "medición del omitido: {}",
        tick_log(&g)
    );
    assert!(
        tick_log(&g).contains("motivo=sin-config"),
        "motivo sin-config: {}",
        tick_log(&g)
    );

    // Con un programa que no existe.
    let (_tmp, g, _proyecto) = escenario(
        &mapa_toml("\"relay-comando-que-no-existe-xyz {file}\"", 4000, 10),
        &["src/existe.rs"],
    );
    let salida = alta(&g);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "rc 0 con comando inexistente"
    );
    let texto = salida_texto(&salida);
    assert_eq!(texto.lines().count(), 1, "alta idéntica: {texto}");
    assert!(!texto.contains("Mapa de los Files"), "sin mapa: {texto}");
    assert!(tiene_fila(&g), "la fila quedó");
    assert!(
        tick_log(&g).contains("motivo=sin-archivos"),
        "sin stdout previo no hay archivos: {}",
        tick_log(&g)
    );
}

/// Fake clock plus spawn for the total-budget rule: no processes, no
/// sleeps. The discovery run names two files; the first per-file run
/// eats the whole budget and times out, so the second never starts.
struct RelojTopeAgotado {
    ahora: RefCell<Instant>,
    tope: Duration,
    corridos: RefCell<Vec<String>>,
}

impl EntornoAlta for RelojTopeAgotado {
    fn current_instant(&self) -> Instant {
        *self.ahora.borrow()
    }

    fn correr(
        &self,
        _programa: &str,
        args: &[String],
        _dir: &str,
        _tope: Duration,
    ) -> Result<String, &'static str> {
        if args.len() == 2 && args[0] == "src/a.rs" && args[1] == "src/b.rs" {
            return Ok("src/a.rs src/b.rs".to_string());
        }
        let archivo = args.last().cloned().unwrap_or_default();
        self.corridos.borrow_mut().push(archivo);
        *self.ahora.borrow_mut() += self.tope;
        Err("timeout")
    }
}

#[test]
fn el_tope_total_corta_antes_del_segundo_archivo_si_el_primero_agota_el_timeout() {
    let (_tmp, g, proyecto) = escenario(
        &mapa_toml(
            "[\"echo src/a.rs src/b.rs\", \"echo MAPA {file}\"]",
            4000,
            1,
        ),
        &["src/a.rs", "src/b.rs"],
    );
    let cfg = relay_config::proyecto::leer(&proyecto)
        .ok()
        .and_then(|c| c.mapa);
    let proyecto_txt = proyecto.to_string_lossy().into_owned();
    let entorno = RelojTopeAgotado {
        ahora: RefCell::new(Instant::now()),
        tope: Duration::from_secs(1),
        corridos: RefCell::new(Vec::new()),
    };
    // `generar_alta_con` never fails: fail-open omits the map (None, so
    // the binary prints no section) and the registration keeps rc 0.
    let (seccion, medicion) = mapa::generar_alta_con(cfg.as_ref(), "Algo", &proyecto_txt, &entorno);
    assert!(seccion.is_none(), "sin mapa: {seccion:?}");
    assert_eq!(
        medicion.motivo,
        Some("timeout"),
        "el primer archivo agota el tope: {medicion:?}"
    );
    assert_eq!(
        *entorno.corridos.borrow(),
        vec!["src/a.rs".to_string()],
        "el primero agota el tope y el segundo nunca corre"
    );
    assert!(
        !entorno
            .corridos
            .borrow()
            .iter()
            .any(|a| a.contains("src/b.rs")),
        "el segundo archivo nunca corre: {:?}",
        entorno.corridos.borrow()
    );
    mapa::registrar_alta(&g.join("inbox"), &medicion);
    assert!(
        tick_log(&g).contains("motivo=timeout"),
        "medición con timeout: {}",
        tick_log(&g)
    );
}

#[test]
fn comando_unico_que_nombra_un_archivo_corre_una_vez_y_max_chars_corta() {
    let (_tmp, g, _proyecto) = escenario(
        &mapa_toml("\"echo MAPA-UNICO src/a.rs src/b.rs\"", 4000, 10),
        &["src/a.rs", "src/b.rs"],
    );
    let salida = alta(&g);
    assert_eq!(salida.status.code(), Some(0), "rc 0");
    let texto = salida_texto(&salida);
    assert_eq!(
        texto.matches("MAPA-UNICO").count(),
        1,
        "una sola vez: {texto}"
    );
    assert!(
        texto.contains("src/a.rs src/b.rs"),
        "el stdout nombra los archivos: {texto}"
    );
    assert!(
        !texto.contains("[mapa truncado:"),
        "bajo el tope no hay aviso: {texto}"
    );

    let (_tmp, g, _proyecto) = escenario(
        &mapa_toml("\"echo 0123456789ABCDEF src/a.rs\"", 5, 10),
        &["src/a.rs"],
    );
    let salida = alta(&g);
    assert_eq!(salida.status.code(), Some(0), "rc 0");
    let texto = salida_texto(&salida);
    // 16 + 1 + 8 = 25 sobre un tope de 5: ni el aviso cabe entero.
    assert!(
        texto.contains("[mapa truncado: 0 de 25 caracteres]"),
        "avisa el corte: {texto}"
    );
    assert!(!texto.contains("56789"), "sin lo que pasa el tope: {texto}");
    assert!(
        tick_log(&g).contains("truncado=25"),
        "la medición lleva el total: {}",
        tick_log(&g)
    );
}
