//! Projection gather: the gestion files as [`Proyeccion`].
//!
//! Everything read here is file-visible: STATUS tables, ticket headers,
//! the launch queue, line records, receipts, freezes and the registry.
//! Harness-live states resolve to the same fail-closed values when its
//! port is unreachable, so the native query never launches what the
//! file state forbids. Git goes through [`Diffs`], injected like every
//! other effect.

#![forbid(unsafe_code)]

pub mod armar;
pub mod cupo;
#[cfg(test)]
pub(crate) mod cupo_fixture;
pub mod diffs;
pub(crate) mod huella;
pub mod recibos;
pub mod rutas;
pub mod status;
pub mod tickets;

pub(crate) use armar::vista;
pub use armar::{entregas_abiertas, lanzables, leer, Dependencias, Entrada, EntregaAbierta};
pub use diffs::{CacheDiffs, CliDiffs, Diffs, Pasada};
pub use status::{estado_escrito, tickets_de_status};

/// Test-level call counters of the gather (MOTOR-PASADA-COMPARTIDA): how
/// many times this thread gathered a gestion's projection or scanned its
/// order map, keyed by the resolved gestion path.
#[cfg(test)]
pub(crate) mod conteo {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::Path;

    thread_local! {
        static CUENTAS: RefCell<BTreeMap<(&'static str, String), usize>> =
            const { RefCell::new(BTreeMap::new()) };
    }

    fn clave(gestion: &Path) -> String {
        super::rutas::realpath(gestion)
    }

    /// One more `que` over `gestion`.
    pub(crate) fn anotar(que: &'static str, gestion: &Path) {
        CUENTAS.with(|c| *c.borrow_mut().entry((que, clave(gestion))).or_default() += 1);
    }

    /// Calls of `que` over `gestion` since the last [`reiniciar`].
    pub(crate) fn cuantas(que: &'static str, gestion: &Path) -> usize {
        CUENTAS.with(|c| c.borrow().get(&(que, clave(gestion))).copied().unwrap_or(0))
    }

    /// Clears this thread's counters.
    pub(crate) fn reiniciar() {
        CUENTAS.with(|c| c.borrow_mut().clear());
    }
}
