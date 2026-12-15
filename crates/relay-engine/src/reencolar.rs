//! MERGE-REENCOLAR-MISMO-HEAD: vuelta de `Devuelto` a `EnColaMerge` sobre
//! el mismo head, por el camino existente (`mergear --pr N`, o el
//! `revisar ok` del PM de nuevo que auto-mergea).
//!
//! La tabla pura abre la puerta (`Devuelto` + `EncoladaMerge`); este
//! módulo exige el cuándo, fail-closed y con el motivo en el mensaje:
//! - el pedido está `Devuelto`;
//! - el head es el firmado (`Firmada` lo cubre);
//! - el gate de entrega sobre ese head está verde;
//! - la vuelta vino del gate de merge, no de una revisión: el último
//!   veredicto del pedido es un `GateTerminado` en rojo sobre ese head
//!   (`revisar devuelve` sigue sin vía de vuelta);
//! - el rojo es ajeno a la PR: solo falla en tests fuera de la selección
//!   que el gate de entrega ya computó sobre ese head (la identidad es la
//!   del propio gate, nunca el nombre del test); un rojo sin resultados
//!   (JUnit ausente: la corrida no llegó a juzgar ningún test) no culpa a
//!   nadie y se reencola dentro del mismo tope;
//! - el actor es el PM del pedido o el PO (cuando hay identidad);
//! - tope: máximo dos reencolados por head; al tercer rojo no hay vuelta.
//!
//! El motor no relanza dev ante ese rojo: el aviso al PM pide reencolar,
//! y este dictamen es la única vía de vuelta (un `Reintentado` sigue
//! naciendo solo de una acción explícita).

use std::path::Path;

/// Reencolados por head antes de cerrar la vía: al tercer rojo el pedido
/// vuelve como hoy, para que un rojo real no quede escondido.
pub const TOPE_REENCOLADOS: u64 = 2;

/// Lo que el dictamen lee.
pub struct Criterio<'a> {
    pub root: &'a Path,
    pub gestion: &'a Path,
    pub pedido: &'a str,
    pub pr: u64,
    pub head: &'a str,
    pub pm: Option<&'a str>,
    /// `AGENT_RELAY_BUZON` del invocador, si lo trae.
    pub actor: Option<&'a str>,
}

fn corto(s: &str) -> String {
    s.chars().take(12).collect::<String>()
}

/// Detalle de la última fila de merge en rojo de la PR sobre `head`:
/// ahí quedó el veredicto del gate (`tests fallidos: …`). `None` sin
/// fila roja: fail-closed, sin reencolado.
fn detalle_rojo(gestion: &Path, pr: u64, head: &str) -> Option<String> {
    let filas = relay_gate::cola_io::leer(gestion).ok()?;
    filas.into_iter().rev().find_map(|f| {
        if f.tipo != "merge" || f.pr != Some(pr) {
            return None;
        }
        let fila_head = f.head.as_deref().filter(|h| !h.is_empty())?;
        if fila_head != head {
            return None;
        }
        let veredicto = f.veredicto.as_ref()?;
        if veredicto.estado != "rojo" && veredicto.estado != "rojo-base" {
            return None;
        }
        (!veredicto.detalle.is_empty()).then(|| veredicto.detalle.clone())
    })
}
/// Rojo sin resultados: el gate no llegó a juzgar ningún test (JUnit
/// ausente, inválido o vacío). No hay fallo que atribuir; si la PR rompe
/// el build, el tope de reencolados la devuelve como hoy.
fn sin_resultados(detalle: &str) -> bool {
    let d = detalle.trim_start();
    d.starts_with(relay_gate::delivery::NO_RESULTS_FULL)
        || d.starts_with(relay_gate::delivery::NO_RESULTS)
}

/// Fila del gate de entrega verde sobre `head` con la selección que
/// corrió: la que el gate ya computó (`tests` de la fila `entrega`).
/// `None` sin entrega verde sobre el head: fail-closed.
fn entrega_verde(gestion: &Path, head: &str) -> Option<Vec<String>> {
    relay_gate::reencolable::seleccion_entrega_verde(&relay_log::gate::rows_for(gestion), head)
}

/// El dictamen: `Ok` reencola el mismo head, `Err` dice por qué no (el
/// llamador lo vuelve `Rechazado`: sin cola, sin aviso nuevo de merge).
pub fn dictamen(c: &Criterio) -> Result<(), String> {
    let ruta = relay_log::ruta_db(c.root);
    let base = relay_log::conectar(&ruta).map_err(|e| e.to_string())?;
    // El último veredicto manda: un `GateTerminado` en rojo sobre el head
    // es la vuelta del gate de merge; un `Devuelto` posterior es una
    // revisión y sigue sin vía de vuelta.
    match relay_log::ultimo_gate_terminado(&base, c.pedido).map_err(|e| e.to_string())? {
        Some((head, false)) if head == c.head => {}
        Some((head, false)) => {
            return Err(format!(
                "el último rojo de merge fue sobre otro head ({}); reencola solo el head rojo {}",
                corto(&head),
                corto(c.head),
            ));
        }
        _ => {
            return Err(format!(
                "{}: la devolución no vino del gate de merge (revisar devuelve no reencola); corrige y relanza",
                c.pedido,
            ));
        }
    }
    if !relay_log::firmada_cubre(&base, c.pedido, c.head).map_err(|e| e.to_string())? {
        return Err(format!(
            "{}: el head {} no es el firmado del pedido; sin firma no hay reencolado",
            c.pedido,
            corto(c.head),
        ));
    }
    let seleccion = entrega_verde(c.gestion, c.head).ok_or_else(|| {
        format!(
            "{}: sin gate de entrega verde sobre {}; reencola solo un head firmado y verde en entrega",
            c.pedido,
            corto(c.head),
        )
    })?;
    let detalle = detalle_rojo(c.gestion, c.pr, c.head).unwrap_or_default();
    let fallos = relay_gate::atribucion::tests_del_detalle(&detalle);
    let sin_resultados = sin_resultados(&detalle);
    if fallos.is_empty() && !sin_resultados {
        return Err(format!(
            "{}: la fila roja no nombra tests fallidos; sin detalle no hay reencolado",
            c.pedido,
        ));
    }
    if !sin_resultados && !relay_gate::reencolable::solo_ajenos(&seleccion, true, &fallos) {
        return Err(format!(
            "{}: el rojo toca tests de la PR ({}); el pedido vuelve como hoy, sin reencolado",
            c.pedido,
            fallos.first().map_or("sin detalle", String::as_str),
        ));
    }
    let rojos = relay_log::rojos_merge(&base, c.pedido, c.head).map_err(|e| e.to_string())?;
    if rojos > TOPE_REENCOLADOS {
        return Err(format!(
            "{}: tercer rojo sobre {} (tope de {} reencolados); el pedido vuelve como hoy",
            c.pedido,
            corto(c.head),
            TOPE_REENCOLADOS,
        ));
    }
    if let Some(actor) = c.actor.map(str::trim).filter(|a| !a.is_empty()) {
        let po = crate::avisos_real::buzon_de_rol(c.root, "po").unwrap_or_default();
        let es_pm = c.pm.is_some_and(|pm| pm == actor);
        if !es_pm && actor != po {
            return Err(format!(
                "{actor} no puede reencolar {}: solo el PM del pedido o el PO",
                c.pedido,
            ));
        }
    }
    Ok(())
}
