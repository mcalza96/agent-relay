#![forbid(unsafe_code)]
//! A request (`pedido`) and its attempts: delivery rules first (RUST-60).
//!
//! `entregar` checks a dev's commit before it reaches the gate. Git runs
//! behind `relay_git::arbol::Git`, so tests script it with `FalsoGit`.

pub mod entregar;
