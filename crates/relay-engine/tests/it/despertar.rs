//! RUST-54 wake nucleus: one notice wakes once, the anchor arrives once.
//!
//! Criterion 1 runs here against the fake harness from
//! `relay-harness::testkit`: a single notice to a sleeping mailbox produces
//! exactly one wake, and after compaction the anchor comes exactly once.
//! The remaining tests replace the deleted Python orphans case by case
//! (see the report's Replacement lines).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::despertar::{
    bucle, decidir_ronda, es_agrupable, etiqueta_de, Directiva, NoLeido, Puerta, Ronda,
};
use relay_engine::despertar_ancla::{
    anclas_entregadas, anotar_ancla, debe_traer_ancla, diferencia, entregar_efecto, filas_ancla,
    huella, motivo_ancla, MotivoAncla,
};
use relay_engine::despertar_cuota::{
    bloqueo_nuevos, cuota_atender, cuota_hasta, cuota_reencolados, iso_segundos,
    procesos_candidatos,
};
use relay_engine::despertar_log::{
    cola_log, estampa, ids_anunciados, parsear_estampa, registrar, ultimo_despertar,
};
use relay_harness::testkit::FalsoHarness;
use std::collections::{HashMap, HashSet};

fn ronda_base() -> Ronda {
    Ronda {
        mensajes: vec![NoLeido {
            id: "M-1".to_string(),
            texto: "[aviso] hola".to_string(),
        }],
        anunciados: HashSet::new(),
        sid: Some("ses-1".to_string()),
        despertable: true,
        no_despertable_ya: false,
        ultimo: None,
        ahora: 1_000.0,
        ventana_s: 0.0,
        ocupada: false,
    }
}

fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

// Criterion 1a: one notice to a sleeping mailbox produces exactly one wake.
#[test]
fn un_aviso_a_buzon_dormido_produce_exactamente_un_despertar() {
    let casa = tempdir();
    let root = casa.path();
    let mut harness = FalsoHarness::nuevo().con_sesion("PM-x", "ses-1");
    let sin_leer = vec![NoLeido {
        id: "M-1".to_string(),
        texto: "[aviso] M-1".to_string(),
    }];
    let mut no_leidos = || sin_leer.clone();
    let anunciados = |sid: &str| {
        let texto = std::fs::read_to_string(relay_engine::despertar_log::ruta_log(root))
            .unwrap_or_default();
        ids_anunciados(&texto, "PM-x", sid)
    };
    let mut decisiones = Vec::new();
    {
        let mut construir =
            |ids: &[String]| (format!("despierta: {}", ids.join(" ")), ids.to_vec());
        let mut registrar_linea = |que: &str| {
            decisiones.push(que.to_string());
            registrar(root, "PM-x", que, 1_000.0, 0).expect("registra");
        };
        let sin_sesion = || "skipped: sin sesion".to_string();
        let mut puerta = Puerta {
            construir_aviso: &mut construir,
            registrar_decision: &mut registrar_linea,
            mensaje_sin_sesion: &sin_sesion,
            observar_ronda: None,
            avisar_sin_sesion: None,
            tras_entregar: None,
        };
        let linea = bucle(
            root,
            "PM-x",
            &mut harness,
            &mut no_leidos,
            &anunciados,
            &mut puerta,
            0.0,
            &|| 1_000.0,
        );
        // Like the Python loop: after delivering, the next round finds
        // everything announced and reports nothing new; the single wake is
        // the recorded decision.
        assert_eq!(linea, "nothing new unread");
    }
    assert_eq!(harness.entregados().len(), 1);
    assert_eq!(harness.entregados()[0].0, "ses-1");
    assert_eq!(decisiones, vec!["woke ses-1 for M-1".to_string()]);
}

