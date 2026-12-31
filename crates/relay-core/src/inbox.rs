//! Inbox root shape: what counts as an inbox and how a gestion resolves to it.
//!
//! The event database lives under exactly one root per gestion,
//! `<gestion>/inbox`, and every outbox next to it. Stray databases appear when
//! a caller passes the project checkout or the gestion instead: SQLite then
//! silently creates a second, empty database and the state splits in two.
//! This module is the single definition of the shape (no twins): a
//! fail-closed predicate plus gestion-to-inbox resolution.

use std::path::{Path, PathBuf};

/// Child directory holding the mailboxes of a gestion.
pub const INBOX_DIR: &str = "inbox";

/// Why `root` is not an inbox root (`None` means it passes).
///
/// Fail-closed on the two shapes that produced the measured strays: a git
/// checkout is never an inbox, and a gestion root (with an `inbox/` child)
/// is never the inbox itself. Anything else passes: mailbox markers cannot
/// be required at open time, because provisioning starts from nothing (an
/// empty directory, a first send racing `archivo/`, reopening a live
/// database) and real inboxes hold tool files no list can close over.
#[must_use]
pub fn not_inbox_reason(root: &Path) -> Option<String> {
    if root.join(".git").exists() {
        return Some(format!(
            "{} is a git checkout, not an inbox root",
            root.display()
        ));
    }
    if nombrado_inbox(root) && root.parent().is_some_and(nombrado_inbox) {
        return Some(format!(
            "{} is an inbox nested in an inbox; use {}",
            root.display(),
            root.parent()
                .map_or_else(String::new, |p| p.display().to_string())
        ));
    }
    if root.join(INBOX_DIR).is_dir() && !nombrado_inbox(root) {
        return Some(format!(
            "{} is a gestion root (it holds inbox/); use {}",
            root.display(),
            root.join(INBOX_DIR).display()
        ));
    }
    None
}

/// The exact fix for a gestion nested inside the application checkout (or
/// pointed at as a nested inbox): declare the external gestion, export it,
/// or create it. With `proyecto` the declaration is named at that checkout;
/// without it the declaration stays generic to the application checkout.
#[must_use]
pub fn arreglo_gestion_anidada(proyecto: Option<&Path>) -> String {
    let donde = match proyecto {
        Some(p) => format!(
            "en `{}/.agent-relay/local.toml` (o en `{}/.agent-relay/proyecto.toml`)",
            p.display(),
            p.display()
        ),
        None => "en el checkout de la aplicación (`.agent-relay/local.toml` o `.agent-relay/proyecto.toml`)"
            .to_string(),
    };
    format!(
        "declara `gestion = '<gestión externa>'` {donde}, exporta \
         `AGENT_RELAY_GESTION=<gestión externa>`, o corre `relay setup` / \
         `relay init <gestión externa>`"
    )
}

/// A directory named `inbox` is the mailbox root, never a gestion: a stray
/// `inbox/inbox` child must not capture it. Without this, the first stray
/// child made every later send resolve into it and the stray fed itself
/// (2026-12-09 15:57: PM mail went to `<gestion>/inbox/inbox`).
fn nombrado_inbox(root: &Path) -> bool {
    root.file_name().is_some_and(|n| n == INBOX_DIR)
}

/// Whether `root` passes [`not_inbox_reason`].
#[must_use]
pub fn is_inbox_root(root: &Path) -> bool {
    not_inbox_reason(root).is_none()
}

/// A mailbox holds the event store (`.relay/`) or the launch log (`.lanzar/`).
fn es_buzon(raiz: &Path) -> bool {
    raiz.join(".relay").is_dir() || raiz.join(".lanzar").is_dir()
}

/// Mailbox markers of a resolved positional inbox: the event store or a
/// mailbox view. Unlike [`es_buzon`] (which also accepts the launch-only
/// `.lanzar/` roots of the dev-worktree `<root>` shape), the CLI entry
/// point only accepts mailboxes: a path without either marker is a flag
/// spilling over, an id, or some other non-mailbox, never a provisioned
/// inbox, and creating state under it made the measured strays.
fn has_mailbox_markers(root: &Path) -> bool {
    root.join(".relay").exists() || root.join("claude.md").exists()
}

/// Positional `<inbox>` resolution: the single chokepoint every command
/// routes an explicitly passed inbox path through.
///
/// The value is rejected with the exact `usage` text (the caller prints it
/// and exits 2) when it is missing, starts with `-` (a flag spilling into
/// the positional, e.g. `--help`), names nothing that exists, or names an
/// existing directory without mailbox markers ([`has_mailbox_markers`]).
/// A gestion root resolves to its `inbox/` before the marker check.
/// Nothing is created here, and nothing downstream may run on a rejected
/// value, so no command creates `.sesiones/` or any other directory under
/// an unchecked path.
pub fn require_inbox_arg(raw: Option<&str>, usage: &str) -> Result<PathBuf, String> {
    let raw = match raw.filter(|r| !r.is_empty()) {
        Some(raw) => raw,
        None => return Err(usage.to_string()),
    };
    if raw.starts_with('-') || !Path::new(raw).is_dir() {
        return Err(format!("{raw} no es un buzón de agent-relay\n{usage}"));
    }
    let base = crate::fs::absolute_as_typed(Path::new(raw)).unwrap_or_else(|_| PathBuf::from(raw));
    let resolved = resolve_inbox(&base);
    if not_inbox_reason(&resolved).is_some() || !has_mailbox_markers(&resolved) {
        return Err(format!("{raw} no es un buzón de agent-relay\n{usage}"));
    }
    Ok(resolved)
}

