//! `relay gate_cola ejecutar <gestion> <id>` (PY-CUT-R1A): one claimed queue
//! row, natively.
//!
//! Dispatch over the native callees: `entrega` runs `delivery::deliver` and
//! then records the delivery through the one registration both delivery
//! lanes share (`dev_worktree_entregar_pasos::registrar_entrega`);
//! `merge` runs the fusion chain
//! (`merge_cadena::fusionar`, the same chain `dev_worktree mergear` runs)
//! with the full suite as its gate, then `cerrar_tras_merge`. The
//! installed-skill advance runs after the row already closed, detached and
//! single-flight (`skill_al_dia::schedule_detached_advance`, best-effort:
//! a failure there never touches the confirmed merge). Notices go
//! through `relay-avisos::envio` (`linea_estado` text) and
//! `relay-request::alarmas`; the row lifecycle (claim, record, terminar,
//! retry, wake) reuses `relay-gate`. The child closes its own row, like the
//! Python worker this replaces (`scripts/gate/queue_exec.py`, deleted).
#![forbid(unsafe_code)]

use relay_gate::cola::{self, Entrada};
use relay_gate::{
    cola_estado, cola_io, cola_linea, cola_reintento, delivery,
    evidencia::{self, FilaJuez},
    tree::Disco,
};
use relay_git::arbol::{Git, GitCli};
use relay_git::fusion::{es_fallo_credenciales, traer_main, FETCH_SIN_CREDENCIALES};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const USO: &str = "uso: relay gate_cola ejecutar <gestion> <id>";

fn texto(fila: &Entrada, clave: &str) -> Option<String> {
    fila.resto
        .get(clave)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn primera(texto: &str) -> String {
    relay_core::texto::primera_linea(texto, "error")
}

/// A fetch failure as a queue outcome (GATE-FETCH-ESPERA): a
/// credentials/authentication failure is infrastructure with its motive
/// on the first attempt (`interrumpido`, never retried); a transient
/// failure goes back as `interrumpido` so the queue retries it with
/// backoff. The classification lives in `relay-git`, never here.
fn salida_fetch(detalle_crudo: &str) -> (String, String) {
    let primero = primera(detalle_crudo);
    if es_fallo_credenciales(detalle_crudo) {
        (
            "interrumpido".to_string(),
            format!("{FETCH_SIN_CREDENCIALES}: {primero}"),
        )
    } else {
        (
            "interrumpido".to_string(),
            format!("fetch transitorio, reintento con espera: {primero}"),
        )
    }
}

/// The two gates of the queue; production runs the native callees, tests
/// script the answers after consulting their fake forge and fake git.
pub(crate) trait Puertas {
    /// One claimed delivery row: `(estado, detalle)`.
    fn entrega(&self, gestion: &Path, fila: &Entrada) -> (String, String);
    /// One claimed merge row: `(estado, detalle)`.
    fn fusion(&self, gestion: &Path, fila: &Entrada) -> (String, String);
    /// Batch turn (MERGE-EN-LOTE): `Some` with the terminal member verdicts
    /// plus the leader's when this turn ran as a batch; `None` keeps the
    /// single path byte for byte. The caller closes every terminal row
    /// like a normal verdict.
    fn lote(&self, _gestion: &Path, _fila: &Entrada) -> Option<LoteEjecutado> {
        None
    }

    /// Post-merge skill advance (MERGE-CIERRA-ANTES-DE-SKILL): detached and
    /// single-flight, once the row already closed. Best-effort: a failure
    /// there never touches the confirmed merge. Tests inject a slow or
    /// recording advance here; production schedules the detached run.
    fn schedule_skill_advance(&self, _root: &Path) {}
}

/// A batch turn already decided per member (MERGE-EN-LOTE): the terminal
/// verdicts to record plus the leader's, for the caller to close.
pub(crate) struct LoteEjecutado {
    /// `(id, estado, detalle)` of every terminal member row.
    pub(crate) cierres: Vec<(String, String, String)>,
    /// The leader's own `(estado, detalle)`.
    pub(crate) lider: (String, String),
}

/// Production gates over the real git, forge, mailboxes and book.
pub(crate) struct Produccion {
    /// Skill checkout the gate trees run under.
    pub(crate) tool: PathBuf,
    /// Isolated home for the slot budget (tests): reaches the phases as
    /// `HOME` through the request, never the process environment.
    pub(crate) home: Option<PathBuf>,
    /// Free-disk measurement and floor of the delivery gate: the queue
    /// passes [`Disco::Maquina`]; unit tests inject, so no test reads the
    /// host disk (GATE-DISCO-AISLADO).
    pub(crate) disco: Disco,
}

fn proyecto_de(fila: &Entrada) -> PathBuf {
    PathBuf::from(cola_reintento::proyecto(fila))
}

fn raiz_de(fila: &Entrada) -> Option<PathBuf> {
    texto(fila, "root").map(PathBuf::from)
}

impl Puertas for Produccion {
    fn entrega(&self, gestion: &Path, fila: &Entrada) -> (String, String) {
        let sha = fila
            .sha
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| fila.head.clone())
            .unwrap_or_default();
        let req = delivery::Request {
            project: proyecto_de(fila),
            gestion: gestion.to_path_buf(),
            head: sha.clone(),
            ticket: fila.ticket.clone(),
            pr: fila.pr,
            gate_base: texto(fila, "gate_base"),
            class: fila.clase.clone().unwrap_or_else(|| "mejora".to_string()),
            wait_s: fila
                .resto
                .get("espera_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            sha_dev: texto(fila, "sha_dev"),
            home: self.home.clone(),
            disco: self.disco,
            ..delivery::Request::default()
        };
        let informe = match delivery::deliver(&req, &GitCli, &self.tool) {
            Ok(informe) => informe,
            Err(e) => return ("error".to_string(), primera(&e.to_string())),
        };
        match informe.outcome {
            delivery::Outcome::Ok => {
                if let Err(e) = registrar_entrega_de_cola(fila, &sha) {
                    return ("error".to_string(), primera(&e));
                }
                ("ok".to_string(), String::new())
            }
            delivery::Outcome::Red { detail, .. } => ("rojo".to_string(), primera(&detail)),
            delivery::Outcome::Timeout { detail } => ("interrumpido".to_string(), primera(&detail)),
            delivery::Outcome::NoResults { detail } => (
                "interrumpido".to_string(),
                format!("{}: {}", cola_reintento::SIN_RESULTADOS, primera(&detail)),
            ),
        }
    }

    fn fusion(&self, gestion: &Path, fila: &Entrada) -> (String, String) {
        let (root, pr, head) = match (
            raiz_de(fila),
            fila.pr,
            fila.head.clone().filter(|h| !h.is_empty()),
        ) {
            (Some(root), Some(pr), Some(head)) => (root, pr, head),
            _ => {
                return (
                    "error".to_string(),
                    "merge row without root, pr or head".to_string(),
                )
            }
        };
        let project = proyecto_de(fila);
        // COLA-UNA-PUERTA: a PR merged or closed outside the queue owes no
        // gate; running it would push an empty merge onto main. A merged PR
        // still owes its close, and this row is its queue turn: the same
        // close the push path runs, without a gate.
        if let Some(fuera) = fuera_de_la_cola(&project, pr) {
            return match fuera {
                Fuera::Mergeada(merge) => {
                    // A hand merge lives on the forge first: its commit may
                    // not exist in this repo yet, and the one close reads it
                    // in `origin/main`. Bring main over before closing.
                    if let Err(e) = traer_main(&GitCli, &project) {
                        return salida_fetch(&e.to_string());
                    }
                    match cerrar_merge(fila, &root, pr, &merge) {
                        Ok(detalle) => (
                            "ok".to_string(),
                            if detalle.is_empty() {
                                format!("F {merge} (PR #{pr} mergeada fuera de la cola)")
                            } else {
                                detalle
                            },
                        ),
                        Err(e) => ("error".to_string(), primera(&e)),
                    }
                }
                Fuera::Cerrada(detalle) => ("reemplazado".to_string(), detalle),
            };
        }
        let base = match texto(fila, "base").filter(|b| !b.is_empty()) {
            Some(base) => base,
            None => match traer_main(&GitCli, &project) {
                Ok(sha) => sha.as_str().to_string(),
                Err(e) => return salida_fetch(&e.to_string()),
            },
        };
        let mundo = MundoFusion {
            lugar: Lugar {
                project: project.clone(),
                gestion: gestion.to_path_buf(),
                root: root.clone(),
                tool: self.tool.clone(),
            },
            numero: pr,
            fila: fila.id.clone(),
            candados_ok: texto(fila, "candados_ok"),
            espera_s: fila
                .resto
                .get("espera_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
        };
        let vista = relay_git::fusion::VistaPr::default();
        let paso = relay_engine_merge::merge_cadena::Paso {
            project: &project,
            gestion,
            numero: pr,
            head: &head,
            vista: &vista,
        };
        let fusion = match relay_engine_merge::merge_cadena::fusionar(&GitCli, &paso, base, &mundo)
        {
            Ok(relay_engine_merge::merge_cadena::Fin::Empujado(f)) => f,
            Ok(relay_engine_merge::merge_cadena::Fin::Rojo(detalle)) => {
                let _ = veredicto_tipado(&root, pr, &head, false);
                return ("rojo".to_string(), primera(&detalle));
            }
            Ok(relay_engine_merge::merge_cadena::Fin::Tope(detalle)) => {
                return ("interrumpido".to_string(), primera(&detalle));
            }
            Ok(relay_engine_merge::merge_cadena::Fin::Conflicto(detalle)) => {
                // CONFLICTO-DEVUELVE: a text conflict with main is a merge
                // verdict too. Without it the order stayed `EnColaMerge`:
                // no signature, no re-registration and no requeue moved it
                // again (mcview #154/#156, 2026-12-16). Red returns it to
                // the PM, who rebases with `reubicar` and registers anew.
                let _ = veredicto_tipado(&root, pr, &head, false);
                return ("error".to_string(), primera(&detalle));
            }
            Err(e) if e.contains("durante el gate") || e.contains(" retirada: ") => {
                return ("reemplazado".to_string(), primera(&e));
            }
            // Fetch failures from inside the chain classify like the base
            // fetch above (GATE-FETCH-ESPERA); anything else keeps `error`.
            Err(e) if e.contains("fetch") && es_fallo_credenciales(&e) => {
                return salida_fetch(&e);
            }
            Err(e) if e.contains("fetch origin") => return salida_fetch(&e),
            Err(e) => return ("error".to_string(), primera(&e)),
        };
        // The cohort takes the verdict as an event; a legacy tree reports
        // zero takers and the red notice below still goes out once.
        let _ = veredicto_tipado(&root, pr, &head, true);
        match cerrar_merge(fila, &root, pr, &fusion) {
            Ok(detalle) => {
                // MERGE-CIERRA-ANTES-DE-SKILL: the merge is confirmed and
                // closed here; the skill advance runs after the row closes
                // (see `ejecutar_una`), never inside the lane.
                // I4: a merge never lands silently; the fusion names the run
                // when the close leaves no constancia of its own.
                if detalle.is_empty() {
                    ("ok".to_string(), format!("F {fusion}"))
                } else {
                    ("ok".to_string(), detalle)
                }
            }
            Err(e) => ("error".to_string(), primera(&e)),
        }
    }

    fn lote(&self, gestion: &Path, fila: &Entrada) -> Option<LoteEjecutado> {
        lote_turno(&self.tool, gestion, fila)
    }

    fn schedule_skill_advance(&self, root: &Path) {
        println!("{}", crate::skill_al_dia::schedule_detached_advance(root));
    }
}

/// Release a batch that never ran: mates back to `encolado` without the
/// batch marks (only rows this leader took); the leader keeps its claim
/// for the single path.
fn desmarcar_lote(gestion: &Path, lider: &str, ids: &[String]) {
    let _ = cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        for id in ids.iter().skip(1) {
            let Some(m) = filas.iter_mut().find(|p| &p.id == id) else {
                continue;
            };
            if m.resto.get("lote_de").and_then(Value::as_str) != Some(lider) {
                continue;
            }
            m.estado = "encolado".to_string();
            m.resto.remove("lote_de");
            m.resto.remove("lote");
            m.resto.remove("dueno");
        }
        if let Some(l) = filas.iter_mut().find(|p| p.id == lider) {
            l.resto.remove("lote");
        }
        cola_io::escribir(gestion, &filas)
    });
}

