//! Criterio 3 del ticket: un subcomando no migrado llega a Python con el
//! argv intacto, y con `RELAY_DESDE_RUST=1` no hay bucle.
//!
//! Solo std: un `python3` falso en el PATH registra argv, marca y PYTHONPATH,
//! y sale con el código que pide `FAKE_RC`. El binario hace `exec`, así que
//! su código de salida es el del falso.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// Repo falso con `scripts/cli/relay.py` (vacío: el enrutador solo exige que
/// exista) y un `python3` falso que registra cada invocación.
struct Falso {
    dir: PathBuf,
    log: PathBuf,
}

impl Falso {
    fn nuevo() -> Falso {
        let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
        let dir = env::temp_dir().join(format!("relay-falso-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(dir.join("scripts").join("cli")).unwrap();
        fs::write(
            dir.join("scripts").join("cli").join("relay.py"),
            "# falso\n",
        )
        .unwrap();
        let log = dir.join("invocaciones.log");
        fs::write(
            dir.join("bin").join("python3"),
            "#!/bin/sh\n{\necho '--- invocacion'\n\
             echo \"marca:${RELAY_DESDE_RUST:-vacia}\"\n\
             echo \"pythonpath:${PYTHONPATH:-vacio}\"\n\
             i=0\nfor a in \"$@\"; do echo \"argv[$i]=$a\"; i=$((i+1)); done\n\
             } >> \"$FAKE_LOG\"\nexit \"${FAKE_RC:-0}\"\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let sh = dir.join("bin").join("python3");
            let mut perms = fs::metadata(&sh).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&sh, perms).unwrap();
        }
        Falso { dir, log }
    }

    fn path_con_falso(&self) -> String {
        format!(
            "{}:{}",
            self.dir.join("bin").display(),
            env::var("PATH").unwrap_or_default()
        )
    }

    fn corre(&self, args: &[&str], marca_previa: Option<&str>, rc_falso: &str) -> (i32, String) {
        let mut cmd = Command::new(binario());
        cmd.args(args);
        cmd.env("PATH", self.path_con_falso());
        cmd.env("RELAY_REPO", &self.dir);
        cmd.env("FAKE_LOG", &self.log);
        cmd.env("FAKE_RC", rc_falso);
        cmd.env_remove("RELAY_DESDE_RUST");
        if let Some(m) = marca_previa {
            cmd.env("RELAY_DESDE_RUST", m);
        }
        let salida = cmd.output().expect("el binario relay corre");
        let codigo = salida.status.code().unwrap_or(-1);
        let log = fs::read_to_string(&self.log).unwrap_or_default();
        (codigo, log)
    }
}

impl Drop for Falso {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn ayuda_lista_los_subcomandos_de_hoy() {
    let salida = Command::new(binario())
        .arg("--help")
        .output()
        .expect("el binario relay corre");
    assert!(
        salida.status.success(),
        "`relay --help` sale 0 (decisión D3)"
    );
    let texto = String::from_utf8_lossy(&salida.stdout);
    for cmd in [
        "inbox",
        "dev_worktree",
        "gate_cola",
        "archivar",
        "wake",
        "registrar",
        "config",
    ] {
        assert!(texto.contains(cmd), "--help no lista {cmd}:\n{texto}");
    }
}

#[test]
fn no_migrado_llega_a_python_con_argv_intacto() {
    let falso = Falso::nuevo();
    let (codigo, log) = falso.corre(
        &[
            // `wake` went native (#1542); the routing lock is checked
            // with `barrido_maquina`, still routed to Python.
            "barrido_maquina",
            "--help",
            "valor con espacios",
            "--flag=con=iguales",
        ],
        None,
        "7",
    );
    let cli = falso.dir.join("scripts").join("cli").join("relay.py");
    assert_eq!(codigo, 7, "el código de salida es el de Python");
    assert!(
        log.contains("marca:1"),
        "el hijo ve RELAY_DESDE_RUST=1:\n{log}"
    );
    for (i, esperado) in [
        cli.display().to_string(),
        "barrido_maquina".to_string(),
        "--help".to_string(),
        "valor con espacios".to_string(),
        "--flag=con=iguales".to_string(),
    ]
    .iter()
    .enumerate()
    {
        assert!(
            log.contains(&format!("argv[{i}]={esperado}")),
            "argv[{i}] intacto:\n{log}"
        );
    }
    assert!(
        log.contains(&format!(
            "pythonpath:{}",
            falso.dir.join("scripts").display()
        )),
        "PYTHONPATH deja `core` importable:\n{log}"
    );
}

#[test]
fn con_marca_no_hay_bucle() {
    let falso = Falso::nuevo();
    let (codigo, log) = falso.corre(&["barrido_maquina", "--help"], Some("1"), "0");
    assert_eq!(codigo, 0, "el código de salida es el de Python");
    assert_eq!(
        log.matches("--- invocacion").count(),
        1,
        "una sola invocación a Python, sin re-ejecutar el binario:\n{log}"
    );
    assert!(log.contains("marca:1"), "la marca sobrevive:\n{log}");
    assert!(
        log.contains("argv[1]=barrido_maquina"),
        "el subcomando llega:\n{log}"
    );
}

#[test]
fn inbox_actions_not_native_reach_python() {
    // RUST-30 routed every `inbox` action to the native code, which only knows
    // send|leer|read|ack|check: `inbox hook` died with usage. RUST-91A-LANZADOR
    // made `inbox lanzar` native, so only the still-routed actions reach Python.
    for action in ["hook", "pending", "registrar"] {
        let falso = Falso::nuevo();
        let (codigo, log) = falso.corre(&["inbox", action, "/raiz", "--pm", "PM-x"], None, "5");
        assert_eq!(
            codigo, 5,
            "`inbox {action}` exits with Python's code:\n{log}"
        );
        for (i, esperado) in ["inbox", action, "/raiz", "--pm", "PM-x"]
            .iter()
            .enumerate()
        {
            assert!(
                log.contains(&format!("argv[{}]={esperado}", i + 1)),
                "`inbox {action}` argv[{}] intact:\n{log}",
                i + 1
            );
        }
    }
}
