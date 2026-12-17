#![forbid(unsafe_code)]
//! Terminal states of the merge queue (I4 by construction).
//!
//! Split from [`cola`](crate::cola): enqueue and claim live there, the
//! terminal half (finish, wait, withdraw, relocate, verdict, invariant)
//! lives here. Both stay under 400 lines (RUST-42).

use serde_json::Value;

use crate::cola::{
    veredicto_de, Entrada, VerdictoFila, REEMPLAZADO, SIN_VEREDICTO, TOPE_ESPERA_TESTS, VIVOS,
};

/// What `terminar_con_firma` did with the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Termino {
    /// Index of the finished (or waiting) row.
    pub indice: usize,
    /// Index of the row queued again when the signature had already
    /// landed (`None` when the row waits or dies).
    pub reencolada: Option<usize>,
}

/// Mark the terminal state; I4: a reason-less merge waits instead of dying.
pub fn terminar(
    pedidos: &mut Vec<Entrada>,
    id: &str,
    estado: &str,
    detalle: Option<String>,
    inicio_ts: f64,
) -> Option<usize> {
    terminar_con_firma(pedidos, id, estado, detalle, inicio_ts, None).map(|t| t.indice)
}

/// Like [`terminar`], but a merge red for lack of signature never waits
/// when its signature already landed: `firma_ahora` (`(ahora_ts,
/// ahora_iso)`, the same signature rows `firmar::exigir` reads) requeues
/// the row at once instead of leaving it in `espera: firma`, where no
/// later signature would ever wake it (M-93380: the signature arrived
/// mid-run, `aprobar` saw the row alive and did nothing). The finished
/// row keeps its red as history (marked, so a later signature never
/// requeues it twice); the retry is a new queued row, like
/// `reencolar_por_firma`. `None` keeps the old wait.
pub fn terminar_con_firma(
    pedidos: &mut Vec<Entrada>,
    id: &str,
    estado: &str,
    detalle: Option<String>,
    inicio_ts: f64,
    firma_ahora: Option<(f64, &str)>,
) -> Option<Termino> {
    let i = pedidos.iter().position(|p| p.id == id)?;
    if pedidos[i].estado == REEMPLAZADO {
        return Some(Termino {
            indice: i,
            reencolada: None,
        });
    }
    let (mut estado, mut detalle) = (estado.to_string(), detalle);
    if let Some((v_estado, v_detalle)) = veredicto_de(&pedidos[i], inicio_ts) {
        estado = v_estado;
        detalle = Some(v_detalle);
    } else if estado == "error" && detalle.as_deref().unwrap_or("").contains(SIN_VEREDICTO) {
        estado = "interrumpido".to_string();
    }
    if pedidos[i].estado == "espera" && estado == "rojo" {
        // ROJO-ATRIBUIDO: the alarm already attributed this red to main and
        // put the row on hold; the worker's own "rojo" must not undo it.
        if let Some(d) = detalle {
            pedidos[i]
                .resto
                .insert("detalle".to_string(), Value::String(d));
        }
        return Some(Termino {
            indice: i,
            reencolada: None,
        });
    }
    if pedidos[i].tipo == "merge"
        && es_terminal(&estado)
        && detalle.as_deref().unwrap_or("").is_empty()
        && !tiene_motivo(&pedidos[i])
    {
        // I4 by construction: a merge never dies silently.
        return esperar(pedidos, id, "", vec!["sin-veredicto".to_string()]).map(|indice| Termino {
            indice,
            reencolada: None,
        });
    }
    // FIRMA-REENCOLA-MERGE: a merge red for lack of signature is not
    // definitive: the row waits for the signature on this head, keeping
    // the recipe as its detail; `aprobar` requeues it when it lands.
    if pedidos[i].tipo == "merge"
        && estado == "rojo"
        && detalle.as_deref().is_some_and(crate::cola::falta_firma)
    {
        // M-93416: a signature retry failing again for the signature waits
        // even when its signature is on record. `hay_firma` is looser than
        // `firmar::exigir` (verified session, pending roles), so requeueing
        // on the same recorded rows would loop red → requeue → red
        // forever; only a new signature (`reencolar_por_firma`) wakes it.
        let firma_ahora = firma_ahora.filter(|_| {
            let id = pedidos[i].id.clone();
            !crate::cola_reintento::es_reintento_firma(pedidos, &id)
        });
        if let Some((ahora_ts, ahora_iso)) = firma_ahora {
            let fuente = pedidos[i].id.clone();
            let seq = pedidos.iter().map(|p| p.seq).max().unwrap_or(0) + 1;
            let nuevo = crate::cola_reintento::clonar_para_firma(
                &pedidos[i],
                seq,
                &fuente,
                ahora_ts,
                ahora_iso,
            );
            let nuevo_id = nuevo.id.clone();
            pedidos[i].estado = "rojo".to_string();
            if let Some(d) = detalle {
                pedidos[i]
                    .resto
                    .insert("detalle".to_string(), Value::String(d));
            } else {
                pedidos[i].resto.remove("detalle");
            }
            pedidos[i].resto.insert(
                crate::cola::REENCOLADO_FIRMA.to_string(),
                Value::String(nuevo_id),
            );
            pedidos.push(nuevo);
            return Some(Termino {
                indice: i,
                reencolada: Some(pedidos.len() - 1),
            });
        }
        pedidos[i].estado = "espera".to_string();
        pedidos[i].espera_main_sha = None;
        pedidos[i].espera_tests.clear();
        pedidos[i].resto.insert(
            "espera".to_string(),
            Value::String(crate::cola::ESPERA_FIRMA.to_string()),
        );
        pedidos[i].resto.insert(
            "motivo".to_string(),
            Value::String(crate::cola::MOTIVO_ESPERA_FIRMA.to_string()),
        );
        if let Some(d) = detalle {
            pedidos[i]
                .resto
                .insert("detalle".to_string(), Value::String(d));
        } else {
            pedidos[i].resto.remove("detalle");
        }
        return Some(Termino {
            indice: i,
            reencolada: None,
        });
    }
    pedidos[i].estado = estado;
    if let Some(d) = detalle {
        pedidos[i]
            .resto
            .insert("detalle".to_string(), Value::String(d));
    } else {
        pedidos[i].resto.remove("detalle");
    }
    Some(Termino {
        indice: i,
        reencolada: None,
    })
}

