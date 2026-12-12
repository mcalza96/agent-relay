//! `relay costo_fondo resumen|anotar` (PY-CUT-LAUNCHER-BOARD): the background cost ledger, native.
//!
//! Ports `scripts/launcher/background_cost.py` (same file, same merge and
//! trim rules): every background task appends one row per pass to
//! `<gestion>/.sesiones/costo-fondo.jsonl`; `resumen` aggregates per task
//! (calls/min, p50/p95 ms, total CPU s, done/skipped/error counts).
//! `--payload-json` serves the Python callers through the `costo.anotar`
//! op (wake `reap`/`despertar`, skill sync), the same bridge shape as
//! `relay lanzables --payload-json`.
//!
//! The caller measures its own CPU/RSS and passes the numbers: a fresh
//! `relay` process cannot see the caller's `getrusage`. Absent numbers
//! write the row without them, like the Python resource-failure path.
//! `medir` (the 20-pass Python benchmark harness) has no native port: it
//! measured the deleted Python wake/sweep paths and has no callers.

#![forbid(unsafe_code)]

use crate::args::{posicional, tomar};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Tasks the summary aggregates (same order as the Python table).
pub const TAREAS: [&str; 2] = ["sweep", "despertar"];
/// Rows kept per file (the reused `carga.jsonl` cap, like the Python trim).
pub const MAX_LINEAS: usize = 11_000;
const NOMBRE: &str = "costo-fondo.jsonl";
const DIR: &str = ".sesiones";

fn uso() -> i32 {
    eprintln!(
        "uso: relay costo_fondo resumen <root> | relay costo_fondo anotar --root R --tarea T --t0-ms F [--resultado RES | --linea L] [--cpu-ms C --rss-max-mb M --ppid P --buzon B]"
    );
    2
}

/// Gestion of a `root` (`<gestion>/inbox` or the gestion itself).
fn gestion_de_raiz(root: &Path) -> PathBuf {
    let mut base = root.to_path_buf();
    if base.file_name().is_none_or(|n| n != "inbox") {
        base.push("inbox");
    }
    base.parent().map(Path::to_path_buf).unwrap_or(base)
}

/// `<gestion>/.sesiones/costo-fondo.jsonl` (`root` is `<gestion>/inbox` or the gestion).
pub fn ruta(root: &Path) -> PathBuf {
    gestion_de_raiz(root).join(DIR).join(NOMBRE)
}

fn ahora_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// `hizo`/`omitido…` from the wake decision line (ports `clasificar`).
pub fn clasificar(linea: Option<&str>) -> String {
    match linea {
        Some(texto) if texto.contains("woke ") => "hizo".to_string(),
        _ => format!(
            "omitido: {}",
            linea
                .unwrap_or("sin linea")
                .chars()
                .take(100)
                .collect::<String>()
        ),
    }
}

