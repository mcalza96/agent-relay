//! Daemon `relay motor`: deadlines with a sleep-discounted monotonic clock.
//!
//! Ports the Python background (`consumer` leases, `deadline_tick`, the
//! sleep clock behind `trait Reloj`, self-update) into one tokio
//! `current_thread` process under launchd. Each responsibility has a single
//! owner from here on: this crate decides, the Python modules bridge.
#![forbid(unsafe_code)]

pub mod alcance;
pub mod avanzar;
pub mod avisos_real;
pub mod delivery;
pub mod delivery_check;
pub mod destinatario;
pub mod destinatario_envio;
pub mod detencion;
pub mod efectos_motor;
pub mod firma_nativa;
pub mod lanzables;
pub mod lanzador;
pub mod launch_check;
pub mod llamadores;
pub mod merge_previo;
pub mod pedido_propio;
pub mod prefirma;
pub mod proyeccion;
pub mod reacciones;
pub mod recursos;
pub mod reglas;
pub mod revisores;
pub mod rework;
pub mod rojo_heredado;
pub mod seed;
pub mod sello_candados;
pub mod sesion_dev;
pub mod stuck;
pub mod tablero;