/// Back to the queue after a batch: `encolado` with the reason, keeping
/// the `lote` record; only rows this leader took.
fn devolver_a_la_cola(gestion: &Path, lider: &str, motivos: &[(String, String)]) {
    let _ = cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        for (id, motivo) in motivos {
            let Some(m) = filas.iter_mut().find(|p| &p.id == id) else {
                continue;
            };
            if m.resto.get("lote_de").and_then(Value::as_str) != Some(lider) {
                continue;
            }
            m.estado = "encolado".to_string();
            m.resto.remove("lote_de");
            m.resto.remove("dueno");
            m.resto.insert("motivo".into(), Value::from(motivo.clone()));
        }
        cola_io::escribir(gestion, &filas)
    });
}

/// The merge lane's batch turn (MERGE-EN-LOTE): with 2+ signed waiting
/// merge rows of the same project, one chain and one suite. `None` keeps
/// the single path byte for byte (batch of 1 included).
fn lote_turno(tool: &Path, gestion: &Path, fila: &Entrada) -> Option<LoteEjecutado> {
    use relay_engine_merge::merge_lote::{fusionar_lote, DestinoMiembro, Miembro, TOPE_LOTE};
    let root = raiz_de(fila)?;
    let pr = fila.pr?;
    let project = proyecto_de(fila);
    if fuera_de_la_cola(&project, pr).is_some() {
        return None;
    }
    let base = match texto(fila, "base").filter(|b| !b.is_empty()) {
        Some(base) => base,
        None => traer_main(&GitCli, &project).ok()?.as_str().to_string(),
    };
    let filas = cola_io::leer(gestion).ok()?;
    let firmada = |p: u64, h: &str| cola_io::hay_firma(gestion, p, h);
    let mut ids = cola::lote_candidatos(&filas, &fila.id, &firmada, TOPE_LOTE);
    if ids.len() < 2 {
        return None;
    }
    // A PR closed outside the queue never joins: its row keeps its turn.
    ids.retain(|id| {
        filas
            .iter()
            .find(|p| &p.id == id)
            .is_none_or(|p| p.pr.is_none_or(|n| fuera_de_la_cola(&project, n).is_none()))
    });
    if ids.len() < 2 {
        return None;
    }
    let prs: Vec<u64> = ids
        .iter()
        .filter_map(|id| filas.iter().find(|p| &p.id == id).and_then(|p| p.pr))
        .collect();
    if prs.len() != ids.len() {
        return None;
    }
    // Mark mates under the lock; the leader is already `corriendo`.
    let pid = std::process::id();
    let sellos: Vec<(String, u64, String, Option<String>)> = cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        let Some(l) = filas.iter().find(|p| p.id == fila.id) else {
            return Err(relay_gate::Error::Payload("pedido ausente".to_string()));
        };
        if l.estado != "corriendo" {
            return Err(relay_gate::Error::Payload(
                "el lider ya no corre".to_string(),
            ));
        }
        let mut sellos = Vec::new();
        for id in &ids {
            let Some(m) = filas.iter().find(|p| &p.id == id) else {
                return Err(relay_gate::Error::Payload("pedido ausente".to_string()));
            };
            if id == &fila.id {
                if m.estado != "corriendo" {
                    return Err(relay_gate::Error::Payload(
                        "el lider ya no corre".to_string(),
                    ));
                }
            } else if m.estado != "encolado" {
                return Err(relay_gate::Error::Payload("el lote se movió".to_string()));
            }
            let (Some(n), Some(h)) = (m.pr, relay_gate::cola::head_de(m).map(str::to_string))
            else {
                return Err(relay_gate::Error::Payload(
                    "merge sin pr o head".to_string(),
                ));
            };
            sellos.push((id.clone(), n, h, texto(m, "candados_ok")));
        }
        for id in ids.iter().skip(1) {
            let m = filas
                .iter_mut()
                .find(|p| &p.id == id)
                .ok_or_else(|| relay_gate::Error::Payload("pedido ausente".to_string()))?;
            m.estado = "corriendo".to_string();
            m.resto.insert("dueno".into(), json!(pid));
            m.resto
                .insert("lote_de".into(), Value::from(fila.id.clone()));
        }
        for id in &ids {
            if let Some(m) = filas.iter_mut().find(|p| &p.id == id) {
                m.resto.insert("lote".into(), json!(prs));
            }
        }
        cola_io::escribir(gestion, &filas)?;
        Ok(sellos)
    })
    .ok()?;
    let vistas: Vec<relay_git::fusion::VistaPr> =
        sellos.iter().map(|_| Default::default()).collect();
    let miembros: Vec<Miembro> = sellos
        .iter()
        .zip(vistas.iter())
        .map(|((id, numero, head, _), vista)| Miembro {
            fila: id,
            numero: *numero,
            head,
            vista,
        })
        .collect();
    let mundo = MundoLoteProd {
        lugar: Lugar {
            project: project.clone(),
            gestion: gestion.to_path_buf(),
            root: root.clone(),
            tool: tool.to_path_buf(),
        },
        sellos: sellos
            .iter()
            .map(|(id, n, _, c)| (id.clone(), *n, c.clone()))
            .collect(),
    };
    let salida = match fusionar_lote(&GitCli, &project, gestion, base, &miembros, &mundo) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("lote {}: {e}; sigue la vía simple", fila.id);
            desmarcar_lote(gestion, &fila.id, &ids);
            return None;
        }
    };
    // No terminal leader means nothing pushed: the single path owns it.
    if salida.miembros.len() != ids.len()
        || !matches!(
            salida.miembros[0],
            DestinoMiembro::Fusionado { .. } | DestinoMiembro::Rojo { .. }
        )
    {
        desmarcar_lote(gestion, &fila.id, &ids);
        return None;
    }
    if let Some(e) = &salida.error {
        eprintln!("lote {} parcial: {e}", fila.id);
    }
    let frescas = cola_io::leer(gestion).unwrap_or_default();
    let mut cierres = Vec::new();
    let mut devoluciones = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let (numero, cabeza) = (sellos[i].1, sellos[i].2.clone());
        match &salida.miembros[i] {
            DestinoMiembro::Fusionado { fusion } => {
                let _ = veredicto_tipado(&root, numero, &cabeza, true);
                let detalle = match frescas.iter().find(|p| &p.id == id) {
                    Some(fila_m) => match cerrar_merge(fila_m, &root, numero, fusion) {
                        Ok(d) if d.is_empty() => format!("F {fusion}"),
                        Ok(d) => d,
                        Err(e) => {
                            cierres.push((id.clone(), "error".to_string(), primera(&e)));
                            continue;
                        }
                    },
                    None => {
                        cierres.push((
                            id.clone(),
                            "error".to_string(),
                            "pedido ausente".to_string(),
                        ));
                        continue;
                    }
                };
                let detalle = match &salida.error {
                    Some(e) if i == 0 => format!("{detalle} [lote parcial: {e}]"),
                    _ => detalle,
                };
                cierres.push((id.clone(), "ok".to_string(), detalle));
            }
            DestinoMiembro::Rojo { detalle, .. } => {
                let _ = veredicto_tipado(&root, numero, &cabeza, false);
                cierres.push((id.clone(), "rojo".to_string(), detalle.clone()));
            }
            DestinoMiembro::EnCola => {
                devoluciones.push((id.clone(), "vuelve a la cola tras el lote rojo".to_string()));
            }
            DestinoMiembro::Conflicto { detalle } => {
                devoluciones.push((
                    id.clone(),
                    format!("fuera del lote por conflicto: {detalle}"),
                ));
            }
        }
    }
    devolver_a_la_cola(gestion, &fila.id, &devoluciones);
    let lider = cierres
        .iter()
        .find(|(id, _, _)| id == &fila.id)
        .map(|(_, e, d)| (e.clone(), d.clone()))
        .unwrap_or_else(|| ("error".to_string(), "lote sin lider".to_string()));
    Some(LoteEjecutado { cierres, lider })
}

/// What the forge says about a PR the queue row still holds.
#[derive(Debug, PartialEq, Eq)]
enum Fuera {
    /// Merged: the merge commit the one close takes.
    Mergeada(String),
    /// Closed without merge: nothing to gate, the reconciler discards it.
    Cerrada(String),
}

/// The row's state from one forge [`relay_git::github::pulls::Vista`]:
/// an open PR owes its gate (`None` here); a merged one owes its close.
fn clasificar_fuera(pr: u64, vista: &relay_git::github::pulls::Vista) -> Option<Fuera> {
    if vista.abierta {
        return None;
    }
    if !vista.mergeada {
        return Some(Fuera::Cerrada(format!(
            "PR #{pr} ya no está abierta (mergeada o cerrada fuera de la cola): sin gate"
        )));
    }
    Some(match &vista.merge {
        Some(merge) => Fuera::Mergeada(merge.clone()),
        None => Fuera::Cerrada(format!(
            "PR #{pr} mergeada sin sha de merge legible: sin gate"
        )),
    })
}

/// The row's state when the forge sees PR `pr` already finished; a read
/// failure is not that (the chain runs and checks the head itself).
fn fuera_de_la_cola(project: &Path, pr: u64) -> Option<Fuera> {
    let repo = project.to_str()?;
    let vista = relay_git::github::pulls::vista(&relay_git::github::GhCli, repo, pr).ok()?;
    clasificar_fuera(pr, &vista)
}

