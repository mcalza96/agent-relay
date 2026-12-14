//! On-disk token totals (PANEL-TOTALES-DISCO): a new process reads only the
//! rows past the cursor, the boundary never double counts, and the day
//! windows match the row windows.
#![forbid(unsafe_code)]

use relay_harness::totales_disco::{SesionRef, Tienda};
use rusqlite::Connection;
use std::path::Path;

const DIA: i64 = 86_400;
/// A UTC midnight (`86400 * 20000`), so `tz = 0` days are exact.
const HOY: f64 = 1_728_000_000.0;

fn seed_opencode(db: &Path, filas: &[(i64, i64, &str, i64, i64, i64)]) {
    if let Some(padre) = db.parent() {
        std::fs::create_dir_all(padre).unwrap();
    }
    let base = Connection::open(db).unwrap();
    base.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_v2 (id TEXT PRIMARY KEY, tokens_input INTEGER, \
          tokens_cache_read INTEGER, tokens_output INTEGER, tokens_reasoning INTEGER); \
          CREATE TABLE IF NOT EXISTS session_message (id INTEGER PRIMARY KEY, session_id TEXT, type TEXT, \
          time_created INTEGER, time_updated INTEGER, data TEXT); \
          CREATE TABLE IF NOT EXISTS message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, \
          time_updated INTEGER, data TEXT); \
          CREATE TABLE IF NOT EXISTS part (message_id TEXT, session_id TEXT, data TEXT);",
    )
    .unwrap();
    base.execute(
        "INSERT OR IGNORE INTO session_v2 VALUES ('ses-pm', 0, 0, 0, 0)",
        [],
    )
    .unwrap();
    for (id, ms, modelo, entrada, cache, salida) in filas {
        base.execute(
            "INSERT INTO session_message (id, session_id, type, time_created, time_updated, data) \
              VALUES (?1, 'ses-pm', 'assistant', ?2, ?2, ?3)",
            rusqlite::params![
                id,
                ms,
                format!(
                    "{{\"model\":{{\"providerID\":\"op\",\"id\":\"{modelo}\"}},\
                      \"tokens\":{{\"input\":{entrada},\"output\":{salida},\
                      \"reasoning\":0,\"cache\":{{\"read\":{cache},\"write\":0}}}}}}"
                ),
            ],
        )
        .unwrap();
    }
}

fn linea_claude(uuid: &str, sid: &str, ts: &str, modelo: &str, uso: &str) -> String {
    format!(
        "{{\"type\":\"assistant\",\"uuid\":\"{uuid}\",\"sessionId\":\"{sid}\",\
          \"timestamp\":\"{ts}\",\"message\":{{\"model\":\"{modelo}\",\"usage\":{uso}}}}}"
    )
}

fn seed_claude(raiz: &Path, lineas: &[String]) {
    let dir = raiz.join("proj");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("sesion.jsonl"), lineas.join("\n") + "\n").unwrap();
}

fn pm(sesion: &str, harness: &str) -> SesionRef {
    SesionRef {
        sesion: sesion.to_string(),
        rol: "pm".to_string(),
        buzon: Some("PM-a".to_string()),
        harness: harness.to_string(),
    }
}

fn ms(dia: f64, hora: f64) -> i64 {
    (dia * DIA as f64 * 1000.0 + hora * 3_600_000.0) as i64
}

