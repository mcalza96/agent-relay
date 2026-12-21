//! `entregar --pedido <encolado> --commit <sha>` (RETRY-CON-DEV-VIVO): a
//! queued request has no launch record and no worktree yet, but the commit
//! already exists on a branch of the ticket (a stranded delivery, e.g. a
//! good commit whose relaunch sits in the queue with no worktree). When the
//! commit is on a branch of the same ticket and it contains the request's
//! base (or merges cleanly onto it), the launcher order leaves the queue —
//! no dev launches —, the receipt records the commit as its delivery, and
//! the normal entrega gate runs over it through `remate_entrega`.

#![forbid(unsafe_code)]

use relay_core::json::texto;
use relay_engine::delivery;
use relay_engine::delivery_check::{quick, reglas, Reglas};
use relay_git::arbol::{Git, GitCli};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Suffix of every queued-delivery refusal: there is no worktree to fix,
/// so each refusal names the `entregar` command that works once the branch
/// is in shape.
fn sufijo(id: &str, sha: &str) -> String {
    format!("corrige la rama del ticket y repite `entregar --pedido {id} --commit {sha}`")
}

/// Ticket of the queued `id`: the queue document, else the id prefix.
fn ticket_de(qe: &Value, id: &str) -> String {
    let t = qe.get("ticket").and_then(Value::as_str).unwrap_or("");
    relay_engine::launch_check::ticket_of(id, Some(t).filter(|t| !t.is_empty()))
}

/// Newest base recorded for `ticket`: the queued request's own, else the
/// newest launch entry of the ticket, else its newest receipt. `None` when
/// nothing names a base.
fn base_del_pedido(
    qe: &Value,
    registros: &[Value],
    recibos: &[(String, Value)],
    ticket: &str,
) -> Option<String> {
    let propia = qe.get("base").and_then(Value::as_str).unwrap_or("");
    if !propia.is_empty() {
        return Some(propia.to_string());
    }
    if let Some(b) = registros
        .iter()
        .rev()
        .filter(|e| texto(e, "ticket") == ticket)
        .filter_map(|e| {
            let b = texto(e, "base");
            (!b.is_empty()).then(|| b.to_string())
        })
        .next()
    {
        return Some(b);
    }
    recibos
        .iter()
        .rev()
        .filter(|(_, d)| {
            d.get("ticket").and_then(Value::as_str) == Some(ticket)
                || relay_engine::launch_check::ticket_of(
                    d.get("id").and_then(Value::as_str).unwrap_or(""),
                    None,
                ) == ticket
        })
        .filter_map(|(_, d)| {
            let b = d.get("base").and_then(Value::as_str).unwrap_or("");
            (!b.is_empty()).then(|| b.to_string())
        })
        .next()
}

/// `branch` → `(ticket, pedido)` over launch entries and receipt documents.
fn ramas(registros: &[Value], recibos: &[(String, Value)]) -> BTreeMap<String, (String, String)> {
    let mut mapa = BTreeMap::new();
    for e in registros {
        let (rama, ticket, pid) = (texto(e, "branch"), texto(e, "ticket"), texto(e, "id"));
        if !rama.is_empty() && !ticket.is_empty() && !pid.is_empty() {
            mapa.insert(rama.to_string(), (ticket.to_string(), pid.to_string()));
        }
    }
    for (pid, d) in recibos {
        let rama = d.get("branch").and_then(Value::as_str).unwrap_or("");
        let ticket = d
            .get("ticket")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| relay_engine::launch_check::ticket_of(pid, None));
        if !rama.is_empty() && !ticket.is_empty() {
            mapa.insert(rama.to_string(), (ticket, pid.clone()));
        }
    }
    mapa
}

