//! Tests for `relay costo_fondo` (PY-CUT-LAUNCHER-BOARD): paths, the wake
//! verdict, the summary math and the same-minute skip merge. No clock, no
//! git, no forge: every timestamp is fixed and the ledger lives in a temp
//! dir.

use super::*;
use serde_json::json;

fn fila(tarea: &str, inicio_s: f64, duracion_ms: f64, resultado: &str) -> Map<String, Value> {
    let mut fila = Map::new();
    fila.insert("tarea".to_string(), json!(tarea));
    fila.insert("inicio_s".to_string(), json!(inicio_s));
    fila.insert("duracion_ms".to_string(), json!(duracion_ms));
    fila.insert("resultado".to_string(), json!(resultado));
    fila.insert("ppid".to_string(), json!(1));
    fila
}

fn gestion_temporal() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|_| panic!("tempdir"))
}

fn escribe(dir: &tempfile::TempDir, filas: &[String]) {
    let gestion = dir.path();
    let destino = gestion.join(DIR).join(NOMBRE);
    std::fs::create_dir_all(destino.parent().unwrap_or(gestion)).unwrap_or(());
    std::fs::write(&destino, filas.join("\n") + "\n").unwrap_or(());
}

#[test]
fn ruta_acepta_buzon_y_gestion() {
    let buzon = Path::new("/g/inbox");
    let gestion = Path::new("/g");
    assert_eq!(ruta(buzon), PathBuf::from("/g/.sesiones/costo-fondo.jsonl"));
    assert_eq!(
        ruta(gestion),
        PathBuf::from("/g/.sesiones/costo-fondo.jsonl")
    );
}

#[test]
fn clasifica_el_despertar_por_woke() {
    assert_eq!(clasificar(Some("woke abc123")), "hizo");
    assert_eq!(clasificar(Some("sin linea")), "omitido: sin linea");
    assert_eq!(clasificar(None), "omitido: sin linea");
    let larga = "x".repeat(150);
    let motivo = clasificar(Some(&larga));
    assert_eq!(motivo.len(), "omitido: ".len() + 100);
}

#[test]
fn pasadas_vale_1_por_defecto() {
    let fila = fila("sweep", 1.0, 2.0, "hizo");
    assert_eq!(pasadas(&fila), 1);
    let mut con_n = fila.clone();
    con_n.insert("n".to_string(), json!(4));
    assert_eq!(pasadas(&con_n), 4);
    let mut cero = fila.clone();
    cero.insert("n".to_string(), json!(0));
    assert_eq!(pasadas(&cero), 1);
}

#[test]
fn mediana_y_p95_sin_ponderar() {
    assert_eq!(mediana(&[1.0, 2.0, 3.0]), 2.0);
    assert_eq!(mediana(&[1.0, 2.0, 3.0, 4.0]), 2.5);
    assert_eq!(mediana(&[]), 0.0);
    let veinte: Vec<f64> = (1..=20).map(|n| n as f64).collect();
    assert_eq!(percentil95(&veinte), 20.0);
    assert_eq!(percentil95(&[5.0]), 5.0);
    assert_eq!(percentil95(&[]), 0.0);
}

#[test]
fn resumen_agrega_por_tarea_y_cuenta_n() {
    let mut omitida = fila("sweep", 60.0, 10.0, "omitido: x");
    omitida.insert("n".to_string(), json!(3));
    let filas = vec![
        fila("sweep", 0.0, 10.0, "hizo"),
        omitida,
        fila("despertar", 0.0, 20.0, "error"),
        fila("otra", 0.0, 99.0, "hizo"),
    ];
    let tabla = formato(&filas);
    let lineas: Vec<&str> = tabla.lines().collect();
    assert_eq!(
        lineas[0],
        "tarea llamadas/min n p50_ms p95_ms cpu_total_s hizo omitido error"
    );
    assert!(lineas[1].starts_with("sweep "));
    assert!(
        lineas[1].contains(" 4 "),
        "n suma n: 1 + 3, valor {lineas:?}"
    );
    assert!(
        lineas[1].ends_with(" 1 3 0"),
        "hizo/omitido/error: {lineas:?}"
    );
    assert!(lineas[2].starts_with("despertar "));
    assert!(lineas[2].ends_with(" 0 0 1"), "error cuenta: {lineas:?}");
}

#[test]
fn resumen_sin_filas_dice_sin_pasadas() {
    let tabla = formato(&[]);
    assert!(tabla.contains("sweep sin pasadas"));
    assert!(tabla.contains("despertar sin pasadas"));
}

