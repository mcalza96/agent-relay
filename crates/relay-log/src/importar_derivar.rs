//! History-only derivation (CONS-MAQUINA R2): the shortest path of domain
//! events that `transicion::aplicar` accepts from genesis (or the stored
//! projection) to a legacy receipt's state, built from the receipt payload
//! with the importer's fill-in values (`ses-importada`, the fixed base sha,
//! attempt `I-1`). Only the history importer (`importar`, which seeds a
//! legacy order from its receipt) may walk these paths; the live write path
//! (`registrar_recibo`) accepts exactly one transition and never invents
//! fields. No path within the depth cap is an error: nothing is written.

use std::collections::{HashSet, VecDeque};

use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};
use relay_core::transicion;
use serde_json::Value;

use crate::importar::{fallo, nuevo, pr_de, sha_de, texto_o};
use crate::Error;

/// Longest synthesized walk (genesis to closed through the PR stage is 9).
const MAX_DEPTH: usize = 12;

/// Payload facts extracted once from the receipt document.
struct Ctx {
    intento_datos: Option<IntentoId>,
    intento_i1: IntentoId,
    sesion_datos: Option<SesionId>,
    sesion_importada: SesionId,
    base_datos: Option<Sha>,
    base_fija: Sha,
    head_datos: Option<Sha>,
    pr: Option<NumeroPr>,
    motivo: String,
}

fn contexto(datos: &Value, origen: &str) -> Result<Ctx, Error> {
    let intento_datos = texto_o(datos, "intento", "")
        .parse::<IntentoId>()
        .ok()
        .filter(|_| !texto_o(datos, "intento", "").is_empty());
    Ok(Ctx {
        intento_i1: nuevo(origen, "I-1", IntentoId::nuevo)?,
        intento_datos,
        sesion_datos: texto_o(datos, "session", "")
            .parse::<SesionId>()
            .ok()
            .filter(|_| !texto_o(datos, "session", "").is_empty()),
        sesion_importada: nuevo(origen, "ses-importada", SesionId::nuevo)?,
        base_datos: sha_de(datos, &["base", "commit"]),
        base_fija: crate::importar::sha_fijo()?,
        head_datos: sha_de(datos, &["pr_head", "commit", "base"]),
        pr: pr_de(datos),
        motivo: texto_o(datos, "motivo", texto_o(datos, "causa", "importado")).to_string(),
    })
}

/// A fresh attempt id: the receipt's own when unused, else the next `I-{n}`.
fn intento_nuevo(probe: &Pedido, ctx: &Ctx) -> IntentoId {
    let used = |id: &IntentoId| probe.intentos().iter().any(|i| i.id() == id);
    if let Some(id) = &ctx.intento_datos {
        if !used(id) {
            return id.clone();
        }
    }
    let mut n = probe.intentos().len() + 1;
    loop {
        let candidate = format!("I-{n}");
        if let Ok(id) = IntentoId::nuevo(candidate) {
            if !used(&id) {
                return id;
            }
        }
        n += 1;
    }
}

