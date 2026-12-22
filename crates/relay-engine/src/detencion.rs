//! Durable stop state of a request and the PM notice when no exit is
//! proven (DETENER-CON-PRUEBA). One owner: `descartar --detener` in the CLI
//! and the motor's `Detener` effect both come through [`anotar`], never a
//! twin.

use crate::avisos_real::EntornoReal;
use relay_core::json::texto;
use relay_core::proceso::Detencion;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{Map, Value};
use std::path::Path;

/// Stop state written before the attempt.
pub const DETENIENDO: &str = "deteniendo";
/// Stop state written only with proof of exit.
pub const DETENIDO: &str = "detenido";
/// Stop state written without proof: the request keeps its own status.
pub const DETENCION_INCIERTA: &str = "detencion_incierta";

/// Writes the stop state on the receipt through the one receipt writer
/// (`detencion` field, never `status`).
pub fn marcar(root: &Path, id: &str, estado: &str, razon: Option<&str>) -> Result<(), String> {
    let mut datos = Map::new();
    datos.insert("detencion".into(), estado.into());
    if let Some(razon) = razon {
        datos.insert("detencion_razon".into(), razon.into());
    }
    let cambio = Cambio {
        datos,
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "detener").map(|_| ())
}

/// The one stop door (DETENER-CON-PRUEBA): closes the request's surface,
/// marks `deteniendo`, stops `sesion` through the harness factory with the
/// dev process the launch recorded, and records the outcome ([`anotar`]).
/// `datos` is the receipt or launch entry (ticket, PM, `dev`). Every stop
/// comes through here: `descartar --detener`, the motor's `Detener` effect
/// and the delivered-dev closure (DEV-VIDA-INTENTO point 2).
pub fn detener(root: &Path, id: &str, harness: &str, sesion: &str, datos: &Value) -> Detencion {
    crate::sesion_dev::cerrar_superficie(root, id);
    let proceso = crate::reacciones::proceso_dev(datos);
    let _ = marcar(root, id, DETENIENDO, None);
    let resultado = relay_harness::fabrica::detener_de_recibo(harness, sesion, id, proceso);
    anotar(root, id, datos, &resultado);
    resultado
}

/// Records `resultado` on the receipt of `id`: `detenido` with proof, or
/// `detencion_incierta` plus a PM notice without it. `datos` is the receipt
/// (or launch entry) the ticket and the PM come from.
pub fn anotar(root: &Path, id: &str, datos: &Value, resultado: &Detencion) {
    match resultado {
        Detencion::Probada(_) => {
            let _ = marcar(root, id, DETENIDO, None);
        }
        Detencion::SinPrueba(razon) => {
            let marca = marcar(root, id, DETENCION_INCIERTA, Some(razon)).err();
            avisar(root, id, datos, razon, marca.as_deref());
        }
    }
}

/// The PM notice: the real exit (check by hand, discard without `--detener`),
/// never a retry that a harness without an interrupt cannot honour.
#[must_use]
pub fn mensaje(ticket: &str, id: &str, razon: &str, extra: &str) -> String {
    format!(
        "[bloqueo] {ticket}: no se pudo probar la detención del pedido {id}: {razon}{extra}. \
         El cupo y el worktree siguen tomados; verifica el proceso a mano y descarta el \
         pedido sin --detener cuando ya no esté."
    )
}

