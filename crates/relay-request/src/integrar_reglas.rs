//! Checks of `integrar` (port of `lines.integrate` and `integrable.exigir`):
//! pure, except the lock wrapper and the `--candados-ok` receipt note. The CLI reads the launch
//! record, the receipt and the line, and asks these in order.

use serde_json::Value;

/// Keys a receipt must share with its launch record.
pub const IDENTIDAD: [&str; 7] = [
    "id",
    "project",
    "branch",
    "base",
    "gestion",
    "directory",
    "session",
];

/// The receipt contradicts its launch: an identity field present in both
/// and different. A field absent or `null` on either side is damage, not a
/// contradiction (2026-12-12: every launch since FUENTE-UNICA-R6 left its
/// receipt without `session` until the launcher fix, and `reubicar` writes
/// it back as `null`), and the record that still holds it stays the
/// reference.
#[must_use]
pub fn identidad_contradice(entry: &Value, data: &Value) -> bool {
    let dato = |v: &Value, k: &str| v.get(k).filter(|x| !x.is_null()).cloned();
    IDENTIDAD
        .iter()
        .any(|k| dato(data, k).is_some_and(|v| dato(entry, k).is_some_and(|e| v != e)))
}

fn texto<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The receipt matches its launch, is a pending delivery, is not held, and
/// the request was launched in a line. Returns the line name.
///
/// # Errors
/// The rejection text the PM reads.
pub fn previas<'a>(entry: &'a Value, data: &Value) -> Result<&'a str, String> {
    if identidad_contradice(entry, data) {
        return Err("la entrega no corresponde al lanzamiento".into());
    }
    if texto(data, "status") != "delivered" {
        return Err("solo una entrega pendiente se integra a la línea".into());
    }
    let motivo = texto(data, "retenido");
    if !motivo.is_empty() {
        return Err(format!("retenido: {motivo}"));
    }
    match texto(entry, "linea") {
        "" => Err("el pedido no se lanzó en una línea; sigue el flujo de un PR por pedido".into()),
        nombre => Ok(nombre),
    }
}

/// T-CONGELA: a line with a registered PR takes no new integrations, unless
/// the request corrects a returned ticket.
///
/// # Errors
/// The freeze message, naming the PR and the closing command.
pub fn congelada(nombre: &str, pr: Option<u64>, devuelto: bool, root: &str) -> Result<(), String> {
    match pr {
        Some(pr) if !devuelto => Err(format!(
            "la línea {nombre} está congelada por el PR #{pr} registrado: no se integra hasta \
             el merge o la cancelación del PR (ver `relay dev_worktree cerrar {root} --linea \
             {nombre} --integrado <SHA>` tras el merge)"
        )),
        _ => Ok(()),
    }
}

/// The STATUS cell of the ticket reads `returned` (`_corrige_devuelto`):
/// exactly one row, its state cell parsed by the caller.
#[must_use]
pub fn corrige_devuelto(estados: &[Option<String>]) -> bool {
    matches!(estados, [Some(e)] if e == "returned")
}

/// INTEGRAR-REGISTRA and LINEA-PR-CERRADA: the line PR an integration
/// re-registers. `abierta` is the PR of the line's latest receipt; `sigue`
/// asks the forge whether it is still open. A closed or merged PR belongs to
/// an earlier cycle and is left alone (the PM opens a new one); one the
/// forge cannot confirm either way is still registered.
pub fn pr_a_registrar(abierta: Option<u64>, sigue: impl Fn(u64) -> Option<bool>) -> Option<u64> {
    abierta.filter(|pr| sigue(*pr) != Some(false))
}

/// INTEGRAR-SIN-AUTOBLOQUEO: runs `f` holding `candado` and releases it
/// before returning, so the receipt writer and `registrar` (which take the
/// same non-reentrant flock) can run after.
///
/// # Errors
/// Whatever taking the lock or `f` returns.
pub fn bajo_candado<C, T>(
    candado: impl FnOnce() -> Result<C, String>,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let guarda = candado()?;
    let hecho = f();
    drop(guarda);
    hecho
}