/// A new process with the store on disk re-reads nothing: with both stores
/// moved away, the totals still answer from disk and nothing new is parsed.
#[test]
fn un_proceso_nuevo_no_relee_filas_ya_agregadas() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let raiz = dir.path().join("projects");
    let tienda_ruta = dir.path().join("totales-tokens.json");
    seed_opencode(
        &db,
        &[
            (1, ms(HOY - DIA as f64, 10.0), "m-uno", 10, 90, 5),
            (2, ms(HOY, 10.0), "m-dos", 20, 80, 6),
        ],
    );
    seed_claude(
        &raiz,
        &[linea_claude(
            "u1",
            "ses-c",
            "2024-10-04T10:00:00.000Z",
            "m-c",
            r#"{"input_tokens":2,"cache_read_input_tokens":1,"output_tokens":3}"#,
        )],
    );
    let sesiones = vec![pm("ses-pm", "opencode"), pm("ses-c", "claude")];
    let mut tienda = Tienda::abrir(&tienda_ruta);
    tienda.refrescar(&db, &raiz, &sesiones, HOY, 0.0);
    assert!(tienda.dirty());
    let antes = tienda.pares();
    assert!(!antes.is_empty(), "cold start aggregates the rows");
    tienda.guardar();
    assert!(!tienda.dirty());
    assert!(tienda_ruta.is_file(), "the store persists under .relay/");

    // Both stores go away: the new process only has the disk totals.
    std::fs::rename(&db, dir.path().join("opencode.db.fuera")).unwrap();
    std::fs::rename(&raiz, dir.path().join("projects-fuera")).unwrap();
    let mut nuevo = Tienda::abrir(&tienda_ruta);
    nuevo.refrescar(
        &dir.path().join("opencode.db"),
        &dir.path().join("projects"),
        &sesiones,
        HOY,
        0.0,
    );
    assert_eq!(nuevo.pares(), antes, "a new process rereads nothing");
    assert!(
        !nuevo.dirty(),
        "no row was parsed: cursors and totals came from disk"
    );
}

/// A row with the same id arriving again at the cursor boundary (the `>=`
/// overlap) never counts twice.
#[test]
fn la_fila_repetida_en_el_borde_no_cuenta_dos_veces() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let raiz = dir.path().join("projects");
    let tienda_ruta = dir.path().join("totales.json");
    let momento = ms(HOY, 10.0);
    seed_opencode(&db, &[(1, momento, "m-uno", 10, 90, 5)]);
    let sesiones = vec![pm("ses-pm", "opencode")];
    let mut tienda = Tienda::abrir(&tienda_ruta);
    tienda.refrescar(&db, &raiz, &sesiones, HOY, 0.0);
    // Same millisecond, new id: the boundary re-read brings the old row
    // back, and the store dedupes it by id.
    seed_opencode(&db, &[(2, momento, "m-uno", 20, 80, 6)]);
    tienda.refrescar(&db, &raiz, &sesiones, HOY, 0.0);
    let total = tienda.totales_sesion("opencode", "ses-pm").expect("totals");
    assert_eq!((total.entrada, total.cache, total.salida), (30, 170, 11));
    tienda.guardar();
    // A third refresh over the same rows changes nothing.
    let mut tercero = Tienda::abrir(&tienda_ruta);
    tercero.refrescar(&db, &raiz, &sesiones, HOY, 0.0);
    let total = tercero
        .totales_sesion("opencode", "ses-pm")
        .expect("totals");
    assert_eq!((total.entrada, total.cache, total.salida), (30, 170, 11));
    assert!(!tercero.dirty());
}

