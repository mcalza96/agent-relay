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

use relay_engine::rework::{Obra, Reaccion};
use relay_engine_motor::cola_puertas::{
    close_after_merge, project_of, root_of, typed_verdict, Place,
};
use relay_gate::cola::{self, Entrada};
use relay_gate::{
    cola_estado, cola_io, cola_linea, cola_reintento, delivery,
    evidencia::{self, FilaJuez},
    tree::Disco,
};
use relay_git::arbol::{Git, GitCli};
use relay_git::fusion::traer_main;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const USO: &str = "uso: relay gate_cola ejecutar <gestion> <id>";

/// How long a row deferred without a verdict (a running forge check,
/// MERGE-ESPERA-CI; low disk, GATE-DISCO-SE-REINTENTA) stays unclaimed
/// before the queue looks at it again.
const ESPERA_POLL_S: f64 = 60.0;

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

impl Puertas for Produccion {
    fn entrega(&self, gestion: &Path, fila: &Entrada) -> (String, String) {
        relay_engine_motor::cola_puertas::entrega(
            &self.tool,
            self.home.clone(),
            self.disco,
            gestion,
            fila,
            &|f, sha| registrar_entrega_de_cola(f, sha),
        )
        .row()
    }

    fn fusion(&self, gestion: &Path, fila: &Entrada) -> (String, String) {
        relay_engine_motor::cola_puertas::fusion(&self.tool, self.disco, gestion, fila).row()
    }