/// Where a merge runs: the project, its management and the skill tree the
/// gate runs under. The single and the batch world share every effect
/// through it (full-suite gate, live head, veto, row fields).
struct Lugar {
    project: PathBuf,
    gestion: PathBuf,
    root: PathBuf,
    tool: PathBuf,
}

impl Lugar {
    fn puerta(
        &self,
        numero: u64,
        candados_ok: Option<String>,
        espera_s: f64,
        (fusion, base, desde): (&str, &str, Option<&str>),
    ) -> relay_engine_merge::merge_cadena::Puerta {
        let g = relay_engine_merge::merge_cadena::PuertaMerge {
            project: &self.project,
            gestion: &self.gestion,
            tool: &self.tool,
            numero,
            ticket: None,
            candados_ok,
            espera_s,
        };
        relay_engine_merge::merge_cadena::puerta_completa(&g, fusion, base, desde)
    }

    fn head_actual(&self, numero: u64) -> Option<String> {
        relay_git::github::pulls::identidad(
            &relay_git::github::GhCli,
            self.project.to_str()?,
            numero,
            false,
        )
        .ok()
        .map(|id| id.head.as_str().to_string())
    }

    fn veto(&self, numero: u64, fila: &str) -> Option<String> {
        relay_engine_merge::merge_veto::veto_merge(&self.root, &self.gestion, numero, Some(fila))
    }

    fn publicar(&self, fila: &str, campos: Value) {
        let Value::Object(campos) = campos else {
            return;
        };
        let _ = cola_io::con_bloqueo(&self.gestion, || {
            let mut filas = cola_io::leer(&self.gestion)?;
            for f in filas.iter_mut().filter(|f| f.id == fila) {
                f.resto.extend(campos.clone());
            }
            cola_io::escribir(&self.gestion, &filas)
        });
    }
}

/// The gate behind a merge chain: the full suite.
struct MundoFusion {
    lugar: Lugar,
    numero: u64,
    fila: String,
    /// The queue row's `candados_ok` seal, when enqueued with one.
    candados_ok: Option<String>,
    /// The queue row's wait in seconds, for the book row.
    espera_s: f64,
}

impl relay_engine_merge::merge_cadena::Mundo for MundoFusion {
    fn puerta(
        &self,
        fusion: &str,
        base: &str,
        desde: Option<&str>,
    ) -> relay_engine_merge::merge_cadena::Puerta {
        self.lugar.puerta(
            self.numero,
            self.candados_ok.clone(),
            self.espera_s,
            (fusion, base, desde),
        )
    }

    fn head_actual(&self) -> Option<String> {
        self.lugar.head_actual(self.numero)
    }

    fn turno(&self, _base: &str) -> Option<String> {
        None
    }

    fn veto(&self) -> Option<String> {
        self.lugar.veto(self.numero, &self.fila)
    }

    fn publicar(&self, campos: Value) {
        self.lugar.publicar(&self.fila, campos);
    }
}

/// The world of a batch (MERGE-EN-LOTE): the full suite per Fi,
/// attributed to the Fi's own PR.
struct MundoLoteProd {
    lugar: Lugar,
    /// `(fila, pr, candados_ok)` of every attempted member, in queue order.
    sellos: Vec<(String, u64, Option<String>)>,
}

impl relay_engine_merge::merge_lote::MundoLote for MundoLoteProd {
    fn puerta(
        &self,
        numero: u64,
        fusion: &str,
        base: &str,
    ) -> relay_engine_merge::merge_cadena::Puerta {
        let candados_ok = self
            .sellos
            .iter()
            .find(|(_, n, _)| *n == numero)
            .and_then(|(_, _, c)| c.clone());
        // The batch carries no per-row wait in `sellos`: 0.0.
        self.lugar
            .puerta(numero, candados_ok, 0.0, (fusion, base, None))
    }

    fn head_actual(&self, numero: u64) -> Option<String> {
        self.lugar.head_actual(numero)
    }

    fn veto(&self) -> Option<String> {
        self.sellos
            .iter()
            .find_map(|(fila, numero, _)| self.lugar.veto(*numero, fila))
    }

    fn publicar(&self, fila: &str, campos: Value) {
        self.lugar.publicar(fila, campos);
    }
}

/// Best-effort typed event for a merge verdict (`gate.veredicto_merge`).
fn veredicto_tipado(root: &Path, pr: u64, head: &str, verde: bool) -> usize {
    match relay_engine_entrega::alarma_merge::veredicto(root, pr, head, verde) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("aviso: veredicto {pr}/{head}: {e}");
            0
        }
    }
}

/// Close after the push: the line or the request, natively.
fn cerrar_merge(fila: &Entrada, root: &Path, pr: u64, fusion: &str) -> Result<String, String> {
    use relay_engine_motor::tras_merge::Merge;
    // An away row stands for no request of its own: nothing to close but
    // the shared checkout, which would stay behind main until someone pulls
    // by hand. Unsynced (tracked changes) is reported, never an error: F is
    // on main. The exception is the PO's own request of the PR
    // (`PO-<pr>`, `pedido_propio`): `encolar_away` approved and queued it,
    // so this same turn closes it. Leaving it `EnColaMerge` with a delivered
    // receipt made the drainer's sweep queue a second row that only waited
    // its turn to close it.
    if relay_engine_entrega::merge_encolar::es_away(fila.resto.get("origen")) {
        let checkout = relay_engine_base::cierre_main::sincronizar(&GitCli, &proyecto_de(fila))
            .map_or_else(|e| format!("checkout sin sincronizar: {e}"), |s| s.linea());
        let mut detalle = format!("F {fusion} (away #{pr}); {checkout}");
        let candados = texto(fila, "origen_candados").or_else(|| texto(fila, "candados_ok"));
        for id in relay_request::recibos::pedidos_de_pr(root, pr)
            .into_iter()
            .filter(|id| relay_engine::pedido_propio::es_id_propio(id))
        {
            let cierre = Merge::nuevo(&id, pr, fusion, candados.as_deref());
            let nota = constancia(relay_engine_motor::tras_merge::cerrar_tras_merge(
                root, &cierre,
            )?);
            if !nota.is_empty() {
                detalle = format!("{detalle}; {nota}");
            }
        }
        return Ok(detalle);
    }
    let id = blame_id(fila);
    let candados = texto(fila, "origen_candados").or_else(|| texto(fila, "candados_ok"));
    let cierre = Merge::nuevo(&id, pr, fusion, candados.as_deref());
    relay_engine_motor::tras_merge::cerrar_tras_merge(root, &cierre).map(constancia)
}

/// The request the push closes: the origin's request, else the row's ticket.
fn blame_id(fila: &Entrada) -> String {
    if let Some(id) = texto(fila, "request_id") {
        return id;
    }
    if let Some(origen) = fila.resto.get("origen") {
        if let Some(id) = origen.get("request_id").and_then(Value::as_str) {
            return id.to_string();
        }
    }
    fila.ticket.clone().unwrap_or_default()
}

fn constancia(valor: Value) -> String {
    valor
        .get("cierre-pendiente")
        .and_then(|p| p.get("motivo"))
        .and_then(Value::as_str)
        .map(|m| format!("cierre pendiente: {m}"))
        .or_else(|| {
            valor
                .get("constancia")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// Records a green queued delivery through the one delivery registration
/// (`dev_worktree_entregar_pasos::registrar_entrega`): the same receipt
/// write, map note, `[listo]` notice, release and supersede the inline lane
/// produces. Its entry is the live receipt, the document the write merges
/// into, so the launch identity (`project`, `branch`, `base`, `directory`,
/// `session`...) stays and `registrar-pr`, `integrar` and `descartar`
/// still match it.
fn registrar_entrega_de_cola(fila: &Entrada, sha: &str) -> Result<(), String> {
    let (Some(root), Some(id)) = (raiz_de(fila), texto(fila, "request_id")) else {
        return Ok(());
    };
    let entry = relay_log::receipt_at(&root, &id).unwrap_or(Value::Null);
    crate::dev_worktree_entregar_pasos::registrar_entrega(
        &root,
        &id,
        &entry,
        sha,
        "gate verde",
        crate::dev_worktree_entregar_pasos::Retiro::Lanzado,
    )
    .map(|_| ())
}

/// Whether the project motor integrates the delivery (MOTOR-ENCENDER).
/// Tolerant read: the gate must not reject a checkout that already carries
/// the judged head's newest keys (GATE-CONFIG-HEAD).
fn motor_integra(project: &Path) -> bool {
    relay_config::proyecto::leer_tolerante(project)
        .ok()
        .and_then(|c| c.motor)
        .unwrap_or(false)
}

/// `rojo` becomes `rojo-base` when every failure of the row already fails on
/// main: the PR waits for the fix, like `evidence.clasificar`.
fn clasificar(gestion: &Path, fila: &Entrada, estado: &str) -> String {
    if estado != "rojo" {
        return estado.to_string();
    }
    let project = proyecto_de(fila);
    if project.as_os_str().is_empty() {
        return estado.to_string();
    }
    let shas = [fila.sha.clone(), fila.head.clone()];
    let libro: Vec<Value> = relay_log::gate::rows_for(gestion);
    let fila_juez = libro
        .iter()
        .rev()
        .filter_map(Value::as_object)
        .map(|r| {
            let mut juez = FilaJuez::desde_valor(&Value::Object(r.clone()));
            juez.verde = delivery::green(r);
            (r, juez)
        })
        .find(|(_, juez)| {
            evidencia::rojo_real(juez)
                && shas
                    .iter()
                    .flatten()
                    .any(|s| &juez.sha == s || juez.sha_dev.as_deref() == Some(s.as_str()))
        });
    let Some((cruda, juez)) = fila_juez else {
        return estado.to_string();
    };
    let _ = cruda;
    let arbol = GitCli
        .correr(&project, &["rev-parse", "refs/remotes/origin/main^{tree}"])
        .unwrap_or_default();
    if arbol.is_empty() {
        return estado.to_string();
    }
    let nombre = project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let filas: Vec<FilaJuez> = libro
        .iter()
        .filter_map(Value::as_object)
        .filter(|r| r.get("proyecto").and_then(Value::as_str) == nombre.as_deref())
        .map(|r| FilaJuez {
            verde: delivery::green(r),
            ..FilaJuez::desde_valor(&Value::Object(r.clone()))
        })
        .collect();
    let salida = evidencia::clasificar(estado, Some(&juez), &evidencia::fallos_en(&filas, &arbol));
    if salida.base_roja {
        "rojo-base".to_string()
    } else {
        estado.to_string()
    }
}

/// Refusal of a manual run outside the queue: a row that is neither queued
/// nor running under this runner owes no gate — running it would hold a
/// heavy slot (and push merges) for a result nobody uses. Names the state
/// and how to requeue it.
fn rehusar_fuera_de_cola(fila: &Entrada) -> String {
    let estado = if fila.estado.is_empty() {
        "?"
    } else {
        fila.estado.as_str()
    };
    let reencolar = if fila.tipo == "merge" {
        "para reencolar un merge usa `mergear`"
    } else {
        "para reencolar una entrega re-entrega el pedido"
    };
    format!(
        "fila {} en estado '{estado}': solo se corre una fila encolada o corriendo por este corredor; nada se corrió; {reencolar}",
        fila.id
    )
}

/// Claim the row: owner, start and wait under the lock, like `_ejecutar_hijo`.
///
/// Refuses a row that is neither `encolado` nor `corriendo` by this own
/// runner: a finished row run by hand (2026-12-14: a `rojo` row run by an
/// opencode session held a heavy slot 10+ minutes for a result nothing
/// used). The row is left untouched.
fn reclamar(gestion: &Path, id: &str, dueno: u32) -> Result<(Entrada, f64), String> {
    let ahora = relay_core::entorno::epoch_now();
    cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        let Some(fila) = filas.iter_mut().find(|p| p.id == id) else {
            return Err(relay_gate::Error::Payload("pedido ausente".to_string()));
        };
        let propio = fila.resto.get("dueno").and_then(Value::as_i64) == Some(i64::from(dueno));
        if fila.estado != "encolado" && !(fila.estado == "corriendo" && propio) {
            return Err(relay_gate::Error::Payload(rehusar_fuera_de_cola(fila)));
        };
        fila.resto.insert("dueno".into(), json!(dueno));
        fila.resto
            .insert("inicio".into(), json!(relay_core::tiempo::ahora_iso()));
        fila.resto.insert("inicio_ts".into(), json!(ahora));
        fila.resto.insert(
            "espera_s".into(),
            json!(((ahora - fila.encolado_ts).max(0.0) * 100.0).round() / 100.0),
        );
        let fila = fila.clone();
        cola_io::escribir(gestion, &filas)?;
        Ok((fila, ahora))
    })
    .map_err(|e| e.to_string())
}

/// Close the row: verdict, terminar, one retry, one notice, like the worker.
fn cerrar(
    gestion: &Path,
    fila: &Entrada,
    estado: &str,
    detalle: &str,
    inicio_ts: f64,
    relay: Option<&Path>,
    tool: &Path,
) -> (String, String) {
    let _ = cola_io::record_verdict(
        gestion,
        &fila.id,
        estado,
        detalle,
        relay_core::entorno::epoch_now(),
    );
    let final_fila = cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        let clasificado = clasificar(gestion, fila, estado);
        cola_estado::terminar(
            &mut filas,
            &fila.id,
            &clasificado,
            Some(detalle.to_string()),
            inicio_ts,
        );
        cola_io::escribir(gestion, &filas)?;
        Ok(filas.into_iter().find(|p| p.id == fila.id))
    });
    let Ok(Some(final_fila)) = final_fila else {
        return (estado.to_string(), detalle.to_string());
    };
    if raiz_de(&final_fila).is_none()
        || final_fila.resto.get("cierre-pendiente").is_some()
        || fila.resto.get("_avisado").and_then(Value::as_bool) == Some(true)
    {
        return (
            final_fila.estado.clone(),
            texto(&final_fila, "detalle").unwrap_or_default(),
        );
    }
    let ahora = relay_core::tiempo::ahora_iso();
    match cola_reintento::reintentar(
        gestion,
        &final_fila,
        relay_core::entorno::epoch_now(),
        &ahora,
    ) {
        Ok(Some(_)) => {}
        Ok(None) => {
            avisar_fila(
                gestion,
                &final_fila,
                &final_fila.estado,
                detalle,
                tool,
                relay.map(Path::to_path_buf),
            );
        }
        Err(e) => eprintln!("gate_cola ejecutar: reintento: {e}"),
    }
    (
        final_fila.estado.clone(),
        texto(&final_fila, "detalle").unwrap_or_default(),
    )
}

