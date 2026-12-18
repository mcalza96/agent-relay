//! The one automatic merge point. `revisar ok`, `registrar-pr` and the
//! signature record their fact and wake the drainer; its sweep
//! ([`encolar_listas`]) runs [`merge_si_cumple`] over the registered
//! `pr_head`. Without requests, head or a met policy it does nothing.

use crate::firma_nativa::{self, Juicio};
use crate::merge_encolar::{candados_ok_vigente, encolar_merge, Encargo, Salida};
use crate::merge_previo::Previo;
use relay_core::json::texto_lleno;
use relay_core::texto::corto;
use relay_core::GitHub;
use relay_gate::cola_reintento::{reencolar_por_firma, FirmaFila};
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The request's line: the receipt rules, the single launch record fills
/// the gap; `None` without one (never an error).
#[must_use]
pub fn linea_del_pedido(root: &Path, request_id: &str) -> Option<String> {
    let s = |v: &Value| {
        v.get("linea")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
    };
    if let Some(l) = crate::receipt_base::show(root, request_id).and_then(|d| s(&d)) {
        return Some(l);
    }
    let hallados: Vec<Value> = relay_log::launches_at(root)
        .into_iter()
        .filter(|e| e.get("id").and_then(Value::as_str) == Some(request_id))
        .collect();
    match hallados.as_slice() {
        [uno] => s(uno),
        _ => None,
    }
}

/// The line every request of the PR shares, when they all name the same
/// one; `None` when any has none or they differ. The manual and the
/// automatic merge both read the PR's line here.
#[must_use]
pub fn linea_comun(root: &Path, pedidos: &[String]) -> Option<String> {
    let lineas: BTreeSet<Option<String>> =
        pedidos.iter().map(|i| linea_del_pedido(root, i)).collect();
    match lineas.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(l)] => Some(l.clone()),
        _ => None,
    }
}

/// What the automatic merge reads.
pub struct Auto<'a> {
    pub root: &'a Path,
    pub pr: u64,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

/// Outcome, as Python's `estado`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    Encolado(String),
    Rechazado(String),
    /// `merge-pendiente` with the notice of what is missing.
    Pendiente(String),
}

/// Why the automatic merge did not queue: every former silent `None` of
/// [`merge_si_cumple`] carries one (an enum, never free text per branch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoEncolado {
    /// The PR has requests but none fixed a head (`pr_head` missing).
    SinPr { pr: u64 },
    /// The signed sha is not the registered head.
    ShaDistinto {
        pr: u64,
        firmado: String,
        registrado: String,
    },
    /// The PR has no requests at all.
    SinPedidos { pr: u64 },
    /// The mailbox log points to zero or several projects.
    ProyectoAmbiguo { pr: u64, proyectos: usize },
}

impl NoEncolado {
    /// Stable codes for the `no-encolado` envelope (scripts match these,
    /// never the human `motivo`).
    pub const SIN_PR: &'static str = "sin-pr-registrada";
    pub const SHA_DISTINTO: &'static str = "sha-distinto-del-head";
    pub const SIN_PEDIDOS: &'static str = "pr-sin-pedidos";
    pub const PROYECTO_AMBIGUO: &'static str = "proyecto-ambiguo";