// Criterion 1b: after compaction the anchor arrives exactly once.
#[test]
fn tras_compactar_se_trae_el_ancla_una_vez() {
    let casa = tempdir();
    let root = casa.path();
    let texto = "| Id | Status |\n| D-1 | open |\n";
    let h = huella(texto);
    // New session: the anchor goes out (condition a).
    let mut registro = anclas_entregadas(root);
    assert!(debe_traer_ancla(&registro, "PM-x", "ses-1", &h, None));
    anotar_ancla(root, "PM-x", "ses-1", &h, 1_000.0, &filas_ancla(texto));
    // Same hash, no compaction: nothing new (exactly once).
    registro = anclas_entregadas(root);
    assert!(!debe_traer_ancla(
        &registro,
        "PM-x",
        "ses-1",
        &h,
        Some(false)
    ));
    assert!(!debe_traer_ancla(&registro, "PM-x", "ses-1", &h, None));
    // The session compacted: the anchor goes out again (condition c), once.
    assert!(debe_traer_ancla(&registro, "PM-x", "ses-1", &h, Some(true)));
    assert_eq!(
        motivo_ancla(&registro, "PM-x", "ses-1", &h, Some(true)),
        Some(MotivoAncla::Compacto)
    );
    anotar_ancla(root, "PM-x", "ses-1", &h, 2_000.0, &filas_ancla(texto));
    registro = anclas_entregadas(root);
    assert!(!debe_traer_ancla(
        &registro,
        "PM-x",
        "ses-1",
        &h,
        Some(false)
    ));
    // Changed hash: the anchor goes out again (condition b), trimmed to new rows.
    let texto2 = "| Id | Status |\n| D-1 | done |\n| D-2 | open |\n";
    let h2 = huella(texto2);
    assert_eq!(
        motivo_ancla(&registro, "PM-x", "ses-1", &h2, Some(false)),
        Some(MotivoAncla::Cambiada)
    );
    let entrega = diferencia(texto2, Some(&filas_ancla(texto)));
    assert!(entrega.contains("D-2"));
    assert!(entrega.contains("| D-1 | done |")); // changed rows come along too
    assert!(entrega.starts_with("Cambio de ancla"));
}

// Round decisions: the nucleus decides, the caller executes.
#[test]
fn ronda_sin_mensajes_o_todo_anunciado_no_hace_nada() {
    let mut vacia = ronda_base();
    vacia.mensajes.clear();
    assert_eq!(decidir_ronda(&vacia), Directiva::NadaNuevo);
    let mut anunciado = ronda_base();
    anunciado.anunciados.insert("M-1".to_string());
    assert_eq!(decidir_ronda(&anunciado), Directiva::NadaNuevo);
}

#[test]
fn ronda_sin_sesion_pide_el_mensaje_sin_sesion() {
    let mut ronda = ronda_base();
    ronda.sid = None;
    assert_eq!(decidir_ronda(&ronda), Directiva::SinSesion);
}

#[test]
fn ronda_no_despertable_se_marca_y_no_insiste() {
    let mut ronda = ronda_base();
    ronda.despertable = false;
    assert_eq!(decidir_ronda(&ronda), Directiva::NoDespertable);
    ronda.no_despertable_ya = true;
    // Already logged: report the same line, never record it twice.
    assert_eq!(decidir_ronda(&ronda), Directiva::NoDespertableYa);
}

#[test]
fn ronda_agrupada_espera_solo_con_ventana_y_despertar_reciente() {
    let ronda = ronda_base();
    assert_eq!(decidir_ronda(&ronda), Directiva::Entregar);
    let mut agrupada = ronda_base();
    agrupada.ventana_s = 300.0;
    agrupada.ultimo = Some(900.0);
    agrupada.ahora = 1_000.0;
    assert_eq!(
        decidir_ronda(&agrupada),
        Directiva::Agrupado {
            nuevos: vec!["M-1".to_string()]
        }
    );
    // Stale wake: delivers. Disabled window: delivers. Mixed tags: delivers.
    let mut vieja = agrupada.clone();
    vieja.ultimo = Some(100.0);
    assert_eq!(decidir_ronda(&vieja), Directiva::Entregar);
    let mut sin_ventana = agrupada.clone();
    sin_ventana.ventana_s = 0.0;
    assert_eq!(decidir_ronda(&sin_ventana), Directiva::Entregar);
    let mut mixta = agrupada.clone();
    mixta.mensajes.push(NoLeido {
        id: "M-9".to_string(),
        texto: "urgente sin etiqueta".to_string(),
    });
    assert_eq!(decidir_ronda(&mixta), Directiva::Entregar);
}

