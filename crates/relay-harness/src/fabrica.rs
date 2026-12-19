//! The harness of a receipt, by name: the one place that maps the receipt's
//! `harness` field to an adapter, so the engine never names a harness (R2).

use crate::cli_harness::CliHarness;
use crate::despertar_grok::GrokDespertarHarness;
use crate::harness_opencode::{CliApi, OpencodeHarness};
use crate::lanzar_opencode::Lanzar;
use crate::sesion::Opencode;
use crate::superficie::Superficie;
use crate::Harness;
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
/// means opencode, the default). A harness without an interrupt answers with
/// its reason; the drainer logs it to `motor.log`.
pub fn detener_de_recibo(harness: &str, sesion: &str, pedido: &str) -> Result<(), String> {
    detener_con(harness, &binario_claude(), sesion, pedido)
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

/// The [`Superficie`] `nombre` declares (ORCA-ADAPTER): empty means none,
/// and an installed surface that is not available here also means none (the
/// caller launches as always and warns). The port owns the name map, so no
/// other module matches a surface name.
///
/// # Errors
/// A name that is not a registered surface.
pub fn superficie_con(nombre: &str) -> Result<Option<Box<dyn Superficie>>, String> {
    match nombre {
        "" => Ok(None),
        "orca" => Ok(crate::orca::Orca::del_entorno().map(|o| Box::new(o) as Box<dyn Superficie>)),
        otro => Err(format!(
            "superficie desconocida '{otro}': usa 'orca' o nada para lanzar sin superficie"
        )),
    }
}

/// [`detener_de_recibo`] with the claude binary injected (test doubles).
pub fn detener_con(
    harness: &str,
    binario_claude: &str,
    sesion: &str,
    pedido: &str,
) -> Result<(), String> {
    match harness {
        // Opencode also kills the `opencode run` marked with the pedido.
        "" | "opencode" => crate::sesion::detener_sesion_opencode(sesion, pedido),
        "claude" => {
            CliHarness::claude(binario_claude, PathBuf::new(), Box::new(|_| None)).detener(sesion)
        }
        "codex" => CliHarness::codex("codex").detener(sesion),
        "grok" => CliHarness::grok("grok", PathBuf::new()).detener(sesion),
        otro => Err(format!("el harness {otro} no soporta interrumpir")),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::superficie_con;

    #[test]
    fn la_superficie_se_despacha_solo_aqui() {
        assert!(
            superficie_con("").unwrap().is_none(),
            "sin nombre no hay superficie"
        );
        assert!(
            superficie_con("otra").is_err(),
            "un nombre desconocido es error"
        );
    }
}
