//! Per-PR efficiency block tests (PANEL-EFICIENCIA-PR).
//!
//! The numbers reuse the m2/m4 attribution through the same port: a PR with
//! dev+PM+PO shows its three columns and the total; two `revision-calidad`
//! returns show by cause; the median ignores open PRs; a missing datum says
//! so instead of reading `0`.
#![forbid(unsafe_code)]

use relay_git::arbol::FalsoGit;
use relay_observe::metricas::despliegue::{LectorTokens, SesionRegistro};
use relay_observe::metricas::fecha::Ts;
use relay_observe::metricas::fuentes::Fuentes;
use relay_observe::metricas::por_pr::{calcular, EntradaPr};
use relay_observe::metricas::{Gh, Ventana};
use relay_observe::observar::tokens::{FilaMensaje, Puerto, Totales};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

/// Null `gh`: the block never reads releases.
struct GhNulo;

impl Gh for GhNulo {
    fn releases(&self) -> Option<String> {
        None
    }
}

fn ahora() -> Ts {
    Ts::parse("2026-11-30T21:00:00-03:00").unwrap()
}

fn raices() -> (tempfile::TempDir, PathBuf) {
    let raiz = tempfile::tempdir().unwrap();
    let gestion = raiz.path().join("gestion");
    fs::create_dir_all(gestion.join("inbox/.lanzar")).unwrap();
    fs::create_dir_all(gestion.join("inbox/.relay")).unwrap();
    (raiz, gestion)
}

/// Seeds typed cycle events with a verbatim payload: `(request, kind,
/// intento, ts, datos)`, so `Arrancado` rows carry their `sesion` and
/// `PrAbierta` rows their `pr`.
fn seed_eventos(gestion: &std::path::Path, rows: &[(&str, &str, &str, &str, &str)]) {
    let db = gestion.join("inbox/.relay/eventos.db");
    let base = relay_log::conectar(&db).unwrap();
    let esc = |s: &str| s.replace('\'', "''");
    for (i, (request, kind, intento, ts, datos)) in rows.iter().enumerate() {
        base.execute(
            &format!(
                "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen) \
                 VALUES('{}', '{}', '{}', '{}', 'fixture', '{}', 'fixture-{i}')",
                esc(request),
                esc(intento),
                esc(kind),
                esc(datos),
                esc(ts)
            ),
            [],
        )
        .unwrap();
    }
}

/// Registers a dev session in the `sesiones` table (its harness).
fn seed_sesion(gestion: &std::path::Path, sesion: &str, harness: &str) {
    let db = gestion.join("inbox/.relay/eventos.db");
    let base = relay_log::conectar(&db).unwrap();
    relay_log::sesiones::registrar(
        &base,
        "dev",
        "hash",
        None,
        harness,
        sesion,
        "2026-11-30T10:00:00-03:00",
    )
    .unwrap();
}

fn fuentes(gestion: &std::path::Path) -> Fuentes {
    let ventana = Ventana::nueva(365, ahora());
    Fuentes::reunir(gestion, None, &ventana, &FalsoGit::default(), &GhNulo)
}

/// Map-backed token port: the harness adapter in miniature.
struct FalsoPuerto {
    filas: HashMap<String, Vec<FilaMensaje>>,
}

impl Puerto for FalsoPuerto {
    fn totales(&self, _sid: &str) -> Option<Totales> {
        None
    }

    fn relevar(&mut self, _buzon: &str, _sid: &str, _cache: i64) -> bool {
        false
    }

    fn mensajes(&self, sid: &str, desde_s: Option<f64>) -> Vec<FilaMensaje> {
        self.filas
            .get(sid)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|m| desde_s.is_none_or(|d| m.ts >= d))
            .collect()
    }
}

fn fila(sesion: &str, id: &str, ts: f64, entrada: i64, cache: i64, salida: i64) -> FilaMensaje {
    FilaMensaje {
        id: id.to_string(),
        ts,
        sesion: sesion.to_string(),
        modelo: Some("m-x".to_string()),
        entrada,
        cache,
        salida,
    }
}

fn precios() -> Value {
    json!({"m-x": {"entrada": 1.0, "cache": 0.5, "salida": 2.0}})
}