#[test]
fn ronda_ocupada_termina_sin_entregar() {
    let mut ronda = ronda_base();
    ronda.ocupada = true;
    assert_eq!(decidir_ronda(&ronda), Directiva::Ocupada);
    let casa = tempdir();
    let root = casa.path();
    let mut harness = FalsoHarness::nuevo()
        .con_sesion("PM-x", "ses-1")
        .con_ocupada("ses-1");
    let mut no_leidos = || {
        vec![NoLeido {
            id: "M-1".to_string(),
            texto: "hola".to_string(),
        }]
    };
    let anunciados = |_: &str| HashSet::new();
    let mut decisiones = Vec::new();
    let mut construir = |ids: &[String]| (String::new(), ids.to_vec());
    let mut registrar_linea = |que: &str| decisiones.push(que.to_string());
    let sin_sesion = || String::new();
    let mut puerta = Puerta {
        construir_aviso: &mut construir,
        registrar_decision: &mut registrar_linea,
        mensaje_sin_sesion: &sin_sesion,
        observar_ronda: None,
        avisar_sin_sesion: None,
        tras_entregar: None,
    };
    let linea = bucle(
        root,
        "PM-x",
        &mut harness,
        &mut no_leidos,
        &anunciados,
        &mut puerta,
        0.0,
        &|| 0.0,
    );
    assert_eq!(linea, "busy: ses-1");
    assert!(harness.entregados().is_empty());
}

#[test]
fn bucle_con_anunciados_congelados_choca_con_el_tope() {
    let casa = tempdir();
    let root = casa.path();
    let mut harness = FalsoHarness::nuevo().con_sesion("PM-x", "ses-1");
    let mut no_leidos = || {
        vec![NoLeido {
            id: "M-1".to_string(),
            texto: "hola".to_string(),
        }]
    };
    let anunciados = |_: &str| HashSet::new();
    let mut decisiones = Vec::new();
    let mut construir = |ids: &[String]| ("aviso".to_string(), ids.to_vec());
    let mut registrar_linea = |que: &str| decisiones.push(que.to_string());
    let sin_sesion = || String::new();
    let mut puerta = Puerta {
        construir_aviso: &mut construir,
        registrar_decision: &mut registrar_linea,
        mensaje_sin_sesion: &sin_sesion,
        observar_ronda: None,
        avisar_sin_sesion: None,
        tras_entregar: None,
    };
    let linea = bucle(
        root,
        "PM-x",
        &mut harness,
        &mut no_leidos,
        &anunciados,
        &mut puerta,
        0.0,
        &|| 0.0,
    );
    assert!(linea.starts_with("error: tope de rondas (100)"));
    assert_eq!(harness.entregados().len(), 100);
}

// Labels, stamps and the log tail.
#[test]
fn etiquetas_y_estampas() {
    assert_eq!(etiqueta_de("[Aviso] hola"), "aviso");
    assert_eq!(etiqueta_de("sin etiqueta"), "");
    assert!(es_agrupable("[oportunidades] x"));
    assert!(!es_agrupable("[bloqueo] x"));
    let sello = estampa(1_764_000_000.0, -10_800);
    assert!(sello.ends_with(" -0300"));
    let ts = parsear_estampa(&sello).expect("redonda");
    assert!((ts - 1_764_000_000.0).abs() < 60.0);
    assert_eq!(parsear_estampa("no es fecha"), None);
}

#[test]
fn log_ids_ultimo_y_registro() {
    let casa = tempdir();
    let root = casa.path();
    registrar(root, "PM-x", "woke ses-1 for M-1 M-2", 1_000.0, 0).expect("registra");
    registrar(root, "PM-x", "busy: ses-1", 1_100.0, 0).expect("registra");
    let texto = std::fs::read_to_string(relay_engine::despertar_log::ruta_log(root)).expect("log");
    assert_eq!(
        ids_anunciados(&texto, "PM-x", "ses-1"),
        HashSet::from(["M-1".to_string(), "M-2".to_string()])
    );
    assert!(ids_anunciados(&texto, "PM-x", "otra").is_empty());
    let crudo = texto.as_bytes().to_vec();
    // Stamps only carry minutes (same `%H:%M` shape as the Python log).
    assert_eq!(ultimo_despertar(cola_log(&crudo), "PM-x"), Some(960.0));
    // Beyond the tail window only old wakes remain: the cut costs nothing.
    let mut grande = vec![b'x'; relay_engine::despertar_log::COLA_BYTES];
    grande.extend_from_slice(b"\n2026-12-06 14:11 +0000 PM-x woke ses-1 for M-9\n");
    assert_eq!(
        ultimo_despertar(cola_log(&grande), "PM-x"),
        parsear_estampa("2026-12-06 14:11 +0000")
    );
}

