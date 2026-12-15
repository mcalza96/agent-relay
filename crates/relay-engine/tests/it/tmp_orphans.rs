//! TMP-HUERFANOS: the daemon sweeps orphan build dirs out of temp.
#![allow(clippy::unwrap_used)]

use relay_engine::recursos::{sweep_tmp_orphans, tmp_orphan_h, TMP_ORPHAN_H_DEFAULT};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

const THRESHOLD_H: f64 = 6.0;

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn lsof_available() -> bool {
    Command::new("lsof")
        .arg("-v")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn require_lsof() -> bool {
    if lsof_available() {
        true
    } else {
        eprintln!("skip: no lsof, the holder probe fails closed");
        false
    }
}

fn roots(root: &tempfile::TempDir) -> Vec<PathBuf> {
    vec![root.path().to_path_buf()]
}

fn live_none() -> HashSet<String> {
    HashSet::new()
}

/// A build dir under `root`: payload plus the `CACHEDIR.TAG` marker, either
/// at its top (like a `CARGO_TARGET_DIR`) or in a direct child (like
/// `target/`). `old` ages the dir and its direct children to 2020.
fn build_dir(root: &Path, name: &str, nested_tag: bool, old: bool) -> PathBuf {
    let dir = root.join(name);
    let marker_dir = if nested_tag {
        dir.join("target")
    } else {
        dir.clone()
    };
    std::fs::create_dir_all(&marker_dir).unwrap();
    std::fs::write(marker_dir.join("CACHEDIR.TAG"), b"build marker").unwrap();
    std::fs::write(dir.join("payload.o"), vec![7u8; 4096]).unwrap();
    if old {
        age(&dir);
    }
    dir
}

/// Sets the mtime of `dir` and its direct children to 2020-01-01
/// (`touch -t` works on macOS and Linux alike).
fn age(dir: &Path) {
    let mut paths = vec![dir.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(dir) {
        paths.extend(entries.flatten().map(|e| e.path()));
    }
    for path in paths {
        let ok = Command::new("touch")
            .args(["-t", "202001010000", &path.to_string_lossy()])
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "touch ages {}", path.display());
    }
}

/// An old tagged dir with no holder goes, with path and size in the line.
#[test]
fn old_tagged_dir_without_holder_goes() {
    if !require_lsof() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let dir = build_dir(root.path(), "base-19m", false, true);
    let lines = sweep_tmp_orphans(&roots(&root), &live_none(), THRESHOLD_H, now());
    assert!(!dir.exists(), "swept: {lines:?}");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("tmp-orphan "), "{lines:?}");
    assert!(lines[0].contains(&dir.display().to_string()), "{lines:?}");
    assert!(lines[0].contains("freed"), "{lines:?}");
    assert!(lines[0].contains("bytes"), "{lines:?}");
}

/// A tag in a direct child counts as a build dir and goes when old.
#[test]
fn nested_tag_in_direct_child_goes_when_old() {
    if !require_lsof() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let dir = build_dir(root.path(), "base19H-target", true, true);
    let lines = sweep_tmp_orphans(&roots(&root), &live_none(), THRESHOLD_H, now());
    assert!(!dir.exists(), "swept: {lines:?}");
    assert_eq!(lines.len(), 1, "{lines:?}");
}

/// A tagged dir with a holder (a child process sitting in it) stays.
#[test]
fn tagged_dir_with_a_holder_stays() {
    let root = tempfile::tempdir().unwrap();
    let dir = build_dir(root.path(), "target-18f-fix", false, true);
    let mut held = Command::new("sleep")
        .arg("120")
        .current_dir(&dir)
        .spawn()
        .unwrap();
    let lines = sweep_tmp_orphans(&roots(&root), &live_none(), THRESHOLD_H, now());
    let _ = held.kill();
    let _ = held.wait();
    assert!(dir.is_dir(), "kept while held: {lines:?}");
    assert!(lines.is_empty(), "{lines:?}");
}

