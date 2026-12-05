#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Seven-day cap: `append` keeps only recent rows live and archives the rest.
//!
//! Rows older than [`RETENTION_DAYS`] move verbatim to `gates-archivo.jsonl`
//! next to the live book; hot readers only ever open the live file.

use relay_core::ids::ArbolId;
use relay_gate::book::{Book, GateFinished, ARCHIVE_NAME, RETENTION_DAYS};
use relay_gate::{Origin, Verdict};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 24 * 60 * 60;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn tree() -> ArbolId {
    ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree")
}

fn event(recorded_at: u64) -> GateFinished {
    GateFinished {
        tree: tree(),
        verdict: Verdict::Green,
        origin: Origin::Run,
        recorded_at,
    }
}

#[test]
fn append_archives_rows_older_than_seven_days() {
    let temp = tempfile::tempdir().expect("tempdir");
    let live = temp.path().join("gates.jsonl");
    let archive = temp.path().join(ARCHIVE_NAME);
    let stamp = now();
    let old = serde_json::to_string(&event(stamp - (RETENTION_DAYS + 1) * DAY)).expect("json");
    let kept = serde_json::to_string(&event(stamp - DAY)).expect("json");
    // Legacy line without a stamp: it archives verbatim, never lost.
    let legacy = format!(
        r#"{{"tree":"{}","verdict":"Green","origin":"Run"}}"#,
        tree().as_str()
    );
    fs::write(&live, format!("{old}\n{kept}\n{legacy}\n")).expect("seed");
    let fresh = serde_json::to_string(&event(stamp)).expect("json");
    Book::from_events(vec![event(stamp)])
        .append(&live)
        .expect("append");

    let live_text = fs::read_to_string(&live).expect("live");
    assert!(live_text.contains(&kept), "recent row stays live");
    assert!(live_text.contains(&fresh), "new row stays live");
    assert!(!live_text.contains(&old), "old row leaves the live book");
    assert!(
        !live_text.contains(&legacy),
        "legacy row leaves the live book"
    );
    let archived = fs::read_to_string(&archive).expect("archive");
    assert!(archived.contains(&old), "old row reaches the archive");
    assert!(
        archived.contains(&legacy),
        "legacy row reaches the archive verbatim"
    );
    // Nothing lost, nothing duplicated across both files.
    let mut all: Vec<&str> = live_text.lines().chain(archived.lines()).collect();
    all.sort_unstable();
    let mut want = vec![old.as_str(), kept.as_str(), legacy.as_str(), fresh.as_str()];
    want.sort_unstable();
    assert_eq!(all, want);
    // Hot readers only see the live book.
    assert_eq!(Book::read(&live).expect("read").events().len(), 2);
}

#[test]
fn first_append_creates_the_live_book_without_archive() {
    let temp = tempfile::tempdir().expect("tempdir");
    let live = temp.path().join("gates.jsonl");
    Book::from_events(vec![event(now())])
        .append(&live)
        .expect("append");
    assert_eq!(Book::read(&live).expect("read").events().len(), 1);
    assert!(
        !temp.path().join(ARCHIVE_NAME).exists(),
        "no archive without old rows"
    );
}
