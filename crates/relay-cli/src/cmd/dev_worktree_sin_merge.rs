//! `relay dev_worktree cerrar <root> --pedido ID --sin-merge --reporte R`
//! (RUST-66 step 2, MD-4): closes a read-only request (Lane «solo lectura»)
//! without a merge. Port of `worktree/close.py::close_sin_merge`: the line
//! integra is reverted, the worktree and the anchor branch are retired and
//! the receipt is written `closed` with `sin_merge` and the report.

use crate::dev_worktree_cerrar_pasos::{borrar_rama_si_libre, leer_recibo, retirar_worktree};
use crate::dev_worktree_descartar::revertir;
use crate::dev_worktree_integrar::{exigir_idle, harness_propio};
use relay_core::json::texto;
use relay_engine::cierre_git::marker_coincide;
use relay_engine::lanzamiento::entrada;
use relay_engine::proyeccion::status::{lane, SOLO_LECTURA};
use relay_git::arbol::Git;
use relay_request::integrar_reglas::{identidad_contradice, IDENTIDAD};
use relay_request::lineas_sync::metadata;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{Map, Value};
use std::path::Path;

/// Emits the launch walk (when unprojected) and the `Entregado` step a
/// no-merge close stands on, from the launch record's own facts
/// (ticket/branch/base/session). A required fact missing from the record
/// fails closed and writes nothing beyond the already-retired worktree.
fn emitir_entrega_sin_merge(root: &Path, id: &str, entry: &Value) -> Result<(), String> {
    use relay_core::entorno::{Reloj, Sistema};
    use relay_core::ids::{PedidoId, Sha, Ticket};
    use rusqlite::TransactionBehavior;
    let campo = |clave: &str| {
        entry
            .get(clave)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let pid = PedidoId::nuevo(id).map_err(|e| format!("id inválido ({e})"))?;
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let actor = relay_core::evento::Actor::nuevo("cerrar").map_err(|e| e.to_string())?;
    let ahora = Sistema.ahora();
    let en = relay_core::evento::Instante::nuevo(ahora.as_str()).map_err(|e| e.to_string())?;
    fn registrar_tipado(
        base: &mut rusqlite::Connection,
        id: &str,
        evento: &relay_core::evento::Evento,
    ) -> Result<(), String> {
        let n = relay_log::consultas::next_event_id(base).unwrap_or(1);
        relay_log::registrar(base, evento, &format!("cerrar-sin-merge/{id}#{n}"), None)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    let vigente = relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())?;
    let base_txt = campo("base").ok_or_else(|| format!("{id}: sin base en el lanzamiento"))?;
    let head = Sha::nuevo(base_txt).map_err(|e| e.to_string())?;
    let intento = relay_core::ids::IntentoId::nuevo(campo("intento").unwrap_or("I-1"))
        .map_err(|e| e.to_string())?;
    let pedido = match vigente {
        Some(p) => p,
        None => {
            let ticket_txt =
                campo("ticket").ok_or_else(|| format!("{id}: sin ticket en el lanzamiento"))?;
            let rama =
                campo("branch").ok_or_else(|| format!("{id}: sin branch en el lanzamiento"))?;
            let ticket = Ticket::nuevo(ticket_txt).map_err(|e| e.to_string())?;
            let semilla = relay_core::estado::Pedido::nuevo(pid.clone(), ticket, rama.to_string());
            let tx = base
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            relay_log::sembrar(&tx, &semilla, ahora.as_str()).map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            let base_sha = Sha::nuevo(base_txt).map_err(|e| e.to_string())?;
            registrar_tipado(
                &mut base,
                id,
                &relay_core::evento::Evento::Lanzado {
                    pedido: pid.clone(),
                    intento: intento.clone(),
                    base: base_sha,
                    rama: rama.to_string(),
                    actor: actor.clone(),
                    en: en.clone(),
                },
            )?;
            let sesion_txt =
                campo("session").ok_or_else(|| format!("{id}: sin session en el lanzamiento"))?;
            let sesion = relay_core::ids::SesionId::nuevo(sesion_txt).map_err(|e| e.to_string())?;
            registrar_tipado(
                &mut base,
                id,
                &relay_core::evento::Evento::Arrancado {
                    pedido: pid.clone(),
                    intento: intento.clone(),
                    sesion,
                    actor: actor.clone(),
                    en: en.clone(),
                },
            )?;
            match relay_log::proyeccion::leer(&base, &pid).map_err(|e| e.to_string())? {
                Some(p) => p,
                None => return Err(format!("{id}: sin proyección tras lanzar")),
            }
        }
    };
    if *pedido.estado() == relay_core::estado::Estado::Trabajando {
        let vivo = pedido
            .intentos()
            .last()
            .map(|i| i.id().clone())
            .ok_or_else(|| format!("{id}: sin intento vivo"))?;
        registrar_tipado(
            &mut base,
            id,
            &relay_core::evento::Evento::Entregado {
                pedido: pid,
                intento: vivo,
                head,
                actor,
                en,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn exigir_limpio(git: &dyn Git, dir: &Path) -> Result<(), String> {
    let sucios = git
        .correr(
            dir,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                ":!target/",
            ],
        )
        .map_err(|e| e.to_string())?;
    if sucios.trim().is_empty() {
        return Ok(());
    }
    let lista: Vec<&str> = sucios
        .lines()
        .filter_map(|l| l.get(3..))
        .map(str::trim)
        .collect();
    Err(format!(
        "el worktree tiene cambios sin commit o archivos sin seguimiento: {}",
        lista.join(", ")
    ))
}

fn exigir_reporte(gestion: &Path, reporte: &str) -> Result<std::path::PathBuf, String> {
    let error = || "--reporte debe ser un archivo no vacío dentro de la carpeta de gestión";
    let ruta = std::fs::canonicalize(reporte).map_err(|_| error())?;
    let gestion = std::fs::canonicalize(gestion).map_err(|_| error())?;
    let lleno = std::fs::read_to_string(&ruta).is_ok_and(|t| !t.trim().is_empty());
    if !lleno || ruta == gestion || !ruta.starts_with(&gestion) {
        return Err(error().into());
    }
    Ok(ruta)
}

/// Closes read-only request `id` with report `reporte`; idempotent.
pub fn cerrar_sin_merge(
    root: &Path,
    id: &str,
    reporte: &str,
    git: &dyn Git,
) -> Result<Value, String> {
    let entry = entrada(root, id, git)?;
    let previo = leer_recibo(root, id);
    let data = previo.clone().unwrap_or_else(|| {
        IDENTIDAD
            .iter()
            .filter_map(|k| entry.get(*k).map(|v| ((*k).to_string(), v.clone())))
            .collect::<Map<_, _>>()
            .into()
    });
    if identidad_contradice(&entry, &data) {
        return Err("el recibo no corresponde al lanzamiento".into());
    }
    if texto(&data, "status") == "closed" {
        return Ok(data);
    }
    let gestion = Path::new(texto(&entry, "gestion"));
    let ticket = texto(&entry, "ticket");
    let hallada = lane(gestion, ticket);
    if hallada.as_deref() != Some(SOLO_LECTURA) {
        let hallada = hallada.unwrap_or_else(|| "sin fila única en epic-*/STATUS.md".into());
        return Err(format!(
            "{ticket}: Lane «{hallada}»; --sin-merge solo cierra tickets con Lane \
             «{SOLO_LECTURA}» y no adivina"
        ));
    }
    let reporte = exigir_reporte(gestion, reporte)?;
    let project = Path::new(texto(&entry, "project"));
    let dir = Path::new(texto(&entry, "directory"));
    exigir_idle(root, &entry, previo.as_ref(), &harness_propio(project))?;
    // LINEA-REVERT: an integra in the line goes out by revert before anything is retired.
    let revertido = revertir(root, &entry)?.is_some();
    if dir.exists() {
        if !marker_coincide(metadata(dir)?.as_ref(), &entry) {
            return Err("metadata no coincide".into());
        }
        exigir_limpio(git, dir)?;
    }
    let rama = format!("refs/heads/{}", texto(&entry, "branch"));
    let tip = git
        .correr(project, &["rev-parse", "--verify", &rama])
        .ok()
        .map(|t| t.trim().to_string());
    if let Some(t) = &tip {
        let base = texto(&entry, "base");
        if !revertido && git.correr(project, &["diff", "--quiet", base, t]).is_err() {
            return Err(
                "la rama trae cambios; un ticket de solo lectura no deja commits \
                        (usa el cierre con merge)"
                    .into(),
            );
        }
    }
    retirar_worktree(git, project, dir, true)?;
    if let Some(t) = &tip {
        borrar_rama_si_libre(git, project, &rama, t, dir)?;
    }
    // CONS-MAQUINA R2: a read-only attempt closes from `Trabajando`, and
    // `Cerrado` needs `Entregado` first — this site emits that typed step
    // (the branch stayed at the base: the clean diff above is the
    // delivery), seeding the launch walk from the launch record when no
    // projection exists yet. A projected `Entregado`-onward order owes
    // nothing here; the `closed` write below is then one `Cerrado` step.
    emitir_entrega_sin_merge(root, id, &entry)?;
    let mut datos: Map<String, Value> = data
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| *k != "id" && *k != "status")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    datos.insert("sin_merge".into(), true.into());
    datos.insert(
        "reporte".into(),
        reporte.to_string_lossy().into_owned().into(),
    );
    let cambio = Cambio {
        a: Some("closed".into()),
        datos,
        esperado: previo,
        ..Cambio::default()
    };
    let hecho = recibo_escritor::actualizar(root, id, &cambio, "cerrar")?;
    // TABLERO-AL-DIA: el cierre pone al día la fila del ticket con la misma
    // derivación de `status sincronizar`, limitada a esa fila. Fail-open.
    crate::status::refrescar_ticket(
        &crate::status::gestion_de(root),
        &crate::status::ticket_de(root, id),
    );
    Ok(hecho)
}
