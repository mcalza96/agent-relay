//! Phase 2 of `registrar-pr` (RUST-66 B): ports `register.completar`.
//! Revalidates delivery, head and foreign registrations against the photo
//! taken before the checks, writes the receipt through the one writer, then
//! sends the «PR listo» notice and tries the automatic merge.

use crate::avanzar::texto;
use crate::aviso_pr::{avisar, Aviso};
use crate::lanzamiento::entrada;
use crate::merge_auto::{merge_si_cumple, Auto, Resultado, Veredicto};
use relay_avisos::envio::Entorno;
use relay_core::GitHub;
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

/// Fields that change what was checked (`_CAMPOS_GATEADOS`).
const GATEADOS: [&str; 4] = ["pr", "pr_head", "commit", "sha"];
/// What phase 2 receives from phase 1.
pub struct Completar<'a> {
    pub root: &'a Path,
    pub request_id: &'a str,
    pub pr: u64,
    /// The observed PR identity (`pr`, `pr_head`, `pr_repo`, ...).
    pub observado: &'a Map<String, Value>,
    /// The receipt photo taken before the checks.
    pub data: &'a Value,
    /// The PR head read again right now.
    pub reciente_head: &'a str,
    pub base: Option<&'a str>,
    pub cupo: Value,
    pub cambia_matriz: bool,
    pub excepcion: Option<&'a str>,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
    pub entorno: &'a dyn Entorno,
}

fn campo<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.get(k).unwrap_or(&Value::Null)
}

fn linea(v: &Value) -> Option<&str> {
    v.get("linea").and_then(Value::as_str)
}

fn corto(s: &str) -> &str {
    s.get(..12).unwrap_or(s)
}

/// The ticket of a launch record: its `ticket` field, else the id prefix
/// (`<ticket>--<pm>--<stamp>`).
fn ticket_de(v: &Value) -> Option<String> {
    texto(v, "ticket")
        .map(str::to_string)
        .or_else(|| texto(v, "id").map(|i| i.split("--").next().unwrap_or(i).to_string()))
}

/// Requests `id` relaunched, transitively, through what the launcher
/// already writes: the `superseded_by` pointer a superseded predecessor
/// carries, and the same-ticket requests launched before a `--retry`
/// (those are the `previos` the relaunch superseded or kept). Fail-closed:
/// a request with no such link has no ancestors.
pub fn antecesores(root: &Path, id: &str) -> Vec<String> {
    let registros = crate::proyeccion::recibos::leer_registro(root);
    let mut orden: Vec<Value> = Vec::new();
    let mut posicion: BTreeMap<String, usize> = BTreeMap::new();
    for e in registros {
        let Some(pid) = texto(&e, "id").map(str::to_string) else {
            continue;
        };
        if let std::collections::btree_map::Entry::Vacant(v) = posicion.entry(pid) {
            v.insert(orden.len());
            orden.push(e);
        }
    }
    // Reverse `superseded_by`: successor -> predecessors it superseded.
    // Every receipt answers, not only `.delivery` ones: a predecessor that
    // never delivered lands as `Descartado` on its queue stage
    // (RETRY-DESDE-TRABAJANDO) and its pointer must still be followed.
    let mut por_sucesor: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (pid, doc) in crate::receipt_base::todos(root) {
        if let Some(sucesor) = texto(&doc, "superseded_by") {
            por_sucesor
                .entry(sucesor.to_string())
                .or_default()
                .push(pid);
        }
    }
    let mut vistos: BTreeSet<String> = [id.to_string()].into_iter().collect();
    let mut cola: VecDeque<String> = [id.to_string()].into_iter().collect();
    while let Some(actual) = cola.pop_front() {
        for previo in por_sucesor.get(&actual).cloned().unwrap_or_default() {
            if vistos.insert(previo.clone()) {
                cola.push_back(previo);
            }
        }
        let Some(&pos) = posicion.get(&actual) else {
            continue;
        };
        let registro = &orden[pos];
        if registro.get("retry").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let Some(ticket) = ticket_de(registro) else {
            continue;
        };
        for previo in &orden[..pos] {
            if ticket_de(previo).as_deref() != Some(ticket.as_str()) {
                continue;
            }
            if let Some(pid) = texto(previo, "id").map(str::to_string) {
                if vistos.insert(pid.clone()) {
                    cola.push_back(pid);
                }
            }
        }
    }
    vistos.remove(id);
    // Launch order first (only records the launcher wrote).
    let en_orden: Vec<String> = orden
        .iter()
        .filter_map(|e| texto(e, "id").map(str::to_string))
        .filter(|pid| vistos.contains(pid))
        .collect();
    let mut fuera = en_orden.clone();
    for pid in &vistos {
        if !en_orden.contains(pid) {
            fuera.push(pid.clone());
        }
    }
    fuera
}