/// `round(x, 3)` exactly: correctly rounded decimal of the binary value,
/// half to even (Python `round`; the naive `*1000` round is half away and
/// flips display ties like `round(7.5/1000, 3) == 0.007`).
fn redondea3(valor: f64) -> f64 {
    if !valor.is_finite() {
        return valor;
    }
    let texto = format!("{:.16e}", valor.abs());
    let (mantisa, exp) = texto.split_once('e').unwrap_or((texto.as_str(), "0"));
    let exponente: i32 = exp.parse().unwrap_or(0);
    let digitos: Vec<u8> = mantisa.bytes().filter(|b| b.is_ascii_digit()).collect();
    if digitos.is_empty() {
        return valor;
    }
    // Decimal point sits after `exponente + 1` digits; keep 3 past it.
    let punto = exponente + 1;
    let mut alineados: Vec<u8> = Vec::new();
    if punto < 0 {
        alineados.extend(std::iter::repeat_n(b'0', (-punto) as usize));
    }
    alineados.extend(digitos.iter());
    let enteros = punto.max(0) as usize;
    let corte = enteros + 3;
    let mut kept: Vec<u8> = Vec::new();
    let mut resto = Vec::new();
    for (i, d) in alineados.iter().enumerate() {
        if i < corte {
            kept.push(*d);
        } else {
            resto.push(*d);
        }
    }
    while kept.len() < corte {
        kept.push(b'0');
    }
    // Round the dropped part (units of the last kept digit): over 5 goes
    // up, under 5 stays, an exact 5 goes to even (half to even).
    let primero = resto.iter().position(|&d| d != b'0');
    let sube = match primero {
        None => false,
        Some(0) if resto[0] > b'5' => true,
        Some(0) if resto[0] < b'5' => false,
        Some(0) => {
            if resto[1..].iter().any(|&d| d != b'0') {
                true
            } else {
                kept.last().is_some_and(|d| (d - b'0') % 2 == 1)
            }
        }
        Some(_) => false,
    };
    let mut enteros = punto.max(0) as usize;
    if sube {
        let mut i = kept.len();
        while i > 0 {
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
        if kept.iter().all(|&d| d == b'0') {
            kept.insert(0, b'1');
            enteros += 1;
        }
    }
    let (int_part, dec_part) = kept.split_at(enteros.min(kept.len()));
    let mut salida = String::from_utf8_lossy(int_part).into_owned();
    if salida.is_empty() {
        salida.push('0');
    }
    let mut dec: Vec<u8> = dec_part.to_vec();
    while dec.len() < 3 {
        dec.push(b'0');
    }
    dec.truncate(3);
    salida.push('.');
    salida.push_str(&String::from_utf8_lossy(&dec));
    if valor.is_sign_negative() {
        salida.insert(0, '-');
    }
    salida.parse().unwrap_or(valor)
}

/// Python-float rendering for the text table (`0.0`, not `0`).
fn numero(valor: f64) -> String {
    if valor.fract() == 0.0 && valor.is_finite() {
        format!("{valor:.1}")
    } else {
        format!("{valor}")
    }
}

/// Passes a row stands for: `n`, 1 by default (old rows, lone skips).
fn pasadas(fila: &Map<String, Value>) -> i64 {
    match fila.get("n") {
        Some(Value::Number(n)) => {
            let entera = n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64));
            match entera {
                Some(0) | None => 1,
                Some(n) => n,
            }
        }
        _ => 1,
    }
}

fn ordena(mut valores: Vec<f64>) -> Vec<f64> {
    valores.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    valores
}

/// Median over one value per row (ports `_p50`: no `n` weighting).
fn mediana(valores: &[f64]) -> f64 {
    let orden = ordena(valores.to_vec());
    if orden.is_empty() {
        return 0.0;
    }
    let mitad = orden.len() / 2;
    if orden.len() % 2 == 1 {
        orden[mitad]
    } else {
        (orden[mitad - 1] + orden[mitad]) / 2.0
    }
}

/// `sorted[min(len-1, int(len*0.95))]` (ports `_p95`).
fn percentil95(valores: &[f64]) -> f64 {
    let orden = ordena(valores.to_vec());
    if orden.is_empty() {
        return 0.0;
    }
    orden[(orden.len() - 1).min((orden.len() as f64 * 0.95) as usize)]
}

/// Aggregate the ledger rows of one task (ports `resumir` per task).
fn resume_grupo(grupo: &[Map<String, Value>]) -> Map<String, Value> {
    let durs: Vec<f64> = grupo
        .iter()
        .map(|g| g.get("duracion_ms").and_then(Value::as_f64).unwrap_or(0.0))
        .collect();
    let inicios: Vec<f64> = grupo
        .iter()
        .map(|g| g.get("inicio_s").and_then(Value::as_f64).unwrap_or(0.0))
        .collect();
    let vano = if inicios.len() > 1 {
        inicios.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
            - inicios.iter().cloned().fold(f64::INFINITY, f64::min)
    } else {
        0.0
    };
    let n: i64 = grupo.iter().map(pasadas).sum();
    let cuenta = |prefijo: &str, igual: bool| {
        grupo
            .iter()
            .filter(|g| {
                let r = g.get("resultado").and_then(Value::as_str).unwrap_or("");
                if igual {
                    r == prefijo
                } else {
                    r.starts_with(prefijo)
                }
            })
            .map(pasadas)
            .sum::<i64>()
    };
    let mut salida = Map::new();
    salida.insert("n".to_string(), json!(n));
    salida.insert(
        "llamadas_min".to_string(),
        json!(redondea3(if vano > 0.0 {
            n as f64 / (vano / 60.0)
        } else {
            0.0
        })),
    );
    salida.insert("p50_ms".to_string(), json!(redondea3(mediana(&durs))));
    salida.insert("p95_ms".to_string(), json!(redondea3(percentil95(&durs))));
    salida.insert(
        "cpu_total_s".to_string(),
        json!(redondea3(durs.iter().sum::<f64>() / 1000.0)),
    );
    salida.insert("hizo".to_string(), json!(cuenta("hizo", false)));
    salida.insert("omitido".to_string(), json!(cuenta("omitido", false)));
    salida.insert("error".to_string(), json!(cuenta("error", true)));
    salida
}

