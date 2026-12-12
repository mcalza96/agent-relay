//! Projection gather (RUST-52): the gestion files as [`Proyeccion`].
//!
//! Everything read here is file-visible: STATUS tables, ticket headers,
//! the launch queue, line records, receipts, freezes and the registry.
//! Harness-live states (dev processes, gate flights) resolve to the same
//! fail-closed values Python uses when its port is unreachable, so the
//! native query never launches what the file state forbids. Git goes through
//! [`Diffs`], injected like every other effect.

#![forbid(unsafe_code)]

pub mod armar;
pub mod cupo;
pub mod diffs;
pub mod lineas;
pub mod recibos;
pub mod rutas;
pub mod status;
pub mod tickets;

pub use armar::{
    cerrados_oportunidades, dependencias_abiertas, entregas_abiertas, lanzables, leer, Entrada,
    EntregaAbierta,
};
pub use diffs::{CacheDiffs, CliDiffs, Diffs};
pub use lineas::{leer_lineas, LineaAbierta};
pub use recibos::{leer_cola, leer_recibos, leer_registro};
pub use rutas::{ruta_normal, ruta_relativa};
pub use status::{celdas_de, estado_escrito, filas_status, tickets_de_status};
pub use tickets::datos_ticket;