// Quota: the nucleus decides, the mailbox file and the send stay out.
#[test]
fn cuota_hasta_solo_vigente() {
    let marca = serde_json::json!({"hasta": "2026-12-06T15:00:00+00:00"});
    assert_eq!(
        cuota_hasta(Some(&marca), 1_000.0),
        parsear_iso_helper("2026-12-06T15:00:00+00:00")
    );
    assert_eq!(cuota_hasta(Some(&marca), 1_800_000_000.0), None);
    assert_eq!(cuota_hasta(None, 0.0), None);
}

#[test]
fn cuota_atender_crea_una_sola_marca_y_avisa() {
    let sesiones = vec!["p1".to_string(), "p2".to_string()];
    let primera = cuota_atender(None, "opencode", "2026-12-06T15:00:00+00:00", &sesiones);
    assert_eq!(primera.get("creada"), Some(&serde_json::Value::Bool(true)));
    let marca = primera.get("marca").expect("marca");
    assert_eq!(
        marca.get("hasta").and_then(|v| v.as_str()),
        Some("2026-12-06T15:00:00+00:00")
    );
    let texto = primera
        .get("texto")
        .and_then(|v| v.as_str())
        .expect("texto");
    assert!(texto.contains("opencode") && texto.contains("p1, p2") && texto.contains("2 devs"));
    // The mark keeps the full ISO; the text truncates to seconds with offset.
    let micro = cuota_atender(
        None,
        "opencode",
        "2026-12-06T15:00:00.123456+00:00",
        &sesiones,
    );
    assert_eq!(
        micro
            .get("marca")
            .and_then(|m| m.get("hasta"))
            .and_then(|v| v.as_str()),
        Some("2026-12-06T15:00:00.123456+00:00")
    );
    assert!(micro
        .get("texto")
        .and_then(|v| v.as_str())
        .expect("texto")
        .contains("se reanuda 2026-12-06T15:00:00+00:00;"));
    assert_eq!(iso_segundos("2026-12-06T15:00:00Z"), "2026-12-06T15:00:00Z");
    assert_eq!(
        cuota_atender(
            Some(marca),
            "opencode",
            "2026-12-06T15:00:00+00:00",
            &sesiones
        )
        .get("creada"),
        Some(&serde_json::Value::Bool(false))
    );
    // An explicit JSON null is "no mark" (the bridge sends null when the
    // file is missing): it must create, like `None`.
    assert_eq!(
        cuota_atender(
            Some(&serde_json::Value::Null),
            "opencode",
            "2026-12-06T15:00:00+00:00",
            &sesiones
        )
        .get("creada"),
        Some(&serde_json::Value::Bool(true))
    );
}

#[test]
fn cuota_reanuda_exactamente_las_sesiones_de_la_marca() {
    let marca = serde_json::json!({"sesiones": ["a", "b", "a", "z"]});
    let registros = vec![
        serde_json::json!({"session": "b", "id": "B"}),
        serde_json::json!({"session": "a", "id": "A"}),
    ];
    assert_eq!(
        cuota_reencolados(&marca, &registros),
        vec!["a".to_string(), "b".to_string()]
            .into_iter()
            .map(|s| if s == "a" { "A" } else { "B" }.to_string())
            .collect::<Vec<_>>()
    );
}