    fn lote(&self, gestion: &Path, fila: &Entrada) -> Option<LoteEjecutado> {
        lote_turno(&self.tool, self.disco, gestion, fila)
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

/// The merge lane's batch turn (MERGE-EN-LOTE): with 2+ waiting merge
/// rows of the same project that could each merge alone
/// ([`crate::lote_admision::Admission`]), one chain and one suite. `None` keeps
/// the single path byte for byte (batch of 1 included).
fn lote_turno(tool: &Path, disco: Disco, gestion: &Path, fila: &Entrada) -> Option<LoteEjecutado> {
    use relay_engine_merge::merge_lote::{fusionar_lote, DestinoMiembro, Miembro, TOPE_LOTE};
    let root = root_of(fila)?;
    let project = project_of(fila);
    let base = match texto(fila, "base").filter(|b| !b.is_empty()) {
        Some(base) => base,
        None => traer_main(&GitCli, &project).ok()?.as_str().to_string(),
    };
    let filas = cola_io::leer(gestion).ok()?;
    let place = Place {
        project: project.clone(),
        gestion: gestion.to_path_buf(),
        root: root.clone(),
        tool: tool.to_path_buf(),
        disco,
    };
    let admission = crate::lote_admision::Admission {
        place: &place,
        base: &base,
        forge: &relay_git::github::GhCli,
        now: relay_core::entorno::epoch_now(),
    };
    let ids = cola::lote_candidatos(&filas, &fila.id, &|p| admission.admits(p), TOPE_LOTE);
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
        lugar: place,
        sellos: sellos.clone(),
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
            DestinoMiembro::Fusionado { .. }
                | DestinoMiembro::Rojo { .. }
                | DestinoMiembro::Retirado { .. }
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
                let _ = typed_verdict(&root, numero, &cabeza, true);
                let detalle = match frescas.iter().find(|p| &p.id == id) {
                    Some(fila_m) => match close_after_merge(fila_m, &root, numero, fusion) {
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
                let _ = typed_verdict(&root, numero, &cabeza, false);
                cierres.push((id.clone(), "rojo".to_string(), detalle.clone()));
            }
            DestinoMiembro::Retirado { detalle } => {
                // Withdrawn by the merge veto: `reemplazado` closes the
                // row, no red notice, no round, no re-queue.
                cierres.push((id.clone(), "reemplazado".to_string(), detalle.clone()));
            }
            DestinoMiembro::EnCola => {
                devoluciones.push((
                    id.clone(),
                    "vuelve a la cola: el lote terminó antes de su turno".to_string(),
                ));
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

/// The world of a batch (MERGE-EN-LOTE): one merge gate per tested Fi,
/// measured from the main of the batch and attributed to the Fi's own PR.
struct MundoLoteProd {
    lugar: Place,
    /// `(fila, pr, head, candados_ok)` of every attempted member, in queue
    /// order.
    sellos: Vec<(String, u64, String, Option<String>)>,
}

impl relay_engine_merge::merge_lote::MundoLote for MundoLoteProd {
    fn puerta(
        &self,
        numero: u64,
        fusion: &str,
        base: &str,
        origen: &str,
        vivos: &[(u64, &str)],
    ) -> relay_engine_merge::merge_cadena::Puerta {
        let candados_ok = self
            .sellos
            .iter()
            .find(|(_, n, _, _)| *n == numero)
            .and_then(|(_, _, _, c)| c.clone());
        let lote = delivery::Lote {
            origen: origen.to_string(),
            sellos: self
                .sellos
                .iter()
                .filter_map(|(_, _, head, c)| Some((head.clone(), c.clone()?)))
                .collect(),
        };
        // The batch carries no per-row wait in `sellos`: 0.0.
        self.lugar.gate(
            numero,
            candados_ok,
            0.0,
            (fusion, base, None),
            Some(lote),
            vivos,
        )
    }

    fn head_actual(&self, numero: u64) -> Option<String> {
        self.lugar.current_head(numero)
    }

    fn veto_de(&self, numero: u64, fila: &str) -> Option<String> {
        self.lugar.veto(numero, fila)
    }

    fn publicar(&self, fila: &str, campos: Value) {
        self.lugar.publish(fila, campos);
    }
}

/// Records a green queued delivery through the one delivery registration
/// (`dev_worktree_entregar_pasos::registrar_entrega`): the same receipt
/// write, map note, `[listo]` notice, release and supersede the inline lane
/// produces. Its entry is the live receipt, the document the write merges
/// into, so the launch identity (`project`, `branch`, `base`, `directory`,
/// `session`...) stays and `registrar-pr`, `integrar` and `descartar`
/// still match it.
fn registrar_entrega_de_cola(fila: &Entrada, sha: &str) -> Result<(), String> {
    let (Some(root), Some(id)) = (root_of(fila), texto(fila, "request_id")) else {
        return Ok(());
    };
    let entry = relay_log::receipt_at(&root, &id).unwrap_or(Value::Null);
    crate::dev_worktree_entregar_pasos::registrar_entrega(&root, &id, &entry, sha, "gate verde")
        .map(|_| ())
}

/// Whether the project motor integrates the delivery (MOTOR-ENCENDER).
/// Tolerant read: the gate must not reject a checkout that already carries
/// the judged head's newest keys (GATE-CONFIG-HEAD).
fn motor_integra(project: &Path) -> bool {
    relay_config::motor_encendido(project)
}

/// `rojo` becomes `rojo-base` when every failure of the row already fails on
/// main: the PR waits for the fix, like `evidence.clasificar`.
fn clasificar(gestion: &Path, fila: &Entrada, estado: &str) -> String {
    if estado != "rojo" {
        return estado.to_string();
    }
    let project = project_of(fila);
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
            juez
        })
        .find(|juez| {
            evidencia::rojo_real(juez)
                && shas
                    .iter()
                    .flatten()
                    .any(|s| &juez.sha == s || juez.sha_dev.as_deref() == Some(s.as_str()))
        });
    let Some(juez) = fila_juez else {
        return estado.to_string();
    };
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
    if evidencia::clasificar(estado, Some(&juez), &evidencia::fallos_en(&filas, &arbol)) {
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
        // A fresh claim spends the previous low-disk wait: this run
        // re-reads the disk and re-stamps the wait only if it is still
        // short (the `ci_*` fields stay: `ci_espera_desde` bounds the
        // forge-check wait across claims).
        fila.resto.remove("disco_libre_gb");
        fila.resto.remove("disco_min_gb");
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
    if root_of(&final_fila).is_none() || final_fila.resto.get("cierre-pendiente").is_some() {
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

/// Give a claimed row back to the queue unclaimed, with no verdict:
/// `encolado` again, owner fields released and due after `espera_s`, so
/// other rows advance and this one is only re-read when its wait may
/// have moved. The row's wait fields stay (`ci_*` for a forge check;
/// `disco_libre_gb`/`disco_min_gb` for low disk): they carry the wait
/// for `relay estado`. Its `encolado_ts` also stays: the queue orders
/// by it, and `no_antes_de` alone already makes the other rows advance.
fn diferir_a_la_cola(
    gestion: &Path,
    fila: &Entrada,
    detalle: &str,
    espera_s: f64,
) -> Result<(), String> {
    let ahora = relay_core::entorno::epoch_now();
    cola_io::con_bloqueo(gestion, || {
        let mut filas = cola_io::leer(gestion)?;
        let Some(f) = filas.iter_mut().find(|p| p.id == fila.id) else {
            return Err(relay_gate::Error::Payload("pedido ausente".to_string()));
        };
        f.estado = "encolado".to_string();
        for campo in relay_core::proceso::CAMPOS_DUENO {
            f.resto.remove(campo);
        }
        f.resto.remove("inicio");
        f.resto.remove("inicio_ts");
        f.resto.insert("detalle".into(), json!(detalle));
        f.resto
            .insert(cola_reintento::NO_ANTES_DE.into(), json!(ahora + espera_s));
        cola_io::escribir(gestion, &filas)?;
        Ok(())
    })
    .map_err(|e| e.to_string())
}

/// The request a row carries: its own `request_id`, else the merge
/// origin's, else its ticket, else the gate id.
fn pedido_de(fila: &Entrada) -> String {
    if let Some(id) = texto(fila, "request_id") {
        return id;
    }
    if let Some(id) = fila
        .resto
        .get("origen")
        .and_then(|o| o.get("request_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return id.to_string();
    }
    fila.ticket
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| fila.id.clone())
}

/// Free/floor GB of a low-disk wait, formatted like the door's detail
/// (`5.0 GB libres < 20 GB`): the numbers the door stamped on the queued
/// row win; the detail's own figures are the fallback; else `?`.
fn cifras_disco(fila: &Entrada, detalle: &str) -> (String, String) {
    let libre = fila.resto.get("disco_libre_gb").and_then(Value::as_f64);
    let minimo = fila.resto.get("disco_min_gb").and_then(Value::as_f64);
    if let (Some(libre), Some(minimo)) = (libre, minimo) {
        return (format!("{libre:.1}"), format!("{minimo:.0}"));
    }
    let antes = detalle.split(" GB libres < ").next().unwrap_or_default();
    let libre_txt = antes.split_whitespace().next_back().unwrap_or_default();
    let minimo_txt = detalle
        .split(" GB libres < ")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .unwrap_or_default();
    let libre = if libre_txt.parse::<f64>().is_ok() {
        libre_txt.to_string()
    } else {
        "?".to_string()
    };
    let minimo = if minimo_txt.parse::<f64>().is_ok() {
        minimo_txt.to_string()
    } else {
        "?".to_string()
    };
    (libre, minimo)
}

/// GATE-SIN-ESPACIO-AVISA: a row deferred for low disk says so to the
/// supervisor once per gate row (`bloqueo`), naming the request, the gate
/// id and the free/floor GB. The send dedups on `(gate id, disco)` in the
/// mailbox key store ([`relay_avisos::envio::enviar`]), so retries of the
/// same row send nothing more. Best-effort: the caller has already put
/// the row back in the queue, and a failed send only logs.
fn avisar_disco_bajo(gestion: &Path, fila: &Entrada, detalle: &str, relay: Option<&Path>) {
    let Some(root) = root_of(fila) else {
        eprintln!("aviso: disco bajo gate {}: la fila no trae root", fila.id);
        return;
    };
    // The door stamped the numbers on the queued row (the claim spent the
    // previous wait, so this run's snapshot lacks them): read them fresh.
    let fresca = cola_io::leer(gestion)
        .ok()
        .and_then(|filas| filas.into_iter().find(|p| p.id == fila.id))
        .unwrap_or_else(|| fila.clone());
    let (libre, minimo) = cifras_disco(&fresca, detalle);
    let pedido = pedido_de(&fresca);
    let texto_aviso = format!(
        "[bloqueo] gate {gate} frenado por disco bajo: pedido {pedido}, gate {gate}, \
         {libre} GB libres < {minimo} GB de mínimo. {detalle}",
        gate = fila.id,
    );
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: root.clone(),
        relay: relay.map(Path::to_path_buf),
    };
    let envio = relay_avisos::envio::Envio {
        clase: "bloqueo",
        remitente: "gate-cola",
        texto: &texto_aviso,
        ticket: Some(&pedido),
        pr: fila.pr,
        pm: None,
        objeto: Some(&fila.id),
        head: Some("disco"),
        hecho: None,
    };
    if let Err(e) = relay_avisos::envio::enviar(&root, &envio, &entorno) {
        eprintln!("aviso: disco bajo gate {}: {e}", fila.id);
    }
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
                if let Some(root) = root_of(&fila) {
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
    // MERGE-ESPERA-CI / GATE-DISCO-SE-REINTENTA: a check still running
    // (or the forge not answering), or low disk before the gate started,
    // is no verdict: the row goes back to `encolado` unclaimed, due again
    // after the poll, and the next rows advance. No verdict is recorded
    // and no round is spent. Low disk additionally raises its one
    // `bloqueo` notice per row (GATE-SIN-ESPACIO-AVISA); the CI wait
    // stays silent.
    let diferir = (fila.tipo == "merge" && estado == "esperando-ci") || estado == "esperando-disco";
    if diferir {
        if let Err(e) = diferir_a_la_cola(gestion, &fila, &detalle, ESPERA_POLL_S) {
            eprintln!("gate_cola ejecutar: diferir a la cola: {e}");
        }
        // Only after the row is back in the queue, and only for low disk:
        // a failed notice never holds the row out of the queue.
        if estado == "esperando-disco" {
            avisar_disco_bajo(gestion, &fila, &detalle, relay);
        }
        if let Some(relay) = relay {
            relay_engine_entrega::merge_encolar::despertar_drenador(gestion, relay);
        }
        return Ok(("encolado".to_string(), detalle));
    }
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
        if let Some(root) = root_of(&fila) {
            puertas.schedule_skill_advance(&root);
        }
    }
    // The close of a gate run fires the per-test notice pass: the run's row
    // is already recorded, and the pass itself caps repeats while an encargo
    // stays open.
    crate::gate_tests_avisar::tras_cierre(gestion);
    Ok(salida)
}

/// The re-queue effect of the one red reaction, for both gate lanes: the
/// same head back through the one merge point.
fn reencolar_mismo_head(
    root: &Path,
    pedido: &str,
    r: &relay_engine::rework::Reencolo,
    exe: &Path,
) -> Result<String, String> {
    relay_engine_entrega::merge_encolar::reencolar_mismo_head(
        root, pedido, &r.project, &r.ticket, &r.pm, r.pr, &r.head, exe,
    )
}

/// Whether the dev of `id` still lives, by the one liveness owner
/// (`relay_engine::efectos_motor::sesion_viva`, declared in
/// `proyecto.toml`): a receipt with no session, or an ended one, never
/// lives; an unanswerable harness stays alive (fail closed).
fn dev_vivo(root: &Path, id: &str) -> bool {
    let doc = relay_log::receipt_at(root, id).unwrap_or(Value::Null);
    relay_engine::efectos_motor::sesion_viva(root, &doc)
}

/// The projected state name of `id`, when a projection exists.
fn estado_proyeccion(root: &Path, id: &str) -> Option<String> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root))?;
    let pid = relay_core::ids::PedidoId::nuevo(id).ok()?;
    relay_log::proyeccion::leer(&base, &pid)
        .ok()?
        .map(|p| p.estado().nombre().to_string())
}

/// Records the delivery gate's red as the order's return (`Devuelto` with
/// the gate-red cause): the move from the working/delivered/review window
/// (`Trabajando`, `Entregado`, `EnRevision`, `PrAbierta`, `Approved`) to `Devuelto`
/// that the one reaction consumes, with the gate detail as its motive.
fn registrar_devuelto_entrega(root: &Path, id: &str, motivo: &str) -> Result<usize, String> {
    use relay_core::evento::{Evento, ReturnCause};
    relay_engine_entrega::cohorte_eventos::registrar_pedidos(
        root,
        &[id.to_string()],
        "gate-cola",
        &relay_core::tiempo::ahora_iso(),
        |pedido, actor, en| Evento::Devuelto {
            pedido,
            motivo: motivo.to_string(),
            actor,
            en,
            cause: Some(ReturnCause::MergeRed),
        },
    )
}

/// A red delivery whose dev has ended: record the return once and run
/// the one red reaction. A relaunched attempt already queued (`Encolado`)
/// is the dedup: the same row processed twice leaves one rework.
/// `Trabajando` is not: a first delivery stays there until its gate is
/// green, and the caller already ruled out a live dev. Taken or escalated, the reaction's own prompt /
/// commitment is the notice; only an ignored or failed reaction falls
/// back to the status line, always with the PO mailbox among its
/// destinations (never silence).
fn entrega_roja_al_dev(
    gestion: &Path,
    root: &Path,
    fila: &Entrada,
    causa: &str,
    id: &str,
) -> Option<String> {
    let proyectado = estado_proyeccion(root, id);
    if proyectado.as_deref() == Some("Encolado") {
        return None;
    }
    if matches!(
        proyectado.as_deref(),
        Some("Trabajando" | "Entregado" | "EnRevision" | "PrAbierta" | "Approved")
    ) {
        if let Err(e) = registrar_devuelto_entrega(root, id, causa) {
            eprintln!("aviso: entrega {id}: {e}");
        }
    }
    match relay_engine::rework::reaccionar_al_rojo(root, id, &reencolar_mismo_head) {
        Ok(Reaccion::Rework(Obra::Ignorado)) => {
            aviso_linea(gestion, root, fila, "rojo", causa, true)
        }
        Ok(_) => None,
        Err(e) => {
            eprintln!("aviso: rework {id}: {e}");
            aviso_linea(gestion, root, fila, "rojo", causa, true)
        }
    }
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
    let root = root_of(fila)?;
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
    // A merge without a verdict is never the PR's: whatever the cause, it
    // reaches the supervisor here and not the red alarm below. A row that is
    // not retried at all (credentials, PR gone) keeps its own notice.
    if estado == "interrumpido"
        && (cola_reintento::sin_resultados(Some(fila), &causa)
            || (fila.tipo == "merge" && !cola_reintento::es_fallo_sin_reintento(fila)))
    {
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
    if estado == "rojo" && fila.tipo == "entrega" {
        // ENTREGA-ROJA-AL-DEV: a red delivery whose dev has ended (it
        // queued the delivery and closed its session) enters the one red
        // reaction below instead of a status line to `quien` — empty
        // since the PMs retired, so the red was silence. A dev still
        // alive sees the red in its own `entregar` output and is never
        // relaunched here. Only `rojo` enters: `interrumpido`,
        // `rojo-base` (returned just below) and infrastructure `error`
        // never spend a round nor relaunch the dev.
        if let Some(id) = texto(fila, "request_id") {
            if !dev_vivo(&root, &id) {
                return entrega_roja_al_dev(gestion, &root, fila, &causa, &id);
            }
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
                        &reencolar_mismo_head,
                    ) {
                        Ok(Reaccion::Rework(Obra::Ignorado | Obra::Escalado)) => {}
                        Ok(_) => tomado = true,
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
    aviso_linea(gestion, &root, fila, estado, &causa, false)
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
    al_po: bool,
) -> Option<String> {
    let filas = cola_io::leer(gestion).unwrap_or_default();
    let libro: Vec<Value> = relay_log::gate::rows_for(gestion);
    let integra = fila.tipo == "entrega" && estado == "ok" && motor_integra(&project_of(fila));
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
        relay: relay_core::entorno::exe_actual(),
    };
    let po = Some(relay_config::po_de_en(root)).filter(|b| !b.is_empty());
    let mut destinos = vec![fila.quien.clone().filter(|q| !q.is_empty())];
    // A merge always reaches the PO box; `al_po` is the delivery lane's
    // not-taken fallback (the reaction could not take the red), where
    // `quien` is empty and the PO box is the only destination that
    // cannot be silence.
    if fila.tipo == "merge" || al_po {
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
        // A non-green `[encargo]` bound for the PO box (`quien` is the PO
        // when the PMs are retired) must carry the escalation class the PO
        // mailbox admits, or the PO filter drops it silently. A green
        // delivery asks for nothing: it stays a fact there.
        let al_po = po.as_deref() == Some(buzon.as_str());
        let clase = if fila.tipo == "merge" && Some(&buzon) == po.as_ref() {
            "estado"
        } else if al_po && estado != "ok" {
            "bloqueo"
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
    let relay = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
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

    /// Declares the PO mailbox in `root` so a `bloqueo` notice resolves
    /// its supervisor destination (GATE-SIN-ESPACIO-AVISA tests).
    fn declarar_po(root: &Path) {
        std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
        std::fs::write(
            root.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n",
        )
        .unwrap();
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
        let detalle = close_after_merge(&fila, base.path(), 7, "abc").unwrap();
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
        let detalle = close_after_merge(&fila, base.path(), 7, "abc").unwrap();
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
        let dir = relay_core::fs::worktrees_root(&app).join("PO-7");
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
            gitdir.join("relay-dev.json"),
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
        let detalle = close_after_merge(&fila, &root, 7, &tip).unwrap();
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

    /// AVISOS-SOLO-ACCION (round 1): a red delivery whose owning mailbox
    /// is the PO box (PMs retired) reaches that box as the escalation
    /// class, instead of being dropped by the PO filter as `tecnico`.
    #[test]
    fn entrega_roja_al_buzon_po_llega_como_bloqueo() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&gestion).unwrap();
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default().con("rev-parse --verify abc123^{commit}", Ok("abc123")),
            entrega: ("rojo".to_string(), "tests en rojo".to_string()),
            fusion: ("ok".to_string(), String::new()),
        };
        let mut nuevo = nuevo_entrega("/fake/proj", "abc123", &root);
        nuevo.quien = Some("PO".to_string());
        let id = cola_io::enqueue(&gestion, nuevo, &iso_fija())
            .expect("enqueue")
            .fila
            .id;
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "rojo");
        let po = std::fs::read_to_string(root.join("PO.md")).unwrap_or_default();
        assert!(po.contains("[encargo]"), "{po}");
        assert!(po.contains("{clase:bloqueo}"), "{po}");
    }

    // ---- ENTREGA-ROJA-AL-DEV -------------------------------------------
    //
    // A red delivery gate whose dev has ended relaunches through the one
    // red reaction; a live dev, an interrupted run, a base red and an
    // infrastructure error never spend a round. The seed mirrors the
    // engine rework harness: a real git project, the launch log and
    // receipt, and the events up to `Entregado` through the one writer.

    const PEDIDO_EJ: &str = "EJ-1--PO-x--1";
    const COMMIT_EJ: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SESION_EJ: &str = "ses-ej-1";

    struct SemillaEntrega {
        _dir: tempfile::TempDir,
        gestion: PathBuf,
        root: PathBuf,
        fila_id: String,
    }

    /// Seeds one delivered order whose dev is alive (`dev_vivo`: its
    /// agent report is `working` under this test process) or ended
    /// (`ended` report) — the two liveness answers the one owner reads.
    fn sembrar_entrega(dev_vivo: bool) -> SemillaEntrega {
        sembrar_entrega_en(dev_vivo, "delivered")
    }

    /// [`sembrar_entrega`] with the receipt left at `ultimo` (`lanzado`, the
    /// first delivery whose gate has not been green yet, or `delivered`).
    fn sembrar_entrega_en(dev_vivo: bool, ultimo: &str) -> SemillaEntrega {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = gestion.join("inbox");
        let project = dir.path().join("app");
        std::fs::create_dir_all(root.join(".agent-relay")).unwrap();
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
        std::fs::write(gestion.join("epic-x/STATUS.md"), "| EJ-1 | reported |\n").unwrap();
        std::fs::write(
            root.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n",
        )
        .unwrap();
        relay_core::testkit::repo::git::init(
            &project,
            ".agent-relay/proyecto.toml",
            &format!("gestion = '{}'\n", gestion.display()),
        )
        .unwrap();
        let (directory, branch) = relay_engine_base::lanzamiento::ubicacion(&project, PEDIDO_EJ);
        std::fs::write(
            root.join(".lanzar/log"),
            format!(
                "{}\n",
                json!({"id": PEDIDO_EJ, "ticket": "EJ-1", "pm": "PO", "project": project,
                       "directory": directory, "branch": branch, "base": COMMIT_EJ,
                       "rama_pr": "dev/EJ-1"})
            ),
        )
        .unwrap();
        let doc = |status: &str| {
            json!({"id": PEDIDO_EJ, "ticket": "EJ-1", "branch": "dev/EJ-1",
                   "base": COMMIT_EJ, "intento": "I-1", "session": SESION_EJ,
                   "status": status, "commit": COMMIT_EJ, "por": "dev-x"})
        };
        {
            let mut base = relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
            let estados = ["pending", "lanzado", "delivered"];
            let hasta = estados.iter().position(|e| *e == ultimo).unwrap();
            for (n, status) in estados.into_iter().enumerate().take(hasta + 1) {
                relay_log::registrar_recibo(
                    &mut base,
                    &root,
                    &relay_core::ids::PedidoId::nuevo(PEDIDO_EJ).unwrap(),
                    &doc(status),
                    "2026-12-08T00:00:00Z",
                    "dev-x",
                    &format!("semilla#{n}"),
                )
                .unwrap();
            }
            // The dev's own last report: working under this process (it
            // lives), or ended (it queued the delivery and closed).
            let (reporte, proceso) = if dev_vivo {
                let pid = std::process::id();
                let inicio = relay_core::proceso::inicio(pid).unwrap_or(0);
                ("working", Some((pid, inicio)))
            } else {
                ("ended", None)
            };
            relay_log::estado_agente::reportar(
                &base,
                SESION_EJ,
                reporte,
                proceso,
                "2026-12-08T00:00:00Z",
            )
            .unwrap();
        }
        std::fs::write(
            root.join(".lanzar").join(format!("{PEDIDO_EJ}.delivery")),
            doc(ultimo).to_string(),
        )
        .unwrap();
        let dir_log = gestion.join(".sesiones/logs");
        std::fs::create_dir_all(&dir_log).unwrap();
        let ruta_log = dir_log.join("gate.log");
        std::fs::write(
            &ruta_log,
            "[gate] fase 1/1: cargo test --lib\n\
             [fase-roja] cargo test --lib\n\
             test foo::bar ... FAILED\n",
        )
        .unwrap();
        let mut nuevo = nuevo_entrega(&project.display().to_string(), COMMIT_EJ, &root);
        // PMs retired: the row names nobody, so a status line alone
        // would reach zero destinations.
        nuevo.quien = None;
        nuevo
            .extra
            .insert("request_id".to_string(), json!(PEDIDO_EJ));
        nuevo
            .extra
            .insert("log".to_string(), json!(ruta_log.display().to_string()));
        let fila_id = cola_io::enqueue(&gestion, nuevo, &iso_fija())
            .expect("enqueue")
            .fila
            .id;
        SemillaEntrega {
            _dir: dir,
            gestion,
            root,
            fila_id,
        }
    }

    fn falsas_entrega(estado: &str, detalle: &str) -> Falsas {
        Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default().con(
                &format!("rev-parse --verify {COMMIT_EJ}^{{commit}}"),
                Ok(COMMIT_EJ),
            ),
            entrega: (estado.to_string(), detalle.to_string()),
            fusion: ("ok".to_string(), String::new()),
        }
    }

    fn conteo_eventos(root: &Path, tipo: &str) -> i64 {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
        base.query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND tipo = ?2",
            rusqlite::params![PEDIDO_EJ, tipo],
            |f| f.get(0),
        )
        .unwrap()
    }

    fn estado_semilla(root: &Path) -> String {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
        relay_log::proyeccion::leer(&base, &relay_core::ids::PedidoId::nuevo(PEDIDO_EJ).unwrap())
            .unwrap()
            .expect("projection")
            .estado()
            .nombre()
            .to_string()
    }

    fn prompts_rework(root: &Path) -> Vec<PathBuf> {
        let dir = root.join(".lanzar/prompts-rework");
        let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "md"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    fn correr_entrega(s: &SemillaEntrega, falsas: &Falsas) -> (String, String) {
        ejecutar_una(
            &s.gestion,
            &s.fila_id,
            falsas,
            None,
            Path::new("/fake/tool"),
        )
        .expect("worker runs")
    }

    /// A red delivery whose dev ended (queued the delivery, closed the
    /// session) relaunches through the one reaction, prompt carrying the
    /// gate detail: failing test, red phase and the log path.
    #[test]
    fn entrega_roja_sin_dev_vivo_encola_rework_con_el_detalle() {
        sin_despertar();
        let s = sembrar_entrega(false);
        assert_eq!(estado_semilla(&s.root), "Entregado");
        let (estado, _) = correr_entrega(&s, &falsas_entrega("rojo", "tests fallidos: foo::bar"));
        assert_eq!(estado, "rojo");
        assert_eq!(conteo_eventos(&s.root, "Devuelto"), 1);
        assert_eq!(conteo_eventos(&s.root, "Reintentado"), 1);
        assert_eq!(estado_semilla(&s.root), "Encolado");
        let prompts = prompts_rework(&s.root);
        assert_eq!(prompts.len(), 1, "{prompts:?}");
        let texto = std::fs::read_to_string(&prompts[0]).unwrap();
        for esperado in [
            "## Rojo del gate de entrega",
            "foo::bar",
            "cargo test --lib",
            COMMIT_EJ,
            "gate.log",
            "test foo::bar ... FAILED",
        ] {
            assert!(texto.contains(esperado), "{esperado} missing in {texto}");
        }
    }

    /// The first delivery is still `Trabajando` when its gate ends red: a
    /// dev that queued it and closed must not leave the red in silence.
    #[test]
    fn la_primera_entrega_roja_sin_dev_vivo_encola_rework() {
        sin_despertar();
        let s = sembrar_entrega_en(false, "lanzado");
        assert_eq!(estado_semilla(&s.root), "Trabajando");
        let (estado, _) = correr_entrega(&s, &falsas_entrega("rojo", "tests fallidos: foo::bar"));
        assert_eq!(estado, "rojo");
        assert_eq!(conteo_eventos(&s.root, "Devuelto"), 1);
        assert_eq!(conteo_eventos(&s.root, "Reintentado"), 1);
        assert_eq!(estado_semilla(&s.root), "Encolado");
        assert_eq!(prompts_rework(&s.root).len(), 1);
    }

    /// A dev still alive (`working` report under a running process)
    /// sees the red in its `entregar` output: nothing is recorded,
    /// nothing relaunches.
    #[test]
    fn entrega_roja_con_dev_vivo_no_relanza() {
        sin_despertar();
        let s = sembrar_entrega(true);
        let (estado, _) = correr_entrega(&s, &falsas_entrega("rojo", "tests fallidos: foo::bar"));
        assert_eq!(estado, "rojo");
        assert_eq!(conteo_eventos(&s.root, "Devuelto"), 0);
        assert_eq!(conteo_eventos(&s.root, "Reintentado"), 0);
        assert!(prompts_rework(&s.root).is_empty());
        assert_eq!(estado_semilla(&s.root), "Entregado");
    }

    /// `interrumpido`, `rojo-base` and infrastructure `error` never
    /// spend a round nor relaunch the dev, even with the dev dead.
    #[test]
    fn entrega_no_roja_no_gasta_ronda_ni_relanza() {
        sin_despertar();
        for (estado, detalle) in [
            ("interrumpido", "sin veredicto: el corredor murió"),
            ("rojo-base", "rojo heredado de main"),
            ("error", "fetch sin credenciales"),
        ] {
            let s = sembrar_entrega(false);
            let _ = correr_entrega(&s, &falsas_entrega(estado, detalle));
            assert_eq!(
                conteo_eventos(&s.root, "Devuelto"),
                0,
                "{estado} recorded a return"
            );
            assert_eq!(
                conteo_eventos(&s.root, "Reintentado"),
                0,
                "{estado} relaunched"
            );
            assert!(
                prompts_rework(&s.root).is_empty(),
                "{estado} left a rework prompt"
            );
        }
    }

    /// The same red row noticed twice leaves exactly one rework: the
    /// relaunched attempt (`Encolado`) already owns the order.
    #[test]
    fn la_misma_fila_roja_dos_veces_deja_un_rework() {
        sin_despertar();
        let s = sembrar_entrega(false);
        let (estado, _) = correr_entrega(&s, &falsas_entrega("rojo", "tests fallidos: foo::bar"));
        assert_eq!(estado, "rojo");
        let fresca = fila(&s.gestion, &s.fila_id);
        avisar_fila(
            &s.gestion,
            &fresca,
            &fresca.estado.clone(),
            "tests fallidos: foo::bar",
            Path::new("/fake/tool"),
            None,
        );
        assert_eq!(conteo_eventos(&s.root, "Devuelto"), 1);
        assert_eq!(conteo_eventos(&s.root, "Reintentado"), 1);
        assert_eq!(prompts_rework(&s.root).len(), 1);
    }

    /// Round cap reached: the reaction escalates instead of relaunching
    /// and the escalation's single commitment to the `po` role stands
    /// in the outbox — never silence.
    #[test]
    fn entrega_roja_con_tope_alcanzado_escala_al_po() {
        sin_despertar();
        let s = sembrar_entrega(false);
        // Two rounds already consumed through the one writer, as lived:
        // return, retry attempt announced, started, delivered again.
        {
            use relay_core::evento::{Actor, Evento, Instante, ReturnCause};
            use relay_core::ids::{IntentoId, PedidoId, SesionId, Sha};
            let pedido = PedidoId::nuevo(PEDIDO_EJ).unwrap();
            let actor = Actor::nuevo("motor").unwrap();
            let en = Instante::nuevo("2026-12-20T00:00:00Z").unwrap();
            let mut base = relay_log::conectar(&relay_log::ruta_db(&s.root)).unwrap();
            for intento in ["I-2", "I-3"] {
                let intento_id = IntentoId::nuevo(intento).unwrap();
                for evento in [
                    Evento::Devuelto {
                        pedido: pedido.clone(),
                        motivo: "tests fallidos: foo::bar".to_string(),
                        actor: actor.clone(),
                        en: en.clone(),
                        cause: Some(ReturnCause::MergeRed),
                    },
                    Evento::Reintentado {
                        pedido: pedido.clone(),
                        intento: intento_id.clone(),
                        base: Sha::nuevo(COMMIT_EJ).unwrap(),
                        actor: actor.clone(),
                        en: en.clone(),
                    },
                    Evento::Arrancado {
                        pedido: pedido.clone(),
                        intento: intento_id.clone(),
                        sesion: SesionId::nuevo(format!("ses-{intento}")).unwrap(),
                        actor: actor.clone(),
                        en: en.clone(),
                    },
                    Evento::Entregado {
                        pedido: pedido.clone(),
                        intento: intento_id,
                        head: Sha::nuevo(COMMIT_EJ).unwrap(),
                        actor: actor.clone(),
                        en: en.clone(),
                    },
                ] {
                    relay_log::registrar(
                        &mut base,
                        &evento,
                        relay_log::Origen::numerado("semilla"),
                        None,
                    )
                    .unwrap();
                }
            }
        }
        assert_eq!(estado_semilla(&s.root), "Entregado");
        let (estado, _) = correr_entrega(&s, &falsas_entrega("rojo", "tests fallidos: foo::bar"));
        assert_eq!(estado, "rojo");
        assert_eq!(estado_semilla(&s.root), "Escalated");
        assert_eq!(conteo_eventos(&s.root, "Escalated"), 1);
        assert_eq!(
            conteo_eventos(&s.root, "Reintentado"),
            2,
            "only the seeded rounds"
        );
        assert!(
            prompts_rework(&s.root).is_empty(),
            "no relaunch past the cap"
        );
        let base = relay_log::conectar(&relay_log::ruta_db(&s.root)).unwrap();
        let al_po: i64 = base
            .query_row(
                "SELECT COUNT(*) FROM outbox WHERE destinatario = 'po' AND clave LIKE '%escalar%'",
                [],
                |f| f.get(0),
            )
            .unwrap();
        assert_eq!(al_po, 1, "one escalation commitment to the po role");
    }

    /// The green twin: a delivery that passed asks for nothing, so the PO
    /// box gets no row.
    #[test]
    fn a_green_delivery_writes_no_row_in_the_po_box() {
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
        let mut nuevo = nuevo_entrega("/fake/proj", "abc123", &root);
        nuevo.quien = Some("PO".to_string());
        let id = cola_io::enqueue(&gestion, nuevo, &iso_fija())
            .expect("enqueue")
            .fila
            .id;
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "ok");
        let po = std::fs::read_to_string(root.join("PO.md")).unwrap_or_default();
        assert!(!po.contains("{clase:"), "{po}");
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
    fn una_fila_que_espera_ci_vuelve_a_la_cola_sin_veredicto() {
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
            fusion: (
                "esperando-ci".to_string(),
                "espera el chequeo de CI `demo-ci`".to_string(),
            ),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, detalle) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "encolado");
        assert!(detalle.contains("demo-ci"));
        let fila = fila(&gestion, &id);
        assert_eq!(fila.estado, "encolado", "la fila espera, no terminó");
        assert!(fila.veredicto.is_none(), "esperar no es un veredicto");
        assert!(fila.resto.get("dueno").is_none(), "sin ocupar el turno");
        let no_antes = fila
            .resto
            .get(cola_reintento::NO_ANTES_DE)
            .and_then(Value::as_f64)
            .expect("queda diferida hasta la próxima pasada");
        assert!(no_antes > relay_core::entorno::epoch_now());
        assert!(!buzon_con_aviso(&root), "esperar no avisa a nadie");
    }