/// `root` as the mailbox root, or a failure naming it (ROOT-INBOX-UNICO).
///
/// `resolve_inbox` first (a gestion resolves to its `inbox/`), then the
/// `not_inbox_reason` fail-closed shape, then the mailbox markers: a valid
/// mailbox that reads an empty registry keeps today's errors, only the
/// wrong-root case changes.
pub fn require_inbox(root: &Path) -> Result<PathBuf, String> {
    let base = crate::fs::absolute_as_typed(root)
        .or_else(|_| std::path::absolute(root))
        .unwrap_or_else(|_| root.to_path_buf());
    let resuelto = resolve_inbox(&base);
    if let Some(motivo) = not_inbox_reason(&resuelto) {
        return Err(format!(
            "{} no es un buzón de agent-relay ({motivo})",
            root.display()
        ));
    }
    if !es_buzon(&resuelto) {
        return Err(format!("{} no es un buzón de agent-relay", root.display()));
    }
    Ok(resuelto)
}

/// Gestion roots resolve to their inbox; anything else is returned as is.
///
/// A gestion root holds the mailboxes one level down (`<gestion>/inbox`);
/// an inbox root itself never resolves further, even in the pathological
/// case of holding an `inbox/` child of its own.
#[must_use]
pub fn resolve_inbox(root: &Path) -> PathBuf {
    if root.join(INBOX_DIR).is_dir() && !is_inbox_root(root) {
        root.join(INBOX_DIR)
    } else {
        root.to_path_buf()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod positional {
    use super::*;

    const USO: &str = "usage: relay cmd <inbox>";

    fn mailbox_with(dir: &std::path::Path, marker: &str) -> String {
        let root = dir.join(marker);
        std::fs::create_dir_all(&root).expect("mailbox");
        std::fs::create_dir_all(root.join(".relay")).expect("marker");
        root.to_string_lossy().into_owned()
    }

    fn canonical(s: &str) -> PathBuf {
        crate::fs::absolute_as_typed(std::path::Path::new(s)).unwrap_or_else(|_| PathBuf::from(s))
    }

    #[test]
    fn nested_fix_names_the_exact_declaration_env_and_commands() {
        let con_proyecto = arreglo_gestion_anidada(Some(Path::new("/tmp/app-ejemplo")));
        assert!(
            con_proyecto.contains("gestion = '<gestión externa>'"),
            "{con_proyecto}"
        );
        assert!(
            con_proyecto.contains("/tmp/app-ejemplo/.agent-relay/local.toml"),
            "{con_proyecto}"
        );
        assert!(
            con_proyecto.contains("AGENT_RELAY_GESTION=<gestión externa>"),
            "{con_proyecto}"
        );
        assert!(
            con_proyecto.contains("relay init <gestión externa>"),
            "{con_proyecto}"
        );
        assert!(con_proyecto.contains("relay setup"), "{con_proyecto}");
        let generico = arreglo_gestion_anidada(None);
        assert!(
            generico.contains("gestion = '<gestión externa>'"),
            "{generico}"
        );
        assert!(
            generico.contains("AGENT_RELAY_GESTION=<gestión externa>"),
            "{generico}"
        );
        assert!(!generico.contains("--repo"), "{generico}");
    }

    #[test]
    fn missing_empty_flag_or_unknown_reject_with_usage() {
        for raw in [None, Some(""), Some("--help"), Some("-h"), Some("G-1")] {
            let err = require_inbox_arg(raw, USO).expect_err("must reject");
            assert!(err.contains(USO), "exact usage in {err:?}");
        }
    }

    #[test]
    fn plain_dir_without_markers_is_not_a_mailbox() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let raw = tmp.path().to_string_lossy().into_owned();
        let err = require_inbox_arg(Some(&raw), USO).expect_err("must reject");
        assert!(err.contains(USO), "exact usage in {err:?}");
    }

    #[test]
    fn gestion_resolves_to_its_marked_inbox() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = mailbox_with(tmp.path(), "inbox");
        let raw = tmp.path().to_string_lossy().into_owned();
        let resuelto = require_inbox_arg(Some(&raw), USO).expect("gestion resolves");
        assert_eq!(resuelto, canonical(&root));
    }

    #[test]
    fn marked_inbox_passes_and_nothing_is_created() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = mailbox_with(tmp.path(), "buzon");
        let antes: Vec<_> = std::fs::read_dir(tmp.path())
            .expect("read")
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect();
        let resuelto = require_inbox_arg(Some(&root), USO).expect("marked mailbox passes");
        assert_eq!(resuelto, canonical(&root));
        let despues: Vec<_> = std::fs::read_dir(tmp.path())
            .expect("read")
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect();
        assert_eq!(antes, despues, "the chokepoint creates nothing");
    }
}
