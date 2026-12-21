//! Queued merges with their precheck (`clase_del_pedido` and the merge
//! queue). The precheck runs before the queue; a refusal notices once per
//! fact and never takes a gate turn. Whoever queues runs no suite: the
//! drainer is woken through the consumer event.

use crate::alarma_merge::MundoAlarma;
use crate::consumidor;
use crate::firma_nativa::{self, Juicio};
use crate::merge_previo::{prechequear, Freno, Previo};
use relay_config::buzon_de_rol_en;
use relay_core::entorno::{Reloj, Sistema};
use relay_core::estado::Estado;
use relay_core::evento::{Actor, Evento, ReturnCause};
use relay_core::merge_decision::{
    merge_decision, Approval, Candados, Decision, MergeFacts, Precheck,
};
use relay_gate::cola::{Entrada, Nuevo};
use relay_request::alarmas;
use relay_request::recibos;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// What a merge queues besides the precheck.
pub struct Encargo<'a> {
    pub previo: Previo<'a>,
    pub ticket: Option<&'a str>,
    pub pm: Option<&'a str>,
    /// The request, when the merge is not a line's.
    pub request_id: Option<&'a str>,
    pub sin_rojo: Option<&'a str>,
    /// The `relay` binary the drainer runs.
    pub relay: &'a Path,
}

/// Outcome of a queued merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Salida {
    /// `merge-encolado` with the gate row id.
    Encolado(String),
    /// `merge-rechazado` with the precheck's reason.
    Rechazado(String),
    /// The merge waits for a missing fact (a signature): no row, no red
    /// alarm.
    Pendiente(String),
}

/// The lock authorization in force: the explicit one, or the one
/// registered over `head` in a receipt of the PR (fail closed). A seal on
/// another head still covers `head` when their fusion with main is the same
/// tree (a clean sync keeps it, like the signature).
pub fn candados_ok_vigente(
    root: &Path,
    pr: u64,
    explicito: Option<&str>,
    head: Option<&str>,
) -> Result<Option<String>, String> {
    let ids = recibos::pedidos_de_pr(root, pr);
    let docs = crate::receipt_base::docs_de(root, &ids);
    let lista: Vec<Value> = ids
        .iter()
        .filter_map(|id| docs.get(id).cloned().flatten())
        .collect();
    let project = lista
        .iter()
        .find_map(|d| d.get("project").and_then(Value::as_str))
        .map(PathBuf::from);
    let misma = |origen: &str| match (project.as_deref(), head) {
        (Some(p), Some(h)) => {
            relay_git::fusion::misma_fusion(&relay_git::arbol::GitCli, p, origen, h, None)
        }
        _ => false,
    };
    Ok(crate::firma_ops::candados_en(
        pr, explicito, head, &lista, &misma,
    ))
}

/// `clase: bug` counts only in a valid header validated by a signer mailbox.
#[must_use]
pub fn clase_ticket(texto: Option<&str>, firmantes: &[String]) -> &'static str {
    let mut t = texto.unwrap_or("").trim_start();
    if t.starts_with("# ") {
        t = t.split_once('\n').map_or("", |(_, r)| r).trim_start();
    }
    let mut campos: Map<String, Value> = Map::new();
    let mut malo = false;
    for linea in t.lines() {
        if linea.trim().is_empty() || ["#", "```", "~~~"].iter().any(|p| linea.starts_with(p)) {
            break;
        }
        let sin = linea
            .strip_prefix("**")
            .and_then(|r| r.split_once(":**"))
            .or_else(|| linea.split_once(':'));
        let Some((clave, valor)) = sin else { continue };
        if clave != "clase" && clave != "clase-validada" {
            continue;
        }
        let valor = valor.trim();
        let admitido = if clave == "clase" {
            valor == "bug" || valor == "mejora"
        } else {
            firmantes.iter().any(|f| f == valor)
        };
        malo |= !admitido || campos.contains_key(clave);
        campos.insert(clave.to_string(), json!(valor));
    }
    let es = |k: &str| campos.get(k).and_then(Value::as_str);
    let validada = es("clase-validada").is_some_and(|v| firmantes.iter().any(|f| f == v));
    if !malo && es("clase") == Some("bug") && validada {
        "bug"
    } else {
        "mejora"
    }
}

