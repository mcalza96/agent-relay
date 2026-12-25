//! MAPA-COMPACTACION: after a compaction the session receives
//! `## Mapa de lo que ya cambiaste` over its changed files, once; without
//! `[mapa] compactacion` (or with a missing program) nothing is added and
//! the anchor reinjection proceeds exactly as before.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_config::proyecto::MapaCfg;
use relay_core::testkit::repo::git::run;
use relay_engine_base::lanzador::mapa::{self, MapEnvironment};
use relay_engine_servicio::despertar_ancla::{
    anclas_entregadas, anotar_ancla, anotar_mapa, debe_traer_ancla, debe_traer_mapa, filas_ancla,
    huella, mapas_entregados,
};
use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

fn config(compactacion: Option<&str>) -> MapaCfg {
    // Built from TOML like `config_toml` below (a single string is the
    // pre-list shape): this file compiles on `main`, where the list
    // tests fail by assertion on the result instead of not compiling.
    let linea = compactacion
        .map(|s| format!("compactacion = \"{s}\"\n"))
        .unwrap_or_default();
    config_toml_texto(&linea, 4000, 10).expect("la config de prueba parsea")
}

/// `[mapa]` from TOML text, `None` when it does not parse (on `main` a
/// list `compactacion` does not parse, so the new tests below fail by
/// assertion on the missing section, not by a compile/import error).
fn config_toml(compactacion: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    config_toml_texto(
        &format!("compactacion = {compactacion}\n"),
        max_chars,
        timeout_s,
    )
}

fn config_toml_texto(linea: &str, max_chars: u64, timeout_s: u64) -> Option<MapaCfg> {
    let texto = format!("[mapa]\n{linea}max_chars = {max_chars}\ntimeout_s = {timeout_s}\n");
    relay_config::proyecto::desde_texto(&texto, Path::new("proyecto.toml"))
        .ok()
        .and_then(|c| c.mapa)
}

/// A repo whose base commit holds `a.rs`/`b.rs`, then `a.rs` committed on
/// top and `b.rs` left modified: two changed files against the base.
fn repo(d: &Path) -> (std::path::PathBuf, String) {
    let wt = d.join("wt");
    std::fs::create_dir_all(&wt).unwrap();
    relay_core::testkit::repo::git::init(&wt, "a.rs", "a0\n").unwrap();
    relay_core::testkit::repo::git::commit_file(&wt, "b.rs", "b0\n", "base").unwrap();
    let base = relay_core::testkit::repo::git::commit(&wt, "HEAD").unwrap();
    std::fs::write(wt.join("a.rs"), "a1\n").unwrap();
    run(&wt, &["add", "."]);
    run(&wt, &["commit", "-qm", "a"]);
    std::fs::write(wt.join("b.rs"), "b1\n").unwrap();
    (wt, base)
}

/// Fake clock plus spawn for the shared-budget rules, shaped like
/// `RelojTopeAgotado` in `status_alta_mapa.rs` (the `generar_alta_con`
/// fake): no processes, no waiting. Each run advances the clock by its
/// scripted amount and records the program and the budget it received,
/// so «the second command never runs» and «each command gets only the
/// remaining time» are asserted on the recording, not on wall time.
enum SalidaFalsa {
    /// Like `echo`: the arguments joined with spaces.
    Eco,
    Timeout,
    SinPrograma,
}

struct CorridaFalsa {
    avance: Duration,
    salida: SalidaFalsa,
}

struct RelojFalso {
    ahora: RefCell<Instant>,
    guion: Vec<CorridaFalsa>,
    corridos: RefCell<Vec<(String, Duration)>>,
}

impl RelojFalso {
    fn nuevo(guion: Vec<CorridaFalsa>) -> Self {
        Self {
            ahora: RefCell::new(Instant::now()),
            guion,
            corridos: RefCell::new(Vec::new()),
        }
    }
}

impl MapEnvironment for RelojFalso {
    fn current_instant(&self) -> Instant {
        *self.ahora.borrow()
    }

    fn correr(
        &self,
        programa: &str,
        args: &[String],
        _dir: &str,
        tope: Duration,
    ) -> Result<String, &'static str> {
        let indice = self.corridos.borrow().len();
        self.corridos
            .borrow_mut()
            .push((programa.to_string(), tope));
        let corrida = &self.guion[indice];
        *self.ahora.borrow_mut() += corrida.avance;
        match corrida.salida {
            SalidaFalsa::Eco => Ok(args.join(" ")),
            SalidaFalsa::Timeout => Err("timeout"),
            SalidaFalsa::SinPrograma => Err("sin-programa"),
        }
    }
}

