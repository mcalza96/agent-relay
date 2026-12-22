//! Distribución del binario y la skill (epic-rust, `MODULOS.md`).
#![forbid(unsafe_code)]

/// Native `dist build` (RUST-92-DIST, part A): packaging parity.
pub mod build;
/// Canonical entries and their check (RUST-91A-LANZADOR): the launcher
/// refuses a worktree while any entry is stale.
pub mod canonicas;
/// The CLI command catalog (SKILL-COMANDOS-GENERADOS): name, one-line use
/// and group in one table, the source of `references/commands.md` and of
/// the daily block in `SKILL.md`.
pub mod comandos;
/// Installed entries stay canonical (RUST-56).
pub mod entradas;
/// Release-package extraction for `relay update` (UPDATE-COMPLETO):
/// stored-gzip + ustar reader for the packages `paquete` writes.
pub mod extraccion;
/// Dev extract generated from the skill (SKILL-DEV-EXTRACTO): one source,
/// no hand copy in the prompt.
pub mod extracto;
/// Stable build, install and signing of the skill binary (RUST-FIRMA-ESTABLE).
pub mod firma;
/// Release forge seam for `publish` and `update` (RUST-92-DIST, part A).
pub mod forge;
/// Production [`forge::Forge`]: the `gh` CLI plus `curl` (RUST-92-DIST).
pub mod forge_cli;
/// Native `dist install` (RUST-92B-INSTALL): project entries, binary mode.
pub mod instalar;
/// Release tarball of the installed skill (RELEASE-PAQUETE-COMPLETO):
/// `bin/relay` plus the runtime tree, deterministic tar.gz.
pub mod paquete;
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
/// Version reading/comparison for `relay update` (UPDATE-COMPLETO).
pub mod versiones;