pub fn clase_del_pedido(root: &Path, gestion: &Path, ticket: Option<&str>) -> &'static str {
    let firmantes: Vec<String> = ["po", "tecnica"]
        .iter()
        .filter_map(|r| buzon_de_rol_en(root, r))
        .collect();
    let texto = ticket
        .and_then(|t| relay_config::ruta_ticket(gestion, t))
        .and_then(|p| std::fs::read_to_string(p).ok());
    clase_ticket(texto.as_deref(), &firmantes)
}

/// Queues the delivery gate of request `id` at `sha`: the one enqueue of
/// both delivery lanes (`entregar` and the motor's rules). Kills the
/// displaced running delivery of the same request and wakes the drainer.
///
/// # Errors
/// An unreadable line or a queue that cannot be written.
pub fn encolar_entrega(
    root: &Path,
    gestion: &Path,
    id: &str,
    entry: &Value,
    sha: &str,
    relay: &Path,
) -> Result<Entrada, String> {
    let campo = |k: &str| entry.get(k).and_then(Value::as_str).unwrap_or("");
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    let proyecto = campo("project");
    let ticket = match campo("ticket") {
        "" => id.split("--").next().unwrap_or(id),
        t => t,
    };
    let ahora_iso = consumidor::ahora_iso();
    let mut extra = Map::new();
    extra.insert("encolado".into(), json!(ahora_iso));
    extra.insert("gate_base".into(), json!(relay_git::MAIN_REF));
    extra.insert("root".into(), json!(root.to_string_lossy()));
    extra.insert("request_id".into(), json!(id));
    let nuevo = Nuevo {
        proyecto: proyecto.to_string(),
        nombre: Path::new(proyecto).file_name().map_or_else(
            || proyecto.to_string(),
            |n| n.to_string_lossy().into_owned(),
        ),
        sha: Some(sha.to_string()),
        tipo: "entrega".into(),
        head: None,
        pr: None,
        ticket: Some(ticket.to_string()),
        clase: Some(clase_del_pedido(&root, gestion, Some(ticket)).into()),
        quien: Some(campo("pm"))
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        etapa: Some("entrega".into()),
        extra,
        ahora_ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64()),
        ahora_iso: ahora_iso.clone(),
    };
    let hecho =
        relay_gate::cola_io::enqueue(gestion, nuevo, &ahora_iso).map_err(|e| e.to_string())?;
    if let Some(pid) = hecho.dueno_reemplazado.filter(|p| *p > 0) {
        if let Ok(pid) = i32::try_from(pid) {
            // candado-detencion: acepta-sin-prueba: el dueño reemplazado ya no
            // es de este pedido; la fila nueva manda y el drenador despierta.
            let _ = relay_core::proceso::terminar_arbol(pid);
        }
    }
    despertar_drenador(gestion, relay);
    Ok(hecho.fila)
}

/// Environment of a gate child: no relay identity and no harness session
/// (IDENTIDAD-NO-SE-HEREDA), whoever queued it.
#[must_use]
pub fn entorno_sin_identidad(relay: &Path) -> Vec<(String, String)> {
    let skill = relay.parent().and_then(Path::parent).unwrap_or(relay);
    let mut fuera: Vec<String> = [
        "AGENT_RELAY_BUZON",
        "PM_LINE",
        "AGENT_RELAY_SESION",
        relay_core::identidad::VARIABLE,
    ]
    .iter()
    .map(|v| (*v).to_string())
    .collect();
    for a in crate::firmante::adapters(&crate::firmante::dir_adapters(skill)) {
        fuera.extend(a.variables_sesion);
    }
    std::env::vars()
        .filter(|(k, _)| !fuera.contains(k))
        .collect()
}

