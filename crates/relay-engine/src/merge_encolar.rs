//! MERGE-EN-COLA (RUST-66 B): ports `approvals.encolar_merge`,
//! `candados_ok_vigente`, `merge_precheck.rechazo`, `clase_del_pedido`
//! (`focus.clase_ticket`) and `gate_cola.encolar` for a merge row. The
//! precheck runs before the queue; a refusal notices once per fact and
//! never takes a gate turn. Whoever queues runs no suite: the drainer is
//! woken through the consumer event.

use crate::avisos_real::{buzon_de_rol, EntornoReal};
use crate::consumidor::{self, Evento, MaquinaReal};
use crate::merge_previo::{prechequear, Previo};
use relay_avisos::envio::Entorno;
use relay_gate::cola::{Entrada, Nuevo};
use relay_request::alarmas::{self, Mundo};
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

/// Outcome, as Python's `estado`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Salida {
    /// `merge-encolado` with the gate row id.
    Encolado(String),
    /// `merge-rechazado` with the precheck's reason.
    Rechazado(String),
}

/// The lock authorization in force: the explicit one, or the one
/// registered over `head` in a receipt of the PR (fail closed).
pub fn candados_ok_vigente(
    root: &Path,
    pr: u64,
    explicito: Option<&str>,
    head: Option<&str>,
) -> Result<Option<String>, String> {
    let todos = recibos::leer_recibos(root);
    let lista: Vec<Value> = recibos::pedidos_de_pr(root, pr)
        .iter()
        .filter_map(|id| todos.get(id).cloned())
        .collect();
    let r = crate::firma_ops::op_candados(
        &json!({"pr": pr, "explicito": explicito, "head": head, "recibos": lista}),
    )?;
    Ok(r.get("motivo").and_then(Value::as_str).map(str::to_string))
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

/// `<gestion>/*/tickets/<ticket>.md`, the first in path order.
pub(crate) fn ruta_ticket(gestion: &Path, ticket: &str) -> Option<PathBuf> {
    let mut hallados: Vec<PathBuf> = std::fs::read_dir(gestion)
        .ok()?
        .flatten()
        .map(|e| e.path().join("tickets").join(format!("{ticket}.md")))
        .filter(|p| p.is_file())
        .collect();
    hallados.sort();
    hallados.into_iter().next()
}

fn clase_del_pedido(root: &Path, gestion: &Path, ticket: Option<&str>) -> &'static str {
    let firmantes: Vec<String> = ["po", "tecnica"]
        .iter()
        .filter_map(|r| buzon_de_rol(root, r))
        .collect();
    let texto = ticket
        .and_then(|t| ruta_ticket(gestion, t))
        .and_then(|p| std::fs::read_to_string(p).ok());
    clase_ticket(texto.as_deref(), &firmantes)
}

/// The notice world of a refusal: only `rechazado` reaches it, so it
/// never attributes a red run nor touches the queue.
struct MundoRechazo {
    entorno: EntornoReal,
    gestion: PathBuf,
}

impl Mundo for MundoRechazo {
    fn entorno(&self) -> &dyn Entorno {
        &self.entorno
    }
    fn gestion(&self, _: &Entrada) -> PathBuf {
        self.gestion.clone()
    }
    fn atribuir(&self, _: &Entrada, _: &[String]) -> (String, String, String) {
        (
            relay_gate::atribucion::NO_CONCLUYENTE.to_string(),
            "un rechazo previo no corrió tests".to_string(),
            String::new(),
        )
    }
    fn main_actual(&self, _: &Entrada) -> Option<String> {
        None
    }
    fn linea(&self, p: &Entrada) -> String {
        let reposo = relay_core::reloj::SinReposo;
        relay_gate::cola_linea::linea_estado(
            p,
            &relay_gate::cola_linea::Contexto {
                cola: &[],
                libro: &[],
                ahora: self.entorno.ahora(),
                reposo: &reposo,
                motor_integra: false,
            },
        )
    }
    fn despertar_cola(&self, _: &Path) {}
    fn ahora(&self) -> (f64, String) {
        (self.entorno.ahora(), self.entorno.cuando())
    }
}