fn registro(sesion: &str, rol: &str) -> SesionRegistro {
    SesionRegistro {
        sesion: sesion.to_string(),
        rol: rol.to_string(),
        buzon: Some(format!("B-{rol}")),
        harness: "opencode".to_string(),
    }
}

fn epoch(texto: &str) -> f64 {
    Ts::parse(texto).unwrap().utc as f64
}

fn cerca(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn pr_abierta<'a>(
    pedido: &'a str,
    pr: i64,
    ts: &'a str,
) -> (&'a str, &'a str, &'a str, &'a str, String) {
    (
        pedido,
        "PrAbierta",
        "I-1",
        ts,
        format!("{{\"PrAbierta\":{{\"pedido\":\"{pedido}\",\"pr\":{pr},\"head\":\"h\",\"actor\":\"fixture\",\"en\":\"{ts}\"}}}}"),
    )
}

fn arrancado<'a>(
    pedido: &'a str,
    sesion: &'a str,
    ts: &'a str,
) -> (&'a str, &'a str, &'a str, &'a str, String) {
    (
        pedido,
        "Arrancado",
        "I-1",
        ts,
        format!("{{\"Arrancado\":{{\"pedido\":\"{pedido}\",\"intento\":\"I-1\",\"sesion\":\"{sesion}\",\"actor\":\"fixture\",\"en\":\"{ts}\"}}}}"),
    )
}

fn devuelto<'a>(
    pedido: &'a str,
    motivo: &'a str,
    ts: &'a str,
) -> (&'a str, &'a str, &'a str, &'a str, String) {
    (
        pedido,
        "Devuelto",
        "I-1",
        ts,
        format!("{{\"Devuelto\":{{\"pedido\":\"{pedido}\",\"motivo\":\"{motivo}\",\"actor\":\"fixture\",\"en\":\"{ts}\"}}}}"),
    )
}

