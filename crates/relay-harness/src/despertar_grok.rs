//! Grok wake transport: detached CLI resume with pid-backed busyness.
//!
//! Ports the delivery half of the grok adapter wake path: the nucleus decides
//! when and who; this module spawns `grok -p … --resume <id>` and tracks
//! whether a notice is in flight through the child pid (fallback:
//! `~/.grok/active_sessions.json` when the grok CLI lists the id).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::cli_harness::{dir_hooks_grok, hook_grok, instalar_guard_grok, PERMISO_GROK};
use crate::trait_harness::Harness;

/// One grok PM/dev session bound for wake rounds.
pub struct GrokDespertarHarness {
    binario: PathBuf,
    hook_js: PathBuf,
    buzon: String,
    sid_reg: String,
    modelo: Option<String>,
    repo: PathBuf,
    inbox: PathBuf,
    hooks_grok: Option<PathBuf>,
}

impl GrokDespertarHarness {
    /// Builds a harness for one mailbox registry row.
    #[must_use]
    pub fn nuevo(
        binario: impl Into<PathBuf>,
        hook_js: impl Into<PathBuf>,
        inbox: impl Into<PathBuf>,
        buzon: impl Into<String>,
        sid_reg: impl Into<String>,
        modelo: Option<String>,
        repo: impl Into<PathBuf>,
    ) -> Self {
        Self {
            binario: binario.into(),
            hook_js: hook_js.into(),
            buzon: buzon.into(),
            sid_reg: sid_reg.into(),
            modelo,
            repo: repo.into(),
            inbox: inbox.into(),
            hooks_grok: None,
        }
    }

    /// Redirect the guard file away from `~/.grok` (tests only).
    #[must_use]
    pub fn con_hooks_grok(mut self, dir: PathBuf) -> Self {
        self.hooks_grok = Some(dir);
        self
    }

    fn hooks_dir(&self) -> Result<PathBuf, String> {
        self.hooks_grok
            .clone()
            .or_else(dir_hooks_grok)
            .ok_or_else(|| "sin HOME para el guard de grok".to_string())
    }

    fn dir_despertar(&self) -> PathBuf {
        self.inbox.join(".despertar")
    }

    fn pid_path(&self, sesion: &str) -> PathBuf {
        self.dir_despertar().join(format!("{sesion}.pid"))
    }

    fn log_path(&self, sesion: &str) -> PathBuf {
        self.dir_despertar().join(format!("{sesion}.log"))
    }

    fn hook_cmd(&self) -> String {
        hook_grok(&self.hook_js)
    }

    /// Wake argv: `env AGENT_RELAY_BUZON=… grok -p <aviso> --resume …`.
    #[must_use]
    pub fn comando_despertar(
        &self,
        aviso: &str,
        sesion: &str,
        buzon: &str,
        modelo: Option<&str>,
        cwd: &Path,
    ) -> Vec<String> {
        let mut cmd = vec![
            "env".to_string(),
            format!("AGENT_RELAY_BUZON={buzon}"),
            self.binario.to_string_lossy().into_owned(),
            "-p".to_string(),
            aviso.to_string(),
            "--resume".to_string(),
            sesion.to_string(),
            "--output-format".to_string(),
            "json".to_string(),
            "--permission-mode".to_string(),
            PERMISO_GROK.to_string(),
        ];
        if let Some(m) = modelo.filter(|m| !m.is_empty()) {
            cmd.extend(["-m".to_string(), m.to_string()]);
        }
        cmd.extend(["--cwd".to_string(), cwd.display().to_string()]);
        cmd
    }
}

