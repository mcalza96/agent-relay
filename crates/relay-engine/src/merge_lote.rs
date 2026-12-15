//! Queued merges tested together with one full suite (MERGE-EN-LOTE).
//!
//! When the merge lane takes a turn and 2 or more signed merge rows of the
//! same project are waiting, the turn builds one chain F1 = main + PR1,
//! F2 = F1 + PR2, … Fn in queue order (cap [`TOPE_LOTE`]) and gates Fn once:
//!
//! - **Green:** F1..Fn are pushed to main in order (fast-forward; each Fi
//!   keeps its own `fusion` GitHub message). Every PR is recorded as merged
//!   with its own Fi. The invariant holds: Fn contains every Fi, and the
//!   tree that passed is the one that lands.
//! - **Red:** nobody is returned yet. Bisect tests F⌈n/2⌉ and recurses to
//!   find the first red Fi. The PRs before it merge as a batch over the
//!   last green Fi; the red PR is returned with its own result; the rest go
//!   back to the queue. With n ≤ 4 this is at most 2 extra suites.
//! - A red the base already has is not blamed on the batch: the gate behind
//!   [`MundoLote::puerta`] lets inherited red through, as `puerta_completa`
//!   does for one PR.
//!
//! No second implementation: the chain reuses `fusion`, the row runner's
//! gate and the push path. A batch of 1 is the caller's single path, not
//! this module. A PR whose fusion conflicts stays out of the batch and keeps
//! its own row; members after it stay out too, in queue order.

use relay_git::arbol::Git;
use relay_git::fusion::{empujar, fusion, VistaPr};
use relay_git::Error;
use serde_json::Value;
use std::path::Path;

use crate::merge_cadena::Puerta;

/// Cap of PRs per batch.
pub const TOPE_LOTE: usize = 4;

/// One PR of the batch, in queue order.
pub struct Miembro<'a> {
    /// Queue row id (for `publicar`).
    pub fila: &'a str,
    /// Forge PR number.
    pub numero: u64,
    /// PR head sha.
    pub head: &'a str,
    /// Forge view for the GitHub merge message.
    pub vista: &'a VistaPr,
}

/// The world of a batch: the gate over a fusion, the forge head per PR,
/// the merge veto and F publication per row.
pub trait MundoLote {
    /// Gate Fi (the fusion over `base` that completes `numero`'s PR) .
    fn puerta(&self, numero: u64, fusion: &str, base: &str) -> Puerta;
    /// Current forge head of `numero`; `None` skips the moved-head check.
    fn head_actual(&self, numero: u64) -> Option<String>;
    /// The merge veto read just before the push: `Some` withdraws the batch
    /// without merging. A read failure must surface as `Some`.
    fn veto(&self) -> Option<String>;
    /// Write these fields into the queue row `fila`, if any.
    fn publicar(&self, fila: &str, campos: Value);
}

/// What the batch decided for one member, aligned with the attempted input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestinoMiembro {
    /// Pushed to main with this fusion commit.
    Fusionado { fusion: String },
    /// First red Fi: returned with its own gate result; `fusion` is its Fi.
    Rojo { detalle: String, fusion: String },
    /// Back to the queue (after the red, or past a conflict): row untouched.
    EnCola,
    /// Its fusion conflicts: out of the batch, keeps its own row.
    Conflicto { detalle: String },
}

/// What one batch run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalidaLote {
    /// One entry per attempted member, in queue order; members past a
    /// conflict are `EnCola`.
    pub miembros: Vec<DestinoMiembro>,
    /// Gate runs performed (1 for Fn plus the bisect extras).
    pub suites: usize,
    /// Bisect steps for the row record (`lote_bisect`), in run order.
    pub bisect: Vec<String>,
    /// Push stopped here: `Some` with the reason when a push failed after
    /// gating; members from that index on stay `EnCola`.
    pub error: Option<String>,
}

