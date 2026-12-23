//! COMPROMISO-RETENIDO: a ticket commitment whose live pedido carries
//! `retenido` neither reminds nor escalates nor climbs by fingerprint; the
//! row stays open. Setting or clearing the retention is progress, so after
//! `soltar` the term runs again from that moment.
#![allow(clippy::expect_used)]

use relay_avisos::compromiso::PLAZO_SECS;
use relay_avisos::drenar::{pasar, Ejecutor};
use relay_avisos::siguiente::{fila_sintetica, siguiente, texto, Accion, Hechos};
use relay_core::epoch_of;
use relay_notify::mailbox::Mailbox;

const ABIERTA: &str = "2026-12-08 15:04 +0000";

#[derive(Default)]
struct Tecnica(std::cell::RefCell<Vec<String>>);

impl Ejecutor for Tecnica {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        matches!(rol, "tecnica" | "po").then(|| "claude".to_string())
    }
    fn publicar_estado(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn libre_gb(&self, _: &std::path::Path) -> f64 {
        f64::INFINITY
    }
    fn despertar(&self, buzon: &str) {
        self.0.borrow_mut().push(buzon.to_string());
    }
}

fn textos(inbox: &std::path::Path, buzon: &str) -> Vec<String> {
    Mailbox::new(inbox, buzon)
        .and_then(|m| m.messages())
        .expect("mailbox")
        .into_iter()
        .map(|m| m.text)
        .collect()
}

/// One receipt of `pedido` (ticket `ticket`) at `status`, with or without
/// `retenido`, through the live path.
fn recibo(
    inbox: &std::path::Path,
    pedido: &str,
    ticket: &str,
    status: &str,
    retenido: Option<&str>,
    n: usize,
) {
    const BASE: &str = "cccccccccccccccccccccccccccccccccccccccc";
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let id = relay_core::ids::PedidoId::nuevo(pedido).expect("pedido id");
    let mut datos = serde_json::json!({
        "ticket": ticket, "branch": format!("dev/{pedido}"),
        "base": BASE, "intento": "I-1", "session": "ses-1",
        "status": status, "commit": BASE, "por": "test",
        "_ruta": inbox.join(".lanzar").join(format!("{pedido}.delivery")).to_string_lossy(),
    });
    if let Some(motivo) = retenido {
        datos["retenido"] = serde_json::Value::String(motivo.to_string());
    }
    // RECIBO-QUITA-CAMPOS: this helper writes complete documents, so the
    // keys the stored row carries and this document does not (the
    // `soltar` case: no `retenido`) leave through the explicit removal —
    // the one way a live write drops a key.
    let guardado = relay_log::mostrar_recibo(&base, inbox, &id)
        .expect("stored row")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let quitar: Vec<&str> = guardado
        .keys()
        .filter(|c| datos.get(*c).is_none() && !c.starts_with('_'))
        .map(String::as_str)
        .collect();
    relay_log::registrar_recibo_con_quitar(
        &mut base,
        inbox,
        &id,
        &datos,
        &quitar,
        "2026-12-12T00:00:00Z",
        "test",
        &format!("r-{n}"),
    )
    .expect("receipt write");
}

fn abrir_ticket(inbox: &std::path::Path) {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    relay_log::compromiso::abrir(
        &base,
        "PM-x",
        "M-9",
        "lanzador",
        ABIERTA,
        Some("ticket:T"),
        relay_log::compromiso::PLAZO_SECS,
    )
    .expect("open");
}

fn pasa(inbox: &std::path::Path, tecnica: &Tecnica, t: i64) -> relay_avisos::drenar::Reporte {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    pasar(&base, inbox, t, tecnica, &|_: &str| false).expect("pass")
}

fn abierto(inbox: &std::path::Path) -> relay_log::compromiso::Encargo {
    let base = relay_log::conectar(&relay_log::ruta_db(inbox)).expect("db");
    let filas = relay_log::compromiso::abiertos(&base).expect("rows");
    assert_eq!(filas.len(), 1, "the commitment stays open: {filas:?}");
    filas.into_iter().next().expect("row")
}