#[test]
fn compacted_session_with_two_changed_files_gets_the_section_once() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    let cfg = config(Some("echo MAPA {files}"));
    // The ticket primitive, through its top-level relay_engine_lanzador::mapa path.
    let (seccion, medicion) =
        relay_engine_lanzador::mapa::tras_compactar(Some(&cfg), &wt, &wt, &base);
    let cuerpo = seccion.expect("two changed files and echo: the section is included");
    assert!(
        cuerpo.starts_with("## Mapa de lo que ya cambiaste"),
        "{cuerpo}"
    );
    assert!(cuerpo.contains("MAPA a.rs b.rs"), "{cuerpo}");
    assert_eq!(medicion.motivo, None);
    assert_eq!(
        medicion.archivos,
        vec!["a.rs".to_string(), "b.rs".to_string()]
    );

    // Once only: the compaction probes true on the first pass; recording
    // the delivery moves the probe ts past the compaction, so a second
    // pass without a new compaction does not repeat the section.
    let sala = d.path().join("inbox");
    std::fs::create_dir_all(&sala).unwrap();
    assert!(debe_traer_mapa(Some(true)));
    assert!(!debe_traer_mapa(Some(false)));
    assert!(!debe_traer_mapa(None));
    assert!(mapas_entregados(&sala).is_empty());
    anotar_mapa(&sala, "ses-1", 1_000.0);
    assert_eq!(mapas_entregados(&sala).get("ses-1"), Some(&1_000.0));
    // A fresh compaction (probe true again against the recorded ts) is
    // the only way the section goes out a second time.
    assert!(debe_traer_mapa(Some(true)));
}

#[test]
fn without_compactacion_or_program_nothing_is_added_and_anchor_stands() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());

    let sin = config(None);
    let (seccion, medicion) = mapa::tras_compactar(Some(&sin), &wt, &wt, &base);
    assert_eq!(seccion, None, "sin [mapa] compactacion no se agrega nada");
    assert_eq!(medicion.motivo, Some("sin-config"));
    let (seccion, medicion) = mapa::tras_compactar(None, &wt, &wt, &base);
    assert_eq!(seccion, None);
    assert_eq!(medicion.motivo, Some("sin-config"));

    let roto = config(Some("relay-no-existe-xyz {files}"));
    // Fake spawn: the missing program must not depend on how long the
    // real git work before it took on a loaded machine.
    let entorno = RelojFalso::nuevo(vec![CorridaFalsa {
        avance: Duration::ZERO,
        salida: SalidaFalsa::SinPrograma,
    }]);
    let (seccion, medicion) = mapa::tras_compactar_con(Some(&roto), &wt, &wt, &base, &entorno);
    assert_eq!(seccion, None, "un comando inexistente omite el mapa");
    // Replacement: crates/relay-engine/tests/it/mapa_compactacion.rs::without_compactacion_or_program_nothing_is_added_and_anchor_stands
    assert_eq!(medicion.motivo, Some("sin-programa"));
    assert_eq!(medicion.archivos.len(), 2);
    assert_eq!(entorno.corridos.borrow().len(), 1);

    // The anchor reinjection is untouched: compacted sessions still get
    // the anchor exactly once (existing ANCLA-UNA-VEZ behavior).
    let casa = tempfile::tempdir().unwrap();
    let root = casa.path();
    let texto = "- D-1 (project): primera instrucción\n";
    let h = huella(texto);
    anotar_ancla(root, "PM-x", "ses-1", &h, 1_000.0, &filas_ancla(texto));
    let registro = anclas_entregadas(root);
    assert!(debe_traer_ancla(&registro, "PM-x", "ses-1", &h, Some(true)));
    assert!(!debe_traer_ancla(
        &registro,
        "PM-x",
        "ses-1",
        &h,
        Some(false)
    ));
    assert!(!debe_traer_ancla(&registro, "PM-x", "ses-1", &h, None));
}