/// Today, month and previous month from the daily buckets match the same
/// windows over the raw rows.
#[test]
fn las_ventanas_desde_dias_igualan_a_las_filas() {
    use relay_core::entorno::dias_desde_civil;
    use relay_core::tiempo::civil_desde_dias;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let raiz = dir.path().join("projects");
    let tienda_ruta = dir.path().join("totales.json");
    #[allow(clippy::cast_possible_truncation)]
    let hoy_dia = (HOY / DIA as f64) as i64;
    let (y, m, _) = civil_desde_dias(hoy_dia);
    let mes = dias_desde_civil(y, m.into(), 1) as f64 * DIA as f64;
    let (py, pmes) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let anterior = dias_desde_civil(py, pmes.into(), 1) as f64 * DIA as f64;
    let ahora = HOY + 12.0 * 3_600.0;
    // One row per window: previous month, this month, today.
    let filas = [
        (1, (anterior + DIA as f64 + 3_600.0) * 1000.0, 100, 0, 10),
        (2, (mes + DIA as f64 + 3_600.0) * 1000.0, 0, 50, 20),
        (3, (HOY + 3_600.0) * 1000.0, 7, 8, 9),
    ];
    #[allow(clippy::cast_possible_truncation)]
    let filas_ms: Vec<(i64, i64, &str, i64, i64, i64)> = filas
        .iter()
        .map(|(id, ms_f, e, c, s)| (*id, *ms_f as i64, "m-uno", *e, *c, *s))
        .collect();
    seed_opencode(&db, &filas_ms);
    let sesiones = vec![pm("ses-pm", "opencode")];
    let mut tienda = Tienda::abrir(&tienda_ruta);
    tienda.refrescar(&db, &raiz, &sesiones, HOY, 0.0);
    let suma = |pares: &[serde_json::Value], desde: f64, hasta: f64| -> (i64, i64, i64) {
        let mut t = (0i64, 0i64, 0i64);
        for par in pares {
            let ts = par.get(0).and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
            if desde <= ts && ts <= hasta {
                let fila = &par[1];
                t.0 += fila.get("entrada").and_then(|v| v.as_i64()).unwrap_or(0);
                t.1 += fila.get("cache").and_then(|v| v.as_i64()).unwrap_or(0);
                t.2 += fila.get("salida").and_then(|v| v.as_i64()).unwrap_or(0);
            }
        }
        t
    };
    let pares = tienda.pares();
    // Same window rules as the photo: each window filters the pairs by time.
    assert_eq!(suma(&pares, HOY, ahora), (7, 8, 9), "hoy {pares:?}");
    assert_eq!(suma(&pares, mes, ahora), (7, 58, 29), "mes {pares:?}");
    assert_eq!(
        suma(&pares, anterior, mes),
        (100, 0, 10),
        "anterior {pares:?}"
    );
    // And the raw rows agree.
    let filas_suma = |desde: f64, hasta: f64| -> (i64, i64, i64) {
        let mut t = (0i64, 0i64, 0i64);
        for (_, ms_f, e, c, s) in &filas {
            let ts = ms_f / 1000.0;
            if desde <= ts && ts <= hasta {
                t.0 += e;
                t.1 += c;
                t.2 += s;
            }
        }
        t
    };
    assert_eq!(filas_suma(HOY, ahora), suma(&pares, HOY, ahora));
    assert_eq!(filas_suma(mes, ahora), suma(&pares, mes, ahora));
    assert_eq!(filas_suma(anterior, mes), suma(&pares, anterior, mes));
    // Per-session totals answer the lifetime sum.
    let total = tienda.totales_sesion("opencode", "ses-pm").expect("totals");
    assert_eq!((total.entrada, total.cache, total.salida), (107, 58, 39));
    assert!(tienda.totales_sesion("opencode", "nadie").is_none());
    assert!(tienda.desde_min().is_some());
}

