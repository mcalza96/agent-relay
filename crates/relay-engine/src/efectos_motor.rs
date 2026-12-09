//! The engine's side of the outbox effects a mailbox cannot run (MD-7):
//! role mailboxes come from the project registry, never a fixed `PO`, and
//! the gate verdict becomes the `agent-relay/gate` commit status.

use std::path::Path;

use relay_avisos::drenar::Ejecutor;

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

    fn libre_gb(&self, raiz: &std::path::Path) -> f64 {
        relay_avisos::disco::libre_gb(raiz)
    }
    fn despertar(&self, buzon: &str) {
        if let Ok(exe) = std::env::current_exe() {
            crate::avisos_real::despertar_buzon(&exe, self.raiz, buzon);
        }
    }
}