#[test]
fn lista_de_dos_comandos_trae_los_dos_bloques_en_orden() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    let cfg = config_toml(
        "[\"echo PRIMERO {files}\", \"echo SEGUNDO {principal}\"]",
        4000,
        10,
    );
    let (seccion, medicion) = mapa::tras_compactar(cfg.as_ref(), &wt, &wt, &base);
    assert!(
        seccion.is_some(),
        "con dos comandos la seccion existe: {seccion:?}"
    );
    let cuerpo = seccion.unwrap_or_default();
    assert!(
        cuerpo.starts_with("## Mapa de lo que ya cambiaste"),
        "{cuerpo}"
    );
    assert!(cuerpo.contains("PRIMERO a.rs b.rs"), "{cuerpo}");
    // {principal} en empate (2 lineas cada uno) desempata alfabetico.
    assert!(cuerpo.contains("SEGUNDO a.rs"), "{cuerpo}");
    let primero = cuerpo.find("PRIMERO").unwrap_or(usize::MAX);
    let segundo = cuerpo.find("SEGUNDO").unwrap_or(usize::MAX);
    assert!(
        primero < segundo,
        "los bloques van en el orden de la lista: {cuerpo}"
    );
    assert_eq!(medicion.motivo, None);
    assert_eq!(
        medicion.archivos,
        vec!["a.rs".to_string(), "b.rs".to_string()]
    );
}

#[test]
fn si_el_primer_comando_falla_el_segundo_igual_aparece() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    let cfg = config_toml(
        "[\"relay-no-existe-xyz {files}\", \"echo SEGUNDO {files}\"]",
        4000,
        10,
    );
    let (seccion, medicion) = mapa::tras_compactar(cfg.as_ref(), &wt, &wt, &base);
    assert!(
        seccion.is_some(),
        "fail-open por comando: el segundo aparece pese al primero roto: {seccion:?}"
    );
    let cuerpo = seccion.unwrap_or_default();
    assert!(cuerpo.contains("SEGUNDO a.rs b.rs"), "{cuerpo}");
    assert_eq!(medicion.motivo, Some("sin-programa"));
    assert_eq!(medicion.proveedor, "relay-no-existe-xyz,echo");
}

#[test]
fn principal_elige_mas_lineas_cambiadas_y_desempata_alfabetico() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    let cfg = config_toml("\"echo PRINCIPAL {principal}\"", 4000, 10);
    // repo(): a.rs committed (+1/-1) y b.rs sin commitear (+1/-1):
    // empate a 2 lineas cambiadas -> orden alfabetico, a.rs.
    let (seccion, _) = mapa::tras_compactar(cfg.as_ref(), &wt, &wt, &base);
    assert!(
        seccion
            .as_deref()
            .is_some_and(|c| c.contains("PRINCIPAL a.rs")),
        "en empate manda el alfabetico: {seccion:?}"
    );
    // b.rs pasa a 5 lineas en el worktree (+4/-0 sobre HEAD): gana.
    std::fs::write(wt.join("b.rs"), "b1\nb2\nb3\nb4\nb5\n").unwrap();
    let (seccion, _) = mapa::tras_compactar(cfg.as_ref(), &wt, &wt, &base);
    assert!(
        seccion
            .as_deref()
            .is_some_and(|c| c.contains("PRINCIPAL b.rs")),
        "el archivo con mas lineas cambiadas es el principal: {seccion:?}"
    );
}