    /// Stable machine code of this motive.
    #[must_use]
    pub fn codigo(&self) -> &'static str {
        match self {
            NoEncolado::SinPr { .. } => Self::SIN_PR,
            NoEncolado::ShaDistinto { .. } => Self::SHA_DISTINTO,
            NoEncolado::SinPedidos { .. } => Self::SIN_PEDIDOS,
            NoEncolado::ProyectoAmbiguo { .. } => Self::PROYECTO_AMBIGUO,
        }
    }

    /// Human motive for the `no-encolado` envelope.
    #[must_use]
    pub fn motivo(&self) -> String {
        match self {
            NoEncolado::SinPr { pr } => {
                format!("la PR #{pr} no tiene head registrado; no se encola")
            }
            NoEncolado::ShaDistinto {
                pr,
                firmado,
                registrado,
            } => format!(
                "el sha {} no es el head registrado {} de la PR #{pr}; no se encola",
                corto(firmado),
                corto(registrado)
            ),
            NoEncolado::SinPedidos { pr } => {
                format!("la PR #{pr} no tiene pedidos; no se encola")
            }
            NoEncolado::ProyectoAmbiguo { proyectos, .. } => {
                format!("el buzón no apunta a un único proyecto ({proyectos}); no se encola")
            }
        }
    }

    /// Exact action that unblocks the queue (`sha` is the signed head when
    /// the caller knows it, else a placeholder).
    #[must_use]
    pub fn accion(&self, root: &Path, sha: Option<&str>) -> String {
        let sha = sha.unwrap_or("<sha>");
        let root = root.display();
        match self {
            NoEncolado::SinPr { pr } | NoEncolado::SinPedidos { pr } => {
                format!(
                    "relay dev_worktree registrar-pr {root} --pedido <id> --pr {pr} --sha {sha}"
                )
            }
            NoEncolado::ShaDistinto { pr, registrado, .. } => {
                format!("relay dev_worktree aprobar {root} --pr {pr} --sha {registrado}")
            }
            NoEncolado::ProyectoAmbiguo { pr, .. } => format!(
                "deja un solo project en el registro y repite: \
                 relay dev_worktree aprobar {root} --pr {pr} --sha {sha}"
            ),
        }
    }
}

/// What the automatic merge decided: it queues (`Procede`) or it says
/// exactly why not (`NoProcede`, never a bare `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Veredicto {
    Procede(Resultado),
    NoProcede(NoEncolado),
}

/// The cheap, immediate part of the decision: the PR has requests, one
/// registered head, and the signer's sha (if any) is that head. Commands
/// answer it at once; the drainer's sweep repeats it inside
/// [`merge_si_cumple`]. `Ok(Ok((requests, head)))` when it holds.
pub fn registrada(
    root: &Path,
    pr: u64,
    sha: Option<&str>,
) -> Result<Result<(Vec<String>, String), NoEncolado>, String> {
    let pedidos = recibos::pedidos_de_pr(root, pr);
    if pedidos.is_empty() {
        return Ok(Err(NoEncolado::SinPedidos { pr }));
    }
    let Some(head) = recibos::head_registrado(root, pr)? else {
        return Ok(Err(NoEncolado::SinPr { pr }));
    };
    if let Some(s) = sha.filter(|s| *s != head) {
        return Ok(Err(NoEncolado::ShaDistinto {
            pr,
            firmado: s.to_string(),
            registrado: head,
        }));
    }
    Ok(Ok((pedidos, head)))
}

/// The single project of the mailbox log and its launch records, or why the
/// sweep cannot decide.
fn proyecto_unico(root: &Path, pr: u64) -> Result<(PathBuf, Vec<Value>), NoEncolado> {
    let lanzamientos: Vec<Value> = relay_log::launches_at(root)
        .into_iter()
        .filter(|e| texto_lleno(e, "project").is_some())
        .collect();
    let proyectos: BTreeSet<&str> = lanzamientos
        .iter()
        .filter_map(|e| texto_lleno(e, "project"))
        .collect();
    let n_proyectos = proyectos.len();
    let [project] = proyectos.into_iter().collect::<Vec<_>>()[..] else {
        return Err(NoEncolado::ProyectoAmbiguo {
            pr,
            proyectos: n_proyectos,
        });
    };
    Ok((PathBuf::from(project), lanzamientos))
}

