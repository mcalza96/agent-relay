//! Native `aprobar` (RUST-66 B): ports `approvals.aprobar`,
//! `_registrar_sin_preview`, `_identidad`, `_registrar_candados_ok` and
//! `_aviso_falta_preview`. The decision stays in [`op_approve`]; this
//! module gathers identity and rows and applies the effects: the signature
//! row, the candados stamp, the automatic merge and the preview notice.

use crate::avisos_real::{buzon_de_rol, EntornoReal};
use crate::firma_nativa::{self, Juicio};
use crate::firma_ops::{approve, candados_stamp};
use crate::firmante::{sesion_registrada, Firmante};
use crate::merge_auto::{registrada, NoEncolado, Resultado};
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
    let pedidos = recibos::pedidos_de_pr(a.root, a.pr);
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
    for pedido in recibos::pedidos_de_pr(a.root, a.pr) {
        let datos = recibo(a.root, &pedido);
        let mut firma_map = Map::new();
        if let Some((h, s)) = firma {
            firma_map.insert("buzon".into(), json!(a.buzon));
            firma_map.insert("harness".into(), json!(h));
            firma_map.insert("sesion".into(), json!(s));
        }
        let fijado = Some(a.sha)
            .filter(|s| !s.is_empty())
            .or_else(|| datos.get("pr_head").and_then(Value::as_str));
        if let Some(cambios) = candados_stamp(
            motivo,
            fijado,
            (!firma_map.is_empty()).then_some(&firma_map),
        ) {
            let cambio = Cambio {
                datos: cambios.clone(),
                ..Cambio::default()
            };
            recibo_escritor::actualizar(a.root, &pedido, &cambio, "aprobar")?;
        }
    }
    Ok(())
}