/// Candidate events from `probe`, in a fixed order (breadth-first search
/// over them yields a deterministic shortest path).
fn candidates(
    probe: &Pedido,
    ctx: &Ctx,
    id: &PedidoId,
    actor: &Actor,
    en: &Instante,
) -> Vec<Evento> {
    let last = probe.intentos().last();
    let vivo = last
        .map(|i| i.id().clone())
        .or_else(|| ctx.intento_datos.clone())
        .unwrap_or_else(|| ctx.intento_i1.clone());
    let nuevo_id = intento_nuevo(probe, ctx);
    let sesion = last
        .and_then(|i| i.sesion().cloned())
        .or_else(|| ctx.sesion_datos.clone())
        .unwrap_or_else(|| ctx.sesion_importada.clone());
    let base = ctx
        .base_datos
        .clone()
        .or_else(|| last.map(|i| i.base().clone()))
        .unwrap_or_else(|| ctx.base_fija.clone());
    let head = ctx.head_datos.clone().unwrap_or_else(|| base.clone());
    let p = || id.clone();
    let a = || actor.clone();
    let t = || en.clone();
    let mut v = vec![
        Evento::Lanzado {
            pedido: p(),
            intento: nuevo_id.clone(),
            base: base.clone(),
            rama: probe.rama().to_string(),
            actor: a(),
            en: t(),
        },
        Evento::Arrancado {
            pedido: p(),
            intento: vivo.clone(),
            sesion,
            actor: a(),
            en: t(),
        },
        Evento::Entregado {
            pedido: p(),
            intento: vivo.clone(),
            head: head.clone(),
            actor: a(),
            en: t(),
        },
    ];
    if let Ok(arbol) = ArbolId::nuevo(head.as_str().to_string()) {
        v.push(Evento::ARevision {
            pedido: p(),
            arbol,
            actor: a(),
            en: t(),
        });
    }
    if let Some(pr) = ctx.pr {
        v.push(Evento::PrAbierta {
            pedido: p(),
            pr,
            head: head.clone(),
            actor: a(),
            en: t(),
        });
    }
    v.extend([
        Evento::Approved {
            pedido: p(),
            head: head.clone(),
            source: ApprovalSource::de_firmante(false),
            actor: a(),
            en: t(),
            // Derived backfill: signer identity is unknown, so it stays
            // unrecorded (same as `importar_chain.rs`).
            harness: None,
            sesion: None,
            nota: None,
            sin_revisores: None,
        },
        Evento::EncoladaMerge {
            pedido: p(),
            actor: a(),
            en: t(),
        },
        Evento::Mergeada {
            pedido: p(),
            actor: a(),
            en: t(),
            nota: None,
        },
        Evento::Cerrado {
            pedido: p(),
            actor: a(),
            en: t(),
        },
        Evento::Detenido {
            pedido: p(),
            motivo: ctx.motivo.clone(),
            actor: a(),
            en: t(),
        },
        Evento::Caido {
            pedido: p(),
            intento: vivo,
            motivo: ctx.motivo.clone(),
            actor: a(),
            en: t(),
            causa: None,
        },
        Evento::Devuelto {
            pedido: p(),
            motivo: ctx.motivo.clone(),
            actor: a(),
            en: t(),
            cause: None,
        },
        Evento::Descartado {
            pedido: p(),
            motivo: ctx.motivo.clone(),
            actor: a(),
            en: t(),
        },
        Evento::Reintentado {
            pedido: p(),
            intento: nuevo_id,
            base,
            actor: a(),
            en: t(),
        },
    ]);
    v
}

/// Whether `actual` stands for `destino`: a legacy-refined target may
/// leave `pr`/`head` unknown (`None`), which any carried value satisfies.
fn alcanza(actual: &Estado, destino: &Estado) -> bool {
    match (actual, destino) {
        (
            Estado::PrAbierta {
                pr: pr_a,
                head: head_a,
            },
            Estado::PrAbierta {
                pr: pr_d,
                head: head_d,
            },
        ) => (pr_d.is_none() || pr_d == pr_a) && (head_d.is_none() || head_d == head_a),
        (Estado::Approved { head: head_a }, Estado::Approved { head: head_d }) => {
            head_d.is_none() || head_d == head_a
        }
        _ => actual == destino,
    }
}

fn clave(probe: &Pedido) -> String {
    format!(
        "{:?}|{}|{:?}",
        probe.estado(),
        probe.intentos().len(),
        probe.pr()
    )
}

/// The shortest typed walk from `vigente` (or genesis `Alta`) to `destino`.
/// Empty when already there (a payload-only receipt update).
pub(crate) fn eventos_hasta(
    vigente: Option<&Pedido>,
    id: &PedidoId,
    datos: &Value,
    destino: &Estado,
    origen: &str,
    actor: &Actor,
    en: &Instante,
) -> Result<Vec<Evento>, Error> {
    let inicio = match vigente {
        Some(p) => p.clone(),
        None => {
            let ticket = nuevo(origen, texto_o(datos, "ticket", id.as_str()), Ticket::nuevo)?;
            Pedido::nuevo(
                id.clone(),
                ticket,
                texto_o(datos, "branch", "importada").to_string(),
            )
        }
    };
    if vigente.is_some() && alcanza(inicio.estado(), destino) {
        return Ok(vec![]);
    }
    let desde = inicio.estado().nombre().to_string();
    let ctx = contexto(datos, origen)?;
    let mut cola: VecDeque<(Pedido, Vec<Evento>)> = VecDeque::new();
    let mut vistos: HashSet<String> = HashSet::new();
    cola.push_back((inicio.clone(), vec![]));
    vistos.insert(clave(&inicio));
    while let Some((probe, camino)) = cola.pop_front() {
        if camino.len() >= MAX_DEPTH {
            continue;
        }
        for evento in candidates(&probe, &ctx, id, actor, en) {
            let Ok(paso) = transicion::aplicar(&probe, &evento) else {
                continue;
            };
            let siguiente = paso.nuevo_pedido().clone();
            let mut nuevo_camino = camino.clone();
            nuevo_camino.push(evento);
            if alcanza(siguiente.estado(), destino) {
                return Ok(nuevo_camino);
            }
            if vistos.insert(clave(&siguiente)) {
                cola.push_back((siguiente, nuevo_camino));
            }
        }
    }
    Err(fallo(
        origen,
        format!(
            "the table does not lead from {desde} to {}",
            destino.nombre()
        ),
    ))
}