/// Moves the queue one step (GATE-PASO): `relay gate_cola paso <gestion>`
/// detached. It claims what fits, launches the children and exits; no
/// drainer stays waiting.
pub fn despertar_drenador(gestion: &Path, relay: &Path) {
    let ses = gestion.join(".sesiones");
    let _ = std::fs::create_dir_all(&ses);
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ses.join("gate-paso.log"));
    let mut cmd = std::process::Command::new(relay);
    cmd.arg("gate_cola")
        .arg("paso")
        .arg(gestion)
        .env_clear()
        .envs(entorno_sin_identidad(relay))
        .stdin(std::process::Stdio::null());
    if let Ok(log) = log {
        if let Ok(otro) = log.try_clone() {
            cmd.stdout(otro);
        }
        cmd.stderr(log);
    }
    let _ = relay_core::proceso::soltar(&mut cmd);
}

/// What every merge row carries, whoever queues it.
struct Fila<'a> {
    project: &'a Path,
    root: &'a Path,
    pr: u64,
    head: &'a str,
    ticket: Option<&'a str>,
    clase: &'static str,
    quien: Option<&'a str>,
    /// What the row stands for: a request, a line, or the away window.
    origen: Value,
}

/// The one shape of a merge row: the queue's fusion reads root, PR, head
/// and origin from it; `extra` adds what only one caller knows.
fn fila_merge(f: &Fila, extra: &[(&str, Value)], ahora: &str) -> Nuevo {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let mut campos = Map::new();
    for (k, v) in [
        ("encolado", json!(ahora)),
        ("gate_base", Value::Null),
        ("root", json!(f.root)),
        ("db_path", json!("")),
        ("head", json!(f.head)),
        ("origen", f.origen.clone()),
    ] {
        campos.insert(k.into(), v);
    }
    for (k, v) in extra {
        campos.insert((*k).into(), v.clone());
    }
    Nuevo {
        proyecto: f.project.display().to_string(),
        nombre: f
            .project
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        sha: Some(f.head.to_string()),
        tipo: "merge".into(),
        head: Some(f.head.to_string()),
        pr: Some(f.pr),
        ticket: f.ticket.map(str::to_string),
        clase: Some(f.clase.into()),
        quien: f.quien.map(str::to_string),
        etapa: Some("merge".into()),
        extra: campos,
        ahora_ts: ts,
        ahora_iso: ahora.to_string(),
    }
}