/// A fresh tagged dir stays, even with nothing holding it.
#[test]
fn fresh_tagged_dir_stays() {
    if !require_lsof() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let dir = build_dir(root.path(), "base07d-target", false, false);
    let lines = sweep_tmp_orphans(&roots(&root), &live_none(), THRESHOLD_H, now());
    assert!(dir.is_dir(), "{lines:?}");
    assert!(lines.is_empty(), "{lines:?}");
}

/// An old dir without the marker stays: the rule never matches on names.
#[test]
fn untagged_dir_stays() {
    if !require_lsof() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("corpus-scratch");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("data.bin"), vec![7u8; 4096]).unwrap();
    age(&dir);
    let lines = sweep_tmp_orphans(&roots(&root), &live_none(), THRESHOLD_H, now());
    assert!(dir.is_dir(), "{lines:?}");
    assert!(lines.is_empty(), "{lines:?}");
}

/// An old tagged dir whose name carries a live request id stays.
#[test]
fn dir_carrying_a_live_request_id_stays() {
    if !require_lsof() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let dir = build_dir(root.path(), "skill-copy-R12345", false, true);
    let live: HashSet<String> = ["R12345".to_string()].into_iter().collect();
    let lines = sweep_tmp_orphans(&roots(&root), &live, THRESHOLD_H, now());
    assert!(dir.is_dir(), "{lines:?}");
    assert!(lines.is_empty(), "{lines:?}");
}

/// Flow-owned temp names stay, even old and tagged: the gate's `g-<pid>-*`
/// trees, `agent-relay-*` files and the gate python scratch dirs.
#[test]
fn flow_owned_names_stay() {
    if !require_lsof() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let gate = build_dir(root.path(), "g-12345-abc", false, true);
    let flow = build_dir(root.path(), "agent-relay-demanda-memo", false, true);
    let scratch = build_dir(root.path(), "relay-py-unittest-999", true, true);
    let lines = sweep_tmp_orphans(&roots(&root), &live_none(), THRESHOLD_H, now());
    assert!(gate.is_dir(), "{lines:?}");
    assert!(flow.is_dir(), "{lines:?}");
    assert!(scratch.is_dir(), "{lines:?}");
    assert!(lines.is_empty(), "{lines:?}");
}

/// Only direct children of the roots go: nested build dirs are not swept
/// from here (their parent is judged, never the grandchild).
#[test]
fn nested_build_dirs_are_not_swept_directly() {
    if !require_lsof() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("plain-parent");
    std::fs::create_dir_all(&parent).unwrap();
    age(&parent);
    let nested = build_dir(&parent, "nested-target", false, true);
    let lines = sweep_tmp_orphans(&roots(&root), &live_none(), THRESHOLD_H, now());
    assert!(
        nested.is_dir(),
        "the sweep only judges direct children: {lines:?}"
    );
    assert!(parent.is_dir(), "{lines:?}");
    assert!(lines.is_empty(), "{lines:?}");
}

/// The threshold comes from `[topes] tmp_huerfano_h`, defaulting to 6.
#[test]
fn threshold_comes_from_the_machine_config_with_a_default_of_six() {
    assert_eq!(TMP_ORPHAN_H_DEFAULT, 6.0);
    let casa = tempfile::tempdir().unwrap();
    assert_eq!(tmp_orphan_h(Some(casa.path())), 6.0, "no config file");
    assert_eq!(tmp_orphan_h(None), 6.0);
    std::fs::write(
        casa.path().join("config.toml"),
        "[topes]\ntmp_huerfano_h = 2\n",
    )
    .unwrap();
    assert_eq!(tmp_orphan_h(Some(casa.path())), 2.0);
    std::fs::write(
        casa.path().join("config.toml"),
        "[topes]\ntmp_huerfano_h = 0\n",
    )
    .unwrap();
    assert_eq!(tmp_orphan_h(Some(casa.path())), 6.0, "zero sweeps nothing");
}