/// Notifies the request's PM that the stop could not be proven: the slot
/// and the worktree stay taken, so silence would strand the ticket. The
/// same request and reason is noticed once, not once per retry.
fn avisar(root: &Path, id: &str, datos: &Value, razon: &str, marca: Option<&str>) {
    let ticket = texto(datos, "ticket");
    let pm = texto(datos, "pm");
    let extra = marca
        .map(|e| format!(" (además no se pudo marcar el recibo: {e})"))
        .unwrap_or_default();
    let etiqueta = if ticket.is_empty() { id } else { ticket };
    let mensaje = mensaje(etiqueta, id, razon, &extra);
    let envio = relay_avisos::envio::Envio {
        // The text is a `[bloqueo]`: the slot stays taken until a human
        // verifies the process, so it is an escalation, not a result.
        clase: "bloqueo",
        remitente: "detener",
        texto: &mensaje,
        ticket: Some(ticket).filter(|t| !t.is_empty()),
        pm: Some(pm).filter(|p| !p.is_empty()),
        // One fact per request and reason (UN-MENSAJE-POR-HECHO): the motor
        // retries an unproven stop every pass, the PM hears it once.
        objeto: Some(id),
        head: Some(razon),
        ..relay_avisos::envio::Envio::default()
    };
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay: None,
    };
    let _ = relay_avisos::envio::enviar(root, &envio, &entorno);
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use relay_core::proceso::Fuente;

    const ID: &str = "P-1";

    /// A proven stop marks `detenido` and sends nothing.
    #[test]
    fn probada_marca_detenido_sin_aviso() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        let datos = serde_json::json!({
            "id": ID, "ticket": "T-1", "pm": "PM-x", "status": "delivered", "commit": "a".repeat(40)
        });
        std::fs::write(
            root.join(".lanzar").join(format!("{ID}.delivery")),
            datos.to_string(),
        )
        .unwrap();
        anotar(root, ID, &datos, &Detencion::Probada(Fuente::Ausente));
        let recibo = relay_log::receipt_at(root, ID).expect("recibo");
        assert_eq!(recibo["detencion"], "detenido");
        assert!(
            relay_notify::mailbox::Mailbox::new(root, "PM-x")
                .unwrap()
                .messages()
                .unwrap()
                .is_empty(),
            "a proven stop does not page the PM"
        );
    }

    /// Without proof the receipt says `detencion_incierta` with its reason and
    /// the PM gets the real exit, not a retry.
    #[test]
    fn sin_prueba_marca_incierta_y_avisa_al_pm() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        let datos = serde_json::json!({
            "id": ID, "ticket": "T-1", "pm": "PM-x", "status": "delivered", "commit": "a".repeat(40)
        });
        std::fs::write(
            root.join(".lanzar").join(format!("{ID}.delivery")),
            datos.to_string(),
        )
        .unwrap();
        anotar(root, ID, &datos, &Detencion::SinPrueba("sigue 99".into()));
        let recibo = relay_log::receipt_at(root, ID).expect("recibo");
        assert_eq!(recibo["detencion"], "detencion_incierta");
        assert_eq!(recibo["detencion_razon"], "sigue 99");
        let avisos = relay_notify::mailbox::Mailbox::new(root, "PM-x")
            .unwrap()
            .messages()
            .unwrap();
        let aviso = avisos.first().expect("the PM is notified");
        let texto = aviso.text.clone();
        assert!(texto.contains("[bloqueo] T-1"), "{texto}");
        assert!(texto.contains("sin --detener"), "{texto}");
        assert!(!texto.contains("repite"), "{texto}");
    }

    /// A stop that stays unproven pass after pass (a terminal receipt, which
    /// the receipt writer no longer marks, whose dev cannot be proven gone)
    /// pages the PM once: the same request and reason is one fact.
    #[test]
    fn la_misma_detencion_incierta_avisa_una_sola_vez() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        let datos = serde_json::json!({
            "id": ID, "ticket": "T-1", "pm": "PM-x", "status": "descartado"
        });
        std::fs::write(
            root.join(".lanzar").join(format!("{ID}.delivery")),
            datos.to_string(),
        )
        .unwrap();
        let razon = Detencion::SinPrueba("sigue 99".into());
        anotar(root, ID, &datos, &razon);
        anotar(root, ID, &datos, &razon);
        let avisos = relay_notify::mailbox::Mailbox::new(root, "PM-x")
            .unwrap()
            .messages()
            .unwrap();
        assert_eq!(avisos.len(), 1, "one notice, not one per pass");
    }
}
