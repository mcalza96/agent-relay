//! Native `aprobar` (RUST-66 B): ports `approvals.aprobar`,
//! `_registrar_sin_preview`, `_identidad`, `_registrar_candados_ok` and
//! `_aviso_falta_preview`. The decision stays in [`op_approve`]; this
//! module gathers identity and rows and applies the effects: the signature
//! row, the candados stamp, the automatic merge and the preview notice.

use crate::avisos_real::{buzon_de_rol, EntornoReal};
use crate::firma_nativa::{self, Juicio};
use crate::firma_ops::{op_approve, op_candados_stamp};
use crate::firmante::{sesion_registrada, Firmante};
use crate::merge_auto::{merge_si_cumple, Auto, Resultado};
use crate::proyeccion::recibos::leer_registro;
use crate::registro_preview::registrar_sin_preview;
use relay_avisos::envio::{enviar, Envio};
use relay_config::proyecto;
use relay_core::GitHub;
use relay_gate::cola_reintento::{reencolar_por_firma, FirmaFila};
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{self, Cambio};
use relay_request::recibos;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

/// One `aprobar` call.
pub struct Aprobacion<'a> {
    pub root: &'a Path,
    pub pr: u64,
    pub sha: &'a str,
    pub nota: Option<&'a str>,
    pub candados_ok: Option<&'a str>,
    pub sin_preview: bool,
    /// `AGENT_RELAY_BUZON` of the signing process.
    pub buzon: &'a str,
    pub firmante: &'a Firmante<'a>,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

fn recibo(root: &Path, id: &str) -> Value {
    crate::receipt_base::show(root, id).unwrap_or_else(|| json!({}))
}

fn con_preview(d: &Value) -> bool {
    d.get("preview")
        .is_some_and(|p| !p.is_null() && p != &json!("") && p != &json!(false))
}

fn sin_preview_de_pr(a: &Aprobacion) -> Result<(), String> {
    let pedidos = crate::receipt_base::pedidos_de_pr(a.root, a.pr);
    if pedidos.is_empty() {
        return Err(format!(
            "PR #{}: no hay pedidos para registrar --sin-preview",
            a.pr
        ));
    }
    if let Some(p) = pedidos.iter().find(|p| con_preview(&recibo(a.root, p))) {
        return Err(format!(
            "el pedido {p} ya tiene preview real; no se pisa con --sin-preview"
        ));
    }
    for p in &pedidos {
        registrar_sin_preview(a.root, p, Some(a.pr), a.git, a.forja)?;
    }
    Ok(())
}

/// Roles the signing mailbox holds (both when po and tecnica coincide).
fn identidad(root: &Path, buzon: &str) -> Result<Vec<String>, String> {
    let ocupados: Vec<String> = ["po", "tecnica"]
        .iter()
        .filter(|r| !buzon.is_empty() && buzon_de_rol(root, r).as_deref() == Some(buzon))
        .map(|r| (*r).to_string())
        .collect();
    if ocupados.is_empty() {
        let de = |r| buzon_de_rol(root, r).unwrap_or_else(|| r.to_string());
        // One mailbox may own both roles: name it once, never twice.
        let mut nombres = vec![de("po")];
        let tecnica = de("tecnica");
        if tecnica != nombres[0] {
            nombres.push(tecnica);
        }
        return Err(format!(
            "sin identidad válida en AGENT_RELAY_BUZON ({})",
            nombres.join(" o ")
        ));
    }
    Ok(ocupados)
}

fn sellar_candados(
    a: &Aprobacion,
    motivo: &str,
    firma: Option<&(String, String)>,
) -> Result<(), String> {
    for pedido in crate::receipt_base::pedidos_de_pr(a.root, a.pr) {
        let datos = recibo(a.root, &pedido);
        let respuesta = op_candados_stamp(&json!({
            "motivo": motivo, "sha": a.sha, "pr_head": datos.get("pr_head"),
            "firma": firma.map(|(h, s)| json!({"buzon": a.buzon, "harness": h, "sesion": s})),
        }))?;
        if let Some(e) = respuesta.get("error").and_then(Value::as_str) {
            return Err(e.to_string());
        }
        if let Some(cambios) = respuesta.get("cambios").and_then(Value::as_object) {
            let cambio = Cambio {
                datos: cambios.clone(),
                ..Cambio::default()
            };
            recibo_escritor::actualizar(a.root, &pedido, &cambio, "aprobar")?;
        }
    }
    Ok(())
}

