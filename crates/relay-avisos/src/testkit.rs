//! Dobles de test de los avisos: un solo [`EntornoFalso`] para los tests que
//! arman su `envio::Entorno` a mano (reloj, timestamp, destinos y despertar).
#![forbid(unsafe_code)]

use crate::envio::Entorno;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

/// Entorno falso de los avisos: respuestas fijas por campo y nada más.
///
/// Por defecto no hay destinos, el reloj vale 1000.0 y el timestamp es fijo;
/// el test sobrescribe solo lo que mira:
/// `EntornoFalso { destinos: vec![..], ..Default::default() }`.
pub struct EntornoFalso {
    /// Destinos que devuelve `destinos` cuando la clase no tiene fila propia.
    pub destinos: Vec<String>,
    /// Destinos por clase, si el test necesita distinguirlas.
    pub destinos_por_clase: BTreeMap<String, Vec<String>>,
    /// Mailbox del asistente.
    pub asistente: String,
    /// Mailbox del supervisor (el rol que mergea); `None` deja el respaldo
    /// histórico al asistente.
    pub supervisor: Option<String>,
    /// PO mailbox for the PO-only-action filter; `None` means no mailbox
    /// is treated as the PO one.
    pub po: Option<String>,
    /// Ventana de deduplicación, segundos.
    pub ventana_s: f64,
    /// Epoch que ven los avisos (mutable: el test puede avanzarlo).
    pub epoch: Cell<f64>,
    /// Timestamp de los avisos.
    pub cuando: String,
    /// Buzones despertados, en orden.
    pub despertados: RefCell<Vec<String>>,
}

impl Default for EntornoFalso {
    fn default() -> Self {
        Self {
            destinos: Vec::new(),
            destinos_por_clase: BTreeMap::new(),
            asistente: "asistente".to_string(),
            supervisor: None,
            po: None,
            ventana_s: 60.0,
            epoch: Cell::new(1000.0),
            cuando: "2026-12-07T12:00:00-03:00".to_string(),
            despertados: RefCell::new(Vec::new()),
        }
    }
}

impl Entorno for EntornoFalso {
    fn destinos(&self, clase: &str, _ticket: Option<&str>, _pr: Option<u64>) -> Vec<String> {
        self.destinos_por_clase
            .get(clase)
            .cloned()
            .unwrap_or_else(|| self.destinos.clone())
    }
    fn asistente(&self) -> String {
        self.asistente.clone()
    }
    fn supervisor(&self) -> Option<String> {
        self.supervisor.clone()
    }
    fn es_po(&self, buzon: &str) -> bool {
        self.po.as_deref() == Some(buzon)
    }
    fn ventana_s(&self) -> f64 {
        self.ventana_s
    }
    fn epoch(&self) -> f64 {
        self.epoch.get()
    }
    fn cuando(&self) -> String {
        self.cuando.clone()
    }
    fn despertar(&self, buzon: &str) {
        self.despertados.borrow_mut().push(buzon.to_string());
    }
}