/// Run one claimed row through the queue: claim, gate, verdict, close.
pub(crate) fn ejecutar_una(
    gestion: &Path,
    id: &str,
    puertas: &dyn Puertas,
    relay: Option<&Path>,
    tool: &Path,
) -> Result<(String, String), String> {
    let dueno = std::process::id();
    let (fila, inicio_ts) = match reclamar(gestion, id, dueno) {
        Ok(claimed) => claimed,
        Err(e) => {
            eprintln!("gate_cola ejecutar: {e}");
            if let Some(relay) = relay {
                relay_engine_entrega::merge_encolar::despertar_drenador(gestion, relay);
            }
            return Ok(("error".to_string(), e));
        }
    };
    // MERGE-EN-LOTE: the merge lane's batch turn runs here; the single
    // path below is untouched (batch of 1 included).
    if fila.tipo == "merge" {
        if let Some(lote) = puertas.lote(gestion, &fila) {
            for (id, estado, detalle) in &lote.cierres {
                let frescas = cola_io::leer(gestion).unwrap_or_default();
                if let Some(f) = frescas.into_iter().find(|p| &p.id == id) {
                    cerrar(gestion, &f, estado, detalle, inicio_ts, relay, tool);
                }
            }
            // Wake the queue first (PASO-ANTES-DE-AVISAR): the per-test
            // notice pass below resolves git touches for the failing tests;
            // the next gate must not wait for it.
            if let Some(relay) = relay {
                relay_engine_entrega::merge_encolar::despertar_drenador(gestion, relay);
            }
            // MERGE-CIERRA-ANTES-DE-SKILL: every member row already closed
            // above; one detached advance for the whole turn, never one per
            // member and never before the close.
            if lote.cierres.iter().any(|(_, e, _)| e == "ok") {
                if let Some(root) = raiz_de(&fila) {
                    puertas.schedule_skill_advance(&root);
                }
            }
            // The close of a gate run fires the per-test notice pass: the
            // rows are already recorded, and the pass itself caps repeats
            // while an encargo stays open.
            crate::gate_tests_avisar::tras_cierre(gestion);
            return Ok(lote.lider);
        }
    }
    let (estado, detalle) = match fila.tipo.as_str() {
        "entrega" => puertas.entrega(gestion, &fila),
        "merge" => puertas.fusion(gestion, &fila),
        otro => (
            "error".to_string(),
            format!("tipo de gate desconocido: {otro:?}"),
        ),
    };
    let salida = cerrar(gestion, &fila, &estado, &detalle, inicio_ts, relay, tool);
    // Wake the queue first (PASO-ANTES-DE-AVISAR): the per-test notice pass
    // below resolves git touches for the failing tests; the next gate
    // must not wait for it.
    if let Some(relay) = relay {
        relay_engine_entrega::merge_encolar::despertar_drenador(gestion, relay);
    }
    // MERGE-CIERRA-ANTES-DE-SKILL: only after the row closed above; the
    // detached advance never holds the lane, and a non-merge or non-green
    // row schedules nothing.
    if fila.tipo == "merge" && salida.0 == "ok" {
        if let Some(root) = raiz_de(&fila) {
            puertas.schedule_skill_advance(&root);
        }
    }
    // The close of a gate run fires the per-test notice pass: the run's row
    // is already recorded, and the pass itself caps repeats while an encargo
    // stays open.
    crate::gate_tests_avisar::tras_cierre(gestion);
    Ok(salida)
}

/// One notice per fact, and the delivery back to its PM on red: the native
/// `_avisar` (infra alarm, red merge alarm, or the status line by mail).
pub(crate) fn avisar_fila(
    gestion: &Path,
    fila: &Entrada,
    estado: &str,
    detalle: &str,
    tool: &Path,
    relay: Option<PathBuf>,
) -> Option<String> {
    let root = raiz_de(fila)?;
    let causa = if detalle.is_empty() {
        texto(fila, "detalle").unwrap_or_default()
    } else {
        detalle.to_string()
    };
    let mundo = relay_engine_entrega::alarma_merge::MundoAlarma::nuevo(
        &root,
        relay.clone(),
        tool.to_path_buf(),
    );
    if estado == "interrumpido" && cola_reintento::sin_resultados(Some(fila), &causa) {
        let entorno = relay_engine::avisos_real::EntornoReal {
            root: root.clone(),
            relay: relay.clone(),
        };
        return match relay_request::alarmas::alarma_infra_interrumpida(
            &root, fila, &causa, &entorno,
        ) {
            Ok(texto) => texto,
            Err(e) => {
                eprintln!("aviso: infra {id}: {e}", id = fila.id);
                None
            }
        };
    }
    if estado != "ok" && fila.tipo == "entrega" {
        if let Some(id) = texto(fila, "request_id") {
            best_effort_lanzado(&root, &id);
        }
    }
    if estado == "rojo-base" && fila.tipo != "merge" {
        return None;
    }
    if fila.tipo == "merge" && estado != "ok" {
        // ROJO-MERGE-A-DEV: the merge red feeds the motor's one reaction (a
        // re-queue of the same head, a one-shot dev with the red as prompt,
        // or the mechanical retouch). A base red never relaunches a dev but
        // the reaction still decides on it (`heredado`). When the reaction
        // takes it, the dev prompt is the one notice and the PM/technical
        // alarm would only repeat the same red.
        if matches!(estado, "rojo" | "error" | "rojo-base") {
            if let Some(pr) = fila.pr {
                let mut tomado = false;
                for id in relay_request::recibos::pedidos_de_pr(&root, pr) {
                    match relay_engine::rework::reaccionar_al_rojo(
                        &root,
                        &id,
                        &|root, pedido, r, exe| {
                            relay_engine_entrega::merge_encolar::reencolar_mismo_head(
                                root, pedido, &r.project, &r.ticket, &r.pm, r.pr, &r.head, exe,
                            )
                        },
                    ) {
                        Ok(
                            relay_engine::rework::Obra::Relanzado { .. }
                            | relay_engine::rework::Obra::Retocado { .. }
                            | relay_engine::rework::Obra::Reencolado { .. },
                        ) => tomado = true,
                        Ok(_) => {}
                        Err(e) => eprintln!("aviso: rework {id}: {e}"),
                    }
                }
                if tomado {
                    return None;
                }
            }
        }
        // Main's own red gets no merge notice, taken or not.
        if estado == "rojo-base" {
            return None;
        }
        return match relay_request::alarmas::alarma_merge_rojo(&root, fila, estado, &causa, &mundo)
        {
            Ok(texto) => texto,
            Err(e) => {
                eprintln!("aviso: merge {id}: {e}", id = fila.id);
                None
            }
        };
    }
    aviso_linea(gestion, &root, fila, estado, &causa)
}

/// Whether the gate owns the write-back of `id` to `lanzado` after a
/// non-green verdict. A `Caido` receipt (`sin_entrega`: the dev died
/// without delivering) never goes back this way: its return to work is
/// the retry chain (`Reintentado`, a new attempt owned by the relaunch),
/// never a direct write over the dead attempt. The projection keeps
/// refusing that resurrection fail-closed, so the gate stays silent
/// instead of attempting it (COMPROMISO-SIN-SALIDA: G-3881 refused
/// `sin_entrega → lanzado`).
fn write_back_lanzado(status: Option<&str>) -> bool {
    !matches!(
        status.map(relay_log::consultas::normalizar),
        Some("sin_entrega")
    )
}

