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

/// The hot operations, straight to the running service over HTTP. The CLI
/// probes the service with a 2 s timeout and, after three misses, kills and
/// restarts it, cutting every live dev at once (ECONNRESET, 2026-12-17: four
/// restarts, eleven devs). `None`: not one of these, or no service to call.
fn por_http(
    operacion: &str,
    sid: Option<&str>,
    datos: Option<&str>,
    params: &[(&str, &str)],
) -> Option<Result<Option<String>, String>> {
    let (metodo, ruta) = match (operacion, sid) {
        ("session.active", None) => ("GET", "/api/session/active".to_string()),
        ("session.interrupt" | "session.prompt", Some(s)) => {
            ("POST", format!("/api/session/{s}/{}", &operacion[8..]))
        }
        _ => return None,
    };
    // The service's own record: address and local password. The password
    // reaches curl on stdin, never on the command line.
    let registro = registro_servicio()?;
    let url = registro.get("url")?.as_str()?.trim_end_matches('/');
    let clave = registro.get("password")?.as_str()?;
    let consulta: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "-K",
        "-",
        "--max-time",
        "120",
        "-w",
        "\n%{http_code}",
        "-X",
        metodo,
    ]);
    if let Some(d) = datos {
        cmd.args(["-H", "content-type: application/json", "--data-binary", d]);
    }
    cmd.arg(if consulta.is_empty() {
        format!("{url}{ruta}")
    } else {
        format!("{url}{ruta}?{}", consulta.join("&"))
    });
    let mut hijo = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let config = format!(
        "user = \"opencode:{}\"\n",
        clave.replace('\\', "\\\\").replace('"', "\\\"")
    );
    if let Some(mut entrada) = hijo.stdin.take() {
        use std::io::Write;
        let _ = entrada.write_all(config.as_bytes());
    }
    let out = hijo.wait_with_output().ok()?;
    // curl 7: nothing listens. The CLI starts the service; with no service
    // there is no live dev to cut.
    if out.status.code() == Some(7) {
        return None;
    }
    let texto = String::from_utf8_lossy(&out.stdout);
    let (cuerpo, codigo) = texto.rsplit_once('\n').unwrap_or(("", &texto));
    if !out.status.success() || !codigo.starts_with('2') {
        let err = String::from_utf8_lossy(&out.stderr);
        return Some(Err(format!(
            "{operacion}: {codigo} {}{}",
            cuerpo.trim(),
            err.trim()
        )));
    }
    if cuerpo.trim().is_empty() {
        return Some(Ok(None));
    }
    Some(
        serde_json::from_str::<serde_json::Value>(cuerpo)
            .map(|v| v.get("data").map(|d| d.to_string()))
            .map_err(|e| format!("{operacion}: {e}")),
    )
}

/// The running service's own record (`service.json`): address and local
/// password. `None` without one.
fn registro_servicio() -> Option<serde_json::Value> {
    let casa = relay_core::entorno::casa()?;
    serde_json::from_slice(&std::fs::read(casa.join(".local/state/opencode/service.json")).ok()?)
        .ok()
}

/// Whether a service listens at the recorded address (one TCP connect,
/// 1 s). Any CLI call probes a listening service and restarts it when busy,
/// cutting every live dev; with nothing listening the CLI is harmless.
#[must_use]
pub fn servicio_escucha() -> bool {
    let Some(url) =
        registro_servicio().and_then(|r| r.get("url").and_then(|u| u.as_str()).map(str::to_string))
    else {
        return false;
    };
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(&url)
        .split('/')
        .next()
        .unwrap_or("");
    use std::net::ToSocketAddrs;
    host.to_socket_addrs()
        .ok()
        .into_iter()
        .flatten()
        .any(|addr| {
            std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(1)).is_ok()
        })
}

impl ApiOpencode for CliApi {
    fn api(
        &mut self,
        operacion: &str,
        sid: Option<&str>,
        datos: Option<&str>,
        params: &[(&str, &str)],
    ) -> Result<Option<String>, String> {
        if let Some(r) = por_http(operacion, sid, datos, params) {
            return r;
        }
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

    fn detener(&self, sesion: &str) -> relay_core::proceso::Detencion {
        use relay_core::proceso::{Detencion, Fuente};
        match crate::sesion::detener_sesion_opencode(sesion, "") {
            Ok(()) => Detencion::Probada(Fuente::SalidaObservada),
            Err(e) => Detencion::SinPrueba(e),
        }
    }

    fn sesion_fallida(&self, sesion: &str) -> Option<String> {
        self.tienda.ultimo_fallo(sesion)
    }
}