// Blockage and process selection.
#[test]
fn bloqueo_solo_lo_nuevo_no_wake_y_sin_leer() {
    let mensajes = vec![
        serde_json::json!({"id": "M-1", "sender": "wake", "unread": true, "sent": "ayer"}),
        serde_json::json!({"id": "M-2", "sender": "PM-a", "unread": true, "sent": "hoy"}),
        serde_json::json!({"id": "M-3", "sender": "PM-a", "unread": false, "sent": "hoy"}),
    ];
    let enviados = HashSet::from(["PM-x M-2".to_string()]);
    assert!(bloqueo_nuevos(&mensajes, &enviados, "PM-x").is_empty());
    let enviados = HashSet::new();
    let nuevos = bloqueo_nuevos(&mensajes, &enviados, "PM-x");
    assert_eq!(nuevos.len(), 1);
    assert_eq!(nuevos[0].get("id").and_then(|v| v.as_str()), Some("M-2"));
}

#[test]
fn procesos_candidatos_por_cwd_y_script() {
    let vistos = HashMap::from([(10, "/repo/wt-1".to_string()), (11, "/otro".to_string())]);
    let scripts = HashMap::from([(12, vec!["/repo/wt-1/dev.py".to_string()])]);
    assert_eq!(
        procesos_candidatos(&vistos, &scripts, "/repo/wt-1"),
        vec![10, 12]
    );
    assert!(procesos_candidatos(&vistos, &HashMap::new(), "/nada").is_empty());
}

// Service freshness decision (retired orchestration, kept decision).
#[test]
fn efecto_despertar_pasa_por_el_harness() {
    let efecto = relay_core::Efecto::despertar("PM-x", "ses-1");
    let mut libre = FalsoHarness::nuevo().con_sesion("PM-x", "ses-1");
    let (buzon, sesion) = match &efecto {
        relay_core::Efecto::Despertar { buzon, sesion } => (buzon.clone(), sesion.clone()),
        _ => panic!("despertar"),
    };
    assert!(entregar_efecto(&buzon, &sesion, "aviso", &mut libre));
    assert_eq!(libre.entregados().len(), 1);
    let mut ocupada = FalsoHarness::nuevo()
        .con_sesion("PM-x", "ses-1")
        .con_ocupada("ses-1");
    assert!(!entregar_efecto(&buzon, &sesion, "aviso", &mut ocupada));
    assert!(ocupada.entregados().is_empty());
}

fn parsear_iso_helper(texto: &str) -> Option<f64> {
    relay_engine::despertar_cuota::parsear_iso(texto)
}
// Parity with the pre-bridge Python (`fixtures/despertar-paridad.json`).
//
// Captured by running the pre-ticket `wakeup/wake_core.py` + `wake_loop.py`
// (from `git HEAD`) over fixed inputs with a frozen clock and `TZ=UTC`
// (`/tmp/gen_paridad.py`, one-shot, not committed). The Rust side replays
// the same loop through its own doubles and must answer identically.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

fn paridad() -> serde_json::Value {
    let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("despertar-paridad.json");
    serde_json::from_str(&std::fs::read_to_string(ruta).unwrap()).unwrap()
}

/// Scripted double mirroring the generator: deliveries announce (unless
/// frozen), everything else is preloaded. No processes, no clock.
struct DobleParidad {
    sid: Option<String>,
    ocupada: bool,
    despertable: bool,
    anunciadas: Rc<RefCell<std::collections::HashSet<String>>>,
    congela: bool,
    entregados: Vec<(String, String)>,
}

impl relay_harness::Harness for DobleParidad {
    fn encontrar_sesion(&self, _buzon: &str) -> Option<String> {
        self.sid.clone()
    }
    fn ocupada(&self, _sesion: &str) -> bool {
        self.ocupada
    }
    fn despertable(&self, _sesion: &str) -> bool {
        self.despertable
    }
    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool {
        self.entregados
            .push((sesion.to_string(), aviso.to_string()));
        if !self.congela {
            let ids: Vec<String> = aviso
                .strip_prefix("aviso ")
                .unwrap_or("")
                .split(',')
                .map(str::to_string)
                .collect();
            self.anunciadas.borrow_mut().extend(ids);
        }
        true
    }
}

