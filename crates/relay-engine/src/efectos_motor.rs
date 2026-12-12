//! The engine's side of the outbox effects a mailbox cannot run (MD-7):
//! role mailboxes come from the project registry, never a fixed `PO`, and
//! the gate verdict becomes the `agent-relay/gate` commit status.

use std::path::Path;

use relay_avisos::drenar::Ejecutor;
use relay_avisos::encargos::Situacion;

/// Effects runner over the inbox root `raiz`.
pub struct EfectosMotor<'a> {
    /// Inbox root: receipts, registry lookup and the status ledger.
    pub raiz: &'a Path,
}

impl Ejecutor for EfectosMotor<'_> {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        crate::avisos_real::buzon_de_rol(self.raiz, rol)
    }

    fn publicar_estado(&self, pedido: &str, head: &str, verde: bool) -> Result<(), String> {
        let recibos = relay_request::recibos::leer_recibos(self.raiz);
        let proyecto = recibos
            .get(pedido)
            .and_then(|d| d.get("project"))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("{pedido}: el recibo no nombra su proyecto"))?;
        relay_git::github::estado::publicar(Path::new(proyecto), head, verde)
    }

    fn situacion_ticket(&self, ticket: &str) -> Situacion {
        situacion_ticket(self.raiz, ticket)
    }

    fn libre_gb(&self, raiz: &std::path::Path) -> f64 {
        relay_avisos::disco::libre_gb(raiz)
    }
    fn despertar(&self, buzon: &str) {
        if let Ok(exe) = std::env::current_exe() {
            crate::avisos_real::despertar_buzon(&exe, self.raiz, buzon);
        }
    }
}

/// Receipt states where an attempt holds the ticket (queued, launching,
/// launched, in gate), in either spelling.
const EN_CURSO: [&str; 7] = [
    "queued",
    "encolado",
    "launching",
    "launched",
    "lanzado",
    "in_gate",
    "en_gate",
];

/// COMPROMISO C1: where `ticket` stands, from the board, its receipts and
/// main. Done means integrated (the derivation the launch check uses) or
/// every board row `dropped`; out of the holder's hands means a live attempt,
/// a delivered PR in review, or a `deferred` row.
#[must_use]
pub fn situacion_ticket(raiz: &Path, ticket: &str) -> Situacion {
    let gestion = raiz.parent().unwrap_or(raiz);
    let estados: Vec<Option<String>> = crate::proyeccion::filas_status(gestion)
        .into_iter()
        .filter(|(_, id, _)| id == ticket)
        .map(|(_, _, c)| crate::proyeccion::estado_escrito(c.get(3).map_or("", String::as_str)))
        .collect();
    if !estados.is_empty() && estados.iter().all(|e| e.as_deref() == Some("dropped")) {
        return Situacion::Hecho("dropped".to_string());
    }
    let recibos = crate::proyeccion::leer_recibos(raiz);
    let derivada = crate::proyeccion::tickets::derivacion(
        ticket,
        &recibos,
        &crate::proyeccion::CliDiffs,
        gestion,
    );
    if derivada == crate::proyeccion::tickets::Derivacion::Cerrada {
        return Situacion::Hecho("integrado".to_string());
    }
    if estados.iter().any(|e| e.as_deref() == Some("deferred")) {
        return Situacion::Fuera;
    }
    let vivo = recibos
        .values()
        .filter(|d| d.get("ticket").and_then(|v| v.as_str()) == Some(ticket))
        .any(|d| {
            let estado = d.get("status").and_then(|v| v.as_str()).unwrap_or("");
            EN_CURSO.contains(&estado)
                || (estado == "delivered" && d.get("pr").is_some_and(|p| !p.is_null()))
        });
    if vivo {
        Situacion::Fuera
    } else {
        Situacion::Espera
    }
}
