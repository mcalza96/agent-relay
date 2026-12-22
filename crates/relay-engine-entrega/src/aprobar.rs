//! Native `aprobar` (RUST-66 B): ports `approvals.aprobar`,
//! `_registrar_sin_preview`, `_identidad`, `_registrar_candados_ok` and
//! `_aviso_falta_preview`. The decision stays in [`op_approve`]; this
//! module gathers identity and rows and applies the effects: the signature
//! row, the candados stamp, the automatic merge and the preview notice.

use crate::merge_auto::{registrada, NoEncolado};
use relay_config::buzon_de_rol_en;
use relay_config::proyecto;
use relay_core::GitHub;
use relay_engine::firma_nativa::{self};
use relay_engine_base::firma_ops::approve;
use relay_engine_base::firmante::{sesion_registrada, Firmante};
use relay_engine_servicio::registro_preview::registrar_sin_preview;
use relay_git::arbol::Git;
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
    /// `--sin-revisores "<motivo>"`: sign without waiting for the lenses.
    pub sin_revisores: Option<&'a str>,
    /// `AGENT_RELAY_BUZON` of the signing process.
    pub buzon: &'a str,
    pub firmante: &'a Firmante<'a>,
    pub git: &'a dyn Git,
    pub forja: &'a dyn GitHub,
    pub relay: &'a Path,
}