/// Whether grok's CLI still lists `sesion` in `active_sessions.json`.
#[must_use]
pub fn activa_en_store_grok(sesion: &str) -> bool {
    let Some(base) = std::env::var_os("GROK_HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| relay_core::fs::home_dir().map(|h| h.join(".grok")))
    else {
        return false;
    };
    let Ok(texto) = std::fs::read_to_string(base.join("active_sessions.json")) else {
        return false;
    };
    texto.contains(sesion)
}

/// Whether the saved pid for `sesion` still names a live process.
#[must_use]
pub fn ocupada_por_pid(inbox: &Path, sesion: &str) -> bool {
    let pid_path = inbox.join(".despertar").join(format!("{sesion}.pid"));
    let Ok(texto) = std::fs::read_to_string(&pid_path) else {
        return false;
    };
    let Ok(pid) = texto.trim().parse::<u32>() else {
        return false;
    };
    relay_core::proceso::viva_u64(u64::from(pid))
}

/// Spawns `cmd` detached with stdout/stderr under `log_base` (`.log` / `.err`).
pub fn spawn_desacoplado(cmd: &[String], log_base: &Path, cwd: &Path) -> Result<u32, String> {
    let (programa, args) = cmd
        .split_first()
        .ok_or_else(|| "empty command".to_string())?;
    let err_path = log_base.with_extension("err");
    let out = std::fs::File::create(log_base).map_err(|e| e.to_string())?;
    let err = std::fs::File::create(&err_path).map_err(|e| e.to_string())?;
    let mut mando = Command::new(programa);
    mando
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    // On macOS this replaces the exec so the agent, not relay, answers for
    // its file access. The slice is the child's whole environment: the hook
    // runs before std applies `Command::env`. The wake inherits the
    // launcher's environment; a relative `env` in argv needs `PATH` in that
    // slice, or the disclaim fails open and the prompt still names relay.
    let entorno: Vec<(String, String)> = std::env::vars().collect();
    relay_core::proceso::responsable_propio(&mut mando, &entorno);
    relay_core::proceso::soltar(&mut mando).map_err(|e| e.to_string())
}

/// True when grok named its quota in CLI output (`usage limit`, GROK-ENSAYO).
#[must_use]
pub fn cuota_agotada(salida: &str) -> bool {
    salida.to_lowercase().contains("usage limit")
}

impl Harness for GrokDespertarHarness {
    fn encontrar_sesion(&self, buzon: &str) -> Option<String> {
        (buzon == self.buzon).then(|| self.sid_reg.clone())
    }

    fn ocupada(&self, sesion: &str) -> bool {
        ocupada_por_pid(&self.inbox, sesion) || activa_en_store_grok(sesion)
    }

    fn despertable(&self, _sesion: &str) -> bool {
        true
    }

    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool {
        if self.ocupada(sesion) {
            return false;
        }
        let dir = match self.hooks_dir() {
            Ok(d) => d,
            Err(_) => return false,
        };
        if instalar_guard_grok(&dir, &self.hook_cmd()).is_err() {
            return false;
        }
        let dir_wake = self.dir_despertar();
        if std::fs::create_dir_all(&dir_wake).is_err() {
            return false;
        }
        let cmd = self.comando_despertar(
            aviso,
            sesion,
            &self.buzon,
            self.modelo.as_deref(),
            &self.repo,
        );
        let log = self.log_path(sesion);
        let pid = match spawn_desacoplado(&cmd, &log, &self.repo) {
            Ok(p) => p,
            Err(_) => return false,
        };
        let pid_path = self.pid_path(sesion);
        std::fs::write(&pid_path, pid.to_string()).is_ok()
    }

    fn sesion_fallida(&self, sesion: &str) -> Option<String> {
        let log = self.log_path(sesion);
        let err = log.with_extension("err");
        let mut texto = String::new();
        if let Ok(t) = std::fs::read_to_string(&log) {
            texto.push_str(&t);
        }
        if let Ok(t) = std::fs::read_to_string(&err) {
            if !texto.is_empty() {
                texto.push('\n');
            }
            texto.push_str(&t);
        }
        if texto.is_empty() {
            return None;
        }
        cuota_agotada(&texto)
            .then(|| "usage limit".to_string())
            .or_else(|| {
                (!ocupada_por_pid(&self.inbox, sesion) && !activa_en_store_grok(sesion))
                    .then(|| texto.chars().take(200).collect())
            })
    }
}