#[test]
fn retenido_puro_domina_y_nombra_el_motivo() {
    let hechos = Hechos {
        retenido: Some("espera T-OTRO (M-62)".to_string()),
        ..Default::default()
    };
    assert!(!hechos.vacio());
    let accion = siguiente(Some("ticket:T"), &hechos);
    assert_eq!(
        accion,
        Accion::Retenido {
            ticket: "T".to_string(),
            motivo: "espera T-OTRO (M-62)".to_string(),
        }
    );
    let fila = fila_sintetica("PM-x", "motor", ABIERTA, Some("ticket:T"));
    let texto = texto(&accion, &fila, "inbox", "PO");
    assert!(texto.contains("retenido: espera T-OTRO (M-62)"), "{texto}");
    assert!(!texto.contains("sin avance"), "{texto}");
    // Rows stored before the field existed still parse (no fact lost).
    let viejos: Hechos = serde_json::from_str(r#"{"alarm":"[bloqueo] x"}"#).expect("old facts");
    assert!(viejos.retenido.is_none());
    assert!(!viejos.vacio());
}

#[test]
fn un_compromiso_retenido_no_escala_aunque_pasen_cuatro_plazos() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    abrir_ticket(inbox);
    recibo(inbox, "T--PM-x--1", "T", "pending", None, 0);
    recibo(
        inbox,
        "T--PM-x--1",
        "T",
        "lanzado",
        Some("espera T-OTRO (M-62)"),
        1,
    );
    let t0 = epoch_of(ABIERTA).expect("epoch");

    // The launch is progress; the pass after it stamps the retention fact.
    pasa(inbox, &tecnica, t0 + PLAZO_SECS);
    pasa(inbox, &tecnica, t0 + 3 * PLAZO_SECS);
    let e = abierto(inbox);
    assert_eq!(
        relay_avisos::siguiente::hechos_de(&e).retenido.as_deref(),
        Some("espera T-OTRO (M-62)")
    );
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    // Past four terms: no reminder, no escalation, no fingerprint climb.
    let reporte = pasa(inbox, &tecnica, quieto + 4 * PLAZO_SECS + 60);
    assert!(
        textos(inbox, "PM-x").is_empty(),
        "reminded a retained ticket"
    );
    assert!(
        textos(inbox, "claude").is_empty(),
        "escalated a retained ticket"
    );
    assert_eq!(reporte.escalados, 0, "{reporte:?}");
    assert!(
        reporte
            .lineas
            .iter()
            .all(|l| !l.contains("[bloqueo]") && !l.contains("[encargo]")),
        "{:?}",
        reporte.lineas
    );
    let e = abierto(inbox);
    assert!(e.huella.is_none(), "climbed by fingerprint: {e:?}");

    // And it stays quiet on the next stretch too.
    let reporte = pasa(inbox, &tecnica, quieto + 8 * PLAZO_SECS + 120);
    assert!(textos(inbox, "PM-x").is_empty());
    assert!(textos(inbox, "claude").is_empty());
    assert_eq!(reporte.escalados, 0, "{reporte:?}");
    abierto(inbox);
}

#[test]
fn sin_retenido_el_mismo_caso_escala_igual_que_hoy() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    abrir_ticket(inbox);
    recibo(inbox, "T--PM-x--1", "T", "pending", None, 0);
    recibo(inbox, "T--PM-x--1", "T", "lanzado", None, 1);
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasa(inbox, &tecnica, t0 + PLAZO_SECS);
    let e = abierto(inbox);
    assert!(relay_avisos::siguiente::hechos_de(&e).retenido.is_none());
    let quieto = epoch_of(e.quieto_desde()).expect("epoch");

    let reporte = pasa(inbox, &tecnica, quieto + 4 * PLAZO_SECS + 60);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "{pm:?}");
    assert!(pm[0].contains("el ticket T sigue sin integrarse"), "{pm:?}");
    let tec = textos(inbox, "claude");
    assert!(
        tec.iter()
            .any(|l| l.contains("[bloqueo] PM-x no mueve el ticket T")),
        "{tec:?}"
    );
    assert!(
        tec.iter().any(|l| l.contains("[al-dueño]")),
        "owner rung missing: {tec:?}"
    );
    assert!(reporte.escalados > 0, "{reporte:?}");
}

#[test]
fn soltar_reinicia_el_plazo_desde_el_soltar() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let inbox = tmp.path();
    let tecnica = Tecnica::default();
    abrir_ticket(inbox);
    recibo(inbox, "T--PM-x--1", "T", "pending", None, 0);
    recibo(
        inbox,
        "T--PM-x--1",
        "T",
        "lanzado",
        Some("espera T-OTRO (M-62)"),
        1,
    );
    let t0 = epoch_of(ABIERTA).expect("epoch");

    pasa(inbox, &tecnica, t0 + PLAZO_SECS);
    pasa(inbox, &tecnica, t0 + 3 * PLAZO_SECS);
    assert!(textos(inbox, "PM-x").is_empty());

    // `soltar`: the receipt loses `retenido` with no status change.
    let suelto = t0 + 6 * PLAZO_SECS;
    recibo(inbox, "T--PM-x--1", "T", "lanzado", None, 2);
    let reporte = pasa(inbox, &tecnica, suelto);
    assert!(
        reporte
            .lineas
            .iter()
            .any(|l| l.contains("avance, retenido soltado")),
        "{:?}",
        reporte.lineas
    );
    let e = abierto(inbox);
    assert!(relay_avisos::siguiente::hechos_de(&e).retenido.is_none());
    assert_eq!(
        epoch_of(e.quieto_desde()).expect("epoch"),
        suelto,
        "quieto_desde is the soltar time"
    );
    assert!(textos(inbox, "PM-x").is_empty());
    assert!(textos(inbox, "claude").is_empty());

    // The ladder does not fire before one term.
    pasa(inbox, &tecnica, suelto + PLAZO_SECS - 60);
    assert!(textos(inbox, "PM-x").is_empty(), "fired inside the term");
    assert!(textos(inbox, "claude").is_empty());

    // At one term only the reminder fires, no escalation.
    pasa(inbox, &tecnica, suelto + PLAZO_SECS);
    let pm = textos(inbox, "PM-x");
    assert_eq!(pm.len(), 1, "{pm:?}");
    assert!(textos(inbox, "claude").is_empty(), "escalated at one term");
}