/// The delivery goes back to `lanzado` after a non-green gate; a foreign,
/// already materialized, or `Caido` receipt is not this gate's business.
fn best_effort_lanzado(root: &Path, id: &str) {
    let estado = relay_log::receipt_at(root, id)
        .and_then(|r| r.get("status").and_then(Value::as_str).map(str::to_string));
    if !write_back_lanzado(estado.as_deref()) {
        return;
    }
    // RECIBO-STUB-GATE: this goes through the receipt writer merge
    // (`recibo_escritor::actualizar`), never a raw stub to the projector:
    // the stub replaced the whole receipt row (launch identity included)
    // and left an orphan `.json.claim`. The merge keeps
    // branch/directory/base/project and writes back to the live
    // `.delivery`.
    let cambio = relay_request::recibo_escritor::Cambio {
        a: Some("lanzado".to_string()),
        ..Default::default()
    };
    if let Err(e) = relay_request::recibo_escritor::actualizar(root, id, &cambio, "gate-cola") {
        eprintln!("aviso: {id} a lanzado: {e}");
    }
}

/// The status line by mail: `[aviso]` for a green merge, `[encargo]` else.
fn aviso_linea(
    gestion: &Path,
    root: &Path,
    fila: &Entrada,
    estado: &str,
    causa: &str,
) -> Option<String> {
    let filas = cola_io::leer(gestion).unwrap_or_default();
    let libro: Vec<Value> = relay_log::gate::rows_for(gestion);
    let integra = fila.tipo == "entrega" && estado == "ok" && motor_integra(&proyecto_de(fila));
    let linea = cola_linea::linea_estado(
        fila,
        &cola_linea::Contexto {
            cola: &filas,
            libro: &libro,
            ahora: relay_core::entorno::epoch_now(),
            reposo: &relay_core::reloj::SinReposo,
            motor_integra: integra,
        },
    );
    let etiqueta = if estado == "ok" && fila.tipo == "merge" {
        "[aviso]"
    } else {
        "[encargo]"
    };
    let sha = fila
        .sha
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| fila.head.clone())
        .unwrap_or_default();
    let texto = format!("{etiqueta} {linea}");
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: root.to_path_buf(),
        relay: std::env::current_exe().ok(),
    };
    let po = Some(relay_config::po_de_en(root)).filter(|b| !b.is_empty());
    let mut destinos = vec![fila.quien.clone().filter(|q| !q.is_empty())];
    if fila.tipo == "merge" {
        destinos.push(po.clone());
    }
    let mut destinos: Vec<String> = destinos.into_iter().flatten().collect();
    destinos.dedup();
    let (hecho, objeto, head) = match (fila.tipo.as_str(), estado, fila.pr, fila.head.clone()) {
        ("merge", "ok", Some(pr), Some(head)) if !head.is_empty() => (
            Some("merge".to_string()),
            Some(format!("PR {pr}")),
            Some(format!("{head} · ok")),
        ),
        _ => (
            None,
            Some(
                fila.ticket
                    .clone()
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| fila.id.clone()),
            ),
            Some(sha),
        ),
    };
    let mut resultado = None;
    for buzon in destinos {
        let clase = if fila.tipo == "merge" && Some(&buzon) == po.as_ref() {
            "estado"
        } else if estado == "ok" && (fila.tipo != "entrega" || integra) {
            "resultado"
        } else {
            "tecnico"
        };
        let envio = relay_avisos::envio::Envio {
            clase,
            remitente: "gate-cola",
            texto: &texto,
            ticket: Some(&fila.id),
            pr: fila.pr,
            pm: if clase != "estado" {
                fila.quien.as_deref()
            } else {
                None
            },
            objeto: objeto.as_deref(),
            head: head.as_deref(),
            hecho: hecho.as_deref(),
        };
        let _ = causa;
        match relay_avisos::envio::enviar(root, &envio, &entorno) {
            Ok(id) => {
                if resultado.is_none() {
                    resultado = id;
                }
            }
            Err(e) => eprintln!(
                "aviso: no se pudo avisar a {buzon} del gate {id}: {e}",
                id = fila.id
            ),
        }
        let _ = buzon;
    }
    resultado
}