fn recibo(root: &Path, id: &str) -> Value {
    relay_engine_base::receipt_base::show(root, id).unwrap_or_else(|| json!({}))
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
        .filter(|r| !buzon.is_empty() && buzon_de_rol_en(root, r).as_deref() == Some(buzon))
        .map(|r| (*r).to_string())
        .collect();
    if ocupados.is_empty() {
        let de = |r| buzon_de_rol_en(root, r).unwrap_or_default();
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

/// The full retry command with `--candados-ok "<motivo>"`, keeping the
/// other flags of this call so the signer repeats one decision, not two.
fn comando_con_candados(a: &Aprobacion) -> String {
    fn entrecomillado(v: &str) -> String {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    }
    let mut comando = format!(
        "relay dev_worktree aprobar {} --pr {} --sha {}",
        entrecomillado(&a.root.display().to_string()),
        a.pr,
        a.sha
    );
    if let Some(nota) = a.nota.filter(|n| !n.is_empty()) {
        comando.push_str(&format!(" --nota {}", entrecomillado(nota)));
    }
    if a.sin_preview {
        comando.push_str(" --sin-preview");
    }
    if let Some(motivo) = a.sin_revisores.filter(|m| !m.is_empty()) {
        comando.push_str(&format!(" --sin-revisores {}", entrecomillado(motivo)));
    }
    comando.push_str(" --candados-ok \"<motivo>\"");
    comando
}

/// Asks the one lock judge (`relay_gate::borrados::revisar`) about this
/// head before anything is recorded: with the `--candados-ok` motive of
/// this call or the authorization still in force for the head. A refusal
/// names every deleted assertion, its file and the full retry command;
/// test-type violations fail with their own text (no motive covers them)
/// and a git failure fails naming it. Nothing is signed on any of them.
fn candados_antes_de_firmar(a: &Aprobacion, project: &Path) -> Result<(), String> {
    let explicito = a.candados_ok.map(str::trim).filter(|m| !m.is_empty());
    let vigente =
        relay_engine_base::firma_ops::candados_ok_vigente(a.root, a.pr, explicito, Some(a.sha))?;
    let globs = relay_engine::prefirma::globs_de(project);
    match relay_gate::borrados::revisar(a.git, project, a.sha, vigente.as_deref(), &globs) {
        Ok(relay_gate::borrados::Salida::Pasa(_)) => Ok(()),
        Ok(relay_gate::borrados::Salida::Rechazo(texto, hallados)) => {
            let mut salida = texto;
            if !hallados.is_empty() {
                salida.push_str("\nasserts borrados:");
                for hallazgo in &hallados {
                    salida.push_str(&format!("\n- {}: {}", hallazgo.ruta, hallazgo.linea));
                }
            }
            salida.push_str(&format!(
                "\nRepite la firma con el comando completo: {}",
                comando_con_candados(a)
            ));
            Err(salida)
        }
        Ok(relay_gate::borrados::Salida::Tipos(texto)) => Err(texto),
        Err(e) => Err(format!(
            "candados: fallo de git al revisar el head {}: {e}",
            a.sha.get(..12).unwrap_or(a.sha)
        )),
    }
}

fn sellar_candados(
    a: &Aprobacion,
    motivo: &str,
    firma: Option<&(String, String)>,
) -> Result<(), String> {
    let mut firma_map = Map::new();
    if let Some((h, s)) = firma {
        firma_map.insert("buzon".into(), json!(a.buzon));
        firma_map.insert("harness".into(), json!(h));
        firma_map.insert("sesion".into(), json!(s));
    }
    relay_engine::sello_candados::sellar(
        a.root,
        a.pr,
        a.sha,
        motivo,
        (!firma_map.is_empty()).then_some(&firma_map),
        None,
        "aprobar",
    )
}

/// The `no-encolado` envelope: the queue did not move and why, with the
/// exact action that unblocks it. Always present when nothing queued, so a
/// bare `{fecha,por,pr,sha}` never leaves the signer guessing.
fn no_encolado_json(m: &NoEncolado, root: &Path, sha: Option<&str>) -> Value {
    json!({"estado": "no-encolado", "codigo": m.codigo(),
           "motivo": m.motivo(), "accion": m.accion(root, sha)})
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
    // APROBAR-VE-CANDADOS: the lock judge answers before anything is
    // recorded -- no signature, stamp, preview-less row or drainer wake
    // when the head deletes assertions without a covering motive.
    candados_antes_de_firmar(a, project)?;
    if a.sin_preview {
        sin_preview_de_pr(a)?;
    }
    // REVISION-ANTES-DE-FIRMA: the signature waits for the lenses of the
    // head, or for `[revisores] espera_max_min`; `--sin-revisores` records
    // its motive instead.
    if let Some(motivo) = a.sin_revisores {
        if motivo.trim().is_empty() {
            return Err("--sin-revisores necesita un motivo".to_string());
        }
    } else {
        revisores_listos(a, project, &cfg)?;
    }
    let firmas_config = (ui && !cfg.merge_autoriza.is_empty()).then_some(&cfg.merge_autoriza);
    // The `[firma]` zones decide when the signature is *required*
    // (`merge_decision`), never whether it can be given: outside them the
    // supervisor's approval is recorded exactly like inside.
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
        .unwrap_or_default()
        .to_string();
    // EVENTO-APROBADA: the signature is the supervisor's `Approved`, or the
    // owner's when it names the `/merge` comment the motor read for this
    // head (the same binding the approval judgement demands).
    let nota = a.nota.filter(|n| !n.is_empty());
    let del_dueno = nota.is_some_and(|n| {
        firma_nativa::merge_dueno_de_pr(a.root, a.pr)
            .iter()
            .any(|(h, url)| h == a.sha && n.contains(url.as_str()))
    });
    let source = if del_dueno {
        relay_core::evento::ApprovalSource::Owner
    } else {
        relay_core::evento::ApprovalSource::Supervisor
    };
    // The cohort gate (`cohorte_eventos::registrar`) no longer applies: its
    // "untouched legacy path" WAS the file. The signature records natively
    // for every projected order of the PR, fail-closed on machine rejection.
    {
        let mut base = relay_log::conectar(&ruta_db).map_err(|e| e.to_string())?;
        for id in recibos::pedidos_de_pr(a.root, a.pr) {
            let pid = relay_core::ids::PedidoId::nuevo(&id).map_err(|e| e.to_string())?;
            // Idempotent re-sign: an order already queued past the signature
            // for this head keeps its coverage. Past the signature the policy
            // is necessarily complete (the merge only queued on a satisfied
            // policy), so skipping loses no signer.
            if crate::cohorte_eventos::aprobada_en_cola(&base, &pid, a.sha)? {
                continue;
            }
            let evento = relay_core::evento::Evento::Approved {
                pedido: pid,
                head: head.clone(),
                source,
                actor: relay_core::evento::Actor::nuevo(&actor).map_err(|e| e.to_string())?,
                en: relay_core::evento::Instante::nuevo(&fecha).map_err(|e| e.to_string())?,
                harness: firma.as_ref().map(|(h, _)| h.clone()),
                sesion: firma.as_ref().map(|(_, s)| s.clone()),
                nota: nota.map(str::to_string),
                sin_revisores: a
                    .sin_revisores
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_string),
            };
            relay_log::registrar(
                &mut base,
                &evento,
                relay_log::Origen::numerado(format!("aprobar:{id}")),
                None,
            )
            .map_err(|e| format!("{id}: {e}"))?;
        }
    }
    // FLUJO-COLA-AL-MOTOR / FLUJO-FIRMA-AL-DRENADOR: the signature is
    // recorded; the drainer decides the enqueue (`merge_auto::encolar_listas`).
    // Only the cheap registration check stays here, to name what is missing.
    let cola_gestion = a.root.parent().unwrap_or(a.root);
    let merge_auto: Value = if let Err(m) = registrada(a.root, a.pr, Some(a.sha))? {
        no_encolado_json(&m, a.root, Some(a.sha))
    } else {
        crate::merge_encolar::despertar_drenador(cola_gestion, a.relay);
        json!("drenador-despertado")
    };
    fila.insert("merge_auto".into(), merge_auto);
    Ok(Value::Object(fila))
}

/// Refuses the signature while a review round of the head still runs and
/// its wait has not expired (REVISION-ANTES-DE-FIRMA): names the missing
/// lenses and the minutes left. No `[revisores]` lenses, no wait.
fn revisores_listos(
    a: &Aprobacion,
    project: &Path,
    cfg: &proyecto::ProyectoConfig,
) -> Result<(), String> {
    let Some(rev) = cfg.revisores.as_ref() else {
        return Ok(());
    };
    let zonas: &[String] = cfg
        .firma
        .as_ref()
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    let ahora = relay_core::entorno::epoch_now();
    let e = relay_engine::revisores::espera_de_pr(
        &relay_engine::revisores::EsperaPrHead {
            root: a.root,
            project,
            pr: a.pr,
            head: a.sha,
            cfg: rev,
            zonas,
            git: a.git,
        },
        ahora,
    );
    // Before the wait is due (every lens answered or `espera_max_min`
    // expired) the signature is refused; after it, the missing lenses are
    // the request's to name, not a reason to keep refusing.
    if e.debida {
        return Ok(());
    }
    Err(format!(
        "revisión antes de firma: la ronda del head {} aún no termina; faltan {}; \
         quedan {} min ([revisores] espera_max_min). \
         Firma igual con --sin-revisores \"<motivo>\"",
        &a.sha[..12],
        e.faltan.join(", "),
        e.restan_min,
    ))
}
