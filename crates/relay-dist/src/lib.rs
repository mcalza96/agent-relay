//! Distribución del binario y la skill (epic-rust, `MODULOS.md`).
#![forbid(unsafe_code)]

/// The commit a release package describes: version and clean tree.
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
/// Release forge seam for `update` (RUST-92-DIST, part A).
pub mod forge;
/// Production [`forge::Forge`]: `curl` (RUST-92-DIST).
pub mod forge_cli;
/// Native `dist install` (RUST-92B-INSTALL): project entries.
pub mod instalar;
/// Release tarball of the installed skill (RELEASE-PAQUETE-COMPLETO):
/// `bin/relay` plus the runtime tree, deterministic tar.gz.
pub mod paquete;
/// Freshness of the installed skill (RUST-56).
pub mod skill;
/// Checksums of the release package: SHA-256 and CRC-32.
pub mod stored_zip;
/// Native `dist update` (RUST-92-DIST, part A): verified atomic updates.
pub mod update;
/// Version reading/comparison for `relay update` (UPDATE-COMPLETO).
pub mod versiones;