/// Read the ledger rows for the summary (broken lines are skipped, never fatal).
fn filas_resumen(root: &Path) -> Vec<Map<String, Value>> {
    let texto = std::fs::read_to_string(ruta(root)).unwrap_or_default();
    let mut filas = Vec::new();
    for linea in texto.lines() {
        if linea.trim().is_empty() {
            continue;
        }
        let Ok(Value::Object(fila)) = serde_json::from_str(linea) else {
            continue;
        };
        if fila
            .get("tarea")
            .and_then(Value::as_str)
            .is_some_and(|t| TAREAS.contains(&t))
        {
            filas.push(fila);
        }
    }
    filas
}

/// The text table (ports `formato`).
pub fn formato(filas: &[Map<String, Value>]) -> String {
    let mut lineas =
        vec!["tarea llamadas/min n p50_ms p95_ms cpu_total_s hizo omitido error".to_string()];
    for tarea in TAREAS {
        let grupo: Vec<Map<String, Value>> = filas
            .iter()
            .filter(|f| f.get("tarea").and_then(Value::as_str) == Some(tarea))
            .cloned()
            .collect();
        if grupo.is_empty() {
            lineas.push(format!("{tarea} sin pasadas"));
            continue;
        }
        let r = resume_grupo(&grupo);
        let num = |k: &str| r.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let entero = |k: &str| r.get(k).and_then(Value::as_i64).unwrap_or(0);
        lineas.push(format!(
            "{tarea} {} {} {} {} {} {} {} {}",
            numero(num("llamadas_min")),
            entero("n"),
            numero(num("p50_ms")),
            numero(num("p95_ms")),
            numero(num("cpu_total_s")),
            entero("hizo"),
            entero("omitido"),
            entero("error"),
        ));
    }
    lineas.join("\n")
}

/// `resumen <root>`: the table over the gestion ledger.
pub fn resumen(root: &str) -> String {
    formato(&filas_resumen(Path::new(root)))
}

/// Minute bucket of `inicio_s` (the count key).
fn minuto(inicio_s: f64) -> i64 {
    (inicio_s / 60.0).floor() as i64
}

/// True when `fila` is the count row of this same-minute skip.
fn misma_omision(
    fila: &Map<String, Value>,
    tarea: &str,
    resultado: &str,
    buzon: Option<&str>,
    minuto: i64,
) -> bool {
    fila.get("tarea").and_then(Value::as_str) == Some(tarea)
        && fila.get("resultado").and_then(Value::as_str) == Some(resultado)
        && fila.get("buzon").and_then(Value::as_str) == buzon
        && fila
            .get("inicio_s")
            .and_then(Value::as_f64)
            .is_some_and(|s| self::minuto(s) == minuto)
}

/// Fold the new resources into a count row (ports `_fusiona_recursos`).
fn fusiona_recursos(ultima: &mut Map<String, Value>, fila: &Map<String, Value>) {
    let Some(cpu) = fila.get("cpu_ms").and_then(Value::as_f64) else {
        return;
    };
    let vieja = ultima.get("cpu_ms").and_then(Value::as_f64).unwrap_or(0.0);
    ultima.insert("cpu_ms".to_string(), json!(redondea3(vieja + cpu)));
    if let Some(rss) = fila.get("rss_max_mb").and_then(Value::as_f64) {
        let vieja_rss = ultima
            .get("rss_max_mb")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        ultima.insert("rss_max_mb".to_string(), json!(vieja_rss.max(rss)));
    }
    let dur = ultima
        .get("duracion_ms")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let cpu_total = ultima.get("cpu_ms").and_then(Value::as_f64).unwrap_or(0.0);
    ultima.insert(
        "espera_ms".to_string(),
        json!(redondea3((dur - cpu_total).max(0.0))),
    );
}

/// Keep the last rows (ports the `carga.jsonl` trim the Python shares).
fn recortar(lineas: &[String]) -> String {
    let desde = lineas.len().saturating_sub(MAX_LINEAS);
    let mut salida = lineas[desde..].join("\n");
    salida.push('\n');
    salida
}