/// `--candados-ok MOTIVO`: the reason goes into the receipt before the
/// checks, where `integrar` reads it. A blank reason writes nothing.
///
/// # Errors
/// The receipt writer's refusal.
pub fn anotar_candados_ok(
    root: &std::path::Path,
    id: &str,
    motivo: Option<&str>,
) -> Result<bool, String> {
    let Some(motivo) = motivo.filter(|m| !m.trim().is_empty()) else {
        return Ok(false);
    };
    let mut datos = serde_json::Map::new();
    datos.insert("candados_ok".into(), Value::String(motivo.to_string()));
    let cambio = crate::recibo_escritor::Cambio {
        datos,
        ..crate::recibo_escritor::Cambio::default()
    };
    crate::recibo_escritor::actualizar(root, id, &cambio, "integrar")?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn par() -> (Value, Value) {
        let entry = json!({"id": "T-1--PM--001", "project": "/p", "branch": "dev/x", "base": "b",
            "gestion": "/g", "directory": "/wt", "session": "ses", "linea": "n"});
        let mut data = entry.clone();
        data["status"] = json!("delivered");
        (entry, data)
    }

    #[test]
    fn an_identity_field_absent_from_the_receipt_is_not_a_contradiction() {
        let (entry, mut data) = par();
        if let Some(o) = data.as_object_mut() {
            o.remove("session");
        }
        assert!(!identidad_contradice(&entry, &data));
        data["branch"] = json!("otra");
        assert!(identidad_contradice(&entry, &data));
    }

    #[test]
    fn a_matching_pending_delivery_in_a_line_passes() {
        let (entry, data) = par();
        assert_eq!(previas(&entry, &data), Ok("n"));
    }

    #[test]
    fn identity_status_hold_and_line_are_rejected_in_order() {
        let (entry, mut data) = par();
        data["session"] = json!("otra");
        assert!(previas(&entry, &data).is_err_and(|e| e.contains("no corresponde")));
        let (entry, mut data) = par();
        data["status"] = json!("closed");
        assert!(previas(&entry, &data).is_err_and(|e| e.contains("solo una entrega pendiente")));
        let (entry, mut data) = par();
        data["retenido"] = json!("espera al dueño");
        assert_eq!(
            previas(&entry, &data),
            Err("retenido: espera al dueño".into())
        );
        let (mut entry, mut data) = par();
        entry["linea"] = json!("");
        data["linea"] = json!("");
        assert!(previas(&entry, &data).is_err_and(|e| e.contains("un PR por pedido")));
    }

    #[test]
    fn a_registered_pr_freezes_the_line_unless_it_corrects_a_returned_ticket() {
        assert!(congelada("n", Some(7), false, "/inbox").is_err_and(|e| e
            .contains("congelada por el PR #7")
            && e.contains("cerrar /inbox --linea n")));
        assert_eq!(congelada("n", Some(7), true, "/inbox"), Ok(()));
        assert_eq!(congelada("n", None, false, "/inbox"), Ok(()));
    }

    #[test]
    fn returned_needs_exactly_one_row() {
        assert!(corrige_devuelto(&[Some("returned".into())]));
        assert!(!corrige_devuelto(&[]));
        assert!(!corrige_devuelto(&[
            Some("returned".into()),
            Some("returned".into())
        ]));
        assert!(!corrige_devuelto(&[Some("pending".into())]));
    }

    #[test]
    fn only_a_pr_still_open_or_unverifiable_is_re_registered() {
        assert_eq!(pr_a_registrar(Some(211), |_| Some(true)), Some(211));
        assert_eq!(pr_a_registrar(Some(211), |_| None), Some(211));
        assert_eq!(pr_a_registrar(Some(211), |_| Some(false)), None);
        assert_eq!(
            pr_a_registrar(None, |_| panic!("no PR, no forge call")),
            None
        );
    }

    #[test]
    fn the_launch_lock_is_free_once_the_checks_return() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = dir.path();
        let tomar = || crate::lineas_descarte::candado_lanzar(root);
        assert_eq!(bajo_candado(tomar, || Ok(7)), Ok(7));
        assert_eq!(
            bajo_candado(tomar, || Err::<(), _>("rechazo".into())),
            Err("rechazo".into())
        );
        // A second descriptor takes the flock at once: released both times.
        // A short retry absorbs the macOS transient where a concurrent spawn
        // in this process briefly holds the just-released lock (WouldBlock
        // with nobody else on the file); a stuck lock still fails below.
        let otro = std::fs::OpenOptions::new()
            .append(true)
            .open(root.join(".lanzar").join(".lanzar.lock"))
            .map_err(|e| e.to_string())?;
        let inicio = std::time::Instant::now();
        let r = loop {
            let r = relay_core::fs::try_acquire(&otro);
            if r.is_ok() || inicio.elapsed() > std::time::Duration::from_secs(5) {
                break r;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(r.is_ok());
        Ok(())
    }

    #[test]
    fn the_cli_reason_lands_in_the_receipt_and_a_blank_one_writes_nothing() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = dir.path();
        let ruta = root.join(".lanzar").join("T-1--PM--001.delivery");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        let (_, mut data) = par();
        data["id"] = serde_json::json!("T-1--PM--001");
        std::fs::write(&ruta, data.to_string()).map_err(|e| e.to_string())?;
        assert_eq!(
            anotar_candados_ok(root, "T-1--PM--001", Some("  ")),
            Ok(false)
        );
        assert_eq!(anotar_candados_ok(root, "T-1--PM--001", None), Ok(false));
        // FUENTE-UNICA-R4: blank reasons project nothing (no row yet), and a
        // landed reason is read back from the `recibos` table, not a file
        // (the projector writes no compat file any more).
        let pid = relay_core::ids::PedidoId::nuevo("T-1--PM--001").map_err(|e| e.to_string())?;
        let leido = |root: &std::path::Path| -> Result<Option<Value>, String> {
            let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
            relay_log::mostrar_recibo(&base, root, &pid).map_err(|e| e.to_string())
        };
        assert!(leido(root)?.is_none());
        assert_eq!(
            anotar_candados_ok(root, "T-1--PM--001", Some("renombre del test")),
            Ok(true)
        );
        let recibo = leido(root)?.ok_or_else(|| "missing projected receipt".to_string())?;
        assert_eq!(recibo["candados_ok"], "renombre del test");
        assert_eq!(recibo["status"], "delivered");
        Ok(())
    }
}