/// Replays one fixture round case through the real loop.
fn corre_caso(
    caso: &serde_json::Value,
    congela: bool,
) -> (String, Vec<(String, String)>, Vec<String>) {
    let casa = tempdir();
    let root = casa.path();
    for linea in caso.get("log_previo").and_then(|v| v.as_array()).unwrap() {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(relay_engine::despertar_log::ruta_log(root))
            .unwrap();
        writeln!(f, "{}", linea.as_str().unwrap()).unwrap();
    }
    let sid = caso.get("sid").and_then(|v| v.as_str()).map(str::to_string);
    let anunciadas = Rc::new(RefCell::new(
        caso.get("anunciados")
            .and_then(|v| v.as_array())
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
    ));
    let mut doble = DobleParidad {
        sid,
        ocupada: caso
            .get("ocupada")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        despertable: caso
            .get("despertable")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        anunciadas: anunciadas.clone(),
        congela,
        entregados: Vec::new(),
    };
    let ahora = caso.get("ahora").and_then(|v| v.as_f64()).unwrap();
    let ventana = caso
        .get("ventana_s")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let sin_sesion = || "nadie".to_string();
    let linea = {
        let mut construir = |ids: &[String]| (format!("aviso {}", ids.join(",")), ids.to_vec());
        let mut registrar_linea = |que: &str| {
            registrar(root, "PM-x", que, ahora, 0).unwrap();
        };
        let mut puerta = Puerta {
            construir_aviso: &mut construir,
            registrar_decision: &mut registrar_linea,
            mensaje_sin_sesion: &sin_sesion,
            observar_ronda: None,
            avisar_sin_sesion: None,
            tras_entregar: None,
        };
        let mut no_leidos = || {
            caso.get("mensajes")
                .and_then(|v| v.as_array())
                .unwrap()
                .iter()
                .map(|m| NoLeido {
                    id: m.get("id").and_then(|v| v.as_str()).unwrap().to_string(),
                    texto: m
                        .get("texto")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                })
                .collect::<Vec<_>>()
        };
        let anunciados = |_sid: &str| anunciadas.borrow().clone();
        bucle(
            root,
            "PM-x",
            &mut doble,
            &mut no_leidos,
            &anunciados,
            &mut puerta,
            ventana,
            &|| ahora,
        )
    };
    let texto =
        std::fs::read_to_string(relay_engine::despertar_log::ruta_log(root)).unwrap_or_default();
    let previas = caso
        .get("log_previo")
        .and_then(|v| v.as_array())
        .unwrap()
        .len();
    let nuevas: Vec<String> = texto.lines().skip(previas).map(str::to_string).collect();
    (linea, doble.entregados, nuevas)
}

#[test]
fn paridad_bucle_con_el_python_previo() {
    let f = paridad();
    for caso in f.get("rondas").and_then(|v| v.as_array()).unwrap() {
        let (linea, entregados, nuevas) = corre_caso(caso, false);
        let nombre = caso.get("nombre").and_then(|v| v.as_str()).unwrap();
        assert_eq!(
            linea.as_str(),
            caso.get("esperado").and_then(|v| v.as_str()).unwrap(),
            "{nombre}"
        );
        let esperadas: Vec<(String, String)> = caso
            .get("entregas")
            .and_then(|v| v.as_array())
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e[0].as_str().unwrap().to_string(),
                    e[1].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(entregados, esperadas, "{nombre}");
        let registro: Vec<String> = caso
            .get("registro_nuevo")
            .and_then(|v| v.as_array())
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(nuevas, registro, "{nombre}");
    }
}

#[test]
fn paridad_tope_con_el_python_previo() {
    let f = paridad();
    let caso = f.get("tope").unwrap();
    let (linea, entregados, nuevas) = corre_caso(caso, true);
    assert_eq!(
        linea.as_str(),
        caso.get("esperado").and_then(|v| v.as_str()).unwrap()
    );
    assert_eq!(
        entregados.len(),
        caso.get("entregas").and_then(|v| v.as_u64()).unwrap() as usize
    );
    assert_eq!(
        nuevas.len(),
        caso.get("registro_nuevo")
            .and_then(|v| v.as_array())
            .unwrap()
            .len()
    );
    assert!(nuevas.last().unwrap().ends_with(&linea));
}