fn es_terminal(estado: &str) -> bool {
    !VIVOS.contains(&estado) && estado != "espera"
}

fn tiene_motivo(p: &Entrada) -> bool {
    p.resto.get("motivo").is_some_and(|v| match v {
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    })
}

/// ROJO-ATRIBUIDO: the merge in red for main waits; it is not returned.
pub fn esperar(
    pedidos: &mut [Entrada],
    id: &str,
    main_sha: &str,
    tests: Vec<String>,
) -> Option<usize> {
    let i = pedidos.iter().position(|p| p.id == id)?;
    pedidos[i].estado = "espera".to_string();
    pedidos[i].espera_main_sha = if main_sha.is_empty() {
        None
    } else {
        Some(main_sha.to_string())
    };
    pedidos[i].espera_tests = tests.into_iter().take(TOPE_ESPERA_TESTS).collect();
    Some(i)
}

/// Merge rows still waiting on a PR that is no longer open: merged or closed
/// outside the queue (by hand, from the web). `abierta(project, pr)` answers
/// `Some(false)` for such a PR and `None` when it cannot tell; doubt keeps
/// the row. Returns the ids to take out (DROP-MERGED-PRS).
#[must_use]
pub fn sin_pr_abierta(
    pedidos: &[Entrada],
    abierta: &dyn Fn(&str, u64) -> Option<bool>,
) -> Vec<String> {
    pedidos
        .iter()
        .filter(|p| {
            p.tipo == "merge" && matches!(p.estado.as_str(), "encolado" | "corriendo" | "espera")
        })
        .filter(|p| {
            let proyecto = p.resto.get("project").and_then(Value::as_str).unwrap_or("");
            match p.pr {
                Some(pr) if !proyecto.is_empty() => abierta(proyecto, pr) == Some(false),
                _ => false,
            }
        })
        .map(|p| p.id.clone())
        .collect()
}