/// The verdict: the outcome when there is something to merge, else the
/// exact motive why nothing queued.
pub fn merge_si_cumple(a: &Auto) -> Result<Veredicto, String> {
    let (pedidos, head) = match registrada(a.root, a.pr, None)? {
        Ok(par) => par,
        Err(m) => return Ok(Veredicto::NoProcede(m)),
    };
    let (project, lanzamientos) = match proyecto_unico(a.root, a.pr) {
        Ok(par) => par,
        Err(m) => return Ok(Veredicto::NoProcede(m)),
    };
    let project = project.as_path();
    let gestion = a.root.parent().unwrap_or(a.root);
    // Non-empty: the `SinPedidos` return above covers the empty case.
    let primero = &pedidos[0];
    let datos = crate::receipt_base::show(a.root, primero).unwrap_or(Value::Null);
    let lanzamiento = lanzamientos
        .iter()
        .rev()
        .find(|e| texto_lleno(e, "id") == Some(primero.as_str()))
        .cloned()
        .unwrap_or(Value::Null);
    let ticket = texto_lleno(&lanzamiento, "ticket")
        .or_else(|| texto_lleno(&datos, "ticket"))
        .map(str::to_string);
    let pm = texto_lleno(&lanzamiento, "pm").map(str::to_string);
    let linea = linea_comun(a.root, &pedidos);
    let encargo = Encargo {
        previo: Previo {
            project,
            root: a.root,
            gestion,
            pr: a.pr,
            head: Some(&head),
            candados_ok: None,
            merge_auto: true,
            linea: linea.as_deref(),
            git: a.git,
            forja: a.forja,
        },
        ticket: ticket.as_deref(),
        pm: pm.as_deref(),
        request_id: if linea.is_some() {
            None
        } else {
            Some(primero.as_str())
        },
        sin_rojo: None,
        relay: a.relay,
    };
    Ok(Veredicto::Procede(match encolar_merge(&encargo)? {
        Salida::Encolado(id) => Resultado::Encolado(id),
        Salida::Rechazado(m) => Resultado::Rechazado(m),
        Salida::Pendiente(m) => Resultado::Pendiente(m),
    }))
}

/// Live queue states: a PR with one of these rows at its head is already
/// decided and must not be queued again (a new enqueue replaces the owner).
const VIVAS: [&str; 3] = ["encolado", "corriendo", "espera"];

/// The queue holds a live merge row for `head` of PR `pr`: the merge is
/// already decided and in flight, whatever an older gate row of the same
/// head said. The drainer and the quiet-PR rule both ask this one question.
#[must_use]
pub fn merge_vivo(cola: &[relay_gate::cola::Entrada], pr: u64, head: &str) -> bool {
    cola.iter().any(|f| {
        f.pr == Some(pr) && f.head.as_deref() == Some(head) && VIVAS.contains(&f.estado.as_str())
    })
}

/// `head` has a merge row a signature may move: a wait, a red, or a live row
/// (a run seals its locks at its start); which one is [`reencolar_por_firma`]'s call.
fn fila_para_firma(cola: &[relay_gate::cola::Entrada], pr: u64, head: &str) -> bool {
    cola.iter().any(|f| {
        f.tipo == "merge"
            && f.pr == Some(pr)
            && relay_gate::cola::head_de(f) == Some(head)
            && (f.estado == "rojo" || VIVAS.contains(&f.estado.as_str()))
    })
}

/// Refreshes `candados_ok` on queue row `id` from the seal stamped on the
/// PR's receipts (CANDADOS-OK-A-COLA): a row queued before the signature
/// carries no motive, and the chain would refuse it for candados despite
/// the seal over this exact head. Same reader and head key as
/// `encolar_merge`; no stamp in force leaves the row untouched.
fn refrescar_candados_en_fila(
    root: &Path,
    gestion: &Path,
    pr: u64,
    sha: &str,
    id: &str,
) -> Result<(), String> {
    let Some(motivo) = candados_ok_vigente(root, pr, None, Some(sha))? else {
        return Ok(());
    };
    relay_gate::cola_io::con_bloqueo(gestion, || {
        let mut filas = relay_gate::cola_io::leer(gestion)?;
        for fila in filas.iter_mut().filter(|f| f.id == id) {
            fila.resto.insert("candados_ok".into(), json!(motivo));
        }
        relay_gate::cola_io::escribir(gestion, &filas)
    })
    .map_err(|e| e.to_string())
}