    #[test]
    fn diferir_espera_ci_conserva_el_encolado_ts_y_el_turno() {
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
            fusion: (
                "esperando-ci".to_string(),
                "espera el chequeo de CI `demo-ci`".to_string(),
            ),
        };
        let id_a = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue a")
        .fila
        .id;
        // Another PR of another request: the queue folds repeats of one PR.
        let mut otra = nuevo_merge("/fake/proj", "beef00", &root);
        otra.pr = Some(8);
        otra.ticket = Some("EJ-3".to_string());
        otra.extra.insert(
            "origen".to_string(),
            json!({"request_id": "EJ-3--PM-x--1", "pr": 8}),
        );
        let id_b = cola_io::enqueue(&gestion, otra, &iso_fija())
            .expect("enqueue b")
            .fila
            .id;
        assert_ne!(id_a, id_b, "two rows compete for the turn");
        // Same class, fixed enqueue stamps: A first, B after.
        cola_io::con_bloqueo(&gestion, || {
            let mut filas = cola_io::leer(&gestion).expect("queue reads");
            for (id, ts) in [(&id_a, 1000.0), (&id_b, 2000.0)] {
                filas
                    .iter_mut()
                    .find(|p| &p.id == id)
                    .expect("row")
                    .encolado_ts = ts;
            }
            cola_io::escribir(&gestion, &filas).expect("queue writes");
            Ok(())
        })
        .expect("rewrite");
        ejecutar_una(&gestion, &id_a, &falsas, None, Path::new("/fake/tool")).expect("worker runs");
        let filas = cola_io::leer(&gestion).expect("queue reads");
        let a = filas.iter().find(|p| p.id == id_a).expect("row a");
        assert_eq!(a.estado, "encolado");
        assert_eq!(a.encolado_ts, 1000.0, "esperar no falsea la espera medida");
        assert_eq!(
            relay_gate::cola::orden_por_defecto(&filas)[0],
            id_a,
            "la fila que esperó sale antes que la de su clase encolada después"
        );
    }

    // GATE-DISCO-SE-REINTENTA + GATE-SIN-ESPACIO-AVISA: a merge row
    // stopped by low disk before its gate goes back to `encolado`
    // unclaimed, keeping its turn, with no verdict and one `bloqueo`
    // notice to the supervisor; the next row is not held behind it.
    #[test]
    fn una_fila_de_merge_frenada_por_disco_vuelve_sin_detener_a_la_siguiente() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        declarar_po(&root);
        std::fs::create_dir_all(&gestion).unwrap();
        let falsas = Falsas {
            forja: FakeGitHub::default()
                .with(
                    "api repos/o/a/pulls/7",
                    Ok(r#"{"state":"open","head":{"sha":"f00f00"}}"#),
                )
                .with(
                    "api repos/o/a/pulls/8",
                    Ok(r#"{"state":"open","head":{"sha":"beef00"}}"#),
                ),
            git: FalsoGit::default(),
            entrega: ("ok".to_string(), String::new()),
            fusion: (
                "esperando-disco".to_string(),
                "disco bajo en /fake: 5.0 GB libres < 20 GB, el gate no compila sin espacio"
                    .to_string(),
            ),
        };
        let id_a = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue a")
        .fila
        .id;
        let mut otra = nuevo_merge("/fake/proj", "beef00", &root);
        otra.pr = Some(8);
        otra.ticket = Some("EJ-3".to_string());
        otra.extra.insert(
            "origen".to_string(),
            json!({"request_id": "EJ-3--PM-x--1", "pr": 8}),
        );
        let id_b = cola_io::enqueue(&gestion, otra, &iso_fija())
            .expect("enqueue b")
            .fila
            .id;
        assert_ne!(id_a, id_b, "two rows compete for the turn");
        cola_io::con_bloqueo(&gestion, || {
            let mut filas = cola_io::leer(&gestion).expect("queue reads");
            for (id, ts) in [(&id_a, 1000.0), (&id_b, 2000.0)] {
                filas
                    .iter_mut()
                    .find(|p| &p.id == id)
                    .expect("row")
                    .encolado_ts = ts;
            }
            cola_io::escribir(&gestion, &filas).expect("queue writes");
            Ok(())
        })
        .expect("rewrite");
        let (estado, detalle) =
            ejecutar_una(&gestion, &id_a, &falsas, None, Path::new("/fake/tool"))
                .expect("worker runs");
        assert_eq!(estado, "encolado");
        assert!(detalle.contains("disco bajo"), "{detalle}");
        let a = fila(&gestion, &id_a);
        assert_eq!(
            a.estado, "encolado",
            "la fila espera espacio, no terminó en error"
        );
        assert_eq!(a.encolado_ts, 1000.0, "conserva su turno");
        assert!(a.veredicto.is_none(), "esperar no es un veredicto");
        assert!(a.resto.get("dueno").is_none(), "sin ocupar el turno");
        let no_antes = a
            .resto
            .get(cola_reintento::NO_ANTES_DE)
            .and_then(Value::as_f64)
            .expect("queda diferida hasta la próxima pasada");
        assert!(no_antes > relay_core::entorno::epoch_now());
        let po = std::fs::read_to_string(root.join("PO.md")).unwrap_or_default();
        assert!(
            po.contains("{clase:bloqueo}") && po.contains(&id_a),
            "la fila frenada por disco avisa al supervisor una vez: {po}"
        );
        assert!(
            po.contains("EJ-2--PM-x--1") && po.contains("5.0 GB libres"),
            "el aviso nombra pedido y GB: {po}"
        );
        // The row behind it claims now: the deferred row keeps its turn
        // but does not hold its slot.
        let mut filas = cola_io::leer(&gestion).expect("queue reads");
        let orden = relay_gate::cola::orden_por_defecto(&filas);
        let i =
            relay_gate::cola::reclamar(&mut filas, &orden, 1, 0, relay_core::entorno::epoch_now())
                .expect("la fila siguiente reclama ya");
        assert_eq!(filas[i].id, id_b, "la siguiente no queda detenida detrás");
    }

    // GATE-SIN-ESPACIO-AVISA (2): the same row deferred three times still
    // leaves exactly one `bloqueo` notice in the supervisor mailbox.
    #[test]
    fn tres_diferidas_por_disco_dejan_un_solo_aviso() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        declarar_po(&root);
        std::fs::create_dir_all(&gestion).unwrap();
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default().con("rev-parse --verify abc123^{commit}", Ok("abc123")),
            entrega: (
                "esperando-disco".to_string(),
                "disco bajo en /fake: 5.0 GB libres < 20 GB, el gate no compila sin espacio"
                    .to_string(),
            ),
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
        for intento in 1..=3 {
            let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
                .expect("worker runs");
            assert_eq!(estado, "encolado", "intento {intento} vuelve a la cola");
            assert_eq!(fila(&gestion, &id).estado, "encolado");
        }
        let po = std::fs::read_to_string(root.join("PO.md")).unwrap_or_default();
        assert_eq!(
            po.matches("frenado por disco bajo").count(),
            1,
            "un solo aviso por fila de gate aunque se reintente: {po}"
        );
        assert!(po.contains(&id), "el aviso nombra el gate: {po}");
    }

    // GATE-SIN-ESPACIO-AVISA (4): when the notice cannot be sent (the
    // mailbox root is a file), the row still goes back to the queue.
    #[test]
    fn si_el_aviso_de_disco_falla_la_fila_vuelve_a_la_cola() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        let root = dir.path().join("inbox");
        std::fs::create_dir_all(&root).unwrap();
        declarar_po(&root);
        std::fs::create_dir_all(&gestion).unwrap();
        let falsas = Falsas {
            forja: FakeGitHub::default(),
            git: FalsoGit::default().con("rev-parse --verify abc123^{commit}", Ok("abc123")),
            entrega: (
                "esperando-disco".to_string(),
                "disco bajo en /fake: 5.0 GB libres < 20 GB, el gate no compila sin espacio"
                    .to_string(),
            ),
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
        // First run: the notice lands (this is what main lacked).
        let (estado, _) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "encolado");
        let po = std::fs::read_to_string(root.join("PO.md")).unwrap_or_default();
        assert!(
            po.contains("frenado por disco bajo"),
            "el primer intento avisa: {po}"
        );
        // Break the mailbox root (a regular file where the inbox dir was)
        // and point the row at it: the send must fail, the row must not care.
        let no_es_dir = dir.path().join("no-es-dir");
        std::fs::write(&no_es_dir, "roto").unwrap();
        cola_io::con_bloqueo(&gestion, || {
            let mut filas = cola_io::leer(&gestion)?;
            let f = filas
                .iter_mut()
                .find(|p| p.id == id)
                .expect("row stays in the queue");
            f.resto
                .insert("root".to_string(), json!(no_es_dir.display().to_string()));
            cola_io::escribir(&gestion, &filas)
        })
        .expect("rewrite root");
        let (estado, detalle) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(
            estado, "encolado",
            "con el aviso imposible, igual vuelve: {detalle}"
        );
        assert!(detalle.contains("disco bajo"), "{detalle}");
        let frenada = fila(&gestion, &id);
        assert_eq!(frenada.estado, "encolado", "la fila quedó encolada igual");
        assert!(frenada.resto.get("dueno").is_none(), "sin ocupar el turno");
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

    /// A row withdrawn by the merge veto closes `reemplazado`: it is not
    /// a red — no notice goes out, no round is spent relaunching its dev,
    /// and the queue does not grow a re-queued row for it.
    #[test]
    fn a_withdrawn_merge_row_is_not_a_red_round_or_a_requeue() {
        sin_despertar();
        let dir = tempfile::tempdir().unwrap();
        let (gestion, root) = cola_nueva(&dir);
        let falsas = Falsas {
            forja: FakeGitHub::default().with(
                "api repos/o/a/pulls/7",
                Ok(r#"{"state":"open","head":{"sha":"f00f00"}}"#),
            ),
            git: FalsoGit::default(),
            entrega: ("ok".to_string(), String::new()),
            fusion: (
                "reemplazado".to_string(),
                "fila G-0 retirada: pedido Devuelto por PO a las 2026-12-14T13:47:16Z".to_string(),
            ),
        };
        let id = cola_io::enqueue(
            &gestion,
            nuevo_merge("/fake/proj", "f00f00", &root),
            &iso_fija(),
        )
        .expect("enqueue")
        .fila
        .id;
        let (estado, detalle) = ejecutar_una(&gestion, &id, &falsas, None, Path::new("/fake/tool"))
            .expect("worker runs");
        assert_eq!(estado, "reemplazado");
        assert!(detalle.contains("retirada: pedido Devuelto"), "{detalle}");
        assert_eq!(fila(&gestion, &id).estado, "reemplazado");
        assert_eq!(
            cola_io::leer(&gestion).expect("queue reads").len(),
            1,
            "a withdrawn row is never re-queued"
        );
        assert!(!buzon_con_aviso(&root), "a withdrawal sends no red notice");
    }

    /// An order approved and queued for merge, with its merge row:
    /// `(seed, row id)`.
    fn sembrar_merge() -> (SemillaEntrega, String) {
        use relay_core::evento::{Actor, Evento, Instante};
        use relay_core::ids::{ArbolId, NumeroPr, PedidoId, Sha};
        let s = sembrar_entrega(false);
        let head = Sha::nuevo(COMMIT_EJ).unwrap();
        let registrar = |hecho: &dyn Fn(PedidoId, Actor, Instante) -> Evento| {
            relay_engine_entrega::cohorte_eventos::registrar_pedidos(
                &s.root,
                &[PEDIDO_EJ.to_string()],
                "PO",
                "2026-12-21T00:00:00Z",
                hecho,
            )
            .unwrap();
        };
        registrar(&|pedido, actor, en| Evento::ARevision {
            pedido,
            arbol: ArbolId::nuevo(COMMIT_EJ).unwrap(),
            actor,
            en,
        });
        registrar(&|pedido, actor, en| Evento::PrAbierta {
            pedido,
            pr: NumeroPr::nuevo(7).unwrap(),
            head: head.clone(),
            actor,
            en,
        });
        registrar(&|pedido, actor, en| Evento::Approved {
            pedido,
            head: head.clone(),
            source: relay_core::evento::ApprovalSource::Owner,
            actor,
            en,
            harness: None,
            sesion: None,
            nota: None,
            sin_revisores: None,
        });
        registrar(&|pedido, actor, en| Evento::EncoladaMerge { pedido, actor, en });
        assert_eq!(estado_semilla(&s.root), "EnColaMerge");
        let mut nuevo = nuevo_merge("/fake/proj", COMMIT_EJ, &s.root);
        nuevo.quien = None;
        nuevo
            .extra
            .insert("origen".into(), json!({"request_id": PEDIDO_EJ, "pr": 7}));
        let id = cola_io::enqueue(&s.gestion, nuevo, &iso_fija())
            .expect("enqueue")
            .fila
            .id;
        (s, id)
    }

    fn falsas_merge(estado: &str, detalle: &str) -> Falsas {
        Falsas {
            forja: FakeGitHub::default().with(
                "api repos/o/a/pulls/7",
                Ok(&format!(
                    r#"{{"state":"open","head":{{"sha":"{COMMIT_EJ}"}}}}"#
                )),
            ),
            git: FalsoGit::default(),
            entrega: ("ok".to_string(), String::new()),
            fusion: (estado.to_string(), detalle.to_string()),
        }
    }

    /// A merge cut by infrastructure keeps the order approved and queued and
    /// goes back once; the second cut stops there and tells the supervisor.
    #[test]
    fn a_merge_without_verdict_is_requeued_once_and_then_told_to_the_supervisor() {
        sin_despertar();
        let (s, id) = sembrar_merge();
        let falsas = falsas_merge("interrumpido", "database is locked");
        let correr = |id: &str| {
            ejecutar_una(&s.gestion, id, &falsas, None, Path::new("/fake/tool"))
                .expect("worker runs")
                .0
        };
        let merges = || -> Vec<Entrada> {
            let mut filas = cola_io::leer(&s.gestion).unwrap();
            filas.retain(|f| f.tipo == "merge");
            filas
        };
        assert_eq!(correr(&id), "interrumpido");
        let filas = merges();
        assert_eq!(filas.len(), 2, "one retry");
        assert_eq!(filas[1].estado, "encolado");
        assert!(!buzon_con_aviso(&s.root), "a retry is not news");
        // The backoff of the retry is over.
        let segunda = filas[1].id.clone();
        cola_io::con_bloqueo(&s.gestion, || {
            let mut filas = cola_io::leer(&s.gestion)?;
            for f in &mut filas {
                f.resto.remove(cola_reintento::NO_ANTES_DE);
            }
            cola_io::escribir(&s.gestion, &filas)
        })
        .unwrap();
        assert_eq!(correr(&segunda), "interrumpido");
        assert_eq!(merges().len(), 2, "the cap is spent");
        let po = std::fs::read_to_string(s.root.join("PO.md")).unwrap_or_default();
        assert!(po.contains("{clase:bloqueo}"), "{po}");
        assert!(
            po.contains("interrumpido por infraestructura, reintentado: database is locked"),
            "{po}"
        );
        assert_eq!(conteo_eventos(&s.root, "Devuelto"), 0);
        assert_eq!(estado_semilla(&s.root), "EnColaMerge");
        assert!(prompts_rework(&s.root).is_empty(), "no dev is relaunched");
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

    /// GATE-DISCO-SE-REINTENTA + GATE-SIN-ESPACIO-AVISA, end to end over
    /// the real delivery gate: with the disk injected below the floor
    /// (`Disco::Fija`, never the host) the claimed row returns to
    /// `encolado` with its turn, its disk stamps and a due time, no
    /// verdict and one `bloqueo` notice to the supervisor; with space
    /// again the same row runs and finishes.
    #[test]
    fn una_fila_frenada_por_disco_vuelve_a_la_cola_y_termina_con_espacio() {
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
        declarar_po(&root);
        let sin_espacio = Produccion {
            tool: p.to_path_buf(),
            home: Some(home.path().to_path_buf()),
            disco: Disco::Fija {
                libre_gb: 5.0,
                min_gb: 20.0,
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
        let turno = fila(gestion.path(), &id).encolado_ts;
        let (estado, detalle) =
            ejecutar_una(gestion.path(), &id, &sin_espacio, None, p).expect("worker runs");
        assert_eq!(
            estado, "encolado",
            "el disco bajo no cierra la fila: {detalle}"
        );
        assert!(detalle.contains("disco bajo"), "{detalle}");
        let frenada = fila(gestion.path(), &id);
        assert_eq!(frenada.estado, "encolado");
        assert_eq!(frenada.encolado_ts, turno, "conserva su turno");
        assert!(frenada.veredicto.is_none(), "sin veredicto ni error");
        assert_eq!(
            frenada.resto.get("disco_libre_gb").and_then(Value::as_f64),
            Some(5.0)
        );
        assert_eq!(
            frenada.resto.get("disco_min_gb").and_then(Value::as_f64),
            Some(20.0)
        );
        let no_antes = frenada
            .resto
            .get(cola_reintento::NO_ANTES_DE)
            .and_then(Value::as_f64)
            .expect("con hora mínima de reintento");
        assert!(no_antes > relay_core::entorno::epoch_now());
        let po = std::fs::read_to_string(root.join("PO.md")).unwrap_or_default();
        assert!(
            po.contains("{clase:bloqueo}") && po.contains(&id),
            "la fila frenada por disco avisa al supervisor: {po}"
        );
        assert!(
            po.contains("EJ-1--PM-x--1")
                && po.contains("5.0 GB libres")
                && po.contains("20 GB de mínimo"),
            "el aviso nombra pedido, gate y GB libres/mínimo: {po}"
        );
        assert!(
            relay_log::gate::rows_for(gestion.path()).is_empty(),
            "el gate ni partió"
        );
        let con_espacio = Produccion {
            tool: p.to_path_buf(),
            home: Some(home.path().to_path_buf()),
            disco: Disco::Fija {
                libre_gb: 100.0,
                min_gb: 20.0,
            },
        };
        let (estado, detalle) =
            ejecutar_una(gestion.path(), &id, &con_espacio, None, p).expect("worker runs");
        assert_eq!((estado.as_str(), detalle.as_str()), ("ok", ""));
        let hecha = fila(gestion.path(), &id);
        assert_eq!(hecha.estado, "ok", "con espacio, la misma fila termina");
        assert!(
            hecha.resto.get("disco_libre_gb").is_none(),
            "la espera de espacio se gastó al reclamarla de nuevo"
        );
        assert_eq!(relay_log::gate::rows_for(gestion.path()).len(), 1);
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