#[test]
fn resumen_ignora_lineas_rotas_y_tareas_ajenas() {
    let dir = gestion_temporal();
    escribe(
        &dir,
        &[
            "{roto".to_string(),
            serde_json::to_string(&fila("sweep", 0.0, 8.0, "hizo")).unwrap_or_default(),
            serde_json::to_string(&fila("reap", 0.0, 8.0, "hizo")).unwrap_or_default(),
        ],
    );
    let tabla = resumen(dir.path().to_str().unwrap_or(""));
    assert!(tabla.lines().any(|l| l.starts_with("sweep 0.0 1 8.0")));
}

#[test]
fn omision_del_mismo_minuto_fusiona_y_la_de_otro_no() {
    let dir = gestion_temporal();
    let gestion = dir.path().to_path_buf();
    let a = |t0_ms: f64, resultado: &str| Anotacion {
        root: gestion.join("inbox"),
        tarea: "despertar".to_string(),
        t0_ms,
        resultado: resultado.to_string(),
        ppid: Some(7),
        buzon: None,
        cpu_ms: None,
        rss_max_mb: None,
        ahora_ms: t0_ms + 5.0,
    };
    anotar(&a(60_000.0, "omitido: sin linea"));
    anotar(&a(61_000.0, "omitido: sin linea"));
    anotar(&a(121_000.0, "omitido: sin linea"));
    let texto = std::fs::read_to_string(ruta(&gestion.join("inbox"))).unwrap_or_default();
    let filas: Vec<Value> = texto
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(filas.len(), 2, "dos cubetas de minuto: {filas:?}");
    assert_eq!(filas[0].get("n").and_then(Value::as_i64), Some(2));
    assert_eq!(filas[1].get("n"), None, "la omisión solitaria no lleva n");
}

#[test]
fn hecho_no_fusiona_y_recursos_suman_en_el_conteo() {
    let dir = gestion_temporal();
    let gestion = dir.path().to_path_buf();
    let a = |resultado: &str, cpu: Option<f64>| Anotacion {
        root: gestion.join("inbox"),
        tarea: "sweep".to_string(),
        t0_ms: 60_000.0,
        resultado: resultado.to_string(),
        ppid: Some(7),
        buzon: None,
        cpu_ms: cpu,
        rss_max_mb: Some(10.0),
        ahora_ms: 60_010.0,
    };
    anotar(&a("omitido: x", Some(4.0)));
    anotar(&a("omitido: x", Some(6.0)));
    anotar(&a("hizo", None));
    let texto = std::fs::read_to_string(ruta(&gestion.join("inbox"))).unwrap_or_default();
    let filas: Vec<Value> = texto
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(filas.len(), 2, "conteo + hecho: {filas:?}");
    assert_eq!(filas[0].get("n").and_then(Value::as_i64), Some(2));
    assert_eq!(filas[0].get("cpu_ms").and_then(Value::as_f64), Some(10.0));
    assert_eq!(
        filas[0].get("rss_max_mb").and_then(Value::as_f64),
        Some(10.0)
    );
    assert_eq!(
        filas[0].get("resultado").and_then(Value::as_str),
        Some("omitido: x")
    );
    assert!(
        filas[1].get("cpu_ms").is_none(),
        "sin recursos no hay campos"
    );
}

#[test]
fn redondea3_igual_que_python() {
    // Ties go to even on the exact binary value, like `round(x, 3)`.
    assert_eq!(redondea3(7.5 / 1000.0), 0.007);
    assert_eq!(redondea3(2.5), 2.5);
    assert_eq!(redondea3(2.0005), 2.001);
    assert_eq!(redondea3(2.0015), 2.002);
    assert_eq!(redondea3(0.0625), 0.062);
    assert_eq!(redondea3(9.9996), 10.0);
    assert_eq!(redondea3(1e-10), 0.0);
    assert_eq!(redondea3(-0.0005), -0.001);
}

#[test]
fn cli_usa_guiones_y_carga_usa_subrayados() {
    let args: Vec<String> = [
        "anotar", "--root", "/g/inbox", "--tarea", "sweep", "--t0-ms", "60000",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let carga = carga_de_cli(&args);
    assert_eq!(carga.get("t0_ms").and_then(Value::as_f64), Some(60000.0));
    assert_eq!(carga.get("root").and_then(Value::as_str), Some("/g/inbox"));
    let anotacion = anotacion_de(&carga).ok().filter(|a| a.tarea == "sweep");
    assert!(anotacion.is_some(), "la carga CLI alimenta costo.anotar");
}

#[test]
fn recortar_conserva_las_ultimas() {
    let lineas: Vec<String> = (0..5).map(|n| format!("f{n}")).collect();
    assert_eq!(recortar(&lineas).lines().count(), 5);
    let muchas: Vec<String> = (0..MAX_LINEAS + 3).map(|n| format!("f{n}")).collect();
    let texto = recortar(&muchas);
    let fuera: Vec<&str> = texto.lines().collect();
    assert_eq!(fuera.len(), MAX_LINEAS);
    assert_eq!(fuera[0], format!("f{}", 3));
}