/// Refreshes `candados_ok` on queue row `id` from the seal stamped on the
/// PR's receipts (CANDADOS-OK-A-COLA): a row queued before this signature
/// — or the clone `reencolar_por_firma` inherited from it — carries no
/// motive, and the chain would refuse it for candados despite the seal
/// over this exact head. Same reader and head key as `encolar_merge`;
/// no stamp in force leaves the row untouched.
fn refrescar_candados_en_fila(
    root: &Path,
    gestion: &Path,
    pr: u64,
    sha: &str,
    id: &str,
) -> Result<(), String> {
    let Some(motivo) = crate::merge_encolar::candados_ok_vigente(root, pr, None, Some(sha))? else {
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

/// The `no-encolado` envelope: the queue did not move and why, with the
/// exact action that unblocks it. Always present when nothing queued, so a
/// bare `{fecha,por,pr,sha}` never leaves the signer guessing.
fn no_encolado_json(m: &NoEncolado, root: &Path, sha: Option<&str>) -> Value {
    json!({"estado": "no-encolado", "codigo": m.codigo(),
           "motivo": m.motivo(), "accion": m.accion(root, sha)})
}

/// Motive of a red row for another cause (`RojaOtra`): the row's own
/// `detalle`, so the signed row says why the queue did not move.
fn motivo_roja_otra(gestion: &Path, id: &str, pr: u64) -> NoEncolado {
    let detalle = relay_gate::cola_io::leer(gestion)
        .unwrap_or_default()
        .into_iter()
        .find(|f| f.id == id)
        .and_then(|f| {
            f.resto
                .get("detalle")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_default();
    NoEncolado::RojaOtra {
        pr,
        fila: id.to_string(),
        detalle,
    }
}

/// Whether the signed row left the merge unqueued for lack of a
/// registration: the CLI exits non-zero then (the signature stays saved).
#[must_use]
pub fn sin_pr_registrada(fila: &Value) -> bool {
    fila.get("merge_auto")
        .and_then(|m| m.get("codigo"))
        .and_then(Value::as_str)
        .is_some_and(|c| c == NoEncolado::SIN_PR || c == NoEncolado::SIN_PEDIDOS)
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
    // FUENTE-UNICA-S6: the signature event is the only record (the
    // `.sesiones/aprobaciones.jsonl` append is cut). Import the legacy files
    // first, before anything below creates the base: otherwise the writers
    // below (`sellar_candados`, the registrar) land on an empty base and a
    // file-only checkout would lose the signature instead of recording it.
    let ruta_db = relay_log::ruta_db(a.root);
    if !ruta_db.is_file() {
        let mut base = relay_log::conectar(&ruta_db).map_err(|e| e.to_string())?;
        relay_log::importar(&mut base, a.root).map_err(|e| e.to_string())?;
    }
    if a.sin_preview {
        sin_preview_de_pr(a)?;
    }
    let ocupados = identidad(a.root, a.buzon)?;
    let firma = sesion_registrada(a.firmante, a.buzon)?;
    let proyectos: BTreeSet<String> = relay_log::launches_at(a.root)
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
    let filas: Vec<Map<String, Value>> = recibos::firmas_de_pr(&gestion, a.pr);
    let por_texto = approve(
        a.pr,
        a.sha,
        ui,
        firmas_config.map(|f| f.as_slice()),
        &ocupados,
        &filas,
        firma.as_ref().map(|(h, s)| (h.as_str(), s.as_str())),
    )?;
    let por = json!(por_texto);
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
    // The cohort gate (`cohorte_eventos::registrar`) no longer applies: its
    // "untouched legacy path" WAS the file. The signature records natively
    // for every projected order of the PR, fail-closed on machine rejection.
    {
        let mut base = relay_log::conectar(&ruta_db).map_err(|e| e.to_string())?;
        for id in recibos::pedidos_de_pr(a.root, a.pr) {
            let pid = relay_core::ids::PedidoId::nuevo(&id).map_err(|e| e.to_string())?;
            // Idempotent re-sign: an order already queued past the signature
            // for this head keeps its coverage. Recording again would fail
            // closed (`Firmada` only walks from `PrAbierta`/`Firmada`), while
            // the requeue step below still reports the live row. Past the
            // signature the policy is necessarily complete (the merge only
            // queued on a satisfied policy), so skipping loses no signer.
            let cubierta = relay_log::proyeccion::leer(&base, &pid)
                .map_err(|e| e.to_string())?
                .is_some_and(|p| *p.estado() == relay_core::estado::Estado::EnColaMerge)
                && relay_log::firmada_cubre(&base, &id, a.sha).map_err(|e| e.to_string())?;
            if cubierta {
                continue;
            }
            let evento = relay_core::evento::Evento::Firmada {
                pedido: pid,
                head: head.clone(),
                actor: relay_core::evento::Actor::nuevo(&actor).map_err(|e| e.to_string())?,
                en: relay_core::evento::Instante::nuevo(&fecha).map_err(|e| e.to_string())?,
                harness: firma.as_ref().map(|(h, _)| h.clone()),
                sesion: firma.as_ref().map(|(_, s)| s.clone()),
                nota: a.nota.filter(|n| !n.is_empty()).map(str::to_string),
            };
            let n = relay_log::next_event_id(&base).map_err(|e| e.to_string())?;
            relay_log::registrar(&mut base, &evento, &format!("aprobar:{id}#{n}"), None)
                .map_err(|e| format!("{id}: {e}"))?;
        }
    }
    // FIRMA-REENCOLA-MERGE: the signature may land after the merge already
    // failed for lack of it. The queue row of this PR and head decides in
    // the same step: a wait or red for lack of signature goes back to the
    // queue (only then is `merge-encolado` reported); a live row picks the
    // signature up when its run starts and reports `en-cola`; a red for
    // another motive stays; no row runs the normal auto-merge.
    let cola_gestion = a.root.parent().unwrap_or(a.root);
    let mut already_queued: Option<String> = None;
    let mut merge_auto: Option<Value> = None;
    let mut pendiente = false;
    match reencolar_por_firma(cola_gestion, a.pr, a.sha, ahora_ts, &fecha)
        .map_err(|e| e.to_string())?
    {
        FirmaFila::Reencolada(id) => {
            refrescar_candados_en_fila(a.root, cola_gestion, a.pr, a.sha, &id)?;
            crate::merge_encolar::despertar_drenador(cola_gestion, a.relay);
            merge_auto = Some(resultado_json(&Resultado::Encolado(id)));
        }
        FirmaFila::Viva(id) => {
            refrescar_candados_en_fila(a.root, cola_gestion, a.pr, a.sha, &id)?;
            already_queued = Some(id);
        }
        FirmaFila::RojaOtra(id) => {
            let motivo = motivo_roja_otra(cola_gestion, &id, a.pr);
            merge_auto = Some(no_encolado_json(&motivo, a.root, Some(a.sha)));
        }
        FirmaFila::Nada => {
            // FLUJO-COLA-AL-MOTOR: the signature is recorded; the drainer
            // decides the enqueue (`merge_auto::encolar_listas`). Only the
            // cheap checks and the policy stay here, to name what is missing.
            if let Err(m) = registrada(a.root, a.pr, Some(a.sha))? {
                merge_auto = Some(no_encolado_json(&m, a.root, Some(a.sha)));
            } else {
                let juicio = Juicio {
                    project,
                    root: a.root,
                    gestion: &gestion,
                    pr: a.pr,
                    sha: a.sha,
                    ui: Some(ui),
                    git: a.git,
                };
                if firma_nativa::juzgar(&juicio).is_err() {
                    pendiente = true;
                    let aviso = firma_nativa::motivo_pendiente(&juicio)
                        .unwrap_or_else(|| "política sin cumplir".to_string());
                    merge_auto = Some(resultado_json(&Resultado::Pendiente(aviso)));
                } else {
                    crate::merge_encolar::despertar_drenador(cola_gestion, a.relay);
                    merge_auto = Some(json!("drenador-despertado"));
                }
            }
        }
    }
    if let Some(m) = merge_auto {
        fila.insert("merge_auto".into(), m);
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
    if pendiente && ui && !a.sin_preview && completa_sin_ui() {
        let pedidos = recibos::pedidos_de_pr(a.root, a.pr);
        if !pedidos.is_empty() {
            if let Some(aviso) = aviso_falta_preview(a, &pedidos) {
                fila.insert("aviso_preview".into(), json!(aviso));
            }
        }
    }
    Ok(Value::Object(fila))
}