fn aviso_falta_preview(a: &Aprobacion, pedidos: &[String]) -> Option<String> {
    let mut linea = None;
    for p in pedidos {
        let d = recibo(a.root, p);
        if con_preview(&d) {
            return None;
        }
        if let Some(l) = d
            .get("linea")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty())
        {
            linea = Some(l.to_string());
        }
    }
    let root = a.root.display();
    let comando = match &linea {
        Some(l) => format!("relay dev_worktree registrar-preview {root} --linea {l} --sin-preview"),
        None => format!(
            "relay dev_worktree registrar-preview {root} --pedido {} --sin-preview",
            pedidos.first()?
        ),
    };
    let texto = format!(
        "[encargo] la firma de la PR #{} está completa sin UI pero no hay preview registrado: \
         sin preview se sigue asumiendo UI y no se mergea. Si el cambio no tiene UI, el comando es: {comando}",
        a.pr
    );
    let entorno = EntornoReal {
        root: a.root.to_path_buf(),
        relay: Some(a.relay.to_path_buf()),
    };
    let clases: &[&str] = if buzon_de_rol(a.root, "po") == buzon_de_rol(a.root, "tecnica") {
        &["autorizacion"]
    } else {
        &["autorizacion", "estado"]
    };
    for clase in clases {
        let envio = Envio {
            clase,
            remitente: "aprobar",
            texto: &texto,
            ..Envio::default()
        };
        if let Err(e) = enviar(a.root, &envio, &entorno) {
            eprintln!("aprobar: aviso de preview no enviado ({e})");
        }
    }
    Some(texto)
}

fn resultado_json(r: &Resultado) -> Value {
    match r {
        Resultado::Encolado(id) => json!({"estado": "merge-encolado", "gate_pedido": id}),
        Resultado::Rechazado(m) => json!({"estado": "merge-rechazado", "motivo": m}),
        Resultado::Pendiente(a) => json!({"estado": "merge-pendiente", "aviso": a}),
    }
}

