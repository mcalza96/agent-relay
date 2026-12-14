//! The one automatic merge point (RUST-66 B): ports
//! `approvals.merge_si_cumple` and `state.linea_del_pedido`. `revisar ok`,
//! `registrar-pr` and the signature that completes the policy all merge
//! over the same sha: the registered `pr_head`. Without requests, head or a
//! met policy it does nothing.

use crate::firma_nativa::{self, Juicio};
use crate::merge_encolar::{encolar_merge, Encargo, Salida};
use crate::merge_previo::Previo;
use crate::proyeccion::recibos::leer_registro;
use relay_core::GitHub;
use relay_git::arbol::Git;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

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
    let hallados: Vec<Value> = leer_registro(root)
        .into_iter()
        .filter(|e| e.get("id").and_then(Value::as_str) == Some(request_id))
        .collect();
    match hallados.as_slice() {
        [uno] => s(uno),
        _ => None,
    }
}

/// What the automatic merge reads.
pub struct Auto<'a> {
    pub root: &'a Path,
    pub pr: u64,
    /// A signer's sha: another sha than the registered head is dropped.
    pub sha: Option<&'a str>,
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
/// `RojaOtra` is built by `aprobar`, not by [`merge_si_cumple`]: it shares
/// the same envelope so the signed row always says why nothing queued.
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
    /// The queue holds a red row for another cause: the signature moves
    /// nothing. Built by `aprobar` from the row's own `detalle`.
    RojaOtra {
        pr: u64,
        fila: String,
        detalle: String,
    },
}

impl NoEncolado {
    /// Stable codes for the `no-encolado` envelope (scripts match these,
    /// never the human `motivo`).
    pub const SIN_PR: &'static str = "sin-pr-registrada";
    pub const SHA_DISTINTO: &'static str = "sha-distinto-del-head";
    pub const SIN_PEDIDOS: &'static str = "pr-sin-pedidos";
    pub const PROYECTO_AMBIGUO: &'static str = "proyecto-ambiguo";
    pub const ROJA_OTRA: &'static str = "roja-otra";

    /// Stable machine code of this motive.
    #[must_use]
    pub fn codigo(&self) -> &'static str {
        match self {
            NoEncolado::SinPr { .. } => Self::SIN_PR,
            NoEncolado::ShaDistinto { .. } => Self::SHA_DISTINTO,
            NoEncolado::SinPedidos { .. } => Self::SIN_PEDIDOS,
            NoEncolado::ProyectoAmbiguo { .. } => Self::PROYECTO_AMBIGUO,
            NoEncolado::RojaOtra { .. } => Self::ROJA_OTRA,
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
            NoEncolado::RojaOtra { fila, detalle, .. } => {
                if detalle.trim().is_empty() {
                    format!("la fila {fila} está en rojo por otro motivo; la firma no la mueve")
                } else {
                    detalle.clone()
                }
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
            NoEncolado::RojaOtra { pr, fila, .. } => format!(
                "corrige el rojo de la fila {fila} y repite: \
                 relay dev_worktree aprobar {root} --pr {pr} --sha {sha}"
            ),
        }
    }

    /// Both faces of "no hay PR registrada": nothing queued for this PR, so
    /// the caller must exit non-zero (the signature itself stays saved).
    #[must_use]
    pub fn es_sin_registro(&self) -> bool {
        matches!(
            self,
            NoEncolado::SinPr { .. } | NoEncolado::SinPedidos { .. }
        )
    }
}

/// What the automatic merge decided: it queues (`Procede`) or it says
/// exactly why not (`NoProcede`, never a bare `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Veredicto {
    Procede(Resultado),
    NoProcede(NoEncolado),
}

fn corto(s: &str) -> &str {
    s.get(..12).unwrap_or(s)
}

fn texto<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The verdict: the outcome when there is something to merge, else the
/// exact motive why nothing queued.
pub fn merge_si_cumple(a: &Auto) -> Result<Veredicto, String> {
    let pedidos = crate::receipt_base::pedidos_de_pr(a.root, a.pr);
    if pedidos.is_empty() {
        return Ok(Veredicto::NoProcede(NoEncolado::SinPedidos { pr: a.pr }));
    }
    let head = match crate::receipt_base::head_registrado(a.root, a.pr)? {
        Some(head) => head,
        None => return Ok(Veredicto::NoProcede(NoEncolado::SinPr { pr: a.pr })),
    };
    if a.sha.is_some_and(|s| s != head) {
        return Ok(Veredicto::NoProcede(NoEncolado::ShaDistinto {
            pr: a.pr,
            firmado: a.sha.unwrap_or_default().to_string(),
            registrado: head.clone(),
        }));
    }
    let lanzamientos: Vec<Value> = leer_registro(a.root)
        .into_iter()
        .filter(|e| texto(e, "project").is_some())
        .collect();
    let proyectos: BTreeSet<&str> = lanzamientos
        .iter()
        .filter_map(|e| texto(e, "project"))
        .collect();
    let n_proyectos = proyectos.len();
    let [project] = proyectos.into_iter().collect::<Vec<_>>()[..] else {
        return Ok(Veredicto::NoProcede(NoEncolado::ProyectoAmbiguo {
            pr: a.pr,
            proyectos: n_proyectos,
        }));
    };
    let project = Path::new(project);
    let gestion = a.root.parent().unwrap_or(a.root);
    // Non-empty: the `SinPedidos` return above covers the empty case.
    let primero = &pedidos[0];
    let ui = firma_nativa::ui_de_pr(a.root, a.pr, a.git)? != Some(false);
    let juicio = Juicio {
        project,
        root: a.root,
        gestion,
        pr: a.pr,
        sha: &head,
        ui: Some(ui),
        git: a.git,
    };
    if firma_nativa::juzgar(&juicio).is_err() {
        let aviso = firma_nativa::motivo_pendiente(&juicio)
            .unwrap_or_else(|| "política sin cumplir".to_string());
        return Ok(Veredicto::Procede(Resultado::Pendiente(aviso)));
    }
    let datos = crate::receipt_base::show(a.root, primero).unwrap_or(Value::Null);
    let lanzamiento = lanzamientos
        .iter()
        .rev()
        .find(|e| texto(e, "id") == Some(primero.as_str()))
        .cloned()
        .unwrap_or(Value::Null);
    let ticket = texto(&lanzamiento, "ticket")
        .or_else(|| texto(&datos, "ticket"))
        .map(str::to_string);
    let pm = texto(&lanzamiento, "pm").map(str::to_string);
    let lineas: BTreeSet<Option<String>> = pedidos
        .iter()
        .map(|i| linea_del_pedido(a.root, i))
        .collect();
    let linea = match lineas.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(l)] => Some(l.clone()),
        _ => None,
    };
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
    }))
}