/// Foreign requests that already register `pr` (same line is not foreign;
/// neither is a predecessor relaunched by `id`, REWORK-HEREDA-PR).
pub fn ajenos(
    root: &Path,
    id: &str,
    pr: u64,
    actual: &Value,
    git: &dyn Git,
) -> Result<Vec<String>, String> {
    let antecesores = antecesores(root, id);
    let mut out = Vec::new();
    for otro in relay_request::recibos::pedidos_de_pr(root, pr) {
        if otro == id || antecesores.contains(&otro) {
            continue;
        }
        if linea(actual).is_none() || linea(&entrada(root, &otro, git)?) != linea(actual) {
            out.push(otro);
        }
    }
    Ok(out)
}

/// Emits the typed PR-opening steps this registration owes from the stored
/// projection: `ARevision` when still `Entregado`, then `PrAbierta`.
/// Idempotent when the PR is already open; a foreign stored state is left
/// for the receipt write to refuse fail-closed.
fn abrir_pr_tipado(root: &Path, id: &str, pr: u64, head: &str) -> Result<(), String> {
    use relay_core::entorno::{Reloj, Sistema};
    use relay_core::estado::Estado;
    use relay_core::evento::{Actor, Evento, Instante};
    use relay_core::ids::{ArbolId, NumeroPr, PedidoId, Sha};
    let pid = PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let ruta = relay_log::ruta_db(root);
    let mut base = relay_log::conectar(&ruta).map_err(|e| e.to_string())?;
    let vigente = relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?;
    let vigente = match vigente {
        Some(p) => p,
        None => {
            // Legacy receipt without a projection: seed its history first
            // (importer only), then emit the opening steps from there.
            let ahora_semilla = Sistema.ahora();
            let doc = crate::receipt_base::show(root, id)
                .ok_or_else(|| format!("sin recibo legible para {id}"))?;
            let n_semilla = relay_log::consultas::next_event_id(&base).unwrap_or(1);
            crate::receipt_base::sembrar_si_sin_proyeccion(
                &mut base,
                root,
                &pid,
                &doc,
                ahora_semilla.as_str(),
                "registrar-pr",
                &format!("registrar-pr-semilla/{id}#{n_semilla}"),
            )?;
            match relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())? {
                Some(p) => p,
                None => return Ok(()),
            }
        }
    };
    let actor = Actor::nuevo("registrar-pr").map_err(|e| e.to_string())?;
    let ahora = Sistema.ahora();
    let en = Instante::nuevo(ahora.as_str()).map_err(|e| e.to_string())?;
    let mut registrar_tipado = |evento: &Evento| -> Result<(), String> {
        let n = relay_log::consultas::next_event_id(&base).unwrap_or(1);
        relay_log::registrar(&mut base, evento, &format!("registrar-pr/{id}#{n}"), None)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    match vigente.estado() {
        Estado::Entregado => {
            let arbol = ArbolId::nuevo(head).map_err(|e| e.to_string())?;
            registrar_tipado(&Evento::ARevision {
                pedido: pid.clone(),
                arbol,
                actor: actor.clone(),
                en: en.clone(),
            })?;
            let head_sha = Sha::nuevo(head).map_err(|e| e.to_string())?;
            let pr_num = NumeroPr::nuevo(pr).map_err(|e| e.to_string())?;
            registrar_tipado(&Evento::PrAbierta {
                pedido: pid,
                pr: pr_num,
                head: head_sha,
                actor,
                en,
            })
        }
        Estado::EnRevision => {
            let head_sha = Sha::nuevo(head).map_err(|e| e.to_string())?;
            let pr_num = NumeroPr::nuevo(pr).map_err(|e| e.to_string())?;
            registrar_tipado(&Evento::PrAbierta {
                pedido: pid,
                pr: pr_num,
                head: head_sha,
                actor,
                en,
            })
        }
        _ => Ok(()),
    }
}