/// A claude session split over two project files (worktrees) with
/// overlapping ranges folds every row once: folding in scan order would let
/// the first file's late rows hide the other file's earlier rows behind the
/// cursor, so the shared scan folds oldest first.
#[test]
fn la_sesion_claude_en_dos_ficheros_cuenta_todo() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let raiz = dir.path().join("projects");
    let tienda_ruta = dir.path().join("totales.json");
    let uso =
        |e: i64| format!(r#"{{"input_tokens":{e},"cache_read_input_tokens":0,"output_tokens":1}}"#);
    for (sub, filas) in [
        (
            "proj-a",
            vec![
                ("ua1", "2024-10-04T10:00:00.000Z", 10),
                ("ua3", "2024-10-04T12:00:00.000Z", 30),
            ],
        ),
        ("proj-b", vec![("ub2", "2024-10-04T11:00:00.000Z", 20)]),
    ] {
        let carpeta = raiz.join(sub);
        std::fs::create_dir_all(&carpeta).unwrap();
        let lineas: Vec<String> = filas
            .into_iter()
            .map(|(u, ts, e)| linea_claude(u, "ses-c", ts, "m-c", &uso(e)))
            .collect();
        std::fs::write(carpeta.join("sesion.jsonl"), lineas.join("\n") + "\n").unwrap();
    }
    let sesiones = vec![pm("ses-c", "claude")];
    let mut tienda = Tienda::abrir(&tienda_ruta);
    tienda.refrescar(&db, &raiz, &sesiones, HOY, 0.0);
    let total = tienda.totales_sesion("claude", "ses-c").expect("totals");
    assert_eq!((total.entrada, total.cache, total.salida), (60, 0, 3));
}
/// A session the registry names twice (its mailbox role plus its launch
/// role, e.g. `pm` and `pm-calidad`) attributes every row to the first
/// entry: the retired row cache read both entries through one shared
/// cursor, so the first entry owned the rows.
#[test]
fn la_sesion_duplicada_atribuye_al_primer_rol() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let raiz = dir.path().join("projects");
    let tienda_ruta = dir.path().join("totales.json");
    seed_opencode(
        &db,
        &[
            (1, ms(HOY - DIA as f64, 10.0), "m-uno", 10, 90, 5),
            (2, ms(HOY, 10.0), "m-uno", 20, 80, 6),
        ],
    );
    let segundo = SesionRef {
        sesion: "ses-pm".to_string(),
        rol: "pm-calidad".to_string(),
        buzon: Some("PM-a".to_string()),
        harness: "opencode".to_string(),
    };
    let sesiones = vec![pm("ses-pm", "opencode"), segundo];
    let mut tienda = Tienda::abrir(&tienda_ruta);
    tienda.refrescar(&db, &raiz, &sesiones, HOY, 0.0);
    let total = tienda.totales_sesion("opencode", "ses-pm").expect("totals");
    assert_eq!((total.entrada, total.cache, total.salida), (30, 170, 11));
    let roles: Vec<String> = tienda
        .pares()
        .iter()
        .filter_map(|par| par.get(1)?.get("rol")?.as_str().map(str::to_string))
        .collect();
    assert!(!roles.is_empty(), "rows were attributed");
    assert!(
        roles.iter().all(|r| r == "pm"),
        "the first entry owns every row, got {roles:?}"
    );
}

/// The per-model split partitions the same rows the window total sums
/// (PANEL-EFICIENCIA-PR): adding the groups up answers the same total, and
/// an unknown session answers empty instead of zero.
#[test]
fn el_reparto_por_modelo_particiona_el_mismo_total() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let raiz = dir.path().join("projects");
    let tienda_ruta = dir.path().join("totales.json");
    #[allow(clippy::cast_possible_truncation)]
    let filas_ms: Vec<(i64, i64, &str, i64, i64, i64)> = [
        (1, (HOY + 10.0 * 3_600.0) * 1000.0, "m-uno", 10, 90, 5),
        (2, (HOY + 11.0 * 3_600.0) * 1000.0, "m-dos", 20, 80, 6),
    ]
    .iter()
    .map(|(id, ms_f, m, e, c, s)| (*id, *ms_f as i64, *m, *e, *c, *s))
    .collect();
    seed_opencode(&db, &filas_ms);
    let mut tienda = Tienda::abrir(&tienda_ruta);
    tienda.refrescar(&db, &raiz, &[pm("ses-pm", "opencode")], HOY, 0.0);
    let (desde, hasta) = (HOY, HOY + 12.0 * 3_600.0);
    let total = tienda
        .suma_ventana("opencode", "ses-pm", desde, hasta)
        .expect("total");
    let grupos = tienda.suma_ventana_por_modelo("opencode", "ses-pm", desde, hasta);
    assert_eq!(grupos.len(), 2, "{grupos:?}");
    assert!(grupos
        .iter()
        .all(|(_, t)| t.entrada + t.cache + t.salida > 0));
    let suma = grupos.iter().fold((0, 0, 0), |(e, c, s), (_, t)| {
        (e + t.entrada, c + t.cache, s + t.salida)
    });
    assert_eq!(suma, (total.entrada, total.cache, total.salida));
    assert_eq!(suma, (30, 170, 11));
    assert!(tienda
        .suma_ventana("opencode", "nadie", desde, hasta)
        .is_none());
    assert!(tienda
        .suma_ventana_por_modelo("opencode", "nadie", desde, hasta)
        .is_empty());
}