/// Merge a skip into the same-minute count row, else append (ports `anotar`).
pub fn mezclar(texto: &str, fila: &Map<String, Value>) -> String {
    let resultado = fila.get("resultado").and_then(Value::as_str).unwrap_or("");
    let tarea = fila.get("tarea").and_then(Value::as_str).unwrap_or("");
    let buzon = fila.get("buzon").and_then(Value::as_str);
    let minuto_fila = fila
        .get("inicio_s")
        .and_then(Value::as_f64)
        .map(minuto)
        .unwrap_or(0);
    let mut lineas: Vec<String> = texto.lines().map(str::to_string).collect();
    let fusiona = resultado.starts_with("omitido")
        && lineas.last().is_some_and(|ultima| {
            serde_json::from_str::<Value>(ultima).is_ok_and(|v| {
                v.as_object().is_some_and(|conteo| {
                    misma_omision(conteo, tarea, resultado, buzon, minuto_fila)
                })
            })
        });
    if fusiona {
        let ultima = lineas.pop().unwrap_or_default();
        let mut conteo: Map<String, Value> = serde_json::from_str::<Value>(&ultima)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        conteo.insert("n".to_string(), json!(pasadas(&conteo) + 1));
        let vieja = conteo
            .get("duracion_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let nueva = fila
            .get("duracion_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        conteo.insert("duracion_ms".to_string(), json!(redondea3(vieja + nueva)));
        fusiona_recursos(&mut conteo, fila);
        lineas.push(serde_json::to_string(&Value::Object(conteo)).unwrap_or_default());
    } else {
        lineas.push(serde_json::to_string(&Value::Object(fila.clone())).unwrap_or_default());
    }
    recortar(&lineas)
}

/// Inputs the caller resolves (CPU/RSS measured by the caller, like `getrusage`).
pub struct Anotacion {
    pub root: PathBuf,
    pub tarea: String,
    pub t0_ms: f64,
    pub resultado: String,
    pub ppid: Option<u32>,
    pub buzon: Option<String>,
    pub cpu_ms: Option<f64>,
    pub rss_max_mb: Option<f64>,
    pub ahora_ms: f64,
}

/// Append the pass row, best-effort (ports `anotar`; never fails the caller).
pub fn anotar(a: &Anotacion) -> String {
    let mut fila = Map::new();
    fila.insert("tarea".to_string(), json!(a.tarea));
    fila.insert("inicio_s".to_string(), json!(a.t0_ms / 1000.0));
    fila.insert(
        "duracion_ms".to_string(),
        json!(redondea3((a.ahora_ms - a.t0_ms).max(0.0))),
    );
    fila.insert("resultado".to_string(), json!(a.resultado));
    fila.insert(
        "ppid".to_string(),
        json!(a.ppid.unwrap_or_else(ppid_por_defecto)),
    );
    if let Some(buzon) = &a.buzon {
        fila.insert("buzon".to_string(), json!(buzon));
    }
    if let Some(cpu) = a.cpu_ms {
        fila.insert("cpu_ms".to_string(), json!(redondea3(cpu)));
        if let Some(rss) = a.rss_max_mb {
            fila.insert("rss_max_mb".to_string(), json!(redondea3(rss)));
        }
        let dur = fila
            .get("duracion_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        fila.insert(
            "espera_ms".to_string(),
            json!(redondea3((dur - cpu).max(0.0))),
        );
    }
    // Through the primitive: a missing or flag-shaped gestion writes nothing.
    let Ok(dir) = relay_config::rutas::sesiones_de(&gestion_de_raiz(&a.root)) else {
        return String::new();
    };
    let destino = dir.join(NOMBRE);
    let texto = std::fs::read_to_string(&destino).unwrap_or_default();
    let mezclado = mezclar(&texto, &fila);
    let _ = std::fs::write(&destino, mezclado);
    String::new()
}

fn ppid_por_defecto() -> u32 {
    #[cfg(unix)]
    {
        std::os::unix::process::parent_id()
    }
    #[cfg(not(unix))]
    {
        std::process::id()
    }
}

fn numero_de(payload: &Map<String, Value>, clave: &str) -> Option<f64> {
    payload.get(clave).and_then(Value::as_f64)
}

fn anotacion_de(payload: &Map<String, Value>) -> Result<Anotacion, String> {
    let root = payload
        .get("root")
        .and_then(Value::as_str)
        .filter(|r| !r.starts_with('-'))
        .map(PathBuf::from)
        .ok_or_else(|| "costo.anotar: la carga trae {\"root\": DIR}".to_string())?;
    let tarea = payload
        .get("tarea")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "costo.anotar: la carga trae {\"tarea\": NOMBRE}".to_string())?;
    let t0_ms = payload
        .get("t0_ms")
        .and_then(Value::as_f64)
        .ok_or_else(|| "costo.anotar: la carga trae {\"t0_ms\": MS}".to_string())?;
    let resultado = match payload.get("resultado").and_then(Value::as_str) {
        Some(r) => r.to_string(),
        None => clasificar(payload.get("linea").and_then(Value::as_str)),
    };
    Ok(Anotacion {
        root,
        tarea,
        t0_ms,
        resultado,
        ppid: payload
            .get("ppid")
            .and_then(Value::as_u64)
            .map(|p| p as u32),
        buzon: payload
            .get("buzon")
            .and_then(Value::as_str)
            .map(str::to_string),
        cpu_ms: numero_de(payload, "cpu_ms"),
        rss_max_mb: numero_de(payload, "rss_max_mb"),
        ahora_ms: ahora_ms(),
    })
}

/// Serves one bridge call; the answer goes to stdout.
fn puente(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        return uso();
    };
    let Some(crudo) = args.get(indice + 1) else {
        return uso();
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay costo_fondo: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let Value::Object(objeto) = &payload else {
        eprintln!("relay costo_fondo: la carga es un objeto JSON");
        return 1;
    };
    match objeto.get("op").and_then(Value::as_str).unwrap_or("") {
        "costo.anotar" => match anotacion_de(objeto) {
            Ok(a) => {
                anotar(&a);
                println!("{{\"ok\":true}}");
                0
            }
            Err(e) => {
                eprintln!("relay costo_fondo: {e}");
                1
            }
        },
        op => {
            eprintln!("relay costo_fondo: op desconocida: {op}");
            1
        }
    }
}

/// CLI flags (`--t0-ms`) to payload keys (`t0_ms`); numbers stay numbers.
fn carga_de_cli(args: &[String]) -> Map<String, Value> {
    let mut carga = Map::new();
    for (flag, guion) in [
        ("root", "root"),
        ("tarea", "tarea"),
        ("resultado", "resultado"),
        ("linea", "linea"),
        ("buzon", "buzon"),
        ("t0_ms", "t0-ms"),
        ("cpu_ms", "cpu-ms"),
        ("rss_max_mb", "rss-max-mb"),
        ("ppid", "ppid"),
    ] {
        if let Some(valor) = tomar(args, &format!("--{guion}")) {
            carga.insert(
                flag.to_string(),
                valor
                    .parse::<f64>()
                    .ok()
                    .map_or_else(|| json!(valor), Value::from),
            );
        }
    }
    carga
}
/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--payload-json") {
        return puente(args);
    }
    let Some(verbo) = args.first().map(String::as_str) else {
        return uso();
    };
    match verbo {
        "resumen" => {
            let Some(root) = posicional(&args[1..], &[]) else {
                return uso();
            };
            println!("{}", resumen(&root));
            0
        }
        "anotar" => {
            let carga = carga_de_cli(args);
            match anotacion_de(&carga) {
                Ok(a) => {
                    anotar(&a);
                    0
                }
                Err(e) => {
                    eprintln!("relay costo_fondo: {e}");
                    2
                }
            }
        }
        _ => uso(),
    }
}

#[cfg(test)]
mod sin_flag {
    use super::*;

    #[test]
    fn help_no_crea_carpeta() {
        let ayuda = vec!["--help".to_string()];
        assert_eq!(run(&ayuda), 2);
        let resumen_flag = vec!["resumen".to_string(), "--help".to_string()];
        assert_eq!(run(&resumen_flag), 2);
        let anotar_flag: Vec<String> = [
            "anotar", "--root", "--help", "--tarea", "sweep", "--t0-ms", "1",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        assert_eq!(run(&anotar_flag), 2);
        assert!(
            !Path::new("--help").exists(),
            "un flag como <gestion> no debe crear --help/"
        );
    }
}

#[cfg(test)]
#[path = "costo_fondo_pruebas.rs"]
mod pruebas;