#[test]
fn timeout_es_total_un_comando_sin_tiempo_se_omite_con_motivo() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    // El primero consume todo el presupuesto (1 s en el reloj falso):
    // el segundo nunca corre, sin pasar el tope total.
    let cfg = config_toml(
        "[\"lento-a {files}\", \"lento-b SEGUNDO {files}\"]",
        4000,
        1,
    );
    let entorno = RelojFalso::nuevo(vec![CorridaFalsa {
        avance: Duration::from_secs(1),
        salida: SalidaFalsa::Timeout,
    }]);
    let (seccion, medicion) = mapa::tras_compactar_con(cfg.as_ref(), &wt, &wt, &base, &entorno);
    assert_eq!(seccion, None, "sin presupuesto el segundo se omite");
    assert_eq!(medicion.motivo, Some("timeout"));
    // Replacement: crates/relay-engine/tests/it/mapa_compactacion.rs::timeout_es_total_un_comando_sin_tiempo_se_omite_con_motivo
    assert_eq!(
        *entorno.corridos.borrow(),
        vec![("lento-a".to_string(), Duration::from_secs(1))],
        "el primero agota el tope y el segundo nunca corre"
    );
    assert_eq!(medicion.ms, 1000, "el tope es total, no por comando");
    // El primero termina a los 400 ms y el segundo recibe solo el
    // resto (600 ms): su bloque se omite con motivo timeout y el
    // primero igual aparece.
    let cfg = config_toml(
        "[\"rapido-a PRIMERO {files}\", \"lento-b SEGUNDO {files}\"]",
        4000,
        1,
    );
    let entorno = RelojFalso::nuevo(vec![
        CorridaFalsa {
            avance: Duration::from_millis(400),
            salida: SalidaFalsa::Eco,
        },
        CorridaFalsa {
            avance: Duration::from_millis(600),
            salida: SalidaFalsa::Timeout,
        },
    ]);
    let (seccion, medicion) = mapa::tras_compactar_con(cfg.as_ref(), &wt, &wt, &base, &entorno);
    assert!(
        seccion
            .as_deref()
            .is_some_and(|c| c.contains("PRIMERO a.rs b.rs")),
        "el primer bloque aparece: {seccion:?}"
    );
    assert_eq!(medicion.motivo, Some("timeout"));
    // Replacement: crates/relay-engine/tests/it/mapa_compactacion.rs::timeout_es_total_un_comando_sin_tiempo_se_omite_con_motivo
    assert_eq!(
        *entorno.corridos.borrow(),
        vec![
            ("rapido-a".to_string(), Duration::from_secs(1)),
            ("lento-b".to_string(), Duration::from_millis(600)),
        ],
        "cada comando recibe solo el tiempo restante"
    );
    assert_eq!(medicion.ms, 1000, "el segundo no pasa el tope total");
}

#[test]
fn max_chars_cubre_el_total_con_aviso_y_truncado() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    let cfg = config_toml(
        "[\"echo AAAAAAAAAAAAAAAAAAAA\", \"echo BBBBBBBBBBBBBBBBBBBB\"]",
        10,
        10,
    );
    let (seccion, medicion) = mapa::tras_compactar(cfg.as_ref(), &wt, &wt, &base);
    assert!(seccion.is_some(), "la seccion existe: {seccion:?}");
    let cuerpo = seccion.unwrap_or_default();
    let bloque = cuerpo
        .strip_prefix("## Mapa de lo que ya cambiaste\n\n")
        .unwrap_or(&cuerpo);
    // 20 + 2 + 20 = 42 sobre un tope de 10: ni el aviso cabe entero.
    assert_eq!(bloque, "\n[mapa truncado: 0 de 42 caracteres]", "{cuerpo}");
    assert_eq!(medicion.truncado, Some(42));
    assert_eq!(medicion.chars, bloque.chars().count());
    assert_eq!(medicion.motivo, None);
    // La medición en el tick.log lleva el total sin cortar.
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(".lanzar")).unwrap();
    mapa::registrar_compactacion(root.path(), "ses-po", &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(
        tick.contains("mapa-compactacion sesion=ses-po proveedor=echo-echo archivos=a.rs,b.rs"),
        "{tick}"
    );
    assert!(tick.contains("truncado=42"), "{tick}");
}

#[test]
fn compactacion_bajo_el_tope_no_avisa_ni_mide_truncado() {
    let d = tempfile::tempdir().unwrap();
    let (wt, base) = repo(d.path());
    let cfg = config_toml(
        "[\"echo AAAAAAAAAAAAAAAAAAAA\", \"echo BBBBBBBBBBBBBBBBBBBB\"]",
        4000,
        10,
    );
    let (seccion, medicion) = mapa::tras_compactar(cfg.as_ref(), &wt, &wt, &base);
    let cuerpo = seccion.expect("bajo el tope la seccion existe");
    assert!(
        cuerpo.contains("AAAAAAAAAAAAAAAAAAAA") && cuerpo.contains("BBBBBBBBBBBBBBBBBBBB"),
        "{cuerpo}"
    );
    assert!(
        !cuerpo.contains("[mapa truncado:"),
        "bajo el tope no hay aviso: {cuerpo}"
    );
    assert_eq!(medicion.truncado, None);
    assert_eq!(medicion.motivo, None);
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join(".lanzar")).unwrap();
    mapa::registrar_compactacion(root.path(), "ses-po", &medicion);
    let tick = std::fs::read_to_string(root.path().join(".lanzar").join("tick.log")).unwrap();
    assert!(!tick.contains("truncado"), "{tick}");
}
