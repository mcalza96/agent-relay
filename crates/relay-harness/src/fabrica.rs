//! The harness of a receipt, by name: the one place that maps the receipt's
//! `harness` field to an adapter, so the engine never names a harness (R2).

use crate::cli_harness::CliHarness;
use crate::despertar_grok::GrokDespertarHarness;
use crate::harness_opencode::{CliApi, OpencodeHarness};
use crate::lanzar_opencode::Lanzar;
use crate::sesion::Opencode;
use crate::superficie::{Orca, Superficie};
use crate::Harness;
use relay_core::proceso::{Detencion, Fuente};
use std::path::{Path, PathBuf};

/// The claude CLI binary the receipts' devs run under.
#[must_use]
pub fn binario_claude() -> String {
    "claude".to_string()
}

/// The CLI binary `harness` launches: the port answers for every adapter, so
/// the engine asks here instead of matching names.
#[must_use]
pub fn binario_de(harness: &str) -> String {
    match harness {
        "claude" => binario_claude(),
        "grok" => "grok".to_string(),
        _ => crate::lanzar_opencode::binario(),
    }
}

/// The [`Lanzar`] adapter of `harness`. The port owns the name-to-adapter
/// map: a new harness is registered here, never as another branch in the
/// engine. Empty or unknown means opencode, the default.
#[must_use]
pub fn lanzar_con(harness: &str, binario: &str, skill: &Path) -> Box<dyn Lanzar> {
    match harness {
        "claude" => Box::new(crate::lanzar_claude::LanzarClaude::real(skill, binario)),
        "grok" => Box::new(CliHarness::grok(
            binario,
            skill.join("adapters/grok/hook.js"),
        )),
        _ => Box::new(crate::lanzar_opencode::LanzarOpencode),
    }
}

/// Stops `sesion` through the harness the receipt of `pedido` names (empty
/// means opencode, the default), with the dev process the receipt recorded
/// (`dev: {pid, inicio}`) when it has one. A harness without an interrupt
/// answers `SinPrueba` with its reason; the drainer logs it to `motor.log`.
pub fn detener_de_recibo(
    harness: &str,
    sesion: &str,
    pedido: &str,
    proceso: Option<(u32, u64)>,
) -> Detencion {
    detener_con(harness, &binario_claude(), sesion, pedido, proceso)
}

/// The surface adapter `nombre` names (ORCA-ADAPTER), or `None` for an
/// unknown name: the port owns this map too, so the engine passes the role
/// config's `superficie` through without matching it.
#[must_use]
pub fn superficie_con(nombre: &str) -> Option<Box<dyn Superficie>> {
    match nombre {
        "orca" => Some(Box::new(Orca::en("orca"))),
        _ => None,
    }
}

/// Closes the tab the receipt's `superficie` record (`{"nombre", "handle"}`)
/// names. Best effort: the harness stop still runs after it.
pub fn cerrar_de_recibo(superficie: &serde_json::Value) -> Result<(), String> {
    let nombre = superficie.get("nombre").and_then(serde_json::Value::as_str);
    let handle = superficie.get("handle").and_then(serde_json::Value::as_str);
    match (nombre.and_then(superficie_con), handle) {
        (Some(s), Some(h)) if !h.is_empty() => s.cerrar(h),
        _ => Ok(()),
    }
}

/// Config the wake needs beyond the registry row.
pub struct DespertarCtx {
    pub inbox: PathBuf,
    pub buzon: String,
    pub sid: String,
    pub creando: bool,
    pub modelo: Option<String>,
    pub repo: PathBuf,
}

/// The [`Harness`] this registry row wakes through (R2 name map).
#[must_use]
pub fn despertar_con(harness: &str, skill: &Path, ctx: DespertarCtx) -> Option<Box<dyn Harness>> {
    match harness {
        "grok" => {
            let binario = binario_de("grok");
            let h = GrokDespertarHarness::nuevo(
                binario,
                skill.join("adapters/grok/hook.js"),
                ctx.inbox,
                ctx.buzon,
                ctx.sid,
                ctx.modelo,
                ctx.repo,
            );
            Some(Box::new(h))
        }
        "" | "opencode" => {
            let tienda = Opencode::del_entorno(&relay_core::entorno::Sistema)?;
            let mut base = OpencodeHarness::en(tienda.ruta()).con_api(CliApi::del_sistema());
            base = if ctx.creando {
                base.con_creando(&ctx.buzon, &ctx.sid)
            } else {
                base.con_registro(&ctx.buzon, &ctx.sid)
            };
            Some(Box::new(base))
        }
        _ => None,
    }
}

/// [`detener_de_recibo`] with the claude binary injected (test doubles).
/// The one door: every caller stops a dev through here, never by harness
/// name in its own code. `proceso` is the receipt's recorded dev process
/// (`dev: {pid, inicio}`), which codex and grok stop when their session has
/// no interrupt.
pub fn detener_con(
    harness: &str,
    binario_claude: &str,
    sesion: &str,
    pedido: &str,
    proceso: Option<(u32, u64)>,
) -> Detencion {
    match harness {
        // Opencode also kills the `opencode run` marked with the pedido.
        "" | "opencode" => crate::sesion::detener_sesion_opencode(sesion, pedido)
            .map_or_else(Detencion::SinPrueba, |()| {
                Detencion::Probada(Fuente::SalidaObservada)
            }),
        "claude" => {
            CliHarness::claude(binario_claude, PathBuf::new(), Box::new(|_| None)).detener(sesion)
        }
        "codex" => CliHarness::codex("codex")
            .con_proceso(proceso)
            .detener(sesion),
        "grok" => CliHarness::grok("grok", PathBuf::new())
            .con_proceso(proceso)
            .detener(sesion),
        otro => Detencion::SinPrueba(format!("el harness {otro} no soporta interrumpir")),
    }
}

/// The session store the engine reads dev life from, behind the port: the
/// engine holds a [`Tienda`] and never names whose store it is
/// (ESTADO-POR-HOOKS point 4). Today only opencode keeps one.
pub type Tienda = Opencode;

/// This machine's session store, if any.
#[must_use]
pub fn tienda() -> Option<Tienda> {
    Opencode::del_entorno(&relay_core::entorno::Sistema)
}

/// This machine's session store without a process snapshot: for readers
/// that never judge an orphaned dev turn (receipt slots, totals), so they
/// pay no extra `ps`.
#[must_use]
pub fn tienda_sin_procesos() -> Option<Tienda> {
    Opencode::ruta_del_entorno(&relay_core::entorno::Sistema).map(Opencode::en)
}

/// Whether [`Tienda`] observes `sesion` of a launch run by `harness` (empty
/// or missing is the default harness). Any other harness, or a session id
/// not of the store's shape, is not the store's to answer.
#[must_use]
pub fn tienda_observa(harness: Option<&str>, sesion: &str) -> bool {
    crate::tienda::propia(harness.map_or("", str::trim))
        && crate::lanzar_opencode::es_sesion_opencode(sesion)
}

/// The harness that ran a launch: the one it recorded, else the one its
/// session id names, else `propio` (the project's dev role).
#[must_use]
pub fn harness_de_sesion<'a>(registrado: &'a str, sesion: &str, propio: &'a str) -> &'a str {
    match registrado {
        "" if crate::lanzar_opencode::es_sesion_opencode(sesion) => "opencode",
        "" => propio,
        h => h,
    }
}