/// Validates and writes; answers the receipt as written.
pub fn completar(c: &Completar<'_>) -> Result<Value, String> {
    let actual = entrada(c.root, c.request_id, c.git)?;
    relay_core::ids::PedidoId::nuevo(c.request_id).map_err(|e| format!("id inválido ({e})"))?;
    let vigente: Value = crate::receipt_base::show(c.root, c.request_id)
        .ok_or_else(|| format!("sin recibo legible para {}", c.request_id))?;
    // The single identity primitive: a field the receipt lost (`session`
    // null after `reubicar` on pre-fix launches) is not a contradiction.
    if relay_request::integrar_reglas::identidad_contradice(&actual, &vigente) {
        return Err(
            "la entrega ya no corresponde al lanzamiento; revisa y repite \
                    registrar-pr; no se registra"
                .into(),
        );
    }
    let estado = vigente.get("status").and_then(Value::as_str);
    if estado != Some("delivered") {
        return Err(format!(
            "el pedido cambió de estado durante el gate (ahora {}); revisa y repite \
             registrar-pr; no se registra",
            estado.unwrap_or("None")
        ));
    }
    if GATEADOS
        .iter()
        .any(|k| campo(&vigente, k) != campo(c.data, k))
    {
        return Err(
            "el pedido cambió durante el gate; revisa y repite registrar-pr; no se registra".into(),
        );
    }
    if let Some(otro) = ajenos(c.root, c.request_id, c.pr, &actual, c.git)?.first() {
        return Err(format!(
            "PR #{} ya lo registra el pedido {otro}; descarta uno de los dos o junta los \
             pedidos en una línea; no se registra",
            c.pr
        ));
    }
    // REWORK-HEREDA-PR: relaunched predecessors registering this PR are
    // inherited, not foreign; once this registration lands they are
    // superseded by it below (no manual discard).
    let registrantes = relay_request::recibos::pedidos_de_pr(c.root, c.pr);
    let heredados: Vec<String> = antecesores(c.root, c.request_id)
        .into_iter()
        .filter(|a| registrantes.contains(a))
        .collect();
    let head = c
        .observado
        .get("pr_head")
        .and_then(Value::as_str)
        .unwrap_or("");
    if c.reciente_head != head {
        return Err(format!(
            "el head del PR #{} cambió durante el gate (gateado {}, ahora {}); revisa el nuevo \
             head y repite registrar-pr; no se registra",
            c.pr,
            corto(head),
            corto(c.reciente_head)
        ));
    }
    let mut datos = c.observado.clone();
    if c.cambia_matriz {
        datos.insert("harness_matrix_gate".into(), Value::Bool(true));
    }
    match c.excepcion {
        Some(e) => datos.insert("sin_rojo".into(), Value::String(e.to_string())),
        None => datos.insert("rojo".into(), json!({"base": c.base, "head": head})),
    };
    let preview_al_dia = vigente
        .get("preview")
        .and_then(|p| p.get("sha"))
        .and_then(Value::as_str)
        == Some(head);
    datos.insert("preview_current".into(), Value::Bool(preview_al_dia));
    datos.insert("cupo_despliegues".into(), c.cupo.clone());
    // PREVIEW-LISTA-AVISA: a pending deploy opens the PO wait; the daemon
    // drain pass polls it and tells the PO when the preview is ready.
    let proyecto = actual.get("project").and_then(Value::as_str).unwrap_or("");
    let deploy = relay_request::deploy::estado(c.forja, proyecto, head);
    if let Some(espera) =
        crate::preview_espera::espera_para(head, &deploy, c.entorno.epoch() as i64)
    {
        datos.insert("preview_wait".into(), espera);
    }
    // CONS-MAQUINA R2: opening the PR from `Entregado` is two typed steps;
    // this site emits them (`ARevision`, then `PrAbierta`) so the receipt
    // write below lands zero steps. From `EnRevision` only `PrAbierta` is
    // owed; any other stored state is left to the receipt write to refuse.
    abrir_pr_tipado(c.root, c.request_id, c.pr, head)?;
    let cambio = Cambio {
        datos,
        esperado: Some(vigente),
        ..Cambio::default()
    };
    let escrito = recibo_escritor::actualizar(c.root, c.request_id, &cambio, "registrar-pr")?;
    for pid in &heredados {
        crate::lanzador::encolar::superseder(c.root, pid, c.request_id, None)?;
    }
    // RESOURCES-LIFECYCLE (criterion 2): the declared build output goes now;
    // the merge gate builds in its own tree. Best-effort, never unregisters.
    let proyecto = actual.get("project").and_then(Value::as_str).unwrap_or("");
    let directorio = actual
        .get("directory")
        .and_then(Value::as_str)
        .unwrap_or("");
    let liberados = crate::recursos::on_pr_registered(Path::new(proyecto), Path::new(directorio));
    if !liberados.is_empty() {
        eprintln!("build output freed: {}", liberados.join(", "));
    }
    if let Some(texto) = relay_request::deploy::aviso(&c.cupo) {
        eprintln!("{texto}");
    }
    let aviso = Aviso {
        root: c.root,
        entry: &actual,
        data: &escrito,
        git: c.git,
        entorno: c.entorno,
    };
    if let Some(mid) = avisar(&aviso)? {
        eprintln!("aviso «PR listo» a firmas: {mid}");
    }
    let auto = Auto {
        root: c.root,
        pr: c.pr,
        sha: None,
        git: c.git,
        forja: c.forja,
        relay: c.relay,
    };
    if let Veredicto::Procede(r) = merge_si_cumple(&auto)? {
        let estado = match r {
            Resultado::Encolado(_) => "encolado",
            Resultado::Rechazado(_) => "rechazado",
            Resultado::Pendiente(_) => "merge-pendiente",
        };
        eprintln!("merge automático al registrar: {estado}");
    }
    Ok(escrito)
}
