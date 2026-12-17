//! One-time legacy importer (FUENTE-UNICA-S3): the only production code
//! that parses a pre-cut `<buzon>.md` file.
//!
//! Before the cut the mailbox file was the source of truth; after it, the
//! `mensaje.*` facts in `eventos.db` are. The first touch of a mailbox
//! (`send`, `read`, `ack`, …) imports its legacy rows once — live rows from
//! `<buzon>.md` plus archived rows from `archivo/<buzon>-*.md` — as idempotent
//! events. The next id exceeds every legacy one by construction: ids come
//! from the row maximum in the events (FUENTE-UNICA-S7; the retired
//! per-mailbox `<pm>.avisos.db` counter and the `.md.seq` sidecar are gone).
//! Mailboxes without legacy files seed nothing and create nothing.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use crate::format::is_valid_name;
use crate::Error;

/// `<pm>-YYYY-MM.md` or `<pm>-rescate-YYYY-MM-DD.md` holds rows of `pm`.
/// A greedy prefix would count `PM-ui-2` as `PM-ui`, so only the declared
/// suffix delimits the mailbox name.
fn archived_name(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".md")?;
    if let Some(i) = base.rfind("-rescate-") {
        let date = &base[i + "-rescate-".len()..];
        let digit_or_dash = |(pos, b): (usize, u8)| pos == 4 || pos == 7 || b.is_ascii_digit();
        return (date.len() == 10 && date.bytes().enumerate().all(digit_or_dash))
            .then_some(&base[..i]);
    }
    let start = base.len().checked_sub(8)?;
    let date = &base[start + 1..];
    let digit_or_dash = |(pos, b): (usize, u8)| pos == 4 || b.is_ascii_digit();
    let date_valid = date.len() == 7 && date.bytes().enumerate().all(digit_or_dash);
    (date_valid && base.as_bytes().get(start) == Some(&b'-')).then_some(&base[..start])
}

/// `YYYY-MM` of an archive file name, for the archive-month fact.
fn archive_month(name: &str) -> Option<String> {
    let base = name.strip_suffix(".md")?;
    if let Some(i) = base.rfind("-rescate-") {
        return Some(base[i + "-rescate-".len()..][..7].to_string());
    }
    let start = base.len().checked_sub(8)?;
    Some(base[start + 1..].to_string())
}

/// Archive files of `buzon`, oldest name first (deterministic import order).
fn archive_files(root: &Path, buzon: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join("archivo")) else {
        return out;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if archived_name(&name) != Some(buzon) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(entry.path()) {
            if let Some(mes) = archive_month(&name) {
                out.push((text, mes));
            }
        }
    }
    out.sort();
    out
}

/// Imports the legacy rows of `buzon` once; a no-op when already seeded or
/// when no legacy rows exist (no database and no outbox file are created
/// then, so a pure read of an absent mailbox — or of a non-mailbox `.md`
/// like `ARCHIVO.md` — stays side-effect free).
pub(crate) fn ensure(root: &Path, buzon: &str) -> Result<(), Error> {
    if !is_valid_name(buzon) {
        return Err(Error::InvalidMailbox(buzon.to_string()));
    }
    // A seeded mailbox is the common case on every send and ack: one cheap
    // query answers it before the view and every archive file are parsed.
    let db_path = relay_log::ruta_db(root);
    if db_path.is_file() {
        let probe = relay_log::conectar(&db_path)?;
        if relay_log::buzon::seeded(&probe, buzon)? {
            return Ok(());
        }
    }
    let legacy_live = std::fs::read_to_string(root.join(format!("{buzon}.md"))).unwrap_or_default();
    let legacy_archived = archive_files(root, buzon);
    let rows: usize = crate::format::parse(&legacy_live).len()
        + legacy_archived
            .iter()
            .map(|(t, _)| crate::format::parse(t).len())
            .sum::<usize>();
    if rows == 0 {
        return Ok(());
    }
    let base = relay_log::conectar(&db_path)?;
    if relay_log::buzon::seeded(&base, buzon)? {
        return Ok(());
    }
    let mut seen: HashMap<String, u32> = HashMap::new();
    let mut import = |text: &str, archived: Option<&str>| -> Result<(), Error> {
        for m in crate::format::parse(text) {
            let vez = seen.get(&m.id).copied().unwrap_or(0);
            seen.insert(m.id.clone(), vez + 1);
            relay_log::buzon::record_sent(&base, buzon, &m.id, &m.sender, &m.text, &m.sent, vez)?;
            if m.read != "unread" {
                relay_log::buzon::record_ack(&base, buzon, &m.id, &m.sent, &m.read, &m.ack_by)?;
            }
            // An archived legacy row is a read one: there is no archive fact.
            if let (Some(mes), "unread") = (archived, m.read.as_str()) {
                relay_log::buzon::record_ack(&base, buzon, &m.id, &m.sent, mes, "semilla")?;
            }
        }
        Ok(())
    };
    // Archived generations first, live rows last: two rows may share an `id`
    // (a pre-cut file reissued ids after archiving moved rows out of the
    // live view, e.g. portafolio buzon:PO M-187..M-196). The fold applies
    // legacy facts without a `sent` key to every same-id row alive at that
    // point, so the old generation's ack and archive facts must fold before
    // the live row's sent fact exists. New facts carry the `sent` stamp and
    // match their own generation regardless of order.
    for (text, mes) in &legacy_archived {
        import(text, Some(mes))?;
    }
    import(&legacy_live, None)?;
    Ok(())
}

/// Legacy mailbox names for the listing door: live `<buzon>.md` views plus
/// archive-only mailboxes (which live only in `archivo/`). Pure directory
/// scan: never imports, never writes.
pub(crate) fn nombres_legado(root: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            if !entry.path().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(pm) = name.strip_suffix(".md").filter(|pm| is_valid_name(pm)) {
                names.insert(pm.to_string());
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(root.join("archivo")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(pm) = archived_name(&name) {
                names.insert(pm.to_string());
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::archived_name;

    #[test]
    fn archive_suffix_still_delimits_the_exact_mailbox() {
        assert_eq!(archived_name("PM-rust-2026-10.md"), Some("PM-rust"));
        assert_eq!(archived_name("PM-rust-2-2026-10.md"), Some("PM-rust-2"));
        assert_eq!(archived_name("PM-rust.md"), None);
        assert_eq!(
            archived_name("PM-rust-rescate-2026-11-02.md"),
            Some("PM-rust")
        );
    }
}
