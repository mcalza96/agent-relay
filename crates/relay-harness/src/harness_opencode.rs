//! The opencode `Harness`: registry bindings over the store + service CLI.
//!
//! Ports the driver side of `adapters/opencode/harness.py`: session lookup
//! from the registry (`sessions.sesion`/`current`: bound while the entry
//! names this harness and no creation is pending), busyness and compaction
//! from the store ([`Opencode`][crate::sesion::Opencode]), delivery through
//! the injected [`ApiOpencode`] seam. Production shells `opencode api …`
//! ([`CliApi`], mirroring `sessions.api` plus M-2445); tests inject the
//! [`ServicioFalso`][crate::testkit::ServicioFalso] behind it. Only the wake
//! nucleus drives this; quota pauses stay with the launcher.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;

use crate::detalle::Desconocida;
use crate::sesion::{Estado, ObservarSesion, Opencode};
use crate::trait_harness::Harness;

/// One `opencode api <operacion>` call (`sessions.api`): parsed `data` on
/// success, `None` for payload-less success (M-2445: `session.interrupt`
/// answers success without a `data` field); `Err` when the CLI fails.
pub trait ApiOpencode {
    /// Runs `operacion` on `sid` with `datos` (`--data` JSON) and `params`.
    ///
    /// # Errors
    /// The CLI's stderr (or exit code) when the call fails.
    fn api(
        &mut self,
        operacion: &str,
        sid: Option<&str>,
        datos: Option<&str>,
        params: &[(&str, &str)],
    ) -> Result<Option<String>, String>;
}

/// Production service: shells `opencode api …` exactly like `sessions.api`.
#[derive(Debug, Clone)]
pub struct CliApi {
    binario: PathBuf,
}

impl CliApi {
    /// Service behind `binario` ([`binario`][crate::lanzar_opencode::binario]
    /// finds the CLI on this machine).
    #[must_use]
    pub fn nuevo(binario: PathBuf) -> Self {
        Self { binario }
    }

    /// The opencode CLI on `PATH`, else `~/.opencode/bin/opencode`.
    #[must_use]
    pub fn del_sistema() -> Self {
        Self::nuevo(PathBuf::from(crate::lanzar_opencode::binario()))
    }
}

impl ApiOpencode for CliApi {
    fn api(
        &mut self,
        operacion: &str,
        sid: Option<&str>,
        datos: Option<&str>,
        params: &[(&str, &str)],
    ) -> Result<Option<String>, String> {
        let mut cmd = Command::new(&self.binario);
        cmd.args(["api", operacion]);
        if let Some(s) = sid {
            cmd.args(["--param", &format!("sessionID={s}")]);
        }
        for (k, v) in params {
            cmd.args(["--param", &format!("{k}={v}")]);
        }
        if let Some(d) = datos {
            cmd.args(["--data", d]);
        }
        let out = cmd
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                format!("{operacion}: {}", out.status)
            } else {
                format!("{operacion}: {err}")
            });
        }
        let cuerpo: serde_json::Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("{operacion}: {e}"))?;
        Ok(cuerpo.get("data").map(|d| d.to_string()))
    }
}

/// Registry binding of one mailbox (`sessions.sesion` row).
#[derive(Debug, Clone, Default)]
struct Registro {
    id: String,
    creando: bool,
}

/// The opencode adapter of [`Harness`]: registry on top, store below,
/// service behind. `session.compact` and `session.interrupt` ride the same
/// seam; they arrive with the callers that own them (RUST-91B owns `wake.py`).
pub struct OpencodeHarness<A = crate::testkit::ServicioFalso> {
    tienda: Opencode,
    registros: HashMap<String, Registro>,
    no_despertables: HashSet<String>,
    api: A,
}

impl OpencodeHarness<crate::testkit::ServicioFalso> {
    /// Harness over the store at `db`, with the fake service behind it.
    #[must_use]
    pub fn en(db: impl Into<PathBuf>) -> Self {
        Self {
            tienda: Opencode::en(db),
            registros: HashMap::new(),
            no_despertables: HashSet::new(),
            api: crate::testkit::ServicioFalso::nuevo(),
        }
    }

    /// What the fake service saw, in order (the contract asserts on it).
    #[must_use]
    pub fn llamadas(&self) -> &[(String, Option<String>)] {
        self.api.llamadas()
    }
}

impl<A> OpencodeHarness<A> {
    /// Same harness over another service (production swaps [`CliApi`] in).
    pub fn con_api<B>(self, api: B) -> OpencodeHarness<B> {
        OpencodeHarness {
            tienda: self.tienda,
            registros: self.registros,
            no_despertables: self.no_despertables,
            api,
        }
    }

