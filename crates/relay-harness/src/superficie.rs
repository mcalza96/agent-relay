//! Surfaces (ORCA-ADAPTER): where a harness process runs *visibly*. A
//! surface is not a harness: the harness adapter still builds the argv, the
//! session id and the stop; the surface only hosts the process in a tab the
//! owner can watch. The name-to-surface map lives in [`crate::fabrica`];
//! this module holds the one surface adapter there is (Orca) and the pure
//! pieces of its wrapping.
//!
//! The dev command is never typed into the surface's shell: Orca types
//! `--command` into an interactive login shell (zsh, bash or fish, the
//! owner's), so a 30 kB prompt with quotes and newlines would depend on
//! that shell's line editor. The launcher writes a POSIX `sh` script
//! instead ([`guion`]) and the tab runs `exec /bin/sh <script>`: the shell
//! is replaced, so the tab's process ends when the dev does.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use relay_core::texto::citar;

/// A process a surface started: its handle there and the OS pid that lives
/// as long as the hosted command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Abierta {
    pub handle: String,
    pub pid: u32,
}

/// One surface adapter. Every method fails open: the caller launches
/// directly when the surface cannot answer.
pub trait Superficie {
    /// The adapter name the receipt records (`adapters/<nombre>`).
    fn nombre(&self) -> &str;
    /// Whether the surface can host a process right now.
    fn disponible(&self) -> bool;
    /// Opens a visible tab titled `titulo` in `dir` running `comando`.
    fn abrir(&self, dir: &Path, titulo: &str, comando: &str) -> Result<Abierta, String>;
    /// Closes the tab `handle`, stopping its process.
    fn cerrar(&self, handle: &str) -> Result<(), String>;
    /// Titles of the tabs still running, or `None` when unreadable.
    fn titulos_vivos(&self) -> Option<Vec<String>>;
}

/// The receipt record of a launch hosted by `s` (stored next to the
/// session and the pid, read back by [`crate::fabrica::cerrar_de_recibo`]).
#[must_use]
pub fn registro_de_superficie(s: &dyn Superficie, abierta: &Abierta) -> Value {
    json!({"nombre": s.nombre(), "handle": abierta.handle})
}

/// The `sh` script that runs `cmd prompt` in `dir` with exactly `env`
/// (`env -i`: the child inherits nothing else, as the direct launch's
/// `env_clear`), stdout appended to `salida` and shown in the tab, stderr
/// appended to `err`. Every word is single-quoted, so a prompt with
/// quotes, spaces, `$` or newlines reaches the CLI unchanged.
#[must_use]
pub fn guion(
    cmd: &[String],
    prompt: &str,
    env: &[(String, String)],
    dir: &Path,
    salida: &Path,
    err: &Path,
) -> String {
    let mut linea: Vec<String> = vec!["env".into(), "-i".into()];
    linea.extend(env.iter().map(|(k, v)| citar(&format!("{k}={v}"))));
    linea.extend(cmd.iter().map(|a| citar(a)));
    linea.push(citar(prompt));
    format!(
        "#!/bin/sh\ncd {} || exit 1\n{} 2>> {} | tee -a {}\n",
        citar(&dir.to_string_lossy()),
        linea.join(" "),
        citar(&err.to_string_lossy()),
        citar(&salida.to_string_lossy()),
    )
}

/// Where the launch script of the dev whose stdout is `salida` lives.
#[must_use]
pub fn ruta_guion(salida: &Path) -> PathBuf {
    salida.with_extension("sh")
}

/// The terminal command that runs the script at `guion`.
#[must_use]
pub fn comando_guion(guion: &Path) -> String {
    format!("exec /bin/sh {}", citar(&guion.to_string_lossy()))
}

/// The argv of `orca terminal create` for a tab titled `titulo` in
/// `worktree` running `comando`, with machine-readable output.
#[must_use]
pub fn envolver_orca(binario: &str, worktree: &Path, titulo: &str, comando: &str) -> Vec<String> {
    vec![
        binario.to_string(),
        "terminal".into(),
        "create".into(),
        "--worktree".into(),
        format!("path:{}", worktree.to_string_lossy()),
        "--title".into(),
        titulo.to_string(),
        "--command".into(),
        comando.to_string(),
        "--json".into(),
    ]
}

/// The shell command of a view template declared by a harness adapter
/// (`vista = ["opencode", "-s", "{sesion}"]`) for `sesion`, each word
/// quoted; `None` for an empty template.
#[must_use]
pub fn comando_vista(plantilla: &[String], sesion: &str) -> Option<String> {
    (!plantilla.is_empty()).then(|| {
        plantilla
            .iter()
            .map(|p| citar(&p.replace("{sesion}", sesion)))
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// Ensures one tab titled `titulo` runs `comando` in `dir`: `Ok(true)` when
/// it opened one, `Ok(false)` when a live tab already has that title.
pub fn asegurar_vista(
    s: &dyn Superficie,
    dir: &Path,
    titulo: &str,
    comando: &str,
) -> Result<bool, String> {
    let vivos = s
        .titulos_vivos()
        .ok_or_else(|| format!("{}: cannot list its tabs", s.nombre()))?;
    if vivos.iter().any(|t| t == titulo) {
        return Ok(false);
    }
    s.abrir(dir, titulo, comando).map(|_| true)
}

/// The Orca desktop app, driven through its `orca` CLI.
pub struct Orca {
    binario: String,
}

impl Orca {
    /// Orca through the CLI at `binario` (a path, or a name on `PATH`).
    #[must_use]
    pub fn en(binario: &str) -> Self {
        Self {
            binario: binario.to_string(),
        }
    }

    fn correr(&self, args: &[&str]) -> Result<Value, String> {
        let salida = Command::new(&self.binario)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("orca: {e}"))?;
        let texto = String::from_utf8_lossy(&salida.stdout);
        let valor: Value = serde_json::from_str(texto.trim()).unwrap_or(Value::Null);
        if salida.status.success() && valor.get("ok") != Some(&Value::Bool(false)) {
            Ok(valor)
        } else {
            Err(format!(
                "orca {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&salida.stderr).trim()
            ))
        }
    }
}

impl Superficie for Orca {
    fn nombre(&self) -> &str {
        "orca"
    }

    fn disponible(&self) -> bool {
        self.correr(&["status", "--json"]).is_ok()
    }

    fn abrir(&self, dir: &Path, titulo: &str, comando: &str) -> Result<Abierta, String> {
        let argv = envolver_orca(&self.binario, dir, titulo, comando);
        let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        let valor = self.correr(&args)?;
        let terminal = &valor["result"]["terminal"];
        let handle = terminal["handle"]
            .as_str()
            .filter(|h| !h.is_empty())
            .ok_or("orca terminal create: no handle")?;
        let pid = terminal["processId"]
            .as_u64()
            .and_then(|p| u32::try_from(p).ok())
            .ok_or("orca terminal create: no processId")?;
        Ok(Abierta {
            handle: handle.to_string(),
            pid,
        })
    }

    fn cerrar(&self, handle: &str) -> Result<(), String> {
        self.correr(&["terminal", "close", "--terminal", handle, "--json"])
            .map(|_| ())
    }

    fn titulos_vivos(&self) -> Option<Vec<String>> {
        let valor = self.correr(&["terminal", "list", "--json"]).ok()?;
        let lista = valor["result"]["terminals"].as_array()?;
        Some(
            lista
                .iter()
                .filter(|t| t["verdict"].as_str() != Some("exited"))
                .filter_map(|t| t["title"].as_str().map(str::to_string))
                .collect(),
        )
    }
}