/// Take the live rows of the request out of the queue (`descartar` hook).
#[allow(clippy::ptr_arg)] // needs `Vec::retain`: the queue owns the rows.
pub fn retirar(pedidos: &mut Vec<Entrada>, root: Option<&str>, request_id: &str) -> Vec<String> {
    let ids: Vec<String> = pedidos
        .iter()
        .filter(|p| {
            VIVOS.contains(&p.estado.as_str())
                && p.resto.get("root").and_then(Value::as_str) == root
                && (p.resto.get("request_id").and_then(Value::as_str) == Some(request_id)
                    || p.resto
                        .get("origen")
                        .and_then(|o| o.get("request_id"))
                        .and_then(Value::as_str)
                        == Some(request_id))
        })
        .map(|p| p.id.clone())
        .collect();
    pedidos.retain(|p| !ids.contains(&p.id));
    ids
}

/// Relocate by fusion: new head and base, back to the line, no rejection.
pub fn reubicar(
    pedidos: &mut [Entrada],
    id: &str,
    nuevo_head: &str,
    nueva_base: &str,
) -> Option<usize> {
    let i = pedidos.iter().position(|p| p.id == id)?;
    if pedidos[i].tipo != "merge" {
        return None;
    }
    pedidos[i].head = Some(nuevo_head.to_string());
    pedidos[i]
        .resto
        .insert("head".to_string(), Value::String(nuevo_head.to_string()));
    pedidos[i]
        .resto
        .insert("base".to_string(), Value::String(nueva_base.to_string()));
    pedidos[i].estado = "encolado".to_string();
    pedidos[i].veredicto = None;
    Some(i)
}

/// Harvest: an `interrumpido` row with a registered book verdict for its exact
/// tree takes the verdict, like a late `terminar` from the book (the verdict
/// rules over the stale detail). A spent retry never hides it: the book is
/// the only key, retry bookkeeping is not consulted. Returns `(id, estado)`.
pub fn cosechar(pedidos: &mut [Entrada], libro: &[Value]) -> Vec<(String, String)> {
    let mut hechos = Vec::new();
    for p in pedidos.iter_mut() {
        // A merge is done when its fusion reaches main, not when a suite on
        // its head went green: the book only knows the suite (and by SHA it
        // finds the delivery gate of the dev commit), so a merge whose
        // worker died goes to the retry instead of closing `ok` unmerged.
        if p.estado != "interrumpido" || p.tipo == "merge" {
            continue;
        }
        let Some((estado, detalle)) = crate::cola_linea::cosecha_veredicto(libro, p) else {
            continue;
        };
        p.estado = estado.clone();
        // Like `terminar` from Python `_terminar`: the verdict detail always
        // lands, even empty (an `ok` clears the stale `sin-resultados` text).
        p.resto
            .insert("detalle".to_string(), Value::String(detalle));
        hechos.push((p.id.clone(), estado));
    }
    hechos
}

/// The child of THIS run leaves its verdict on the row (REGISTRO-MINIMO).
pub fn anotar_veredicto(
    pedidos: &mut [Entrada],
    id: &str,
    estado: &str,
    detalle: &str,
    ts: f64,
) -> Option<usize> {
    let i = pedidos.iter().position(|p| p.id == id)?;
    pedidos[i].veredicto = Some(VerdictoFila {
        estado: estado.to_string(),
        detalle: detalle.to_string(),
        ts,
    });
    Some(i)
}

/// I4: every merge entry has a run in course, a turn in line or a wait
/// with reason; terminal merges always carry detail or motive.
#[must_use]
pub fn invariante_i4(pedidos: &[Entrada]) -> bool {
    pedidos.iter().all(|p| {
        if p.tipo != "merge" {
            return true;
        }
        match p.estado.as_str() {
            "corriendo" | "encolado" => true,
            "espera" => {
                p.espera_main_sha.as_deref().is_some_and(|s| !s.is_empty()) || tiene_motivo(p)
            }
            _ => {
                p.resto
                    .get("detalle")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                    || tiene_motivo(p)
            }
        }
    })
}