    /// Binds `sesion` to `buzon` (what `encontrar_sesion` returns).
    pub fn con_registro(mut self, buzon: &str, sesion: &str) -> Self {
        self.registros.insert(
            buzon.to_string(),
            Registro {
                id: sesion.to_string(),
                creando: false,
            },
        );
        self
    }

    /// Binding whose creation is still pending (reads as unbound, like
    /// `sessions.sesion` while the entry carries `creating`).
    pub fn con_creando(mut self, buzon: &str, sesion: &str) -> Self {
        self.registros.insert(
            buzon.to_string(),
            Registro {
                id: sesion.to_string(),
                creando: true,
            },
        );
        self
    }

    /// Marks `sesion` as not wakeable (interactive opt-out).
    pub fn con_no_despertable(mut self, sesion: &str) -> Self {
        self.no_despertables.insert(sesion.to_string());
        self
    }

    /// Turns, context, tokens and tools of `sid` (the `detalle_sesion.py`
    /// port lives in [`detalle`][crate::detalle]).
    ///
    /// # Errors
    /// [`Desconocida`] when neither table family knows the session.
    pub fn detalle(&self, sid: &str) -> Result<crate::detalle::Detalle, Desconocida> {
        self.tienda.detalle(sid)
    }

    /// Asks the service to compact `sid` (`session.compact`, queued like a
    /// prompt); `true` when the call went out.
    pub fn compactar(&mut self, sid: &str) -> bool
    where
        A: ApiOpencode,
    {
        let datos = serde_json::json!({"delivery": "queue"}).to_string();
        self.api
            .api("session.compact", Some(sid), Some(&datos), &[])
            .is_ok()
    }

    /// Puts `sid` on `modelo` before a notice
    /// ([`fijar_modelo`][crate::despertar_opencode::fijar_modelo]).
    ///
    /// # Errors
    /// A model without a provider, or the service refusing the switch.
    pub fn fijar_modelo(&mut self, sid: &str, modelo: &str) -> Result<bool, String>
    where
        A: ApiOpencode,
    {
        crate::despertar_opencode::fijar_modelo(&self.tienda, &mut self.api, sid, modelo)
    }

    /// Tokens of the last assistant turn of `sid`.
    #[must_use]
    pub fn contexto(&self, sid: &str) -> Option<i64> {
        self.tienda.contexto(sid)
    }
}

impl<A: ApiOpencode> Harness for OpencodeHarness<A> {
    fn encontrar_sesion(&self, buzon: &str) -> Option<String> {
        self.registros
            .get(buzon)
            .filter(|r| !r.creando)
            .map(|r| r.id.clone())
    }

    fn ocupada(&self, sesion: &str) -> bool {
        matches!(self.tienda.estado(sesion), Ok(Estado::Ocupada))
    }

    fn despertable(&self, sesion: &str) -> bool {
        !self.no_despertables.contains(sesion)
    }

    fn entregar(&mut self, sesion: &str, aviso: &str) -> bool {
        // Busy never waits: the round ends at once and the sweep retries.
        // Quota or service error: the notice went nowhere, read as unsent.
        crate::despertar_opencode::entregar(&self.tienda, &mut self.api, sesion, aviso)
    }

    fn contexto(&self, sesion: &str) -> Option<i64> {
        OpencodeHarness::contexto(self, sesion)
    }

    fn compactar(&mut self, sesion: &str) -> bool {
        OpencodeHarness::compactar(self, sesion)
    }

    fn fijar_modelo(&mut self, sesion: &str, modelo: &str) -> Result<bool, String> {
        OpencodeHarness::fijar_modelo(self, sesion, modelo)
    }

    fn compacto_desde(&self, sesion: &str, ts: f64) -> Option<bool> {
        // One bounded query; an unreadable store is None (the anchor-once
        // rule then skips condition c, same as a harness without the probe).
        let db = crate::sesion::abrir_lectura(self.tienda.ruta()).ok()?;
        let max: Option<i64> = db
            .query_row(
                "select max(time_created) from session_message \
                 where session_id = ?1 and type = 'compaction'",
                [sesion],
                |f| f.get(0),
            )
            .ok()?;
        Some(max.is_some_and(|m| m as f64 > ts))
    }

    fn detener(&self, sesion: &str) -> Result<(), String> {
        crate::sesion::detener_sesion_opencode(sesion, "")
    }

    fn sesion_fallida(&self, sesion: &str) -> Option<String> {
        self.tienda.ultimo_fallo(sesion)
    }
}