/// Runs the step; returns the exit code.
pub fn run(args: &[String]) -> i32 {
    if args.len() != 3 || args[0] != "ejecutar" {
        eprintln!("{USO}");
        return 2;
    }
    let gestion = PathBuf::from(&args[1]);
    let tool = crate::raiz::raiz_repo().unwrap_or_else(|| gestion.clone());
    let relay = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("relay"));
    let produccion = Produccion {
        tool: tool.clone(),
        home: None,
        disco: Disco::Maquina,
    };
    match ejecutar_una(&gestion, &args[2], &produccion, Some(&relay), &tool) {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("relay gate_cola ejecutar: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    //! A complete merge and a complete delivery through the queue
    //! (PO M-2677.3): fake forge and fake git behind the gates, the real
    //! queue file, verdict, close and notice in between.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use relay_core::testkit::github::FakeGitHub;
    use relay_core::GitHub as _;
    use relay_gate::cola::Nuevo;
    use relay_git::arbol::FalsoGit;

    /// Isolated `HOME` with a single slot, passed to the gate through the
    /// request (never the process environment: unit tests of this binary
    /// run in parallel threads sharing one environment, so no test may
    /// mutate it). The slot budget and the phase shims resolve the same
    /// slot dir from the phase `HOME`.
    fn home_aislado_con_un_slot() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".agent-relay")).unwrap();
        std::fs::write(
            home.path().join(".agent-relay/config.toml"),
            "[resources]\nheavy_slots = 1\n",
        )
        .unwrap();
        home
    }

    /// Scripted gates: they consult the fake forge and the fake git, then
    /// answer, so the row lifecycle runs for real.
    struct Falsas {
        forja: FakeGitHub,
        git: FalsoGit,
        entrega: (String, String),
        fusion: (String, String),
    }

    impl Puertas for Falsas {
        fn entrega(&self, _gestion: &Path, fila: &Entrada) -> (String, String) {
            let sha = fila.sha.clone().unwrap_or_default();
            self.git
                .correr(
                    Path::new("/fake"),
                    &["rev-parse", "--verify", &format!("{sha}^{{commit}}")],
                )
                .expect("fake git knows the tree");
            self.entrega.clone()
        }

        fn fusion(&self, _gestion: &Path, fila: &Entrada) -> (String, String) {
            let pr = fila.pr.expect("a merge row carries its PR");
            let crudo = self
                .forja
                .api("/fake", &format!("repos/o/a/pulls/{pr}"))
                .expect("fake forge answers");
            let abierta: Value = serde_json::from_str(&crudo).expect("forge json");
            assert_eq!(abierta.get("state").and_then(Value::as_str), Some("open"));
            let cabeza = abierta
                .get("head")
                .and_then(|h| h.get("sha"))
                .and_then(Value::as_str)
                .expect("forge head");
            assert_eq!(Some(cabeza), fila.head.as_deref());
            self.fusion.clone()
        }
    }

    fn iso_fija() -> String {
        "2024-01-01T00:00:00+00:00".to_string()
    }

    fn nuevo_entrega(project: &str, sha: &str, root: &Path) -> Nuevo {
        Nuevo {
            proyecto: project.to_string(),
            nombre: "app".to_string(),
            sha: Some(sha.to_string()),
            tipo: "entrega".to_string(),
            head: None,
            pr: None,
            ticket: Some("EJ-1".to_string()),
            clase: Some("mejora".to_string()),
            quien: Some("pm-canal".to_string()),
            etapa: Some("entrega".to_string()),
            extra: [
                ("encolado".to_string(), json!(iso_fija())),
                ("root".to_string(), json!(root.display().to_string())),
                ("request_id".to_string(), json!("EJ-1--PM-x--1")),
            ]
            .into_iter()
            .collect(),
            ahora_ts: 1_700_000_000.0,
            ahora_iso: iso_fija(),
        }
    }

    fn nuevo_merge(project: &str, head: &str, root: &Path) -> Nuevo {
        Nuevo {
            proyecto: project.to_string(),
            nombre: "app".to_string(),
            sha: Some(head.to_string()),
            tipo: "merge".to_string(),
            head: Some(head.to_string()),
            pr: Some(7),
            ticket: Some("EJ-2".to_string()),
            clase: Some("mejora".to_string()),
            quien: Some("pm-canal".to_string()),
            etapa: Some("merge".to_string()),
            extra: [
                ("encolado".to_string(), json!(iso_fija())),
                ("root".to_string(), json!(root.display().to_string())),
                (
                    "origen".to_string(),
                    json!({"request_id": "EJ-2--PM-x--1", "pr": 7}),
                ),
            ]
            .into_iter()
            .collect(),
            ahora_ts: 1_700_000_000.0,
            ahora_iso: iso_fija(),
        }
    }

    fn sin_despertar() {
        std::env::set_var("AGENT_RELAY_TEST_REPO", "1");
    }

    fn fila(gestion: &Path, id: &str) -> Entrada {
        cola_io::leer(gestion)
            .expect("queue reads")
            .into_iter()
            .find(|p| p.id == id)
            .expect("row stays in the queue")
    }

    fn buzon_con_aviso(root: &Path) -> bool {
        std::fs::read_dir(root)
            .map(|d| {
                d.filter_map(|e| e.ok()).any(|e| {
                    e.path().extension().is_some_and(|x| x == "md")
                        && !std::fs::read_to_string(e.path())
                            .unwrap_or_default()
                            .is_empty()
                })
            })
            .unwrap_or(false)
    }

    /// An away row stands for no request: its close brings the shared
    /// checkout to the new main and names it, and a local change the
    /// fast-forward would overwrite stays where it was, reported, never an
    /// error.
    #[test]
    fn an_away_row_closes_by_syncing_the_main_checkout() {
        use relay_core::testkit::git;
        let base = tempfile::tempdir().unwrap();
        let (_bare, clon) = git::with_remote(base.path(), "p").unwrap();
        let seed = base.path().join("p-seed");
        let nuevo = git::commit_file(&seed, "f.txt", "base\nsecond\n", "second").unwrap();
        let empuja = relay_core::entorno::entorno_git()
            .args([
                "-C",
                &seed.to_string_lossy(),
                "push",
                "-q",
                "origin",
                "main",
            ])
            .output()
            .unwrap();
        assert!(empuja.status.success());
        let fila: Entrada = serde_json::from_value(serde_json::json!({
            "id": "merge-1", "tipo": "merge", "pr": 7,
            "proyecto": clon.to_string_lossy(),
            "origen": {"away": true, "pr": 7},
        }))
        .unwrap();
        let sucia = git::commit(&clon, "HEAD").unwrap();
        std::fs::write(clon.join("f.txt"), "local edit\n").unwrap();
        let detalle = cerrar_merge(&fila, base.path(), 7, "abc").unwrap();
        assert!(
            detalle.contains("(away #7)") && detalle.contains("sin sincronizar"),
            "{detalle}"
        );
        assert_eq!(
            git::commit(&clon, "HEAD").unwrap(),
            sucia,
            "a dirty checkout is not moved"
        );
        std::fs::write(clon.join("f.txt"), "base\n").unwrap();
        let detalle = cerrar_merge(&fila, base.path(), 7, "abc").unwrap();
        assert!(detalle.contains("checkout principal avanzó"), "{detalle}");
        assert_eq!(git::commit(&clon, "HEAD").unwrap(), nuevo);
    }

    /// An away row over a PR with the PO's own request (`PO-<pr>` receipt,
    /// approved and queued by `encolar_away`): the same turn closes that
    /// request (`Mergeada`+`Cerrado`), so the drainer's sweep finds no
    /// delivered receipt and queues no second row for the PR.
    #[test]
    fn an_away_row_with_own_request_closes_it_without_a_second_row() {
        use relay_core::evento::Evento;
        use relay_core::ids::{NumeroPr, Sha};
        use relay_core::testkit::repo::Repo;

        fn git(dir: &Path, args: &[&str]) -> String {
            let salida = std::process::Command::new("git")
                .current_dir(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                salida.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&salida.stderr)
            );
            String::from_utf8_lossy(&salida.stdout).trim().to_string()
        }

        let repo = Repo::new().unwrap();
        let base = repo.base().to_path_buf();
        let app = repo.app().to_path_buf();
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
        std::fs::create_dir_all(root.join(".consumidores")).unwrap();
        std::fs::write(
            root.join(".agent-relay/proyecto.toml"),
            "[roles.pm]\nbuzon = \"PO\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            format!("gestion = '{}'\n", gestion.display()),
        )
        .unwrap();
        let base_sha = git(&app, &["rev-parse", "HEAD"]);
        let dir = base.join(".scrum-worktrees/app/PO-7");
        git(
            &app,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "PO/fix",
                &dir.to_string_lossy(),
                "main",
            ],
        );
        std::fs::write(dir.join("hecho.txt"), "x").unwrap();
        git(&dir, &["add", "hecho.txt"]);
        git(&dir, &["commit", "-q", "-m", "entrega"]);
        let tip = git(&dir, &["rev-parse", "HEAD"]);
        let entry = json!({"id": "PO-7", "project": app, "branch": "PO/fix",
            "rama_pr": "PO/fix",
            "base": base_sha, "gestion": gestion, "directory": dir,
            "session": "ses-propio-1", "harness": "sin-lector",
            "ticket": "PO-7", "pm": "PO"});
        let gitdir = app.join(".git/worktrees/PO-7");
        std::fs::write(
            gitdir.join("scrum-dev.json"),
            json!({"id": "PO-7", "project": app, "branch": "PO/fix",
                   "base": base_sha, "gestion": gestion, "directory": dir})
            .to_string(),
        )
        .unwrap();
        std::fs::write(root.join(".lanzar/log"), format!("{entry}\n")).unwrap();
        {
            let base_db = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
            relay_log::notice::mark_dev(&base_db, "ses-propio-1", "2026-01-01 00:00 +0000")
                .unwrap();
        }
        let mut recibo = entry.clone();
        recibo["status"] = json!("delivered");
        recibo["commit"] = json!(tip);
        recibo["pr_head"] = json!(tip);
        recibo["pr"] = json!(7);
        std::fs::write(root.join(".lanzar/PO-7.delivery"), recibo.to_string()).unwrap();
        git(&app, &["push", "-q", "origin", &format!("{tip}:main")]);
        git(&app, &["fetch", "-q", "origin"]);
        // The away enqueue's facts: opened, approved by the window, queued.
        let en = "2026-12-21T00:00:00Z";
        let head = Sha::nuevo(&tip).unwrap();
        relay_engine_entrega::cohorte_eventos::registrar_pedidos(
            &root,
            &["PO-7".to_string()],
            "PO",
            en,
            |pedido, actor, en| Evento::PrAbierta {
                pedido,
                pr: NumeroPr::nuevo(7).unwrap(),
                head: head.clone(),
                actor,
                en,
            },
        )
        .unwrap();
        relay_engine_entrega::cohorte_eventos::registrar_pedidos(
            &root,
            &["PO-7".to_string()],
            "PO",
            en,
            |pedido, actor, en| Evento::Approved {
                pedido,
                head: head.clone(),
                source: relay_core::evento::ApprovalSource::Owner,
                actor,
                en,
                harness: None,
                sesion: None,
                nota: Some("ventana away del dueño".to_string()),
                sin_revisores: None,
            },
        )
        .unwrap();
        relay_engine_entrega::cohorte_eventos::registrar_pedidos(
            &root,
            &["PO-7".to_string()],
            "PO",
            en,
            |pedido, actor, en| Evento::EncoladaMerge { pedido, actor, en },
        )
        .unwrap();

        let fila: Entrada = serde_json::from_value(json!({
            "id": "merge-1", "tipo": "merge", "pr": 7,
            "proyecto": app.to_string_lossy(),
            "origen": {"away": true, "pr": 7},
        }))
        .unwrap();
        let detalle = cerrar_merge(&fila, &root, 7, &tip).unwrap();
        assert!(detalle.contains("(away #7)"), "{detalle}");
        let cerrado = relay_log::receipt_at(&root, "PO-7").expect("receipt stands");
        assert_eq!(
            cerrado.get("status").and_then(Value::as_str),
            Some("closed"),
            "{cerrado}"
        );
        let conteo = |tipo: &str| -> i64 {
            let base_db = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
            base_db
                .query_row(
                    "SELECT COUNT(*) FROM eventos WHERE pedido = 'PO-7' AND tipo = ?1",
                    [tipo],
                    |f| f.get(0),
                )
                .unwrap()
        };
        assert_eq!(conteo("EncoladaMerge"), 1, "one queued fact only");
        assert_eq!(conteo("Mergeada"), 1, "the away turn merged it");
        assert_eq!(conteo("Cerrado"), 1, "the away turn closed it");
        // The sweep that used to queue the second row now finds nothing.
        let hechos = relay_engine_entrega::merge_auto::encolar_listas(
            &root,
            &relay_git::arbol::GitCli,
            &FakeGitHub::default(),
            Path::new("/no/existe/bin/relay"),
        )
        .unwrap();
        assert!(hechos.is_empty(), "no re-enqueue: {hechos:?}");
        assert!(
            cola_io::leer(&gestion).unwrap_or_default().is_empty(),
            "no second queue row"
        );
        assert_eq!(conteo("EncoladaMerge"), 1, "the sweep recorded nothing");
    }

    #[test]
    fn entrega_completa_por_cola_con_git_falso() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&gestion).unwrap();
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default().con("rev-parse --verify abc123^{commit}", Ok("abc123")),
            entrega: ("ok".to_string(), String::new()),
            fusion: ("ok".to_string(), String::new()),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_entrega("/fake/proj", "abc123", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "ok");
        let fila = fila(&gestion, &id);
        assert_eq!(fila.estado, "ok");
        let veredicto = fila.veredicto.expect("the child leaves its verdict");
        assert_eq!(veredicto.estado, "ok");
        assert!(veredicto.ts >= fila.resto["inicio_ts"].as_f64().unwrap_or(0.0));
        assert!(
            buzon_con_aviso(&root),
            "the green delivery notifies a mailbox"
        );
    }

    #[test]
    fn merge_completo_por_cola_con_forja_falsa() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&gestion).unwrap();
        let falsas = Falsas {
            forja: FakeGitHub::default().with(
                "api repos/o/a/pulls/7",
                Ok(r#"{"state":"open","head":{"sha":"f00f00"}}"#),
            ),
            git: FalsoGit::default(),
            entrega: ("ok".to_string(), String::new()),
            fusion: ("ok".to_string(), "F f00f00".to_string()),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "ok");
        let fila = fila(&gestion, &id);
        assert_eq!(fila.estado, "ok");
        assert_eq!(
            fila.veredicto.as_ref().map(|v| v.estado.as_str()),
            Some("ok")
        );
        assert!(buzon_con_aviso(&root), "the green merge notifies a mailbox");
    }

    #[test]
    fn tipo_desconocido_deja_fila_error() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&gestion).unwrap();
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default(),
            entrega: ("ok".to_string(), String::new()),
            fusion: ("ok".to_string(), String::new()),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_entrega("/fake/proj", "abc123", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        // The door only takes merge/entrega: a row rewritten behind it hits
        // the unknown-type arm instead of any gate.
        cola_io::con_bloqueo(&gestion, || {
            let mut filas = cola_io::leer(&gestion).expect("queue reads");
            filas.iter_mut().find(|p| p.id == id).expect("row").tipo = "nube".to_string();
            cola_io::escribir(&gestion, &filas).expect("queue writes");
            Ok(())
        })
        .expect("rewrite");
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "error");
        assert_eq!(fila(&gestion, &id).estado, "error");
    }

    /// The close of a gate run fires the per-test notice pass on its own: no
    /// manual `tests-avisar` call. The seeded history crosses the threshold
    /// (same-tree fail/pass is flaky), so the PO mailbox gains the encargo.
    #[test]
    fn gate_close_fires_tests_notice_without_manual_call() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(gestion.join("inbox")).unwrap();
        let inicio = relay_gate::delivery::iso_utc(
            (relay_core::entorno::epoch_now() as u64).saturating_sub(3600),
        );
        for pruebas in [
            json!([
                {"id": "m::wobbly", "seconds": 1.0, "status": "failed", "flaky": false},
            ]),
            json!([
                {"id": "m::wobbly", "seconds": 1.0, "status": "passed", "flaky": false},
            ]),
        ] {
            relay_log::gate::record_at(
                &gestion,
                &json!({
                    "inicio": inicio,
                    "proyecto": "demo",
                    "tree": "tree-a",
                    "sha": "tree-a",
                    "etapa": "mergear",
                    "resultado": "ok",
                    "espera_s": 1.0,
                    "duracion_s": 12.0,
                    "suite_s": 10.0,
                    "preparacion_s": 2.0,
                    "fases": {"suite": 10.0},
                    "tests": {"corridos": 1, "fallidos": 0, "errores": 0, "saltados": 0},
                    "fallos": [],
                    "pruebas": pruebas,
                }),
            )
            .unwrap();
        }
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default().con("rev-parse --verify abc123^{commit}", Ok("abc123")),
            entrega: ("ok".to_string(), String::new()),
            fusion: ("ok".to_string(), String::new()),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_entrega("/fake/proj", "abc123", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "ok");
        let mail = std::fs::read_to_string(gestion.join("inbox").join("PO.md")).unwrap_or_default();
        assert!(
            mail.contains("[encargo]") && mail.contains("m::wobbly"),
            "the close fires the notice pass without a manual call: {mail}"
        );
    }

    #[test]
    fn pedido_ausente_no_revienta() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default(),
            entrega: ("ok".to_string(), String::new()),
            fusion: ("ok".to_string(), String::new()),
        };
        let (estado, _) = ejecutar_una(&gestion, "G-9", &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "error");
    }

    /// Scripted gates plus a controllable post-merge advance
    /// (MERGE-CIERRA-ANTES-DE-SKILL): the advance signals its start and then
    /// waits for the test's release, so the test can watch the row close
    /// while the advance is still running.
    struct FalsasConAvance {
        falsas: Falsas,
        empezado: std::sync::mpsc::Sender<()>,
        soltar: std::sync::mpsc::Receiver<()>,
        programados: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Puertas for FalsasConAvance {
        fn entrega(&self, gestion: &Path, fila: &Entrada) -> (String, String) {
            self.falsas.entrega(gestion, fila)
        }

        fn fusion(&self, gestion: &Path, fila: &Entrada) -> (String, String) {
            self.falsas.fusion(gestion, fila)
        }

        fn schedule_skill_advance(&self, _root: &Path) {
            use std::sync::atomic::Ordering;
            self.programados.fetch_add(1, Ordering::SeqCst);
            let _ = self.empezado.send(());
            let _ = self.soltar.recv();
        }
    }

    /// Scripted batch plus a counting advance: the turn schedules one
    /// advance for all its members, never one per member.
    struct FalsasLote {
        cierres: Vec<(String, String, String)>,
        lider: (String, String),
        programados: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Puertas for FalsasLote {
        fn entrega(&self, _gestion: &Path, _fila: &Entrada) -> (String, String) {
            (
                "error".to_string(),
                "a batch turn never delivers".to_string(),
            )
        }

        fn fusion(&self, _gestion: &Path, _fila: &Entrada) -> (String, String) {
            ("error".to_string(), "a batch turn never fuses".to_string())
        }

        fn lote(&self, _gestion: &Path, _fila: &Entrada) -> Option<LoteEjecutado> {
            Some(LoteEjecutado {
                cierres: self.cierres.clone(),
                lider: self.lider.clone(),
            })
        }

        fn schedule_skill_advance(&self, _root: &Path) {
            use std::sync::atomic::Ordering;
            self.programados.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// MERGE-CIERRA-ANTES-DE-SKILL: the merge row (verdict + terminar)
    /// closes while the injected slow advance is still running; the advance
    /// never holds the lane.
    #[test]
    fn la_fila_del_merge_termina_antes_que_el_avance_lento() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&gestion).unwrap();
        let (tx_emp, rx_emp) = std::sync::mpsc::channel();
        let (tx_sol, rx_sol) = std::sync::mpsc::channel();
        let programados = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let falsas = FalsasConAvance {
            falsas: Falsas {
                forja: FakeGitHub::default().with(
                    "api repos/o/a/pulls/7",
                    Ok(r#"{"state":"open","head":{"sha":"f00f00"}}"#),
                ),
                git: FalsoGit::default(),
                entrega: ("ok".to_string(), String::new()),
                fusion: ("ok".to_string(), "F f00f00".to_string()),
            },
            empezado: tx_emp,
            soltar: rx_sol,
            programados: std::sync::Arc::clone(&programados),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let gestion_hilo = gestion.clone();
        let id_hilo = id.clone();
        let hilo = std::thread::spawn(move || {
            ejecutar_una(
                &gestion_hilo,
                &id_hilo,
                &falsas,
                None,
                Path::new("/fake/tool"),
            )
        });
        rx_emp
            .recv_timeout(Duration::from_secs(30))
            .expect("the slow advance starts");
        // The row closes while the advance is still blocked above.
        let tope = Instant::now() + Duration::from_secs(10);
        loop {
            if fila(&gestion, &id).estado == "ok" {
                break;
            }
            assert!(
                Instant::now() < tope,
                "the row stays open while the slow advance runs"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            programados.load(Ordering::SeqCst),
            1,
            "one advance scheduled for the merge"
        );
        tx_sol.send(()).expect("release the slow advance");
        let (estado, _) = hilo.join().expect("worker joins").expect("worker runs");
        assert_eq!(estado, "ok");
        assert_eq!(fila(&gestion, &id).estado, "ok");
    }

    /// MERGE-CIERRA-ANTES-DE-SKILL: one batch turn, even with every member
    /// fused, schedules a single advance after all rows closed.
    #[test]
    fn el_lote_programa_un_solo_avance_para_todos_sus_miembros() {
        use std::sync::atomic::Ordering;
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let (gestion, root) = cola_nueva(&dir);
        let lider = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        // Another PR: since a new head replaces its PR's waiting row
        // (#1974), a second head of PR 7 would replace the leader.
        let mut otro = nuevo_merge("/fake/proj", "f00f01", &root);
        otro.pr = Some(8);
        otro.ticket = Some("EJ-3".to_string());
        otro.extra.insert(
            "origen".to_string(),
            json!({"request_id": "EJ-3--PM-x--1", "pr": 8}),
        );
        let miembro = cola_io::enqueue(&gestion, otro, &iso_fija())
            .expect("enqueue")
            .fila
            .id;
        let programados = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let falsas = FalsasLote {
            cierres: vec![
                (lider.clone(), "ok".to_string(), "F a".to_string()),
                (miembro.clone(), "ok".to_string(), "F b".to_string()),
            ],
            lider: ("ok".to_string(), "F a".to_string()),
            programados: std::sync::Arc::clone(&programados),
        };
        let (estado, _) = ejecutar_una(&gestion, &lider, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "ok");
        assert_eq!(
            programados.load(Ordering::SeqCst),
            1,
            "one advance for the whole turn"
        );
        assert_eq!(fila(&gestion, &lider).estado, "ok");
        assert_eq!(fila(&gestion, &miembro).estado, "ok");
    }

    /// MERGE-CIERRA-ANTES-DE-SKILL: a red merge schedules no advance; the
    /// row still closes red.
    #[test]
    fn un_merge_rojo_no_programa_avance() {
        use std::sync::atomic::Ordering;
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let (gestion, root) = cola_nueva(&dir);
        let programados = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let falsas = FalsasConAvance {
            falsas: Falsas {
                forja: FakeGitHub::default().with(
                    "api repos/o/a/pulls/7",
                    Ok(r#"{"state":"open","head":{"sha":"f00f00"}}"#),
                ),
                git: FalsoGit::default(),
                entrega: ("ok".to_string(), String::new()),
                fusion: ("rojo".to_string(), "suite roja".to_string()),
            },
            empezado: std::sync::mpsc::channel().0,
            soltar: {
                let (tx, rx) = std::sync::mpsc::channel();
                let _ = tx.send(());
                rx
            },
            programados: std::sync::Arc::clone(&programados),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "rojo");
        assert_eq!(fila(&gestion, &id).estado, "rojo");
        assert_eq!(
            programados.load(Ordering::SeqCst),
            0,
            "no advance for a red merge"
        );
    }

    /// A row rewritten behind the door: estado and owner, like the queue
    /// leaves them.
    fn reescribir(gestion: &Path, id: &str, estado: &str, dueno: Option<i64>) {
        cola_io::con_bloqueo(gestion, || {
            let mut filas = cola_io::leer(gestion).expect("queue reads");
            let fila = filas.iter_mut().find(|p| p.id == id).expect("row");
            fila.estado = estado.to_string();
            match dueno {
                Some(pid) => {
                    fila.resto.insert("dueno".into(), json!(pid));
                }
                None => {
                    fila.resto.remove("dueno");
                }
            }
            cola_io::escribir(gestion, &filas).expect("queue writes");
            Ok(())
        })
        .expect("rewrite");
    }

    /// Gates that panic when called: a refused run must never reach them.
    fn ciegas() -> Falsas {
        Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default(),
            entrega: ("ok".to_string(), String::new()),
            fusion: ("ok".to_string(), String::new()),
        }
    }

    fn cola_nueva(dir: &tempfile::TempDir) -> (PathBuf, PathBuf) {
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&gestion).unwrap();
        (gestion, root)
    }

    // GATE-PRIORIDAD-RANURA: `gate_cola ejecutar` on a `rojo` row refuses
    // and runs nothing (2026-12-14: a hand-run red row held a heavy slot
    // 10+ minutes for a result nothing used).
    #[test]
    fn ejecutar_rechaza_fila_roja_sin_correr_nada() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let (gestion, root) = cola_nueva(&dir);
        let id = cola_io::enqueue(
            &gestion,
            nuevo_entrega("/fake/proj", "abc123", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        reescribir(&gestion, &id, "rojo", None);
        let (estado, detalle) =
            ejecutar_una(&gestion, &id, &ciegas(), None, Path::new("/fake/tool"))
                .expect("worker answers");
        assert_eq!(estado, "error");
        assert!(detalle.contains("rojo"), "{detalle}");
        assert!(detalle.contains("re-entrega"), "{detalle}");
        assert_eq!(fila(&gestion, &id).estado, "rojo", "the row is untouched");
    }

    // GATE-PRIORIDAD-RANURA: the merge refusal names `mergear`.
    #[test]
    fn ejecutar_rechaza_merge_rojo_diciendo_mergear() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let (gestion, root) = cola_nueva(&dir);
        let id = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        reescribir(&gestion, &id, "rojo", None);
        let (estado, detalle) =
            ejecutar_una(&gestion, &id, &ciegas(), None, Path::new("/fake/tool"))
                .expect("worker answers");
        assert_eq!(estado, "error");
        assert!(detalle.contains("mergear"), "{detalle}");
        assert_eq!(fila(&gestion, &id).estado, "rojo", "the row is untouched");
    }

    // GATE-PRIORIDAD-RANURA: `corriendo` by another owner is not ours.
    #[test]
    fn ejecutar_rechaza_corriendo_de_otro_dueno() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let (gestion, root) = cola_nueva(&dir);
        let id = cola_io::enqueue(
            &gestion,
            nuevo_entrega("/fake/proj", "abc123", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let ajeno = i64::from(u32::MAX);
        assert_ne!(ajeno, i64::from(std::process::id()));
        reescribir(&gestion, &id, "corriendo", Some(ajeno));
        let (estado, detalle) =
            ejecutar_una(&gestion, &id, &ciegas(), None, Path::new("/fake/tool"))
                .expect("worker answers");
        assert_eq!(estado, "error");
        assert!(detalle.contains("corriendo"), "{detalle}");
        let fila = fila(&gestion, &id);
        assert_eq!(fila.estado, "corriendo", "the row is untouched");
        assert_eq!(
            fila.resto.get("dueno").and_then(Value::as_i64),
            Some(ajeno),
            "the owner is untouched"
        );
    }

    // GATE-PRIORIDAD-RANURA: `corriendo` by this own runner still runs (the
    // paso flow: claim, launch, the child runs its own row).
    #[test]
    fn ejecutar_acepta_corriendo_del_propio_corredor() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let (gestion, root) = cola_nueva(&dir);
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default().con("rev-parse --verify abc123^{commit}", Ok("abc123")),
            entrega: ("ok".to_string(), String::new()),
            fusion: ("ok".to_string(), String::new()),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_entrega("/fake/proj", "abc123", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        reescribir(
            &gestion,
            &id,
            "corriendo",
            Some(i64::from(std::process::id())),
        );
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "ok");
        assert_eq!(fila(&gestion, &id).estado, "ok");
    }

    /// A real project with a passing delivery gate and one commit:
    /// `(project dir, head)`.
    fn proyecto_verde() -> (tempfile::TempDir, String) {
        let project = tempfile::tempdir().unwrap();
        let p = project.path();
        let run = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(p)
                .args(args)
                .output()
                .expect("git runs");
            assert!(out.status.success(), "{args:?}");
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.email", "t@t"]);
        run(&["config", "user.name", "t"]);
        std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
        std::fs::create_dir_all(p.join("fx")).unwrap();
        std::fs::write(
            p.join(".agent-relay/proyecto.toml"),
            "gate_entrega = [\"mkdir -p r && cp fx/pass.xml r/a.xml\"]\njunit = [\"r/a.xml\"]\n\n[entrega.mapas]\norientar = [\"mcview --orient\"]\n",
        )
        .unwrap();
        relay_gate::arbol_generado::escribir_vigente(p).unwrap();
        std::fs::write(
            p.join("fx/pass.xml"),
            r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="a"/></testsuite>"#,
        )
        .unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "base"]);
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(p)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (project, head)
    }

    /// The production delivery gate through the queue: a real repo, the real
    /// `delivery::deliver` callee and the projected receipt.
    #[test]
    fn entrega_real_por_cola_proyecta_recibo() {
        let home = home_aislado_con_un_slot();
        sin_despertar();
        let (project, head) = proyecto_verde();
        let gestion = tempfile::tempdir().unwrap();
        let inbox = tempfile::tempdir().unwrap();
        let p = project.path();
        let root = inbox.path().join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        let identidad = json!({"id": "EJ-1--PM-x--1", "status": "en_gate", "project": p,
            "branch": "dev/EJ-1--PM-x--1", "base": head, "gestion": gestion.path(),
            "directory": p, "session": "ses-1"});
        std::fs::write(
            root.join(".lanzar").join("EJ-1--PM-x--1.delivery"),
            identidad.to_string(),
        )
        .unwrap();
        let produccion = Produccion {
            tool: p.to_path_buf(),
            home: Some(home.path().to_path_buf()),
            // Injected: the unit test never reads the host disk.
            disco: Disco::Fija {
                libre_gb: f64::INFINITY,
                min_gb: 0.0,
            },
        };
        let id = cola_io::enqueue(
            gestion.path(),
            nuevo_entrega(&p.display().to_string(), &head, &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, detalle) =
            ejecutar_una(gestion.path(), &id, &produccion, None, p).expect("worker runs");
        assert_eq!((estado.as_str(), detalle.as_str()), ("ok", ""));
        let fila = fila(gestion.path(), &id);
        assert_eq!(fila.estado, "ok");
        // FUENTE-UNICA-R4: the green delivery projects its receipt into the
        // table only; the staged legacy file is untouched on disk.
        // A green gate merges into the receipt: the launch identity stays,
        // or registrar-pr / integrar / descartar reject the delivery.
        let base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
        let pid = relay_core::ids::PedidoId::nuevo("EJ-1--PM-x--1").unwrap();
        let recibo: Value = relay_log::mostrar_recibo(&base, &root, &pid)
            .unwrap()
            .expect("the green delivery projects its receipt row");
        assert_eq!(recibo["status"], "delivered");
        assert_eq!(recibo["commit"], Value::from(head.clone()));
        for clave in [
            "project",
            "branch",
            "base",
            "gestion",
            "directory",
            "session",
        ] {
            assert_eq!(
                recibo[clave], identidad[clave],
                "{clave} survives the green gate"
            );
        }
        let libro: Vec<Value> = relay_log::gate::rows_for(gestion.path());
        assert_eq!(libro.len(), 1);
    }

    /// The `[listo]` notice a mailbox received, without the class mark.
    fn listo(root: &Path) -> String {
        let texto = std::fs::read_to_string(root.join("PM-x.md")).unwrap_or_default();
        let desde = texto
            .find("[listo]")
            .map(|i| &texto[i..])
            .unwrap_or_default();
        desde
            .split(" {clase:")
            .next()
            .unwrap_or_default()
            .to_string()
    }

    /// The event types of `id` in `root`'s log, in order: the delivery
    /// transitions both lanes must record identically.
    fn tipos(root: &Path, id: &str) -> Vec<String> {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
        let mut consulta = base
            .prepare("SELECT tipo FROM eventos WHERE pedido = ?1 ORDER BY id")
            .unwrap();
        let filas = consulta.query_map([id], |f| f.get::<_, String>(0)).unwrap();
        filas.map(Result::unwrap).collect()
    }

    /// D10 ENTREGA-UN-REGISTRO: a green delivery through the queue and the
    /// inline registration produce the same receipt events and the same
    /// `[listo]` notice.
    #[test]
    fn queue_and_inline_lanes_record_the_same_delivery() {
        let home = home_aislado_con_un_slot();
        sin_despertar();
        let (project, head) = proyecto_verde();
        let gestion = tempfile::tempdir().unwrap();
        let p = project.path();
        let identidad = |id: &str| {
            json!({"id": id, "ticket": "EJ-1", "status": "en_gate", "project": p,
                "branch": format!("dev/{id}"), "base": head, "gestion": gestion.path(),
                "directory": p, "session": "ses-1", "harness": "opencode", "pm": "PM-x"})
        };

        // Queued lane: the production gate worker records the delivery.
        let cola = tempfile::tempdir().unwrap();
        let root_cola = cola.path().join("inbox");
        std::fs::create_dir_all(root_cola.join(".lanzar")).unwrap();
        let id_cola = "EJ-1--PM-x--1";
        std::fs::write(
            root_cola
                .join(".lanzar")
                .join(format!("{id_cola}.delivery")),
            identidad(id_cola).to_string(),
        )
        .unwrap();
        let produccion = Produccion {
            tool: p.to_path_buf(),
            home: Some(home.path().to_path_buf()),
            disco: Disco::Fija {
                libre_gb: f64::INFINITY,
                min_gb: 0.0,
            },
        };
        let fila_id = cola_io::enqueue(
            gestion.path(),
            nuevo_entrega(&p.display().to_string(), &head, &root_cola),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, detalle) =
            ejecutar_una(gestion.path(), &fila_id, &produccion, None, p).expect("worker runs");
        assert_eq!((estado.as_str(), detalle.as_str()), ("ok", ""));

        // Inline lane: the same registration the worktree delivery runs.
        let inline = tempfile::tempdir().unwrap();
        let root_inline = inline.path().join("inbox");
        std::fs::create_dir_all(root_inline.join(".lanzar")).unwrap();
        let id_inline = "EJ-1--PM-x--2";
        let identidad_inline = identidad(id_inline);
        std::fs::write(
            root_inline
                .join(".lanzar")
                .join(format!("{id_inline}.delivery")),
            identidad_inline.to_string(),
        )
        .unwrap();
        crate::dev_worktree_entregar_pasos::registrar_entrega(
            &root_inline,
            id_inline,
            &identidad_inline,
            &head,
            "gate verde",
            crate::dev_worktree_entregar_pasos::Retiro::Lanzado,
        )
        .expect("inline registration");

        let recibo = |root: &Path, id: &str| {
            let mut r = relay_log::receipt_at(root, id).expect("receipt");
            let m = r.as_object_mut().unwrap();
            m.remove("id");
            // Per-attempt identity and the close stamp that reads the clock.
            m.remove("branch");
            m.remove("cierre_en");
            r
        };
        assert_eq!(recibo(&root_cola, id_cola), recibo(&root_inline, id_inline));
        assert_eq!(
            recibo(&root_cola, id_cola)["mapas"],
            crate::dev_worktree_entregar_pasos::SIN_REGISTRO,
            "the map note enters the queued receipt"
        );
        assert_eq!(listo(&root_cola), listo(&root_inline));
        assert!(listo(&root_cola).starts_with("[listo] EJ-1 "));
        assert_eq!(tipos(&root_cola, id_cola), tipos(&root_inline, id_inline));
    }

    #[test]
    fn a_pr_merged_outside_the_queue_closes_its_row_without_a_gate() {
        use relay_core::ids::Sha;
        use relay_git::github::pulls::Vista;
        let head = Sha::nuevo("a".repeat(40)).unwrap();
        let vista = |abierta: bool, mergeada: bool, merge: Option<String>| Vista {
            head: head.clone(),
            abierta,
            mergeada,
            merge,
        };
        // Merged: the row's turn runs the one close on the merge commit.
        let merge = "b".repeat(40);
        assert_eq!(
            clasificar_fuera(1599, &vista(false, true, Some(merge.clone()))),
            Some(Fuera::Mergeada(merge.clone()))
        );
        // Merged without a readable merge sha: no gate, no close either.
        assert!(matches!(
            clasificar_fuera(1599, &vista(false, true, None)),
            Some(Fuera::Cerrada(d)) if d.contains("mergeada sin sha")
        ));
        // Closed without merge: nothing to gate; the reconciler discards it.
        assert!(matches!(
            clasificar_fuera(1599, &vista(false, false, None)),
            Some(Fuera::Cerrada(d)) if d.contains("PR #1599")
        ));
        // Open: the chain runs its gate.
        assert_eq!(clasificar_fuera(1599, &vista(true, false, None)), None);
    }

    #[test]
    fn only_a_live_delivery_goes_back_to_lanzado() {
        // The retry chain owns a `Caido` receipt: `Reintentado` (a new
        // attempt), never a direct write-back over the dead attempt.
        assert!(!write_back_lanzado(Some("sin_entrega")));
        for estado in [None, Some("en_gate"), Some("encolado"), Some("lanzado")] {
            assert!(write_back_lanzado(estado), "{estado:?} still writes back");
        }
    }

    #[test]
    fn a_caido_receipt_is_not_the_gate_write_back_business() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        let id = "EJ-9--PM-x--9";
        let caido = json!({"id": id, "status": "sin_entrega", "branch": "dev/x"});
        std::fs::write(
            root.join(".lanzar").join(format!("{id}.delivery")),
            caido.to_string(),
        )
        .unwrap();
        best_effort_lanzado(root, id);
        let tras =
            std::fs::read_to_string(root.join(".lanzar").join(format!("{id}.delivery"))).unwrap();
        assert_eq!(tras, caido.to_string(), "a Caido receipt never resurrects");
    }
}