/// A merge row of `head` waiting for the signature (or red for lack of it)
/// goes back to the queue once the policy holds (FLUJO-FIRMA-AL-DRENADOR):
/// the drainer decides it, never `aprobar`. Returns the new row id when one
/// was queued; a row for another motive stays untouched.
fn reencolar_por_firma_en_barrido(
    root: &Path,
    gestion: &Path,
    pr: u64,
    head: &str,
    git: &dyn Git,
    ahora_ts: f64,
    fecha: &str,
) -> Result<Option<String>, String> {
    let Ok((project, _)) = proyecto_unico(root, pr) else {
        return Ok(None);
    };
    let juicio = Juicio {
        project: &project,
        root,
        gestion,
        pr,
        sha: head,
        ui: None,
        git,
    };
    if firma_nativa::juzgar(&juicio).is_err() {
        return Ok(None);
    }
    let (id, nueva) =
        match reencolar_por_firma(gestion, pr, head, ahora_ts, fecha).map_err(|e| e.to_string())? {
            FirmaFila::Reencolada(id) => (id, true),
            FirmaFila::Viva(id) => (id, false),
            FirmaFila::RojaOtra(_) | FirmaFila::Nada => return Ok(None),
        };
    refrescar_candados_en_fila(root, gestion, pr, head, &id)?;
    Ok(nueva.then_some(id))
}

/// The drainer's single enqueue decision (FLUJO-COLA-AL-MOTOR).
///
/// Every PR whose request got a new event since the stored cursor goes
/// through [`merge_si_cumple`] once, unless the queue already holds a live
/// row for its registered head. `revisar`, `aprobar` and `registrar-pr`
/// only record their fact and wake the drainer; the verdict is decided
/// here. The cursor lives in `<root>/.consumidores/encolar.cursor`; without
/// an event DB there is nothing to read and nothing is queued.
pub fn encolar_listas(
    root: &Path,
    git: &dyn Git,
    forja: &dyn GitHub,
    relay: &Path,
) -> Result<Vec<(u64, Veredicto)>, String> {
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return Ok(Vec::new());
    };
    let cursor_path = crate::consumidor::ruta(root, "encolar", "cursor");
    let desde = std::fs::read_to_string(&cursor_path)
        .ok()
        .and_then(|t| t.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let (hasta, pedidos) =
        relay_log::consultas::pedidos_desde(&base, desde).map_err(|e| e.to_string())?;
    if pedidos.is_empty() {
        let _ = std::fs::write(&cursor_path, hasta.to_string());
        return Ok(Vec::new());
    }
    let recibos_vivos = relay_log::receipts_at(root);
    let prs: BTreeSet<u64> = pedidos
        .iter()
        .filter_map(|id| recibos_vivos.get(id))
        .filter(|d| texto_lleno(d, "status") == Some("delivered"))
        .filter_map(|d| d.get("pr").and_then(Value::as_u64))
        .collect();
    let gestion = root.parent().unwrap_or(root);
    let cola = relay_gate::cola_io::leer(gestion).map_err(|e| e.to_string())?;
    let ahora_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let fecha = relay_gate::delivery::iso_utc(ahora_ts as u64);
    let mut hechos = Vec::new();
    for pr in prs {
        let Some(head) = recibos::head_registrado(root, pr)? else {
            continue;
        };
        // A wait or red for lack of the signature goes back to the queue
        // once the policy holds; the row itself says whether it was for it.
        if fila_para_firma(&cola, pr, &head) {
            if let Some(id) =
                reencolar_por_firma_en_barrido(root, gestion, pr, &head, git, ahora_ts, &fecha)?
            {
                hechos.push((pr, Veredicto::Procede(Resultado::Encolado(id))));
                continue;
            }
        }
        if merge_vivo(&cola, pr, &head) {
            continue;
        }
        let veredicto = merge_si_cumple(&Auto {
            root,
            pr,
            git,
            forja,
            relay,
        })?;
        hechos.push((pr, veredicto));
    }
    std::fs::write(&cursor_path, hasta.to_string()).map_err(|e| e.to_string())?;
    Ok(hechos)
}

/// One line per verdict for the drainer log.
#[must_use]
pub fn describir(v: &Veredicto) -> String {
    match v {
        Veredicto::Procede(Resultado::Encolado(id)) => format!("encolado {id}"),
        Veredicto::Procede(Resultado::Rechazado(m)) => format!("rechazado: {m}"),
        Veredicto::Procede(Resultado::Pendiente(a)) => format!("pendiente: {a}"),
        Veredicto::NoProcede(m) => format!("no encola: {m:?}"),
    }
}
