//! Queued merges tested together with one gate run (MERGE-EN-LOTE).
//!
//! When the merge lane takes a turn and 2 or more waiting merge rows of the
//! same project could each merge alone, the turn builds one chain F1 = main + PR1,
//! F2 = F1 + PR2, … Fn in queue order (cap [`TOPE_LOTE`]) and gates Fn once.
//! That run is the declared selection over `main..Fn`, so it covers what
//! every PR of the batch changes; the whole suite runs when the selection
//! does not apply. The gate-key lock covers the same range, each PR under
//! its own seal.
//!
//! - **Green:** F1..Fn are pushed to main in order (fast-forward; each Fi
//!   keeps its own `fusion` GitHub message). Every PR is recorded as merged
//!   with its own Fi. Fn contains every Fi, and the tree that passed is the
//!   one that lands.
//! - **Red, or no verdict** ([`Puerta::Rojo`], [`Puerta::Tope`],
//!   [`Puerta::DiscoBajo`]): nothing is
//!   pushed, no PR is returned, the batch ends in an error and the caller
//!   takes the single path, where each PR proves alone (and a low-disk
//!   row waits for space there). A member withdrawn
//!   between two phases ([`Puerta::Retirada`]) ends the batch the same way:
//!   Fn carries its commits and could no longer be pushed. When a single PR
//!   survived the chain, its red is its own and closes it here.
//!
//! No second implementation: the chain reuses `fusion`, the row runner's
//! gate and the push path. A batch of 1 is the caller's single path, not
//! this module. A PR whose fusion conflicts stays out of the batch and keeps
//! its own row; members after it stay out too, in queue order.
//!
//! The same per-row merge veto (`merge_veto::veto_merge`, asked through
//! [`MundoLote::veto_de`]) is consulted before building the chain: a vetoed
//! member is withdrawn with its `fila <id> retirada: …` reason, builds no
//! F and gates nothing, so the members behind it are tested over the base
//! (main), never over the withdrawn member. The veto is asked again per
//! surviving member between the phases of the gate and just before the push,
//! covering a return that arrives during the gate.

use relay_core::texto::primera_linea;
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
    /// Gate Fi (the fusion over `base` that completes `numero`'s PR).
    /// `origen` is the main the batch was built from: the gate selects its
    /// tests and checks the gate keys over `origen..fusion`. `vivos` are the
    /// `(PR, row)` pairs F carries: one withdrawn between phases ends the run.
    fn puerta(
        &self,
        numero: u64,
        fusion: &str,
        base: &str,
        origen: &str,
        vivos: &[(u64, &str)],
    ) -> Puerta;
    /// Current forge head of `numero`; `None` skips the moved-head check.
    fn head_actual(&self, numero: u64) -> Option<String>;
    /// The merge veto over one member's row (`merge_veto::veto_merge`):
    /// `Some` with the `fila <id> retirada: …` reason withdraws that member.
    /// It is read before building the chain (a vetoed member builds no F
    /// and spends no gate) and again per surviving member just before the
    /// push. A read failure must surface as `Some`: fail closed.
    fn veto_de(&self, numero: u64, fila: &str) -> Option<String>;
    /// Write these fields into the queue row `fila`, if any.
    fn publicar(&self, fila: &str, campos: Value);
}

/// What the batch decided for one member, aligned with the attempted input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestinoMiembro {
    /// Pushed to main with this fusion commit.
    Fusionado { fusion: String },
    /// The only PR left in the chain went red: returned with its own gate
    /// result; `fusion` is its F.
    Rojo { detalle: String, fusion: String },
    /// Back to the queue (past a conflict, or a push that stopped before it):
    /// row untouched.
    EnCola,
    /// Its fusion conflicts: out of the batch, keeps its own row.
    Conflicto { detalle: String },
    /// Withdrawn by the merge veto before any gate: terminal, recorded as
    /// `reemplazado` with the `fila <id> retirada: …` reason — never a red,
    /// never re-queued.
    Retirado { detalle: String },
}

