//! The single merge veto (DEVUELVE-CANCELA-MERGE): just before the push,
//! the queue reads the state of the orders the row stands for. A state off
//! `EnColaMerge` (`Devuelto`, `Descartado`, …) withdraws the row without
//! merging: the row records why, `fila <id> retirada: pedido <Tipo> por
//! <actor> a las <ts>`. A fact that never moves the order (a lens's
//! `Revisado`, the round's `RoundDecided`) does not withdraw it: the state
//! machine is the one owner of what an event means. `revisar devuelve` only
//! records the event; it never touches the queue, so this is the one place
//! that decides. A running gate asks the same rule between its phases
//! ([`veto_firme`]) so a withdrawn row does not hold the queue.
//!
//! The veto scopes to the row's own orders (its `request_id`): a relaunched attempt has its own row and never
//! vetoes its replacement. Orders without typed events fall back to the
//! receipt brake, like the old push check did.
//!
//! A `Devuelto` whose head reached main anyway is a separate one-shot
//! repair ([`registrar_mergeada_tras_devolucion`]), never a normal path.

use relay_core::estado::Estado;
use relay_core::ids::PedidoId;
use relay_git::arbol::Git;
use serde_json::{json, Value};
use std::path::Path;

/// Repair note of a `Devuelto` order whose head reached main anyway.
pub const NOTA_INTEGRADO_TRAS_DEVOLUCION: &str = "integrado tras devolución";

/// Live receipts of the PR for rows that name no order: `delivered` only,
/// the same coverage the old receipt-brake check had, so nothing new can
/// veto here — the typed check only adds the crash window.
fn vivos_de_pr(root: &Path, pr: u64) -> Vec<String> {
    relay_log::receipts_at(root)
        .into_iter()
        .filter(|(_, d)| {
            d.get("pr").and_then(Value::as_u64) == Some(pr)
                && d.get("status").and_then(Value::as_str) == Some("delivered")
        })
        .map(|(id, _)| id)
        .collect()
}

/// A withdrawal and whether every read behind it succeeded.
struct Retiro {
    detalle: String,
    firme: bool,
}

