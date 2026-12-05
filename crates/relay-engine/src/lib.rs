//! Daemon `relay motor`: deadlines with a sleep-discounted monotonic clock.
//!
//! Ports the Python background (`consumer` leases, `deadline_tick`, the
//! sleep clock behind `trait Reloj`, self-update) into one tokio
//! `current_thread` process under launchd. Each responsibility has a single
//! owner from RUST-50 on: this crate decides, the Python modules bridge.
#![forbid(unsafe_code)]

pub mod adoptar;
pub mod autoexec;
pub mod cupo;
pub mod daemon;
pub mod instalacion;
pub mod ops;
pub mod plazos;
pub mod pr_vigia;
pub mod puente;
pub mod reposo_macos;
pub mod supervisor;