/// What one batch run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalidaLote {
    /// One entry per attempted member, in queue order; members past a
    /// conflict are `EnCola`.
    pub miembros: Vec<DestinoMiembro>,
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
    // Chain the surviving members in queue order; a vetoed member builds
    // no F (the next survivor chains on the last built F, main when none),
    // and a conflict leaves that member and the rest out.
    let mut fusiones: Vec<String> = Vec::new();
    let mut activos: Vec<usize> = Vec::new();
    let mut destinos: Vec<DestinoMiembro> = vec![DestinoMiembro::EnCola; miembros.len()];
    let mut actual = base.clone();
    for (i, x) in miembros.iter().enumerate() {
        if let Some(detalle) = m.veto_de(x.numero, x.fila) {
            destinos[i] = DestinoMiembro::Retirado { detalle };
            continue;
        }
        match fusion(git, project, &actual, x.head, x.numero, x.vista) {
            Ok(f) => {
                let f = f.as_str().to_string();
                m.publicar(x.fila, serde_json::json!({"fusion": f, "lote": prs}));
                actual = f.clone();
                activos.push(i);
                fusiones.push(f);
            }
            Err(conflicto @ Error::Conflicto { .. }) => {
                let detalle = conflicto.to_string();
                destinos[i] = DestinoMiembro::Conflicto {
                    detalle: detalle.clone(),
                };
                m.publicar(
                    x.fila,
                    serde_json::json!({"lote": prs, "lote_motivo": detalle}),
                );
                for y in miembros.iter().skip(i + 1) {
                    m.publicar(y.fila, serde_json::json!({"lote": prs}));
                }
                break;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let Some(ultima) = fusiones.len().checked_sub(1) else {
        return Ok(SalidaLote {
            miembros: destinos,
            error: None,
        });
    };
    let previa = ultima.checked_sub(1).map_or(&base, |i| &fusiones[i]);
    let vivos: Vec<(u64, &str)> = activos
        .iter()
        .map(|&i| (miembros[i].numero, miembros[i].fila))
        .collect();
    // One gate run over Fn.
    match m.puerta(
        miembros[activos[ultima]].numero,
        &fusiones[ultima],
        previa,
        &base,
        &vivos,
    ) {
        Puerta::Verde => {
            let error = empujar_lote(
                git,
                project,
                gestion,
                &base,
                miembros,
                &activos,
                &fusiones,
                m,
                &prs,
                &mut destinos,
            );
            Ok(SalidaLote {
                miembros: destinos,
                error,
            })
        }
        Puerta::Rojo(detalle) if ultima == 0 => {
            destinos[activos[0]] = DestinoMiembro::Rojo {
                detalle: primera_linea(&detalle, "rojo"),
                fusion: fusiones.remove(0),
            };
            Ok(SalidaLote {
                miembros: destinos,
                error: None,
            })
        }
        Puerta::Rojo(detalle)
        | Puerta::Tope(detalle)
        | Puerta::Retirada(detalle)
        | Puerta::DiscoBajo { detalle, .. } => Err(primera_linea(&detalle, "rojo")),
    }
}

/// Check heads and veto, then push F1..Fn in order under the project
/// merge lock. Members pushed are `Fusionado`. Returns `Some` with the
/// reason when a push failed: members from that index on stay `EnCola`.
#[allow(clippy::too_many_arguments)]
fn empujar_lote(
    git: &impl Git,
    project: &Path,
    gestion: &Path,
    base: &str,
    miembros: &[Miembro],
    activos: &[usize],
    fusiones: &[String],
    m: &dyn MundoLote,
    prs: &[u64],
    salida: &mut [DestinoMiembro],
) -> Option<String> {
    for &i in activos {
        let x = &miembros[i];
        if m.head_actual(x.numero).is_some_and(|h| h != x.head) {
            return Some(format!(
                "el head del PR #{} cambió durante el gate; repite registrar-pr; no se mergeó",
                x.numero
            ));
        }
        // The veto again, per surviving member, just before the push: a
        // return recorded during the gate still stops every push.
        if let Some(detalle) = m.veto_de(x.numero, x.fila) {
            return Some(detalle);
        }
    }
    let _candado = match crate::merge_cadena::candado(gestion) {
        Ok(c) => c,
        Err(e) => return Some(e.to_string()),
    };
    for (k, f) in fusiones.iter().enumerate() {
        let i = activos[k];
        let anterior = if k == 0 { base } else { &fusiones[k - 1] };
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
                    k + 1
                ));
            }
            Err(e) => return Some(e.to_string()),
        }
    }
    None
}