/// The orders the merge row `fila` stands for: its `request_id`, or —
/// without a row — the live receipts of the PR. One row, its own orders.
/// `false` when the row was named and could not be read.
fn pedidos_de_fila(
    root: &Path,
    gestion: &Path,
    pr: u64,
    fila: Option<&str>,
) -> (Vec<String>, bool) {
    let mut leida = fila.is_none();
    if let Some(id) = fila {
        if let Ok(filas) = relay_gate::cola_io::leer(gestion) {
            if let Some(f) = filas.iter().find(|f| f.id == id) {
                leida = true;
                if let Some(pid) = f
                    .resto
                    .get("request_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        f.resto
                            .get("origen")
                            .and_then(|o| o.get("request_id"))
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                {
                    return (vec![pid], true);
                }
            }
        }
    }
    (vivos_de_pr(root, pr), leida)
}

/// The receipt row the brake reads, like `firma_nativa::frenos` builds it.
fn fila_recibo(id: &str, datos: Option<&Value>) -> Value {
    json!({"id": id, "commit": datos.and_then(|d| d.get("commit")),
        "revision": datos.and_then(|d| d.get("revision")).filter(|r| r.is_object())})
}

/// Whether the order's projected state still stands on its merge.
/// `EncoladaMerge` enters `EnColaMerge`; a fact recorded later (a lens's
/// `Revisado`, the round's `RoundDecided`) is a no-transition event, so the
/// state machine keeps the order there. `Ok(None)` without a projection and
/// `Err` when it does not read: the caller keeps the strict last-event rule.
fn en_cola(base: &rusqlite::Connection, pedido: &str) -> Result<Option<bool>, String> {
    let Ok(id) = PedidoId::nuevo(pedido) else {
        return Ok(None);
    };
    relay_log::proyeccion::leer(base, &id)
        .map(|proy| proy.map(|p| p.estado() == &Estado::EnColaMerge))
        .map_err(|e| e.to_string())
}

/// The order's projected state decides; a fact that never moved it does
/// not withdraw the row. Without typed events the receipt brake does, like
/// the old push check. `None` merges: every order checked stands on its
/// merge and no brake names it.
pub fn veto_pedidos(root: &Path, pedidos: &[String], fila: &str) -> Option<String> {
    retiro(root, pedidos, fila).map(|r| r.detalle)
}

fn retiro(root: &Path, pedidos: &[String], fila: &str) -> Option<Retiro> {
    let mut sin_eventos: Vec<String> = Vec::new();
    let ruta = relay_log::ruta_db(root);
    let mut leida = true;
    if let Some(base) = relay_log::connect_if_present(&ruta) {
        for pedido in pedidos {
            match relay_log::ultimo_evento(&base, pedido) {
                Ok(Some((tipo, actor, ts))) => {
                    // The projected state owns what an event did to the order:
                    // only a state off `EnColaMerge` withdraws the row. A late
                    // fact (a lens's `Revisado` after `EncoladaMerge`) leaves
                    // it in place, so a merge is never retired in silence by a
                    // second reader of the same order.
                    let proyectado = en_cola(&base, pedido);
                    let retira = match &proyectado {
                        Ok(Some(sigue)) => !sigue,
                        Ok(None) | Err(_) => tipo != "EncoladaMerge",
                    };
                    if retira {
                        return Some(Retiro {
                            detalle: format!(
                                "fila {fila} retirada: pedido {tipo} por {actor} a las {ts}"
                            ),
                            firme: proyectado.is_ok(),
                        });
                    }
                }
                Ok(None) => sin_eventos.push(pedido.clone()),
                Err(e) => {
                    return Some(Retiro {
                        detalle: format!(
                            "fila {fila} retirada: sin último evento de {pedido} ({e})"
                        ),
                        firme: false,
                    });
                }
            }
        }
    } else {
        // No base is a legacy inbox; one that does not open is a failed read.
        leida = !ruta.exists();
        sin_eventos.extend(pedidos.iter().cloned());
    }
    if sin_eventos.is_empty() {
        return None;
    }
    let docs = relay_engine_base::receipt_base::docs_de(root, &sin_eventos);
    leida &= docs.values().all(Option::is_some);
    let lista: Vec<Value> = sin_eventos
        .iter()
        .map(|id| fila_recibo(id, docs.get(id).and_then(|d| d.as_ref())))
        .collect();
    relay_engine_base::revisar::frenos_sobre(&lista)
        .into_iter()
        .next()
        .map(|freno| Retiro {
            detalle: format!("fila {fila} retirada: {freno}"),
            firme: leida,
        })
}

/// Whether the merge row `fila` of PR `pr` may push: the veto over its own
/// orders, `Some` with the `fila <id> retirada: …` reason when it must not.
pub fn veto_merge(root: &Path, gestion: &Path, pr: u64, fila: Option<&str>) -> Option<String> {
    retiro_de_fila(root, gestion, pr, fila).map(|r| r.detalle)
}

/// [`veto_merge`] for a gate already running: only a withdrawal whose reads
/// all succeeded ends it. A failed read lets the gate go on, and the check
/// before the push, which fails closed, decides.
pub fn veto_firme(root: &Path, gestion: &Path, pr: u64, fila: &str) -> Option<String> {
    retiro_de_fila(root, gestion, pr, Some(fila))
        .filter(|r| r.firme)
        .map(|r| r.detalle)
}

fn retiro_de_fila(root: &Path, gestion: &Path, pr: u64, fila: Option<&str>) -> Option<Retiro> {
    let (pedidos, leida) = pedidos_de_fila(root, gestion, pr, fila);
    if pedidos.is_empty() {
        return None;
    }
    let etiqueta = fila.unwrap_or(&format!("PR-{pr}")).to_string();
    let mut retiro = retiro(root, &pedidos, &etiqueta)?;
    retiro.firme &= leida;
    Some(retiro)
}

/// One-shot repair (DEVUELVE-CANCELA-MERGE §2): records `Mergeada` with the
/// repair note on a `Devuelto` order whose `head` is already in main's
/// ancestry (a race the veto now stops, or an owner's hand merge). Refused
/// when the order is not `Devuelto` or the head is not in main, so the
/// event keeps meaning "integrated": the `Devuelto` stays in history and
/// the measures keep counting it.
#[allow(clippy::too_many_arguments)]
pub fn registrar_mergeada_tras_devolucion(
    root: &Path,
    git: &dyn Git,
    project: &Path,
    pedido: &str,
    head: &str,
    actor: &str,
    en: &str,
) -> Result<(), String> {
    let ultimo = match relay_log::connect_if_present(&relay_log::ruta_db(root)) {
        Some(base) => relay_log::ultimo_evento(&base, pedido).map_err(|e| e.to_string())?,
        None => None,
    };
    if !matches!(
        ultimo.as_ref().map(|(t, _, _)| t.as_str()),
        Some("Devuelto")
    ) {
        return Err(format!(
            "{pedido}: no está Devuelto; no se registra la reparación"
        ));
    }
    if !relay_git::en_main(git, project, head) {
        let corto = &head[..head.len().min(12)];
        return Err(format!(
            "{corto} no está en main: el pedido sigue Devuelto; no se registra Mergeada"
        ));
    }
    let evento = relay_core::evento::Evento::Mergeada {
        pedido: relay_core::ids::PedidoId::nuevo(pedido).map_err(|e| e.to_string())?,
        actor: relay_core::evento::Actor::nuevo(actor).map_err(|e| e.to_string())?,
        en: relay_core::evento::Instante::nuevo(en).map_err(|e| e.to_string())?,
        nota: Some(NOTA_INTEGRADO_TRAS_DEVOLUCION.to_string()),
    };
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    relay_log::registrar(
        &mut base,
        &evento,
        relay_log::Origen::numerado(format!("reparacion/{pedido}")),
        None,
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}
