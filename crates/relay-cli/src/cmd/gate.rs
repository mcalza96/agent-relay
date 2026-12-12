//! `relay gate --payload-json` (RUST-41): modo puente.
//!
//! Recibe la carga del puente Python y devuelve el dict vigente por
//! stdout. Misma firma que `pedido transicionar` (RUST-22): el modo plano
//! solo añade una entrada JSON para los puentes, sin lógica en Python.

use relay_gate::book::{Book, GateFinished};
use relay_gate::python_runner::{self, RunOptions};
use relay_gate::verdict::{from_result, Context};
use relay_gate::{borrados, candados, carriles, junit, resumen, runner, verdict};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn uso() -> i32 {
    eprintln!(
        "uso: relay gate --payload-json \
         {{\"op\":OP, ...}}"
    );
    2
}

fn texto(valor: Option<&Value>) -> Option<String> {
    valor.and_then(Value::as_str).map(str::to_string)
}

fn cadena_lista(valor: Option<&Value>) -> Vec<String> {
    valor
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn conjunto(valor: Option<&Value>) -> BTreeSet<String> {
    cadena_lista(valor).into_iter().collect()
}

fn mapa_texto(valor: Option<&Value>) -> BTreeMap<String, String> {
    valor
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn contexto_de(payload: &Value) -> Result<Context, String> {
    let arbol = match payload.get("arbol").and_then(Value::as_str) {
        Some(a) => Some(a.parse().map_err(|e| format!("arbol invalido: {e:?}"))?),
        None => None,
    };
    Ok(Context {
        tree: arbol,
        attribution: match payload.get("atribucion").and_then(Value::as_str) {
            Some(a) => Some(a.parse().map_err(|e| format!("atribucion: {e:?}"))?),
            None => None,
        },
        tests: cadena_lista(payload.get("tests"))
            .into_iter()
            .map(verdict::TestId::new)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("tests: {e:?}"))?,
        cause: texto(payload.get("causa")),
        selection: texto(payload.get("seleccion")),
    })
}

fn responder(salida: Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(&salida).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

fn fallar(motivo: String) -> i32 {
    eprintln!("relay gate: {motivo}");
    1
}

/// Atiende una operación del puente; el JSON vigente sale por stdout.
pub fn ejecutar(args: &[String]) -> i32 {
    let Some(indice) = args.iter().position(|a| a == "--payload-json") else {
        return uso();
    };
    let Some(crudo) = args.get(indice + 1) else {
        return uso();
    };
    let payload: Value = match serde_json::from_str(crudo) {
        Ok(valor) => valor,
        Err(e) => {
            eprintln!("relay gate: --payload-json no es JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "carril.cupo" => {
            let defecto = payload.get("defecto").and_then(Value::as_i64).unwrap_or(1);
            let valor = payload.get("valor").and_then(Value::as_i64);
            responder(json!({"cupo": carriles::cupo(valor, defecto)}))
        }
        "carril.reclamar" => {
            let pedidos: Vec<carriles::Pedido> = match serde_json::from_value(
                payload.get("pedidos").cloned().unwrap_or(Value::Null),
            ) {
                Ok(p) => p,
                Err(e) => return fallar(format!("pedidos: {e}")),
            };
            let concurrencia = payload
                .get("concurrencia")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let carril = payload.get("carril").and_then(Value::as_u64).unwrap_or(0) as usize;
            let orden = cadena_lista(payload.get("orden"));
            responder(json!({"id": carriles::reclamable(&pedidos, concurrencia, carril, &orden)}))
        }
        "candado.escanear" => {
            let diff = payload.get("diff").and_then(Value::as_str).unwrap_or("");
            let referencia = payload
                .get("referencia")
                .and_then(Value::as_str)
                .unwrap_or("");
            let pruebas = conjunto(payload.get("pruebas"));
            let solo = texto(payload.get("solo"));
            let mut hallados = if solo.as_deref() != Some("omisiones") {
                candados::borrados_en_diff(diff, referencia, &pruebas)
            } else {
                Vec::new()
            };
            if solo.as_deref() != Some("borrados") {
                hallados.extend(candados::omisiones_en_diff(diff, referencia, &pruebas));
            }
            responder(json!({"hallados": hallados}))
        }
        "candado.borrados" => {
            let proyecto = texto(payload.get("project")).unwrap_or_default();
            let head = texto(payload.get("head")).unwrap_or_default();
            let motivo = texto(payload.get("candados_ok"));
            let globs = texto(payload.get("globs")).unwrap_or_default();
            match borrados::revisar(
                &relay_git::arbol::GitCli,
                std::path::Path::new(&proyecto),
                &head,
                motivo.as_deref(),
                &globs,
            ) {
                Ok(borrados::Salida::Pasa(m)) => responder(json!({"motivo": m})),
                Ok(borrados::Salida::Rechazo(t)) => responder(json!({"rechazo": t})),
                Err(e) => responder(json!({"error": e})),
            }
        }
        "candado.resumir" => {
            let hallados: Vec<candados::Hallazgo> = match serde_json::from_value(
                payload.get("hallados").cloned().unwrap_or(Value::Null),
            ) {
                Ok(h) => h,
                Err(e) => return fallar(format!("hallados: {e}")),
            };
            let archivos = payload.get("archivos").and_then(Value::as_u64).unwrap_or(3) as usize;
            responder(json!({"texto": candados::resumen(&hallados, archivos)}))
        }
        "junit.leer" => {
            let ruta = match texto(payload.get("ruta")) {
                Some(r) => PathBuf::from(r),
                None => return fallar("junit.leer sin ruta".to_string()),
            };
            let max = payload
                .get("test_max_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let conocidos = conjunto(payload.get("conocidos"));
            match junit::parse_file(&ruta, max, &conocidos) {
                Ok((resumen, aviso, tiempos)) => responder(json!({
                    "resumen": resumen, "aviso": aviso, "tiempos": tiempos,
                })),
                Err(e) => fallar(format!("junit.leer: {e:?}")),
            }
        }
        "junit.unir" => {
            let primero: Option<junit::Summary> = match payload.get("primero") {
                Some(Value::Null) | None => None,
                Some(v) => match serde_json::from_value(v.clone()) {
                    Ok(s) => s,
                    Err(e) => return fallar(format!("primero: {e}")),
                },
            };
            let segundo: junit::Summary = match serde_json::from_value(
                payload.get("segundo").cloned().unwrap_or(Value::Null),
            ) {
                Ok(s) => s,
                Err(e) => return fallar(format!("segundo: {e}")),
            };
            responder(json!({"unido": resumen::merge(primero, &segundo)}))
        }
        "junit.conteo" => {
            let resumen: Option<junit::Summary> = match payload.get("resumen") {
                Some(Value::Null) | None => None,
                Some(v) => match serde_json::from_value(v.clone()) {
                    Ok(s) => s,
                    Err(e) => return fallar(format!("resumen: {e}")),
                },
            };
            responder(json!({"conteo": resumen::count(resumen.as_ref())}))
        }
        "junit.fallos" => {
            let resumen: Option<junit::Summary> = match payload.get("resumen") {
                Some(Value::Null) | None => None,
                Some(v) => match serde_json::from_value(v.clone()) {
                    Ok(s) => s,
                    Err(e) => return fallar(format!("resumen: {e}")),
                },
            };
            responder(json!({"nombres": resumen::failure_names(resumen.as_ref())}))
        }
        "veredicto.mapear" => {
            let resultado = payload
                .get("resultado")
                .and_then(Value::as_str)
                .unwrap_or("");
            let ctx = match contexto_de(&payload) {
                Ok(c) => c,
                Err(e) => return fallar(e),
            };
            match from_result(resultado, &ctx) {
                Ok((veredicto, origen)) => responder(json!({
                    "veredicto": veredicto, "origen": origen,
                })),
                Err(e) => fallar(format!("mapear: {e:?}")),
            }
        }
        "veredicto.verde" => {
            let resultado = payload
                .get("resultado")
                .and_then(Value::as_str)
                .unwrap_or("");
            let sha = payload.get("sha").and_then(Value::as_str);
            let sin = cadena_lista(payload.get("sin"));
            let modo = payload.get("modo").and_then(Value::as_str);
            let tiene = payload
                .get("tiene_tests")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let nulo = payload
                .get("tests_nulo")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cruza = payload
                .get("cruza")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            responder(
                json!({"verde": verdict::es_verde(resultado, sha, &sin, modo, tiene, nulo, cruza)}),
            )
        }
        "veredicto.conteo" => {
            let fallidos = payload.get("fallidos").and_then(Value::as_u64).unwrap_or(0) as usize;
            let errores = payload.get("errores").and_then(Value::as_u64).unwrap_or(0) as usize;
            responder(json!({"con_fallos": verdict::cuenta_con_fallos(fallidos, errores)}))
        }
        "veredicto.detalle" => {
            let codigo = payload.get("codigo").and_then(Value::as_i64).unwrap_or(0) as i32;
            let fallos = cadena_lista(payload.get("fallos"));
            let incremental = payload
                .get("incremental")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let salida = texto(payload.get("salida")).unwrap_or_default();
            let fase = verdict::fase_roja(&salida);
            responder(
                json!({"detalle": verdict::detalle_rechazo(codigo, &fallos, incremental, fase)}),
            )
        }
        "libro.leer" => {
            let ruta = match texto(payload.get("ruta")) {
                Some(r) => PathBuf::from(r),
                None => return fallar("libro.leer sin ruta".to_string()),
            };
            match Book::read(&ruta) {
                Ok(libro) => responder(json!({"eventos": libro.events()})),
                Err(e) => fallar(format!("libro.leer: {e:?}")),
            }
        }
        "libro.anexar" => {
            let ruta = match texto(payload.get("ruta")) {
                Some(r) => PathBuf::from(r),
                None => return fallar("libro.anexar sin ruta".to_string()),
            };
            let eventos: Vec<GateFinished> = match serde_json::from_value(
                payload.get("eventos").cloned().unwrap_or(Value::Null),
            ) {
                Ok(e) => e,
                Err(e) => return fallar(format!("eventos: {e}")),
            };
            let libro = Book::from_events(eventos);
            match libro.append(&ruta) {
                Ok(()) => responder(json!({"n": libro.events().len()})),
                Err(e) => fallar(format!("libro.anexar: {e:?}")),
            }
        }
        "libro.proyectar" => {
            let eventos: Vec<GateFinished> = match serde_json::from_value(
                payload.get("eventos").cloned().unwrap_or(Value::Null),
            ) {
                Ok(e) => e,
                Err(e) => return fallar(format!("eventos: {e}")),
            };
            let libro = Book::from_events(eventos);
            responder(json!({"filas": libro.project()}))
        }
        "correr.ejecutar" => {
            let argv = cadena_lista(payload.get("argv"));
            let cwd = match texto(payload.get("cwd")) {
                Some(c) => PathBuf::from(c),
                None => return fallar("correr sin cwd".to_string()),
            };
            let entorno = mapa_texto(payload.get("entorno"));
            let permitir = cadena_lista(payload.get("permitir"));
            let extra = mapa_texto(payload.get("extra"));
            let tmpdir = match texto(payload.get("tmpdir")) {
                Some(t) => PathBuf::from(t),
                None => return fallar("correr sin tmpdir".to_string()),
            };
            let tope = payload.get("tope_s").and_then(Value::as_f64);
            match runner::correr(&argv, &cwd, &entorno, &permitir, &extra, &tmpdir, tope) {
                Ok(corrida) => responder(json!({
                    "codigo": corrida.codigo,
                    "salida": corrida.salida,
                    "expiro": corrida.expiro,
                })),
                Err(e) => fallar(format!("correr: {e:?}")),
            }
        }
        "repite.revisar" => {
            let registrado = payload.get("registrado").and_then(Value::as_str);
            let actual = payload.get("actual").and_then(Value::as_str);
            let pr = payload.get("pr").and_then(Value::as_u64);
            let tree = payload.get("tree").and_then(Value::as_str).unwrap_or("");
            responder(json!({
                "fila": runner::revisar_head(registrado, actual, pr, tree),
            }))
        }
        _ => {
            eprintln!("relay gate: op desconocida ({op})");
            2
        }
    }
}

/// `relay gate python-unittest <mode> ...`: the native Python
/// unittest runner (PY-RESIDUO-GATE-ADAPTERS), replacing the deleted
/// `adapters/gate/python_unittest.py` as a gate phase command.
///
/// Modes mirror the adapter: `correr --junit RUTA [--workers N|auto]
/// -- discover -s DIR`, `afectados --junit RUTA [--base S --head S]
/// [--dir DIR]` (base/head fall back to `GATE_BASE`/`GATE_HEAD`),
/// `reglas --junit RUTA [--workers N|auto] [--dir DIR]` and
/// `rojo {tests}` (JUnit from the project config). Exit codes are
/// the adapter's: 0 green, 1 red, 5 empty suite, 2 usage/config.
pub fn python_unittest(args: &[String]) -> i32 {
    fn uso() -> i32 {
        eprintln!(
            "uso: relay gate python-unittest correr --junit RUTA [--workers 1|N|auto] -- discover -s DIR | \
             afectados --junit RUTA | reglas --junit RUTA | rojo {{tests}}"
        );
        2
    }
    let Some(modo) = args.first().map(String::as_str) else {
        return uso();
    };
    if !matches!(modo, "correr" | "afectados" | "reglas" | "rojo") {
        return uso();
    }
    let mut junit_flag: Option<String> = None;
    let mut workers = if modo == "reglas" { "auto" } else { "1" }.to_string();
    let mut base: Option<String> = None;
    let mut head: Option<String> = None;
    let mut dir = "scripts/tests".to_string();
    let mut targets: Vec<String> = Vec::new();
    let mut i = 1;
    let mut tras_guion = false;
    while i < args.len() {
        let arg = &args[i];
        if tras_guion {
            targets.push(arg.clone());
            i += 1;
            continue;
        }
        match arg.as_str() {
            "--" => tras_guion = true,
            "--junit" | "--workers" | "--base" | "--head" | "--dir" => {
                let Some(valor) = args.get(i + 1) else {
                    return uso();
                };
                match arg.as_str() {
                    "--junit" => junit_flag = Some(valor.clone()),
                    "--workers" => workers = valor.clone(),
                    "--base" => base = Some(valor.clone()),
                    "--head" => head = Some(valor.clone()),
                    _ => dir = valor.clone(),
                }
                i += 1;
            }
            _ => {
                // Positional targets (`rojo {tests}`) and anything after.
                tras_guion = true;
                targets.push(arg.clone());
            }
        }
        i += 1;
    }

    use relay_core::entorno::{Entorno, Sistema};
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    for clave in [
        "PATH",
        "HOME",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "RELAY_TOPE_TEST_S",
        "GATE_BASE",
        "GATE_HEAD",
    ] {
        if let Some(valor) = Sistema.var(clave) {
            env.insert(clave.to_string(), valor);
        }
    }
    let project = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let scratch = std::env::temp_dir().join(format!("relay-py-unittest-{}", std::process::id()));
    if std::fs::create_dir_all(&scratch).is_err() {
        eprintln!("relay gate python-unittest: cannot create scratch dir");
        return 1;
    }
    let finish = |codigo: i32| -> i32 {
        let _ = std::fs::remove_dir_all(&scratch);
        codigo
    };

    let junit: PathBuf = match junit_flag {
        Some(ruta) => PathBuf::from(ruta),
        None if modo == "rojo" => match python_runner::project_junit(&project) {
            Some(ruta) => project.join(ruta),
            None => {
                eprintln!("rojo: junit no declarado en .agent-relay/proyecto.toml");
                return finish(2);
            }
        },
        None => return finish(uso()),
    };
    let mut opts = RunOptions {
        project_root: project.clone(),
        junit,
        workers,
        targets,
        env: env.clone(),
        scratch: scratch.clone(),
        ..RunOptions::default()
    };

    let resultado = match modo {
        "correr" => python_runner::run_unittest(&opts),
        "afectados" => {
            let base = base
                .or_else(|| env.get("GATE_BASE").cloned())
                .unwrap_or_default();
            let head = head
                .or_else(|| env.get("GATE_HEAD").cloned())
                .unwrap_or_default();
            if base.is_empty() || head.is_empty() {
                eprintln!("afectados: GATE_BASE y GATE_HEAD son obligatorios");
                return finish(2);
            }
            python_runner::run_affected(
                &opts,
                &base,
                &head,
                &dir,
                &["rust_puente", "binario_relay"],
            )
        }
        "reglas" => python_runner::run_always(&opts, &dir),
        _ => {
            let targets = std::mem::take(&mut opts.targets);
            python_runner::run_rojo(&opts, &targets)
        }
    };
    match resultado {
        Ok(outcome) => {
            print!("{}", outcome.output);
            finish(outcome.code)
        }
        Err(e) => {
            eprintln!("relay gate python-unittest: {e}");
            finish(1)
        }
    }
}