/// Signs PR `pr` at `sha` with the role of this mailbox; returns the row.
pub fn aprobar(a: &Aprobacion) -> Result<Value, String> {
    if a.pr < 1 {
        return Err("--pr debe ser entero positivo".to_string());
    }
    if a.sha.len() != 40
        || !a
            .sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("--sha debe ser un SHA completo de 40 caracteres hexadecimales".to_string());
    }
    if a.sin_preview {
        sin_preview_de_pr(a)?;
    }
    let ocupados = identidad(a.root, a.buzon)?;
    let firma = sesion_registrada(a.firmante, a.buzon)?;
    let proyectos: BTreeSet<String> = leer_registro(a.root)
        .iter()
        .filter_map(|e| e.get("project").and_then(Value::as_str))
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    let [project] = proyectos.iter().collect::<Vec<_>>()[..] else {
        return Err(format!(
            "aprobar: el buzón no apunta a un único proyecto ({})",
            proyectos.len()
        ));
    };
    let project = Path::new(project);
    let ui = firma_nativa::ui_de_pr(a.root, a.pr, a.git)? != Some(false);
    let cfg = proyecto::leer(project).map_err(|e| e.to_string())?;
    let firmas_config = (ui && !cfg.merge_autoriza.is_empty()).then_some(&cfg.merge_autoriza);
    let gestion = relay_config::gestion_declarada(project);
    let filas: Vec<Value> = recibos::firmas_de_pr(&gestion, a.pr)
        .into_iter()
        .map(Value::Object)
        .collect();
    let respuesta = op_approve(&json!({
        "pr": a.pr, "sha": a.sha, "ui": ui, "firmas_config": firmas_config,
        "ocupados": ocupados, "filas": filas,
        "firma": firma.as_ref().map(|(h, s)| json!({"harness": h, "sesion": s})),
    }))?;
    if let Some(e) = respuesta.get("error").and_then(Value::as_str) {
        return Err(e.to_string());
    }
    let por = respuesta.get("por").cloned().unwrap_or(Value::Null);
    if let Some(motivo) = a.candados_ok.map(str::trim).filter(|m| !m.is_empty()) {
        sellar_candados(a, motivo, firma.as_ref())?;
    }
    let ahora_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let fecha = relay_gate::delivery::iso_utc(ahora_ts as u64);
    let mut fila = Map::new();
    fila.insert("pr".into(), json!(a.pr));
    fila.insert("sha".into(), json!(a.sha));
    fila.insert("por".into(), por);
    fila.insert("fecha".into(), json!(fecha));
    if let Some((h, s)) = &firma {
        fila.insert("harness".into(), json!(h));
        fila.insert("sesion".into(), json!(s));
    }
    if let Some(n) = a.nota.filter(|n| !n.is_empty()) {
        fila.insert("nota".into(), json!(n));
    }
    let head = relay_core::ids::Sha::nuevo(a.sha).map_err(|e| e.to_string())?;
    let actor = fila
        .get("por")
        .and_then(Value::as_str)
        .unwrap_or("po")
        .to_string();
    crate::cohorte_eventos::registrar(a.root, a.pr, &actor, &fecha, |pedido, actor, en| {
        relay_core::evento::Evento::Firmada {
            pedido,
            head: head.clone(),
            actor,
            en,
        }
    })?;
    let ruta = gestion.join(".sesiones/aprobaciones.jsonl");
    if let Some(dir) = ruta.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ruta)
        .map_err(|e| format!("{}: {e}", ruta.display()))?;
    writeln!(f, "{}", Value::Object(fila.clone())).map_err(|e| e.to_string())?;
    // FIRMA-REENCOLA-MERGE: the signature may land after the merge already
    // failed for lack of it. The queue row of this PR and head decides in
    // the same step: a wait or red for lack of signature goes back to the
    // queue (only then is `merge-encolado` reported); a live row picks the
    // signature up when its run starts and reports `en-cola`; a red for
    // another motive stays; no row runs the normal auto-merge.
    let cola_gestion = a.root.parent().unwrap_or(a.root);
    let mut already_queued: Option<String> = None;
    let auto = match reencolar_por_firma(cola_gestion, a.pr, a.sha, ahora_ts, &fecha)
        .map_err(|e| e.to_string())?
    {
        FirmaFila::Reencolada(id) => {
            crate::merge_encolar::despertar_drenador(cola_gestion, a.relay);
            Some(Resultado::Encolado(id))
        }
        FirmaFila::Viva(id) => {
            already_queued = Some(id);
            None
        }
        FirmaFila::RojaOtra(_) => None,
        FirmaFila::Nada => merge_si_cumple(&Auto {
            root: a.root,
            pr: a.pr,
            sha: Some(a.sha),
            git: a.git,
            forja: a.forja,
            relay: a.relay,
        })?,
    };
    if let Some(r) = &auto {
        fila.insert("merge_auto".into(), resultado_json(r));
    } else if let Some(id) = &already_queued {
        fila.insert(
            "merge_auto".into(),
            json!({"estado": "en-cola", "gate_pedido": id}),
        );
    }
    let completa_sin_ui = || {
        firma_nativa::juzgar(&Juicio {
            project,
            root: a.root,
            gestion: &gestion,
            pr: a.pr,
            sha: a.sha,
            ui: Some(false),
            git: a.git,
        })
        .is_ok()
    };
    if matches!(auto, Some(Resultado::Pendiente(_))) && ui && !a.sin_preview && completa_sin_ui() {
        let pedidos = crate::receipt_base::pedidos_de_pr(a.root, a.pr);
        if !pedidos.is_empty() {
            if let Some(aviso) = aviso_falta_preview(a, &pedidos) {
                fila.insert("aviso_preview".into(), json!(aviso));
            }
        }
    }
    Ok(Value::Object(fila))
}