/// Wakes the queue drainer (`gate.drain.despertar`).
pub fn despertar_drenador(gestion: &Path, relay: &Path) {
    let ses = gestion.join(".sesiones");
    let _ = std::fs::create_dir_all(&ses);
    let argv: Vec<String> = vec![
        relay.display().to_string(),
        "gate_cola".into(),
        "drenar".into(),
        "0".into(),
    ];
    // IDENTIDAD-NO-SE-HEREDA: no relay identity and no harness session.
    let skill = relay.parent().and_then(Path::parent).unwrap_or(relay);
    let mut fuera: Vec<String> = ["AGENT_RELAY_BUZON", "PM_LINE", "AGENT_RELAY_SESION"]
        .iter()
        .map(|v| (*v).to_string())
        .collect();
    for a in crate::firmante::adapters(&crate::firmante::dir_adapters(skill)) {
        fuera.extend(a.variables_sesion);
    }
    let env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| !fuera.contains(k))
        .collect();
    let log = ses.join("gate-drenador.log");
    let candado = ses.join("gate-drenador.lock");
    consumidor::asegurar(
        &Evento {
            nombre: "gate-drenador",
            raiz: &ses,
            argv: &argv,
            log: Some(&log),
            env: &env,
            candado: Some(&candado),
        },
        &MaquinaReal,
    );
}

/// Prechecks, then queues the merge row and wakes the drainer.
pub fn encolar_merge(e: &Encargo) -> Result<Salida, String> {
    let p = &e.previo;
    let head = p.head.ok_or("encolar_merge: falta el head de la PR")?;
    let candados = candados_ok_vigente(p.root, p.pr, p.candados_ok, Some(head))?;
    let previo = Previo {
        candados_ok: candados.as_deref(),
        ..*p
    };
    if let Some(motivo) = prechequear(&previo) {
        let fila: Entrada = serde_json::from_value(json!({
            "id": e.ticket.unwrap_or_default(), "pr": p.pr, "head": head,
            "quien": e.pm, "merge_auto": p.merge_auto,
        }))
        .map_err(|x| x.to_string())?;
        let mundo = MundoRechazo {
            entorno: EntornoReal {
                root: p.root.to_path_buf(),
                relay: Some(e.relay.to_path_buf()),
            },
            gestion: p.gestion.to_path_buf(),
        };
        alarmas::alarma_merge_rojo(p.root, &fila, "rechazado", &motivo, &mundo)?;
        return Ok(Salida::Rechazado(motivo));
    }
    let ahora = consumidor::ahora_iso();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let origen = match p.linea {
        Some(l) => json!({"linea": l, "pr": p.pr}),
        None => json!({"request_id": e.request_id, "pr": p.pr}),
    };
    let mut extra = Map::new();
    for (k, v) in [
        ("encolado", json!(ahora)),
        ("gate_base", Value::Null),
        ("root", json!(p.root)),
        ("db_path", json!("")),
        ("candados_ok", json!(candados)),
        ("merge_auto", json!(p.merge_auto)),
        ("sin_rojo", json!(e.sin_rojo)),
        ("head", json!(head)),
        ("origen", origen),
    ] {
        extra.insert(k.into(), v);
    }
    let nuevo = Nuevo {
        proyecto: p.project.display().to_string(),
        nombre: p
            .project
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        sha: Some(head.to_string()),
        tipo: "merge".into(),
        head: Some(head.to_string()),
        pr: Some(p.pr),
        ticket: e.ticket.map(str::to_string),
        clase: Some(clase_del_pedido(p.root, p.gestion, e.ticket).into()),
        quien: e.pm.map(str::to_string),
        etapa: Some("merge".into()),
        extra,
        ahora_ts: ts,
        ahora_iso: ahora.clone(),
    };
    let quien = e.pm.unwrap_or("mergear");
    crate::cohorte_eventos::registrar(p.root, p.pr, quien, &ahora, |pedido, actor, en| {
        relay_core::evento::Evento::EncoladaMerge { pedido, actor, en }
    })?;
    let salida =
        relay_gate::cola_io::enqueue(p.gestion, nuevo, &ahora).map_err(|x| x.to_string())?;
    if let Some(pid) = salida.dueno_reemplazado.filter(|p| *p > 0) {
        let pid = nix::unistd::Pid::from_raw(pid as i32);
        let _ = nix::sys::signal::killpg(pid, nix::sys::signal::Signal::SIGKILL);
        let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL);
    }
    despertar_drenador(p.gestion, e.relay);
    Ok(Salida::Encolado(salida.fila.id))
}
