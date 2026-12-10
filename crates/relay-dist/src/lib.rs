//! Distribución del binario y la skill (epic-rust, `MODULOS.md`).
#![forbid(unsafe_code)]

/// Native `dist build` (RUST-92-DIST, part A): packaging parity.
pub mod build;
/// Canonical entries and their check (RUST-91A-LANZADOR): the launcher
/// refuses a worktree while any entry is stale.
pub mod canonicas;
/// Fast-forward of the main checkout for `skill_al_dia --forzar`.
pub mod checkout;
/// Installed entries stay canonical (RUST-56).
pub mod entradas;
/// Stable build, install and signing of the skill binary (RUST-FIRMA-ESTABLE).
pub mod firma;
/// Release forge seam for `publish` and `update` (RUST-92-DIST, part A).
pub mod forge;
/// Production [`forge::Forge`]: the `gh` CLI plus `curl` (RUST-92-DIST).
pub mod forge_cli;
/// Native `dist install` (RUST-92B-INSTALL): project entries, binary mode.
pub mod instalar;
/// Gate presets of `dist install` (RUST-92B-INSTALL).
pub mod presets;
/// Native `dist publish` (RUST-92-DIST, part A): owner-gated releases.
pub mod publish;
/// Adapter fallback for `dist build` (RUST-92-DIST, R2): closed pyz anyway.
pub mod respaldo;
/// Freshness of the installed skill (RUST-56).
pub mod skill;
/// Atomic install and shared snapshots (RUST-56).
pub mod snapshot;
/// Stored-method zip writer for the packaged app (RUST-92-DIST, part A).
pub mod stored_zip;
/// Native `dist update` (RUST-92-DIST, part A): verified atomic updates.
pub mod update;