/// Run the batch from `base` over `miembros` (already capped by the caller
/// at [`TOPE_LOTE`]) and push what passed.
pub fn fusionar_lote(
    git: &impl Git,
    project: &Path,
    gestion: &Path,
    base: String,
    miembros: &[Miembro],
    m: &dyn MundoLote,
) -> Result<SalidaLote, String> {
    if miembros.is_empty() {
        return Err("lote vacío: no se mergeó".to_string());
    }
    let prs: Vec<u64> = miembros.iter().map(|x| x.numero).collect();
    // Chain F1..Fn in queue order; a conflict leaves that member and the
    // rest out, each keeping its row.
    let mut fusiones: Vec<String> = Vec::new();
    let mut destinos: Vec<DestinoMiembro> = Vec::new();
    let mut actual = base.clone();
    for (i, x) in miembros.iter().enumerate() {
        match fusion(git, project, &actual, x.head, x.numero, x.vista) {
            Ok(f) => {
                let f = f.as_str().to_string();
                m.publicar(x.fila, serde_json::json!({"fusion": f, "lote": prs}));
                actual = f.clone();
                fusiones.push(f);
                destinos.push(DestinoMiembro::EnCola);
            }
            Err(conflicto @ Error::Conflicto { .. }) => {
                let detalle = conflicto.to_string();
                destinos.push(DestinoMiembro::Conflicto {
                    detalle: detalle.clone(),
                });
                m.publicar(
                    x.fila,
                    serde_json::json!({"lote": prs, "lote_motivo": detalle}),
                );
                for y in miembros.iter().skip(i + 1) {
                    destinos.push(DestinoMiembro::EnCola);
                    m.publicar(y.fila, serde_json::json!({"lote": prs}));
                }
                break;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    if fusiones.is_empty() {
        return Ok(SalidaLote {
            miembros: destinos,
            suites: 0,
            bisect: Vec::new(),
            error: None,
        });
    }
    let mut suites = 0usize;
    let mut bisect = Vec::new();
    // One suite over Fn.
    let ultima = fusiones.len() - 1;
    suites += 1;
    match m.puerta(
        miembros[ultima].numero,
        &fusiones[ultima],
        &base_de(&base, &fusiones, ultima),
    ) {
        Puerta::Verde => {
            bisect.push(format!("F{}: verde", fusiones.len()));
            let mut salida = destinos;
            let error = fusionar_hasta(
                git,
                project,
                gestion,
                &base,
                miembros,
                &fusiones,
                fusiones.len(),
                m,
                &prs,
                &mut salida,
            );
            Ok(SalidaLote {
                miembros: salida,
                suites,
                bisect,
                error,
            })
        }
        Puerta::Rojo(detalle) => {
            bisect.push(format!("F{}: rojo", fusiones.len()));
            let (primera, detalle_primera) = primera_roja(
                miembros,
                &fusiones,
                &base,
                &mut suites,
                &mut bisect,
                m,
                &detalle,
            );
            // The PRs before it merge as a batch over the last green Fi.
            let mut salida = destinos;
            let error = fusionar_hasta(
                git,
                project,
                gestion,
                &base,
                miembros,
                &fusiones,
                primera,
                m,
                &prs,
                &mut salida,
            );
            if error.is_none() {
                salida[primera] = DestinoMiembro::Rojo {
                    detalle: primera_linea(&detalle_primera),
                    fusion: fusiones[primera].clone(),
                };
                m.publicar(
                    miembros[primera].fila,
                    serde_json::json!({
                        "fusion": fusiones[primera],
                        "lote": prs,
                        "lote_bisect": bisect,
                    }),
                );
            }
            Ok(SalidaLote {
                miembros: salida,
                suites,
                bisect,
                error,
            })
        }
        Puerta::Tope(detalle) => Err(primera_linea(&detalle)),
    }
}

/// Base Fi was built on: main for F1, F(i-1) after.
fn base_de(base: &str, fusiones: &[String], i: usize) -> String {
    if i == 0 {
        base.to_string()
    } else {
        fusiones[i - 1].clone()
    }
}

fn primera_linea(t: &str) -> String {
    t.trim()
        .lines()
        .next()
        .filter(|l| !l.is_empty())
        .unwrap_or("rojo")
        .to_string()
}

/// Bisect to the first red Fi: tests F⌈n/2⌉ and recurses. Returns the index
/// and its own gate detail. With n ≤ 4 this runs at most 2 extra suites.
fn primera_roja(
    miembros: &[Miembro],
    fusiones: &[String],
    base: &str,
    suites: &mut usize,
    bisect: &mut Vec<String>,
    m: &dyn MundoLote,
    detalle_ultima: &str,
) -> (usize, String) {
    let n = fusiones.len();
    if n == 1 {
        return (0, detalle_ultima.to_string());
    }
    // Fn is red: lo..=hi with fusiones[hi] red.
    let mut lo = 0usize;
    let mut hi = n - 1;
    let mut detalle = detalle_ultima.to_string();
    while lo < hi {
        let medio = (lo + hi) / 2;
        *suites += 1;
        match m.puerta(
            miembros[medio].numero,
            &fusiones[medio],
            &base_de(base, fusiones, medio),
        ) {
            Puerta::Verde => {
                bisect.push(format!("F{}: verde", medio + 1));
                lo = medio + 1;
            }
            Puerta::Rojo(d) => {
                bisect.push(format!("F{}: rojo", medio + 1));
                detalle = d;
                hi = medio;
            }
            Puerta::Tope(d) => {
                bisect.push(format!("F{}: tope", medio + 1));
                detalle = d;
                hi = medio;
            }
        }
    }
    (lo, detalle)
}

/// Check heads and veto, then push F1..F(`hasta`) in order under the project
/// merge lock. Members pushed are `Fusionado`. Returns `Some` with the
/// reason when a push failed: members from that index on stay `EnCola`.
#[allow(clippy::too_many_arguments)]
fn fusionar_hasta(
    git: &impl Git,
    project: &Path,
    gestion: &Path,
    base: &str,
    miembros: &[Miembro],
    fusiones: &[String],
    hasta: usize,
    m: &dyn MundoLote,
    prs: &[u64],
    salida: &mut [DestinoMiembro],
) -> Option<String> {
    for x in miembros.iter().take(hasta) {
        if m.head_actual(x.numero).is_some_and(|h| h != x.head) {
            return Some(format!(
                "el head del PR #{} cambió durante el gate; repite registrar-pr; no se mergeó",
                x.numero
            ));
        }
    }
    if let Some(detalle) = m.veto() {
        return Some(detalle);
    }
    let _candado = match crate::merge_cadena::candado(gestion) {
        Ok(c) => c,
        Err(e) => return Some(e.to_string()),
    };
    for (i, f) in fusiones.iter().enumerate().take(hasta) {
        let anterior = if i == 0 { base } else { &fusiones[i - 1] };
        match empujar(git, project, f, anterior) {
            Ok(()) => {
                m.publicar(
                    miembros[i].fila,
                    serde_json::json!({"fusion": f, "empujado": f, "lote": prs}),
                );
                salida[i] = DestinoMiembro::Fusionado { fusion: f.clone() };
            }
            Err(Error::MainAvanzo { .. }) => {
                return Some(format!(
                    "main avanzó durante el push del lote en F{}; no se mergeó el resto",
                    i + 1
                ));
            }
            Err(e) => return Some(e.to_string()),
        }
    }
    None
}