/// Whether a merge row was queued by the PO's away window: it stands for
/// no request, so its close only brings the main checkout up to date.
#[must_use]
pub fn es_away(origen: Option<&Value>) -> bool {
    origen
        .and_then(|o| o.get("away"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Queues PR `pr` at `head` for the PO's away window: the same row and
/// the same queue as any merge (fusion with main, full suite, push), with
/// the window's checks, already passed by the caller, in place of a
/// request and its signature. Top priority, like a bug.
///
/// # Errors
/// A queue that cannot be written.
pub fn encolar_away(
    project: &Path,
    root: &Path,
    gestion: &Path,
    pr: u64,
    head: &str,
    po: &str,
    relay: &Path,
) -> Result<String, String> {
    let ahora = consumidor::ahora_iso();
    let nuevo = fila_merge(
        &Fila {
            project,
            root,
            pr,
            head,
            ticket: None,
            clase: "bug",
            quien: Some(po),
            origen: json!({"away": true, "pr": pr}),
        },
        &[],
        &ahora,
    );
    // AWAY-ENCOLA-ESTADO: the row only stands while its orders stand in
    // `EnColaMerge` (`merge_veto`); a row queued over an open PR was retired
    // as stale on the drainer's first pass (G-4517, 2026-12-21). The owner's
    // open window is the approval of this head, so the orders record it and
    // enter the queue before the row does, like `aprobar` then `mergear`.
    crate::cohorte_eventos::aprobar_por_ventana(root, pr, head, po, &ahora)?;
    crate::cohorte_eventos::registrar(root, pr, po, &ahora, |pedido, actor, en| {
        relay_core::evento::Evento::EncoladaMerge { pedido, actor, en }
    })?;
    let salida = relay_gate::cola_io::enqueue(gestion, nuevo, &ahora).map_err(|x| x.to_string())?;
    despertar_drenador(gestion, relay);
    Ok(salida.fila.id)
}

/// Whether `head` touches a `[firma]` zone: an unreadable config or an
/// unknown diff counts as inside, where the signature is required.
fn en_zona(p: &Previo, head: &str) -> bool {
    let Ok(cfg) = relay_config::proyecto::leer(p.project) else {
        return true;
    };
    let zonas: &[String] = cfg
        .firma
        .as_ref()
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    firma_nativa::toca_zona_pr(p.project, head, zonas, p.git)
}

/// Whether every order of the PR already stands queued at `head` (with
/// its approval of that head recorded): queueing it again would only
/// write a second `EncoladaMerge` fact over the same queue row.
fn todos_encolados(root: &Path, pr: u64, head: &str) -> bool {
    let pedidos = recibos::pedidos_de_pr(root, pr);
    if pedidos.is_empty() {
        return false;
    }
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return false;
    };
    pedidos.iter().all(|id| {
        let Ok(pid) = relay_core::ids::PedidoId::nuevo(id.as_str()) else {
            return false;
        };
        relay_log::proyeccion::leer(&base, &pid)
            .ok()
            .flatten()
            .is_some_and(|p| matches!(p.estado(), Estado::EnColaMerge))
            && relay_log::aprobada_cubre(&base, id, head).unwrap_or(false)
    })
}

/// The live merge queue row of `pr` at `head`, if any: the same live
/// states [`crate::merge_auto::merge_vivo`] names, so an already-queued
/// order returns its existing row instead of enqueueing a second one.
fn fila_viva_merge(gestion: &Path, pr: u64, head: &str) -> Option<String> {
    let filas = relay_gate::cola_io::leer(gestion).ok()?;
    filas
        .iter()
        .find(|f| {
            f.pr == Some(pr)
                && f.head.as_deref() == Some(head)
                && ["encolado", "corriendo", "espera"].contains(&f.estado.as_str())
        })
        .map(|f| f.id.clone())
}

/// Prechecks, then queues the merge row and wakes the drainer.
pub fn encolar_merge(e: &Encargo) -> Result<Salida, String> {
    let p = &e.previo;
    let head = p.head.ok_or("encolar_merge: falta el head de la PR")?;
    // CANDADOS-OK-PERDIDO: the explicit authorization is a fact of the head,
    // not of this queue row. It is sealed on the PR's receipts first (the one
    // writer, `sello_candados`), so a row retired by another fact (the merge
    // veto) does not take the authorization with it.
    if let Some(motivo) = p.candados_ok.filter(|m| !m.trim().is_empty()) {
        crate::sello_candados::sellar(p.root, p.pr, head, motivo, None, None, "mergear")?;
    }
    let mut candados = candados_ok_vigente(p.root, p.pr, p.candados_ok, Some(head))?;
    let ahora = consumidor::ahora_iso();
    let quien = e.pm.unwrap_or("mergear");
    let juicio = Juicio {
        project: p.project,
        root: p.root,
        pr: p.pr,
        sha: head,
        git: p.git,
    };
    // The approval in force (exact, or inherited from the same fusion): one
    // fact of the decision, recorded by the queue below when it is inherited.
    let cobertura = firma_nativa::firma_que_cubre(&juicio)?;
    // Lock rule (rule 4), the cheap check first: a head that changes
    // gate-defining keys (against its merge base with origin/main: main's own
    // advance is not the PR's) needs the same `candados-ok` seal over this
    // head, or the merge refuses here naming the keys — a PR never loosens its
    // own gate unsigned. Without a known main the worker decides, as in
    // precheck.
    let candado_gate = match p.git.correr(
        p.project,
        &["rev-parse", "--verify", "refs/remotes/origin/main^{commit}"],
    ) {
        Ok(main) => relay_gate::delivery::rechazo_candado_pr(
            p.git,
            p.project,
            main.trim(),
            head,
            candados.as_deref(),
        )
        .map_err(|e| e.to_string())?
        .map(Freno::Candados),
        Err(_) => None,
    };
    // PRECHEQUEO-UNICO, consulted and not repeated; the slow precheck only
    // runs when the cheap lock check did not already refuse.
    let precheck = candado_gate.or_else(|| {
        prechequear(&Previo {
            candados_ok: candados.as_deref(),
            ..*p
        })
    });
    // The seal can land while the (slow) precheck runs: `aprobar` writes it and
    // the drainer or `mergear` already read the receipts without it. Re-read it
    // before a lock refusal becomes a return, so one head is authorized once
    // (CANDADOS-UNA-VEZ); `merge_decision` decides whether it lifts the refusal.
    if matches!(precheck, Some(Freno::Candados(_))) {
        if let Some(fresco) = candados_ok_vigente(p.root, p.pr, p.candados_ok, Some(head))? {
            candados = Some(fresco);
        }
    }
    // ROJO-MERGE-A-DEV: a text conflict keeps its files, so the refusal can
    // return the order to a dev that merges origin/main.
    let conflicto = match &precheck {
        Some(Freno::Conflicto { archivos, .. }) => Some(archivos.clone()),
        _ => None,
    };
    let facts = MergeFacts {
        head: Some(head.to_string()),
        approval: cobertura.as_ref().map(|c| Approval {
            head: c.head.clone(),
            source: c.source,
        }),
        in_zone: en_zona(p, head),
        precheck: match precheck {
            None => Precheck::Passed,
            Some(Freno::Candados(m)) => Precheck::RefusesCandados(m),
            Some(freno) => Precheck::Refuses(freno.motivo().to_string()),
        },
        candados: if candados.is_some() {
            Candados::Sellado
        } else {
            Candados::SinSello
        },
    };
    let motivo = match merge_decision(&facts) {
        Decision::Enqueue => None,
        Decision::Wait(m) => {
            // A missing approval names the command that gives it, in the
            // `faltan aprobaciones` wording the queue reads as a signature
            // wait (`relay_gate::cola::falta_firma`).
            let m = if m == relay_core::MISSING_APPROVAL {
                crate::merge_previo::falta_aprobacion(p.root, p.pr, head)
            } else {
                m
            };
            // `merge_auto` does not change the decision: it only decides
            // whether the wait is notified. A quiet wait writes no row and
            // raises no red.
            if p.merge_auto {
                return Ok(Salida::Pendiente(m));
            }
            Some(m)
        }
        Decision::Return(m) => Some(m),
        Decision::Escalate(clase) => Some(format!(
            "escala ({}): la PR #{} no converge sobre el head {}",
            clase.as_str(),
            p.pr,
            relay_core::texto::corto(head)
        )),
    };
    if let Some(motivo) = motivo {
        // ROJO-MERGE-A-DEV: a text conflict is no longer a dead end for the
        // PM. The order is returned with cause `conflict` and the motor
        // relaunches a one-shot dev that merges origin/main; when that
        // cannot run, the alarm below stays as the fallback.
        let relevado = match &conflicto {
            Some(archivos) => devolver_por_conflicto(p, &motivo, archivos).unwrap_or(false),
            None => false,
        };
        if !relevado {
            let fila: Entrada = serde_json::from_value(json!({
                "id": e.ticket.unwrap_or_default(), "pr": p.pr, "head": head,
                "quien": e.pm, "merge_auto": p.merge_auto,
            }))
            .map_err(|x| x.to_string())?;
            // A refusal runs no tests: the alarm world only routes and formats it.
            let mundo = MundoAlarma::nuevo(p.root, Some(e.relay.to_path_buf()), PathBuf::new());
            alarmas::alarma_merge_rojo(p.root, &fila, "rechazado", &motivo, &mundo)?;
        }
        return Ok(Salida::Rechazado(motivo));
    }
    // EVENTO-APROBADA: queueing stands on the `Approved` already recorded at
    // `head` (the PO's `aprobar`, REVISION-UNICA-PO). A signature of another
    // head with the same merged tree covers this one: that inherited
    // approval is recorded first, citing its origin (COLA-REUBICA-ARBOL).
    if let Some(cubre) = &cobertura {
        crate::cohorte_eventos::heredar_aprobacion(p.root, p.pr, head, cubre, quien, &ahora)?;
    }
    let origen = json!({"request_id": e.request_id, "pr": p.pr});
    let nuevo = fila_merge(
        &Fila {
            project: p.project,
            root: p.root,
            pr: p.pr,
            head,
            ticket: e.ticket,
            clase: clase_del_pedido(p.root, p.gestion, e.ticket),
            quien: e.pm,
            origen,
        },
        &[
            ("candados_ok", json!(candados)),
            ("merge_auto", json!(p.merge_auto)),
            ("sin_rojo", json!(e.sin_rojo)),
        ],
        &ahora,
    );
    // UNA-REACCION-AL-ROJO: a `Devuelto` order only re-queues its same head
    // when the red's one dictamen says re-queue (signed, delivery green,
    // origin merge, foreign/base red, actor, tope). The reaction itself runs
    // in `rework::tras_devuelto`; this is the guard of a manual `mergear`,
    // never a second reaction. Without a typed base there is no projection
    // to read and the way stays as today; with base, the seeding is the same
    // history the registrar would use, so the dictamen sees what the table
    // would see. A refusal queues nothing and runs no tests.
    if relay_log::connect_if_present(&relay_log::ruta_db(p.root)).is_some() {
        let mut base =
            relay_log::conectar(&relay_log::ruta_db(p.root)).map_err(|e| e.to_string())?;
        for id in recibos::pedidos_de_pr(p.root, p.pr) {
            let pid = relay_core::ids::PedidoId::nuevo(id.as_str()).map_err(|e| e.to_string())?;
            if let Some(doc) = crate::receipt_base::show(p.root, &id) {
                crate::receipt_base::sembrar_si_sin_proyeccion(
                    &mut base, p.root, &pid, &doc, &ahora, quien, "mergear",
                )?;
            }
            let devuelto = relay_log::proyeccion::leer(&base, &pid)
                .map_err(|e| e.to_string())?
                .is_some_and(|proy| proy.estado() == &relay_core::estado::Estado::Devuelto);
            if !devuelto {
                continue;
            }
            let actor_env = std::env::var("AGENT_RELAY_BUZON").ok();
            let criterio = crate::reencolar::Criterio {
                root: p.root,
                gestion: p.gestion,
                pedido: &id,
                head,
                pm: e.pm,
                actor: actor_env.as_deref(),
            };
            if let Err(motivo) = crate::reencolar::dictamen(&criterio) {
                let fila: Entrada = serde_json::from_value(json!({
                    "id": e.ticket.unwrap_or_default(), "pr": p.pr, "head": head,
                    "quien": e.pm, "merge_auto": p.merge_auto,
                }))
                .map_err(|x| x.to_string())?;
                let mundo = MundoAlarma::nuevo(p.root, Some(e.relay.to_path_buf()), PathBuf::new());
                alarmas::alarma_merge_rojo(p.root, &fila, "rechazado", &motivo, &mundo)?;
                return Ok(Salida::Rechazado(motivo));
            }
        }
    }
    // The queue records no approval nobody gave on this head: the table
    // refuses an order without one, and the refusal queues nothing and
    // names what is missing.
    let sin_aprobar = crate::cohorte_eventos::rechazan_encolada(p.root, p.pr, quien, &ahora)?;
    if !sin_aprobar.is_empty() {
        let motivo = format!(
            "PR #{} sin aprobación registrada sobre el head {} ({}): falta la firma del PO \
             (aprobar) sobre este head",
            p.pr,
            relay_core::texto::corto(head),
            sin_aprobar.join(", ")
        );
        let fila: Entrada = serde_json::from_value(json!({
            "id": e.ticket.unwrap_or_default(), "pr": p.pr, "head": head,
            "quien": e.pm, "merge_auto": p.merge_auto,
        }))
        .map_err(|x| x.to_string())?;
        let mundo = MundoAlarma::nuevo(p.root, Some(e.relay.to_path_buf()), PathBuf::new());
        alarmas::alarma_merge_rojo(p.root, &fila, "rechazado", &motivo, &mundo)?;
        return Ok(Salida::Rechazado(motivo));
    }
    // Ya encolado sobre este head (lo encoló `merge_auto`, p. ej., tras
    // `aprobar`): devuelve la fila viva existente y no registra un
    // segundo `EncoladaMerge`. Sin fila viva se sigue el camino normal.
    if todos_encolados(p.root, p.pr, head) {
        if let Some(existente) = fila_viva_merge(p.gestion, p.pr, head) {
            return Ok(Salida::Encolado(existente));
        }
    }
    crate::cohorte_eventos::registrar(p.root, p.pr, quien, &ahora, |pedido, actor, en| {
        relay_core::evento::Evento::EncoladaMerge { pedido, actor, en }
    })?;
    let salida =
        relay_gate::cola_io::enqueue(p.gestion, nuevo, &ahora).map_err(|x| x.to_string())?;
    if let Some(pid) = salida.dueno_reemplazado.filter(|p| *p > 0) {
        if let Ok(pid) = i32::try_from(pid) {
            // candado-detencion: acepta-sin-prueba: el dueño reemplazado ya no
            // es de este pedido; la fila nueva manda y el drenador despierta.
            let _ = relay_core::proceso::terminar_arbol(pid);
        }
    }
    despertar_drenador(p.gestion, e.relay);
    Ok(Salida::Encolado(salida.fila.id))
}

/// ROJO-MERGE-A-DEV: a text conflict returns each order of the PR a
/// `Devuelto` can move, with cause `conflict`, and hands it to the rework
/// (the same rounds as every other return). The dev prompt carries the
/// precheck's motive and the order to merge `origin/main`. `Ok(true)` when at
/// least one order was returned and relaunched.
fn devolver_por_conflicto(p: &Previo, motivo: &str, archivos: &[String]) -> Result<bool, String> {
    let Some(mut base) = relay_log::connect_if_present(&relay_log::ruta_db(p.root)) else {
        return Ok(false);
    };
    let mut devueltos = Vec::new();
    for id in recibos::pedidos_de_pr(p.root, p.pr) {
        let pid = relay_core::ids::PedidoId::nuevo(id.as_str()).map_err(|e| e.to_string())?;
        let estado = relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?;
        let acepta = matches!(
            estado.as_ref().map(relay_core::estado::Pedido::estado),
            Some(
                Estado::Entregado
                    | Estado::EnRevision
                    | Estado::PrAbierta { .. }
                    | Estado::Approved { .. }
                    | Estado::EnColaMerge
            )
        );
        if !acepta {
            continue;
        }
        let lista = if archivos.is_empty() {
            String::new()
        } else {
            format!(" Archivos: {}.", archivos.join(", "))
        };
        let evento = Evento::Devuelto {
            pedido: pid,
            motivo: format!(
                "{motivo}{lista} Fusiona origin/main en la rama del pedido y entrega de nuevo."
            ),
            actor: Actor::nuevo("motor").map_err(|e| e.to_string())?,
            en: Sistema.ahora(),
            cause: Some(ReturnCause::Conflict),
        };
        relay_log::registrar(
            &mut base,
            &evento,
            relay_log::Origen::numerado("merge-conflicto"),
            None,
        )
        .map_err(|e| e.to_string())?;
        devueltos.push(id);
    }
    drop(base);
    let mut alguno = false;
    for id in devueltos {
        match crate::rework::tras_devuelto(p.root, &id) {
            Ok(crate::rework::Obra::Ignorado) => {}
            Ok(_) => alguno = true,
            Err(e) => eprintln!("conflicto {id}: rework no encolado: {e}"),
        }
    }
    Ok(alguno)
}
