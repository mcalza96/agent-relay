//! Transition -> notice recipients table, as data (`MAQUINA-ESTADOS.md` §5).
//!
//! Every valid transition produces exactly the notices of this table: the
//! property generator checks it against `aplicar`, so a notice forgotten in
//! a new transition breaks the test before the branch.
//!
//! The normal path notifies nobody (AVISOS-RESULTADO-A-EVENTO): an order's
//! progress and its results are events, read with `relay estado` and
//! `relay panel`. The table only escalates; its one rule, `* -> Escalated`
//! to the `po` role, enters with the `Escalated` state (ESTADO-ESCALADO).

use crate::efecto::Efecto;
use crate::estado::Fase;

/// One row of the table: from this phase to that one, notify these.
pub struct ReglaAviso {
    /// Phase of origin.
    pub desde: Fase,
    /// Phase of destination.
    pub hasta: Fase,
    /// Recipient roles, without duplicates.
    pub para: &'static [&'static str],
}

/// The §5 table as data: no row on the normal path.
pub static TABLA: &[ReglaAviso] = &[];

/// Recipients to notify on `desde -> hasta`, per the table.
#[must_use]
pub fn destinatarios(desde: Fase, hasta: Fase) -> &'static [&'static str] {
    TABLA
        .iter()
        .find(|fila| fila.desde == desde && fila.hasta == hasta)
        .map_or(&[], |fila| fila.para)
}

/// Clave idempotente del aviso: `(pedido, desde->hasta, destinatario)`.
#[must_use]
pub fn clave_aviso(pedido: &str, desde: Fase, hasta: Fase, destinatario: &str) -> String {
    format!("{pedido}:{desde:?}->{hasta:?}:{destinatario}")
}

/// Efectos `Avisar` de la transicion, uno por destinatario de la tabla.
#[must_use]
pub fn avisos_de(desde: Fase, hasta: Fase, pedido: &str) -> Vec<Efecto> {
    destinatarios(desde, hasta)
        .iter()
        .map(|d| Efecto::avisar(d, clave_aviso(pedido, desde, hasta, d)))
        .collect()
}