#[test]
fn paridad_cuota_con_el_python_previo() {
    let f = paridad();
    let cuota = f.get("cuota").unwrap();
    let reanudar = cuota.get("reanudar_iso").and_then(|v| v.as_str()).unwrap();
    let sesiones: Vec<String> = cuota
        .get("marca")
        .and_then(|m| m.get("sesiones"))
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let primera = cuota_atender(None, "opencode", reanudar, &sesiones);
    assert_eq!(primera.get("creada"), Some(&serde_json::Value::Bool(true)));
    assert_eq!(primera.get("marca"), cuota.get("marca"));
    assert_eq!(
        primera.get("texto").and_then(|v| v.as_str()),
        cuota.get("texto").and_then(|v| v.as_str())
    );
    assert_eq!(
        cuota_atender(primera.get("marca"), "opencode", reanudar, &sesiones).get("creada"),
        Some(&serde_json::Value::Bool(false))
    );
    let marca = cuota.get("marca").unwrap();
    let hasta_viva = cuota.get("hasta_viva").and_then(|v| v.as_str()).unwrap();
    assert_eq!(
        cuota_hasta(
            Some(marca),
            cuota.get("ahora_viva").and_then(|v| v.as_f64()).unwrap()
        ),
        parsear_iso_helper(hasta_viva)
    );
    assert_eq!(
        cuota_hasta(
            Some(marca),
            cuota.get("ahora_muerta").and_then(|v| v.as_f64()).unwrap()
        ),
        None
    );
    let registros: Vec<serde_json::Value> = cuota
        .get("registros")
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .map(|e| serde_json::json!({"session": e.get("session"), "id": e.get("id")}))
        .collect();
    let marca_reanudar = cuota.get("marca_reanudar").unwrap();
    let reencolados: Vec<String> = cuota
        .get("reencolados")
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(cuota_reencolados(marca_reanudar, &registros), reencolados);
}

#[test]
fn paridad_bloqueo_con_el_python_previo() {
    let f = paridad();
    let mensajes: Vec<serde_json::Value> = f
        .get("bloqueo")
        .and_then(|b| b.get("mensajes"))
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .map(|m| {
            serde_json::json!({
                "id": m.get("id"),
                "sender": m.get("sender"),
                "unread": m.get("unread"),
                "sent": m.get("sent"),
            })
        })
        .collect();
    let nuevos = bloqueo_nuevos(&mensajes, &std::collections::HashSet::new(), "PM-x");
    assert_eq!(nuevos.len(), 1);
    assert_eq!(
        nuevos[0].get("clave").and_then(|v| v.as_str()),
        Some("PM-x B-1")
    );
    assert_eq!(nuevos[0].get("id").and_then(|v| v.as_str()), Some("B-1"));
    assert_eq!(
        nuevos[0].get("enviado").and_then(|v| v.as_str()),
        Some("2026-05-01 00:00 -0300")
    );
    let enviados: std::collections::HashSet<String> = ["PM-x B-1".to_string()].into();
    assert!(bloqueo_nuevos(&mensajes, &enviados, "PM-x").is_empty());
}

#[test]
fn paridad_procesos_con_el_python_previo() {
    let f = paridad();
    let proc = f.get("procesos").unwrap();
    let top = proc.get("dentro").and_then(|v| v.as_str()).unwrap();
    let vistos: std::collections::HashMap<i64, String> = proc
        .get("tabla")
        .and_then(|v| v.as_object())
        .unwrap()
        .iter()
        .map(|(k, v)| (k.parse().unwrap(), v.as_str().unwrap().to_string()))
        .collect();
    // Same rule as the loop: the command is `argv[1]`, resolved by the caller.
    let mut scripts: std::collections::HashMap<i64, Vec<String>> = Default::default();
    for (pid, entrada) in proc.get("argv").and_then(|v| v.as_object()).unwrap() {
        if let Some(comando) = entrada.get(1).and_then(|v| v.as_str()) {
            if comando.starts_with('/') {
                scripts.insert(pid.parse().unwrap(), vec![comando.to_string()]);
            }
        }
    }
    let mut candidatos = procesos_candidatos(&vistos, &scripts, top);
    candidatos.sort_unstable();
    let mut esperados: Vec<i64> = proc
        .get("resultado")
        .and_then(|r| r.get("terminados"))
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    esperados.sort_unstable();
    assert_eq!(candidatos, esperados);
}
