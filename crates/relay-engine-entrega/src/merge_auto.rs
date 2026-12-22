//! The one automatic merge point. `revisar ok`, `registrar-pr` and the
//! signature record their fact and wake the drainer; its sweep
//! ([`encolar_listas`]) runs [`merge_si_cumple`] over the registered
//! `pr_head`. Without requests, head or a met policy it does nothing.

use crate::merge_encolar::{encolar_merge, Encargo, Salida};
use relay_core::json::texto_lleno;
use relay_core::texto::corto;
use relay_core::GitHub;
use relay_engine::merge_previo::Previo;
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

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
    match proyecto_de_lanzamientos(&lanzamientos) {
        Ok(project) => Ok((project, lanzamientos)),
        Err(proyectos) => Err(NoEncolado::ProyectoAmbiguo { pr, proyectos }),
    }
}

/// The one project the launches name, or how many they name. Two spellings
/// of one directory (a checkout reached through a symlink) are the same
/// project; the first recorded spelling answers, so it never changes with
/// a later launch.
pub(crate) fn proyecto_de_lanzamientos(lanzamientos: &[Value]) -> Result<PathBuf, usize> {
    let mut distintos: Vec<&Path> = Vec::new();
    for nombre in lanzamientos
        .iter()
        .filter_map(|e| texto_lleno(e, "project"))
        .map(Path::new)
    {
        // Text first: the whole history names one spelling, and resolving
        // every record would touch the disk once per launch.
        if !distintos
            .iter()
            .any(|d| *d == nombre || relay_core::fs::misma_ruta(d, nombre))
        {
            distintos.push(nombre);
        }
    }
    match distintos[..] {
        [unico] => Ok(unico.to_path_buf()),
        _ => Err(distintos.len()),
    }
}

/// The verdict: the outcome when there is something to merge, else the
/// exact motive why nothing queued.
pub fn merge_si_cumple(a: &Auto) -> Result<Veredicto, String> {
    merge_si_cumple_con(a, None, None, None)
}

/// [`merge_si_cumple`] with what a manual `mergear` brings: an explicit
/// head, a lock authorization and the request it names. One decision for
/// both paths (the drainer and the CLI).
pub fn merge_si_cumple_con(
    a: &Auto,
    head: Option<&str>,
    candados_ok: Option<&str>,
    request_id: Option<&str>,
) -> Result<Veredicto, String> {
    let (pedidos, registrado) = match registrada(a.root, a.pr, None)? {
        Ok(par) => par,
        Err(m) => return Ok(Veredicto::NoProcede(m)),
    };
    let head = head.unwrap_or(&registrado);
    let (project, lanzamientos) = match proyecto_unico(a.root, a.pr) {
        Ok(par) => par,
        Err(m) => return Ok(Veredicto::NoProcede(m)),
    };
    let project = project.as_path();
    let gestion = a.root.parent().unwrap_or(a.root);
    // Non-empty: the `SinPedidos` return above covers the empty case.
    let primero = request_id.unwrap_or(&pedidos[0]);
    let datos = relay_engine_base::receipt_base::show(a.root, primero).unwrap_or(Value::Null);
    let lanzamiento = lanzamientos
        .iter()
        .rev()
        .find(|e| texto_lleno(e, "id") == Some(primero))
        .cloned()
        .unwrap_or(Value::Null);
    let ticket = texto_lleno(&lanzamiento, "ticket")
        .or_else(|| texto_lleno(&datos, "ticket"))
        .map(str::to_string);
    let pm = texto_lleno(&lanzamiento, "pm").map(str::to_string);
    let encargo = Encargo {
        previo: Previo {
            project,
            root: a.root,
            gestion,
            pr: a.pr,
            head: Some(head),
            candados_ok,
            merge_auto: true,
            git: a.git,
            forja: a.forja,
        },
        ticket: ticket.as_deref(),
        pm: pm.as_deref(),
        request_id: Some(primero),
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

/// Records a failed sweep over `pr` as a fact of each of its orders, with
/// the notice: the cursor may advance because the fact names the orders
/// again on the next sweep, which retries the PR. A write failure fails the
/// sweep (the cursor then stays put).
fn fallar(
    base: &mut rusqlite::Connection,
    root: &Path,
    pr: u64,
    head: Option<&str>,
    e: &str,
) -> Result<(), String> {
    eprintln!("merge auto: PR #{pr} se salta ({e})");
    let fecha = relay_engine_base::consumidor::ahora_iso();
    for pedido in recibos::pedidos_de_pr(root, pr) {
        relay_log::merge_auto::registrar(base, &pedido, pr, head, e, &fecha)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The file of the enqueue sweep's cursor and the last event it read.
fn enqueue_cursor(root: &Path) -> (PathBuf, i64) {
    let path = relay_engine_base::consumidor::ruta(root, "encolar", "cursor");
    let desde = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| t.trim().parse::<i64>().ok())
        .unwrap_or(0);
    (path, desde)
}

/// Whether an approval waits for [`encolar_listas`] to read it. Whoever
/// approves only records the fact; without a wake the approved PR would
/// wait for an unrelated gate to move the queue.
#[must_use]
pub fn approval_waits(root: &Path) -> bool {
    relay_log::connect_if_present(&relay_log::ruta_db(root)).is_some_and(|base| {
        relay_log::consultas::approved_since(&base, enqueue_cursor(root).1).unwrap_or(false)
    })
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
    let Some(mut base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return Ok(Vec::new());
    };
    let (cursor_path, desde) = enqueue_cursor(root);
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
    let mut hechos = Vec::new();
    for pr in prs {
        let head = match recibos::head_registrado(root, pr) {
            Ok(head) => head,
            // One corrupt row skips this PR with a notice, never the whole
            // sweep (the other PRs keep their turn).
            Err(e) => {
                fallar(&mut base, root, pr, None, &e)?;
                continue;
            }
        };
        let Some(head) = head else {
            continue;
        };
        if merge_vivo(&cola, pr, &head) {
            continue;
        }
        let veredicto = match merge_si_cumple(&Auto {
            root,
            pr,
            git,
            forja,
            relay,
        }) {
            Ok(v) => v,
            // The failure is recorded as a fact of the PR's orders: the
            // next sweep reads it and retries the PR instead of losing it
            // when the cursor advances. If the fact cannot be written the
            // sweep fails, so the cursor does not advance either.
            Err(e) => {
                fallar(&mut base, root, pr, Some(&head), &e)?;
                continue;
            }
        };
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
