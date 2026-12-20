//! Cadena de transiciones para la proyección importada (RUST-21).
//!
//! La tabla pura decide; si no alcanza el destino, la línea va al informe.
//! Módulo hermano de `importar` para cumplir el tope de 400 líneas por `.rs`.

use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{ApprovalSource, Evento};
use relay_core::ids::{ArbolId, IntentoId, PedidoId, SesionId, Ticket};
use relay_core::transicion;
use serde_json::Value;

use crate::importar::{
    actor_de, fallo, instante_de, nuevo, pr_de, sha_de, sha_fijo, texto_o, EPOCA,
};
use crate::Error;

pub(crate) fn cadena(
    id: &PedidoId,
    datos: &Value,
    destino_estado: &Estado,
    origen: &str,
) -> Result<Vec<Evento>, Error> {
    let actor = actor_de(datos)?;
    let en = instante_de(datos)?;
    let intento = nuevo(origen, texto_o(datos, "intento", "I-1"), IntentoId::nuevo)?;
    let base = sha_de(datos, &["base", "commit"]).map_or_else(sha_fijo, Ok)?;
    let rama = texto_o(datos, "branch", "importada").to_string();
    let head = sha_de(datos, &["pr_head", "commit", "base"]).unwrap_or_else(|| base.clone());
    let sesion = nuevo(
        origen,
        texto_o(datos, "session", "ses-importada"),
        SesionId::nuevo,
    )?;
    let arbol = nuevo(origen, base.as_str(), ArbolId::nuevo)?;
    let motivo = texto_o(datos, "motivo", "importado").to_string();
    let mut v = vec![Evento::Lanzado {
        pedido: id.clone(),
        intento: intento.clone(),
        base,
        rama,
        actor: actor.clone(),
        en: en.clone(),
    }];
    match destino_estado {
        Estado::Alta | Estado::Encolado => {}
        Estado::Detenido => v.push(Evento::Detenido {
            pedido: id.clone(),
            motivo,
            actor: actor.clone(),
            en: en.clone(),
        }),
        Estado::Caido => v.push(Evento::Caido {
            pedido: id.clone(),
            intento: intento.clone(),
            motivo,
            actor: actor.clone(),
            en: en.clone(),
            causa: None,
        }),
        Estado::Descartado => v.push(Evento::Descartado {
            pedido: id.clone(),
            motivo,
            actor: actor.clone(),
            en: en.clone(),
        }),
        Estado::Trabajando => v.push(Evento::Arrancado {
            pedido: id.clone(),
            intento,
            sesion,
            actor,
            en,
        }),
        Estado::Entregado
        | Estado::EnRevision
        | Estado::Devuelto
        | Estado::Escalated { .. }
        | Estado::PrAbierta { .. }
        | Estado::Approved { .. }
        | Estado::EnColaMerge
        | Estado::Mergeado
        | Estado::Cerrado => {
            v.push(Evento::Arrancado {
                pedido: id.clone(),
                intento: intento.clone(),
                sesion,
                actor: actor.clone(),
                en: en.clone(),
            });
            v.push(Evento::Entregado {
                pedido: id.clone(),
                intento,
                head: head.clone(),
                actor: actor.clone(),
                en: en.clone(),
            });
            if matches!(destino_estado, Estado::Entregado) {
                return Ok(v);
            }
            v.push(Evento::ARevision {
                pedido: id.clone(),
                arbol,
                actor: actor.clone(),
                en: en.clone(),
            });
            if matches!(destino_estado, Estado::EnRevision | Estado::Devuelto) {
                if matches!(destino_estado, Estado::Devuelto) {
                    v.push(Evento::Devuelto {
                        pedido: id.clone(),
                        motivo,
                        actor,
                        en,
                        cause: None,
                    });
                }
                return Ok(v);
            }
            let pr = pr_de(datos).ok_or_else(|| fallo(origen, "estado avanzado sin pr"))?;
            v.push(Evento::PrAbierta {
                pedido: id.clone(),
                pr,
                head: head.clone(),
                actor: actor.clone(),
                en: en.clone(),
            });
            if !matches!(destino_estado, Estado::PrAbierta { .. }) {
                // Rebuilt from receipt state, not from a recorded row: the
                // signer identity is unknown (the receipt session launched,
                // it did not necessarily sign), so it stays unrecorded.
                v.push(Evento::Approved {
                    pedido: id.clone(),
                    head: head.clone(),
                    source: ApprovalSource::de_firmante(false),
                    actor: actor.clone(),
                    en: en.clone(),
                    harness: None,
                    sesion: None,
                    nota: None,
                    sin_revisores: None,
                });
                if !matches!(destino_estado, Estado::Approved { .. }) {
                    v.push(Evento::EncoladaMerge {
                        pedido: id.clone(),
                        actor: actor.clone(),
                        en: en.clone(),
                    });
                    if matches!(destino_estado, Estado::Mergeado | Estado::Cerrado) {
                        v.push(Evento::Mergeada {
                            pedido: id.clone(),
                            actor: actor.clone(),
                            en: en.clone(),
                            nota: None,
                        });
                        if matches!(destino_estado, Estado::Cerrado) {
                            v.push(Evento::Cerrado {
                                pedido: id.clone(),
                                actor,
                                en,
                            });
                        }
                    }
                }
            }
        }
    }
    Ok(v)
}

/// Aplica la tabla en memoria y devuelve la proyección final.
pub(crate) fn proyectar(
    id: &PedidoId,
    datos: &Value,
    destino_estado: &Estado,
    origen: &str,
) -> Result<(Pedido, String), Error> {
    let ticket = nuevo(origen, texto_o(datos, "ticket", id.as_str()), Ticket::nuevo)?;
    let mut pedido = Pedido::nuevo(
        id.clone(),
        ticket,
        texto_o(datos, "branch", "importada").to_string(),
    );
    for evento in &cadena(id, datos, destino_estado, origen)? {
        pedido = transicion::aplicar(&pedido, evento)
            .map_err(|e| fallo(origen, e))?
            .nuevo_pedido()
            .clone();
    }
    if pedido.estado() != destino_estado {
        return Err(fallo(
            origen,
            format!("la tabla no alcanza {}", destino_estado.nombre()),
        ));
    }
    Ok((
        pedido,
        texto_o(datos, "fecha", texto_o(datos, "created", EPOCA)).to_string(),
    ))
}

pub(crate) fn campos(
    evento: &Evento,
    origen: &str,
) -> Result<(Option<String>, String, String, String), Error> {
    let valor = serde_json::to_value(evento).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    let cuerpo = valor
        .get(evento.nombre())
        .ok_or_else(|| fallo(origen, "evento sin cuerpo"))?;
    let campo = |clave: &str| {
        cuerpo
            .get(clave)
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let actor = campo("actor").ok_or_else(|| fallo(origen, "evento sin actor"))?;
    let en = campo("en").ok_or_else(|| fallo(origen, "evento sin instante"))?;
    let datos = serde_json::to_string(evento).map_err(|e| Error::Json {
        motivo: e.to_string(),
    })?;
    Ok((campo("intento"), datos, actor, en))
}