#[test]
fn pr_with_dev_pm_and_po_shows_three_columns_and_total() {
    let (_tmp, gestion) = raices();
    let merge = epoch("2026-11-30T12:00:00-03:00");
    let ts = merge - 3600.0;
    seed_eventos(
        &gestion,
        &[
            pr_abierta("T1--PM-x--1", 10, "2026-11-30 11:00 -0300"),
            arrancado("T1--PM-x--1", "ses-a", "2026-11-30 10:00 -0300"),
        ]
        .iter()
        .map(|(a, b, c, d, e)| (*a, *b, *c, *d, e.as_str()))
        .collect::<Vec<_>>(),
    );
    seed_sesion(&gestion, "ses-a", "opencode");
    let f = fuentes(&gestion);
    let puerto = FalsoPuerto {
        filas: [
            (
                "ses-a".to_string(),
                vec![fila("ses-a", "r1", ts, 100, 10, 50)],
            ),
            (
                "pm-1".to_string(),
                vec![
                    fila("pm-1", "p1", ts, 30, 10, 20),
                    fila("pm-1", "p2", ts, 30, 10, 20),
                ],
            ),
            ("po-1".to_string(), vec![fila("po-1", "o1", ts, 10, 5, 10)]),
        ]
        .into_iter()
        .collect(),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let entradas = [EntradaPr {
        pr: 10,
        ticket: Some("T1".to_string()),
        abierta: false,
        merge_s: Some(merge),
        lanzamiento_s: Some(merge - 5.0 * 3600.0),
        lineas_netas: Some(120),
    }];
    let pm_po = [registro("pm-1", "pm"), registro("po-1", "po")];
    let bloque = calcular(
        &entradas,
        &f,
        Some(lector),
        &precios(),
        &pm_po,
        ahora().utc as f64,
    );
    let fila = &bloque["filas"][0];
    assert_eq!(fila["pr"], json!(10));
    assert_eq!(fila["estado"], json!("mergeada"));
    // Dev: the session rows (e+s=150, cache=10).
    assert_eq!(fila["dev"]["tokens"], json!(150.0));
    assert_eq!(fila["dev"]["cache"], json!(10.0));
    assert!(cerca(
        fila["dev"]["usd"].as_f64().unwrap(),
        205.0 / 1_000_000.0
    ));
    // PM/PO: the window rows prorated over the single merged PR.
    assert_eq!(fila["pm"]["tokens"], json!(100.0));
    assert_eq!(fila["po"]["tokens"], json!(20.0));
    assert!(cerca(
        fila["pm"]["usd"].as_f64().unwrap(),
        150.0 / 1_000_000.0
    ));
    assert!(cerca(
        fila["po"]["usd"].as_f64().unwrap(),
        32.5 / 1_000_000.0
    ));
    // The total sums the three priced roles.
    assert!(cerca(
        fila["usd_total"].as_f64().unwrap(),
        387.5 / 1_000_000.0
    ));
    assert_eq!(fila["sesiones_dev"], json!(1));
    assert_eq!(fila["lineas_netas"], json!(120));
    assert!(cerca(fila["lanzamiento_merge_h"].as_f64().unwrap(), 5.0));
}

#[test]
fn pr_returned_twice_by_revision_calidad_shows_it() {
    let (_tmp, gestion) = raices();
    let merge = epoch("2026-11-30T12:00:00-03:00");
    seed_eventos(
        &gestion,
        &[
            pr_abierta("T1--PM-x--1", 10, "2026-11-30 11:00 -0300"),
            arrancado("T1--PM-x--1", "ses-a", "2026-11-30 10:00 -0300"),
            devuelto("T1--PM-x--1", "revision-calidad", "2026-11-30 12:00 -0300"),
            devuelto("T1--PM-x--1", "revision-calidad", "2026-11-30 12:30 -0300"),
        ]
        .iter()
        .map(|(a, b, c, d, e)| (*a, *b, *c, *d, e.as_str()))
        .collect::<Vec<_>>(),
    );
    seed_sesion(&gestion, "ses-a", "opencode");
    let f = fuentes(&gestion);
    let puerto = FalsoPuerto {
        filas: [(
            "ses-a".to_string(),
            vec![fila("ses-a", "r1", merge - 3600.0, 10, 0, 10)],
        )]
        .into_iter()
        .collect(),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let entradas = [EntradaPr {
        pr: 10,
        ticket: Some("T1".to_string()),
        abierta: false,
        merge_s: Some(merge),
        lanzamiento_s: Some(merge - 5.0 * 3600.0),
        lineas_netas: None,
    }];
    let bloque = calcular(
        &entradas,
        &f,
        Some(lector),
        &precios(),
        &[],
        ahora().utc as f64,
    );
    assert_eq!(
        bloque["filas"][0]["devoluciones"],
        json!({"revision-calidad": 2})
    );
    assert_eq!(bloque["mediana"]["devoluciones"], json!(2));
}

#[test]
fn median_ignores_open_prs() {
    let (_tmp, gestion) = raices();
    let base = epoch("2026-11-30T12:00:00-03:00");
    let mut eventos = Vec::new();
    for (i, pr) in [11, 12, 13].iter().enumerate() {
        let pedido = format!("T{pr}--PM-x--1");
        let ts = format!("2026-11-30 0{i}:00 -0300");
        eventos.push(pr_abierta(
            Box::leak(pedido.clone().into_boxed_str()),
            *pr,
            Box::leak(ts.clone().into_boxed_str()),
        ));
        eventos.push(arrancado(
            Box::leak(pedido.into_boxed_str()),
            Box::leak(format!("ses-{pr}").into_boxed_str()),
            Box::leak(ts.into_boxed_str()),
        ));
    }
    eventos.push(pr_abierta("T99--PM-x--1", 99, "2026-11-30 20:00 -0300"));
    eventos.push(arrancado(
        "T99--PM-x--1",
        "ses-99",
        "2026-11-30 20:00 -0300",
    ));
    seed_eventos(
        &gestion,
        &eventos
            .iter()
            .map(|(a, b, c, d, e)| (*a, *b, *c, *d, e.as_str()))
            .collect::<Vec<_>>(),
    );
    for sesion in ["ses-11", "ses-12", "ses-13", "ses-99"] {
        seed_sesion(&gestion, sesion, "opencode");
    }
    let f = fuentes(&gestion);
    let puerto = FalsoPuerto {
        filas: [
            (
                "ses-11".to_string(),
                vec![fila("ses-11", "a", base, 60, 0, 40)],
            ),
            (
                "ses-12".to_string(),
                vec![fila("ses-12", "b", base, 120, 0, 80)],
            ),
            (
                "ses-13".to_string(),
                vec![fila("ses-13", "c", base, 180, 0, 120)],
            ),
            (
                "ses-99".to_string(),
                vec![fila("ses-99", "z", base, 999_000, 0, 1_000)],
            ),
        ]
        .into_iter()
        .collect(),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let entradas = [
        EntradaPr {
            pr: 11,
            ticket: Some("T11".to_string()),
            abierta: false,
            merge_s: Some(base),
            lanzamiento_s: Some(base - 3600.0),
            lineas_netas: Some(10),
        },
        EntradaPr {
            pr: 12,
            ticket: Some("T12".to_string()),
            abierta: false,
            merge_s: Some(base + 60.0),
            lanzamiento_s: Some(base - 3600.0),
            lineas_netas: Some(20),
        },
        EntradaPr {
            pr: 13,
            ticket: Some("T13".to_string()),
            abierta: false,
            merge_s: Some(base + 120.0),
            lanzamiento_s: Some(base - 3600.0),
            lineas_netas: Some(30),
        },
        EntradaPr {
            pr: 99,
            ticket: Some("T99".to_string()),
            abierta: true,
            merge_s: None,
            lanzamiento_s: Some(base),
            lineas_netas: None,
        },
    ];
    let bloque = calcular(
        &entradas,
        &f,
        Some(lector),
        &precios(),
        &[],
        ahora().utc as f64,
    );
    assert_eq!(bloque["filas"].as_array().unwrap().len(), 4);
    assert_eq!(bloque["filas"][3]["estado"], json!("abierta"));
    // Nearest-rank p50 of [100, 200, 300] is 200; the open 1M never moves it.
    assert_eq!(bloque["mediana"]["n"], json!(3));
    assert_eq!(bloque["mediana"]["dev_tokens"], json!(200.0));
    assert_eq!(bloque["mediana"]["lineas_netas"], json!(20.0));
}

#[test]
fn missing_data_says_so_never_zero() {
    let (_tmp, gestion) = raices();
    let merge = epoch("2026-11-30T12:00:00-03:00");
    seed_eventos(
        &gestion,
        &[pr_abierta("T1--PM-x--1", 10, "2026-11-30 11:00 -0300")]
            .iter()
            .map(|(a, b, c, d, e)| (*a, *b, *c, *d, e.as_str()))
            .collect::<Vec<_>>(),
    );
    let f = fuentes(&gestion);
    let entradas = [EntradaPr {
        pr: 10,
        ticket: Some("T1".to_string()),
        abierta: false,
        merge_s: Some(merge),
        lanzamiento_s: Some(merge - 3600.0),
        lineas_netas: None,
    }];
    // Without a reader every role says why, and the total stays missing.
    let bloque = calcular(&entradas, &f, None, &precios(), &[], ahora().utc as f64);
    let fila = &bloque["filas"][0];
    for rol in ["dev", "pm", "po"] {
        assert_eq!(fila[rol]["tokens"], Value::Null, "{rol}");
        assert!(
            fila[rol]["razon"].as_str().unwrap().contains("sin lector"),
            "{rol}"
        );
    }
    assert_eq!(fila["usd_total"], Value::Null);
    assert_eq!(fila["lineas_netas"], Value::Null);
    assert!(cerca(fila["lanzamiento_merge_h"].as_f64().unwrap(), 1.0));
    // With a reader but no sessions, the PR still never reads zero.
    let puerto = FalsoPuerto {
        filas: HashMap::new(),
    };
    let lector = LectorTokens {
        harness: "opencode",
        puerto: &puerto,
    };
    let bloque = calcular(
        &entradas,
        &f,
        Some(lector),
        &precios(),
        &[],
        ahora().utc as f64,
    );
    let fila = &bloque["filas"][0];
    assert_eq!(fila["dev"]["tokens"], Value::Null);
    assert!(fila["dev"]["razon"]
        .as_str()
        .unwrap()
        .contains("sin sesiones dev"));
}