/// The delivery itself over a queued request: every check the worktree
/// lane cannot run (no worktree, no HEAD), then the normal gate tail.
pub(crate) fn entregar_encolado(
    root: &Path,
    id: &str,
    commit: &str,
    regate: Option<&str>,
    revisar: bool,
) -> Result<Value, String> {
    let git = GitCli;
    // A launch record means a dev owns the request: only the worktree lane
    // delivers it, and it already refused above.
    if relay_log::launches_at(root)
        .iter()
        .any(|e| texto(e, "id") == id)
    {
        return Err("[regla:pedido-vivo] pedido sin worktree administrado verificable: el pedido tiene lanzamiento; entrega desde su worktree".to_string());
    }
    let qe = relay_log::queue_entry_at(root, id)
        .filter(|e| e.suffix == ".json")
        .ok_or_else(|| {
            format!(
                "[regla:pedido-encolado] el pedido {id} no está encolado sin worktree; `entregar --pedido <encolado> --commit <sha>` solo entrega pedidos encolados"
            )
        })?;
    let recibo = relay_log::receipt_at(root, id).unwrap_or(Value::Null);
    let estado = recibo.get("status").and_then(Value::as_str).unwrap_or("");
    if !matches!(
        relay_log::consultas::normalizar(estado),
        "encolado" | "pending"
    ) {
        return Err(format!(
            "[regla:pedido-encolado] el pedido {id} está en «{estado}», no encolado; `entregar --pedido <encolado> --commit <sha>` solo entrega pedidos encolados"
        ));
    }
    let ticket = ticket_de(&qe.data, id);
    let project = PathBuf::from(texto(&qe.data, "project"));
    if project.as_os_str().is_empty() {
        return Err(format!(
            "[regla:pedido-encolado] el pedido {id} no registra proyecto; no se puede resolver el commit"
        ));
    }
    let sha = delivery::resolve(&git, &project, commit)?;
    let base_conexion = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let recibos: Vec<(String, Value)> = relay_log::mostrar_todos(base_conexion.as_ref(), root)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let registros = relay_log::launches_at(root);
    let mapa = ramas(&registros, &recibos);
    let contiene = git
        .correr(
            &project,
            &["branch", "--contains", &sha, "--format=%(refname:short)"],
        )
        .map_err(|e| e.to_string())?;
    let en_ramas: Vec<&str> = contiene
        .lines()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .collect();
    let corto: String = sha.chars().take(12).collect();
    let mut propias: Vec<&str> = en_ramas
        .iter()
        .copied()
        .filter(|b| mapa.get(*b).is_some_and(|(t, _)| t == &ticket))
        .collect();
    propias.sort();
    let Some(rama) = propias.first().copied() else {
        if let Some((otro, pid)) = en_ramas.iter().find_map(|b| {
            mapa.get(*b)
                .filter(|(t, _)| t != &ticket)
                .map(|(t, p)| (t.clone(), p.clone()))
        }) {
            return Err(format!(
                "[regla:ticket-rama] el commit {corto} es del ticket {otro}, no de {ticket}; entrégalo sobre su propio pedido con `entregar --pedido {pid} --commit {sha}`"
            ));
        }
        let ramas_txt = if en_ramas.is_empty() {
            "ninguna".to_string()
        } else {
            en_ramas.join(", ")
        };
        return Err(format!(
            "[regla:ticket-rama] el commit {corto} no está en una rama del ticket {ticket} (ramas con el commit: {ramas_txt}); publícalo en una rama del pedido y {}",
            sufijo(id, &sha)
        ));
    };
    let Some(base) = base_del_pedido(&qe.data, &registros, &recibos, &ticket) else {
        return Err(format!(
            "[regla:base-encolada] el pedido {id} no registra base y el ticket {ticket} no deja intentos previos con base; lanza primero y {}",
            sufijo(id, &sha)
        ));
    };
    // REWORK-BASE-MAIN: a rebase onto main is legitimate on this lane
    // too, like on the worktree lane; a clean merge onto the base still
    // delivers without a rebase.
    let base_ok = delivery::base_holds(&git, &project, &base, &sha);
    let fusiona = relay_git::arbol::arbol_fusion(&git, &project, &base, &sha).is_ok();
    if !base_ok && !fusiona {
        return Err(format!(
            "[regla:base-encolada] el commit {corto} no desciende de la base del pedido ni fusiona limpio sobre ella; actualiza la rama y {}",
            sufijo(id, &sha)
        ));
    }
    // RETRY-TRAE-DEVOLUCION: delivering the same HEAD a devolución
    // returned before is refused, like the worktree lane.
    if let Some(rechazo) =
        relay_engine_base::lanzador::devolucion::rechazo_sha(root, &ticket, id, &sha)
    {
        return Err(rechazo);
    }
    // ENTREGAR-UNA-VEZ: un veredicto por commit, igual que el carril con
    // worktree: un `--revisar` verde previo sobre el mismo árbol salta las
    // reglas y va directo a encolar.
    let tree = relay_engine_servicio::delivery_veredicto::arbol(&git, &project, &sha)
        .map_err(|e| format!("[regla:veredicto] no se pudo leer el árbol del commit ({e})"))?;
    let veredicto = !revisar && relay_engine_servicio::delivery_veredicto::vigente(root, id, &tree);
    // Cheap checks first (ENTREGA-SIN-REPETIR-SUITE): rules before any test.
    let reglas = if veredicto {
        Reglas::Pasa { avisos: Vec::new() }
    } else {
        reglas(&project, &base, &sha, Some(&project))?
    };
    match &reglas {
        Reglas::Pasa { avisos } => {
            for aviso in avisos {
                println!("{aviso}");
            }
        }
        Reglas::Expiro { tope_s, .. } => {
            return Err(format!(
                "[regla:gate-reglas] entrega no verificada: reglas excedieron el tope de {tope_s} s bajo carga; repite `entregar --pedido {id} --commit {sha}`"
            ));
        }
        Reglas::Rechazo { motivo, .. } => {
            let salida = "corrige en este worktree, haz commit y vuelve a entregar";
            let motivo = if motivo.contains(salida) {
                motivo.replacen(salida, "corrige la rama del ticket y", 1)
            } else {
                format!("{motivo}. {}", sufijo(id, &sha))
            };
            return Err(motivo);
        }
    }
    if !veredicto {
        let rapidas = quick(&project, &project)?;
        if !rapidas.ok {
            let detalle = rapidas.output.trim();
            let fase = rapidas.phase.as_deref().unwrap_or("?");
            if rapidas.timeout {
                return Err(format!(
                    "[regla:fase-rapida] entrega no verificada: fase rápida excedió el tope ({fase}); repite `entregar --pedido {id} --commit {sha}`"
                ));
            }
            return Err(format!(
                "[regla:fase-rapida] entrega rechazada: fase rápida en rojo ({fase}):\n{detalle}. {}",
                sufijo(id, &sha)
            ));
        }
    }
    let mut sintetica = qe.data.clone();
    if let Some(objeto) = sintetica.as_object_mut() {
        objeto.insert("base".to_string(), Value::String(base));
        // The delivery comes from this ticket branch: the receipt and the
        // seeded launch history record it, like a launched attempt would.
        objeto.insert("branch".to_string(), Value::String(rama.to_string()));
    }
    if let Some(nota) =
        crate::dev_worktree_entregar_pasos::verificar_mapas(&project, &sintetica, &sha)?
    {
        println!("mapas: {nota}");
    }
    if revisar {
        relay_engine_servicio::delivery_veredicto::guardar(root, id, &tree, &sha)?;
        return Ok(serde_json::json!({"id": id, "sha": sha, "status": "listo-para-entregar"}));
    }
    let ruta_cola = qe.path.clone();
    crate::dev_worktree_entregar_pasos::remate_entrega(
        root,
        id,
        &sintetica,
        &sha,
        regate,
        &|puerta| {
            crate::dev_worktree_entregar_pasos::registrar_entrega(
                root,
                id,
                &sintetica,
                &sha,
                puerta,
                crate::dev_worktree_entregar_pasos::Retiro::Encolado {
                    ruta_cola: ruta_cola.clone(),
                },
            )
        },
    )
}
