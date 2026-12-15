//! Devoluciones previas de un ticket para el relanzamiento
//! (RETRY-TRAE-DEVOLUCION): quién devolvió, causa, fecha, motivo literal y
//! SHA devuelto. El dato sale del recibo del pedido previo (la revisión
//! `devuelve` que `revisar … devuelve` deja); cuando el recibo no trae un
//! campo, se completa desde el último evento `Devuelto` del pedido. La más
//! reciente primero (por `created`, desempate por id).

use relay_core::json::texto;
use serde_json::Value;
use std::path::Path;

/// Una devolución encadenada del mismo ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Devolucion {
    pub pedido: String,
    pub por: String,
    pub causa: String,
    pub fecha: String,
    pub motivo: String,
    pub sha: String,
}

/// Último evento `Devuelto` de `pid`: (actor, fecha, motivo).
fn evento_devuelto(root: &Path, pid: &str) -> Option<(String, String, String)> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root))?;
    let (actor, ts, datos): (String, String, String) = base
        .prepare(
            "SELECT actor, ts, datos FROM eventos \
             WHERE pedido = ?1 AND tipo = 'Devuelto' ORDER BY id DESC LIMIT 1",
        )
        .ok()?
        .query_row([pid], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))
        .ok()?;
    let cuerpo: Value = serde_json::from_str(&datos).ok()?;
    let cuerpo = cuerpo.get("Devuelto")?;
    let motivo = cuerpo
        .get("motivo")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let actor_datos = cuerpo
        .get("actor")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let fecha_datos = cuerpo
        .get("en")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some((
        if actor_datos.is_empty() {
            actor
        } else {
            actor_datos
        },
        if fecha_datos.is_empty() {
            ts
        } else {
            fecha_datos
        },
        motivo,
    ))
}

/// Pedidos del `ticket` que ya llegaron a `Mergeada` o `Cerrado`: lo ya
/// integrado no vuelve a aparecer, así que marcan el corte de vigencia.
/// Lee el `status` del recibo (`mergeado`/`closed`) y, cuando la base de
/// eventos existe, los tipos `Mergeada`/`Cerrado` (un merge forjado puede
/// constar en eventos sin que el recibo diga `mergeado`).
fn corte_integrado(root: &Path, ticket: &str) -> Option<(String, String)> {
    let mut corte: Option<(String, String)> = None;
    let mut mejor = |creado: &str, id: &str| {
        let clave = (creado.to_string(), id.to_string());
        if corte.as_ref().is_none_or(|c| clave > *c) {
            corte = Some(clave);
        }
    };
    let todos = crate::receipt_base::todos(root);
    for (id, doc) in &todos {
        if doc.get("ticket").and_then(Value::as_str) != Some(ticket) {
            continue;
        }
        if matches!(
            doc.get("status").and_then(Value::as_str),
            Some("mergeado" | "cerrado" | "closed")
        ) {
            mejor(texto(doc, "created"), id);
        }
    }
    if let Some(base) = crate::receipt_base::base(root) {
        let mut consulta = base
            .prepare(
                "SELECT DISTINCT pedido FROM eventos \
                 WHERE ticket = ?1 AND tipo IN ('Mergeada', 'Cerrado')",
            )
            .ok()?;
        let pedidos: Vec<String> = consulta
            .query_map([ticket], |f| f.get(0))
            .ok()?
            .filter_map(|r| r.ok())
            .collect();
        for pid in pedidos {
            match todos.get(&pid) {
                Some(doc) => mejor(texto(doc, "created"), &pid),
                None => mejor("", &pid),
            }
        }
    }
    corte
}

/// Devoluciones del `ticket`, de la más reciente a la más antigua, sin el
/// pedido `excluir` (el que se lanza). Vacío sin ticket o sin `devuelve`.
/// Solo las vigentes: posteriores al último pedido del ticket que llegó a
/// `Mergeada` o `Cerrado` (LANZAR-TRAE-DEVOLUCION: un lanzamiento nuevo
/// también trae la devolución, y lo ya integrado no vuelve a aparecer).
#[must_use]
pub fn previas(root: &Path, ticket: &str, excluir: Option<&str>) -> Vec<Devolucion> {
    if ticket.is_empty() {
        return Vec::new();
    }
    let mut salida: Vec<(String, String, Devolucion)> = Vec::new();
    let corte = corte_integrado(root, ticket);
    for (id, doc) in crate::receipt_base::todos(root) {
        if excluir == Some(id.as_str()) {
            continue;
        }
        if doc.get("ticket").and_then(Value::as_str) != Some(ticket) {
            continue;
        }
        let creado = texto(&doc, "created").to_string();
        if let Some((ref corte_creado, ref corte_id)) = corte {
            if (creado.clone(), id.clone()) <= (corte_creado.clone(), corte_id.clone()) {
                continue;
            }
        }
        let revision = match doc.get("revision") {
            Some(r) if r.get("veredicto").and_then(Value::as_str) == Some("devuelve") => r,
            _ => continue,
        };
        let mut por = texto(revision, "por").to_string();
        let mut fecha = texto(revision, "fecha").to_string();
        let mut motivo = texto(revision, "motivo").to_string();
        if motivo.is_empty() {
            motivo = texto(&doc, "motivo").to_string();
        }
        if por.is_empty() || fecha.is_empty() || motivo.is_empty() {
            if let Some((actor, ts, motivo_evento)) = evento_devuelto(root, &id) {
                if por.is_empty() {
                    por = actor;
                }
                if fecha.is_empty() {
                    fecha = ts;
                }
                if motivo.is_empty() {
                    motivo = motivo_evento;
                }
            }
        }
        let sha = texto(revision, "commit");
        let sha = if sha.is_empty() {
            texto(&doc, "commit")
        } else {
            sha
        }
        .to_string();
        let causa_rev = texto(revision, "causa");
        let causa = if causa_rev.is_empty() {
            texto(&doc, "causa")
        } else {
            causa_rev
        }
        .to_string();
        salida.push((
            creado,
            id.clone(),
            Devolucion {
                pedido: doc
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string(),
                por,
                causa,
                fecha,
                motivo,
                sha,
            },
        ));
    }
    salida.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    salida.into_iter().map(|(_, _, d)| d).collect()
}

/// Rechazo de `entregar` cuando `sha` es el SHA devuelto de una devolución
/// previa del ticket: nombra el pedido devuelto. `None` si entrega puede
/// seguir.
#[must_use]
pub fn rechazo_sha(root: &Path, ticket: &str, excluir: &str, sha: &str) -> Option<String> {
    if sha.is_empty() {
        return None;
    }
    previas(root, ticket, Some(excluir))
        .into_iter()
        .find(|d| d.sha == sha)
        .map(|d| {
            let causa = if d.causa.is_empty() {
                "sin causa".to_string()
            } else {
                d.causa
            };
            format!(
                "[regla:sha-devuelto] entrega rechazada: {sha} es el SHA devuelto del pedido {} \
                 (lo devolvió {} el {}, causa {}). Entrega un HEAD nuevo con `--commit $(git rev-parse HEAD)`, no el devuelto.",
                d.pedido, d.por, d.fecha, causa
            )
        })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn sin_ticket_no_hay_previas() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(previas(dir.path(), "", None).is_empty());
        assert!(rechazo_sha(dir.path(), "", "x", "abc").is_none());
    }
}
