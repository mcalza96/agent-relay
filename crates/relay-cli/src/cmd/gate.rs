//! `relay gate` (RUST-41): the native gate phases (`python-unittest` is
//! the runner below); the bridge entry died with PY-RESIDUO-PUENTE.

use relay_gate::python_runner::{self, RunOptions};
use std::collections::BTreeMap;
use std::path::PathBuf;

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
            python_runner::run_affected(&opts, &base, &head, &dir, &["binario_relay"])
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
