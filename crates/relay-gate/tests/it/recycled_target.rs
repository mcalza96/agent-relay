//! A `target/` recycled from another path keeps no foreign build-script
//! state (TARGET-SIN-RUTAS-AJENAS): cargo trusts a fresh fingerprint without
//! re-running the script, and the next compile dies with
//! `couldn't find file ... out/bindgen.rs` on an already-deleted gate. It
//! also keeps no foreign dep-info (incident #1050): a unit whose recorded
//! inputs belong to another tree rebuilds from this tree, even when the
//! other tree still exists and its unchanged mtimes would read as fresh.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::tree::{clone_state, sanitize_recycled_target, State};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// `[workspace]` isolates the fixture crate: under a gate `TMPDIR` points
/// inside the gate tree, and without its own workspace cargo would walk up
/// into the gate checkout (or a stray `/tmp/Cargo.toml`).
const FIXTURE_MANIFEST: &str = r#"[package]
name = "recyc"
version = "0.0.0"
edition = "2021"
build = "build.rs"

[workspace]
"#;

const FIXTURE_BUILD: &str = r#"fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(format!("{out}/bindgen.rs"), "pub const X: u32 = 1;\n").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
"#;

const FIXTURE_MAIN: &str = r#"include!(concat!(env!("OUT_DIR"), "/bindgen.rs"));
fn main() {
    println!("X={X}");
}
"#;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn state_deps(deps: &[&str]) -> State {
    State::from_config(Some(&serde_json::json!({ "dependencias": deps }))).unwrap()
}

/// A current-layout `target/` with build-script state (`recyc`) and a
/// script-less package (`other`), plus an rlib outside `build/`.
fn fixture_target(root: &Path) -> PathBuf {
    let target = root.join("target");
    let run = target.join("debug/build/recyc/aa11/fingerprint");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::write(run.join("run-build-script-build-script-build"), "x").unwrap();
    std::fs::write(run.join("run-build-script-build-script-build.json"), "{}").unwrap();
    let out = target.join("debug/build/recyc/aa11/out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("bindgen.rs"), "pub const X: u32 = 1;\n").unwrap();
    std::fs::write(
        target.join("debug/build/recyc/aa11/output"),
        "cargo:rerun-if-changed=build.rs\n",
    )
    .unwrap();
    let bin = target.join("debug/build/recyc/bb22/fingerprint");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("bin-recyc"), "x").unwrap();
    std::fs::write(bin.join("bin-recyc.json"), "{}").unwrap();
    let other = target.join("debug/build/other/cc33/fingerprint");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("lib-other"), "x").unwrap();
    std::fs::write(other.join("lib-other.json"), "{}").unwrap();
    let deps = target.join("debug/deps");
    std::fs::create_dir_all(&deps).unwrap();
    std::fs::write(deps.join("libother.rlib"), "rlib").unwrap();
    std::fs::write(target.join("CACHEDIR.TAG"), "tag").unwrap();
    target
}

/// A recycled `target/` (copied from another path) loses its build-script
/// state but keeps the rest: the next cargo re-runs the scripts instead of
/// trusting foreign absolute paths.
#[test]
fn sanitize_drops_build_script_state_and_keeps_other_artifacts() {
    let root = tempfile::tempdir().unwrap();
    let target = fixture_target(root.path());
    let removed = sanitize_recycled_target(&target);

    assert!(
        !target.join("debug/build/recyc/aa11/out").exists(),
        "the run outputs go"
    );
    assert!(
        std::fs::read_dir(target.join("debug/build/recyc/aa11/fingerprint"))
            .unwrap()
            .next()
            .is_none(),
        "the run fingerprints go"
    );
    assert!(
        std::fs::read_dir(target.join("debug/build/recyc/bb22/fingerprint"))
            .unwrap()
            .next()
            .is_none(),
        "the dependents recompile"
    );
    assert!(
        target
            .join("debug/build/other/cc33/fingerprint/lib-other")
            .is_file(),
        "a script-less package stays warm"
    );
    assert!(
        target.join("debug/deps/libother.rlib").is_file(),
        "rlibs stay"
    );
    assert!(target.join("CACHEDIR.TAG").is_file(), "the tag stays");
    assert!(
        removed
            .iter()
            .any(|p| p.ends_with("debug/build/recyc/aa11/out")),
        "the removed paths are reported, got {removed:?}"
    );
}

/// `clone_state` sanitizes a just-copied `target/`: the tree inherits no
/// foreign build-script state from the project's checkout.
#[test]
fn clone_state_sanitizes_a_recycled_target() {
    let base = tempfile::tempdir().unwrap();
    let project = base.path().join("app");
    std::fs::create_dir_all(&project).unwrap();
    fixture_target(&project);
    let tree = base.path().join("tree");
    std::fs::create_dir_all(&tree).unwrap();
    git(&tree, &["init", "-q"]);
    git(&tree, &["config", "user.email", "t@t"]);
    git(&tree, &["config", "user.name", "t"]);
    std::fs::write(tree.join(".gitignore"), "target/\n").unwrap();
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-q", "-m", "base"]);

    clone_state(&project, &tree, &state_deps(&["target"]));

    assert!(tree.join("target").is_dir(), "the target is cloned");
    assert!(
        !tree.join("target/debug/build/recyc/aa11/out").exists(),
        "no foreign build-script output survives the clone"
    );
    assert!(
        std::fs::read_dir(tree.join("target/debug/build/recyc/aa11/fingerprint"))
            .unwrap()
            .next()
            .is_none(),
        "no foreign build-script fingerprint survives the clone"
    );
    assert!(
        tree.join("target/debug/deps/libother.rlib").is_file(),
        "the warm artifacts survive the clone"
    );
}

/// `cargo` for the fixture, isolated from the gate's build environment.
///
/// The fixture lives under the run's `TMPDIR`, inside the gate tree, so
/// cargo's hierarchical config finds the tree's `.cargo/config.toml`
/// (sccache wrapper, shared target dir): the fixture would compile into the
/// gate's target, under its lock and its disk, through the shared cache.
/// None of that belongs to this fixture: strip the inherited wrapper and
/// `CARGO_*`/`SCCACHE_*` knobs (`HOME` stays), then pin the two settings the
/// config would still apply once the environment is gone.
fn cargo(dir: &Path, args: &[&str]) -> (bool, String) {
    let mut cmd = Command::new("cargo");
    cmd.args(args).current_dir(dir);
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        if k == "RUSTC_WRAPPER" || k.starts_with("CARGO_") || k.starts_with("SCCACHE_") {
            cmd.env_remove(k.as_ref());
        }
    }
    // An empty wrapper disables the config's `rustc-wrapper`, and an explicit
    // target dir overrides its `target-dir`: the fixture keeps its own target.
    cmd.env("RUSTC_WRAPPER", "");
    cmd.env("CARGO_TARGET_DIR", dir.join("target"));
    let out = cmd.output().unwrap();
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

fn touch(path: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

/// Fingerprint files cargo trusts for the script run (plus the run's
/// captured `output`): touching them last keeps the run fresh while the
/// touched binary must recompile.
fn glob_run_markers(target: &Path) -> Vec<PathBuf> {
    walk(target)
        .into_iter()
        .filter(|p| {
            p.is_file()
                && (p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("run-build-script"))
                    || p.file_name().is_some_and(|n| n == "output"))
        })
        .collect()
}

/// A torn copy from a live seed (TARGET-CLONADO shape): the fixture builds
/// at A, its tree is copied to B, and B loses one build-script output while
/// the fingerprints stay clean — but A stays alive, so every recorded
/// absolute input still exists. `src/main.rs` is touched last-but-one so the
/// binary must recompile while the script run stays fresh.
fn torn_live_copy() -> (tempfile::TempDir, tempfile::TempDir, PathBuf) {
    let a = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(a.path().join("src")).unwrap();
    std::fs::write(a.path().join("Cargo.toml"), FIXTURE_MANIFEST).unwrap();
    std::fs::write(a.path().join("build.rs"), FIXTURE_BUILD).unwrap();
    std::fs::write(a.path().join("src/main.rs"), FIXTURE_MAIN).unwrap();
    let (ok, output) = cargo(a.path(), &["build"]);
    assert!(ok, "the fixture builds at A: {output}");

    let b = tempfile::tempdir().unwrap();
    cp_rec(a.path(), b.path());
    // A stays alive: the recorded absolute inputs still resolve.
    // Drop one build-script output, keeping the fingerprints clean.
    let outs: Vec<PathBuf> = glob_outs(&b.path().join("target"));
    assert!(!outs.is_empty(), "the recycled target has outputs");
    std::fs::remove_file(outs[0].join("bindgen.rs")).unwrap();
    let _ = std::fs::remove_dir(outs[0].clone());
    // Binary dirty (recompiles), script run fresh (build.rs untouched).
    // Run markers go last so they stay the newest file the run tracks.
    touch(&b.path().join("src/main.rs"));
    for f in glob_run_markers(&b.path().join("target")) {
        touch(&f);
    }
    let dir = b.path().to_path_buf();
    (a, b, dir)
}

/// A whole tree recycled from another path (`cp -R`, no mtime care): the
/// fixture builds at A, its tree is copied to B, the old gate A is deleted,
/// and B loses one build-script output while the fingerprints stay clean.
/// `src/main.rs` is touched last-but-one so the binary must recompile while
/// the script run stays fresh — exactly the incident shape.
fn recycled_broken() -> (tempfile::TempDir, PathBuf) {
    let a = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(a.path().join("src")).unwrap();
    std::fs::write(a.path().join("Cargo.toml"), FIXTURE_MANIFEST).unwrap();
    std::fs::write(a.path().join("build.rs"), FIXTURE_BUILD).unwrap();
    std::fs::write(a.path().join("src/main.rs"), FIXTURE_MAIN).unwrap();
    let (ok, output) = cargo(a.path(), &["build"]);
    assert!(ok, "the fixture builds at A: {output}");

    let b = tempfile::tempdir().unwrap();
    cp_rec(a.path(), b.path());
    // The old gate is gone: every recorded absolute path now dangles.
    drop(a);
    // Drop one build-script output, keeping the fingerprints clean.
    let outs: Vec<PathBuf> = glob_outs(&b.path().join("target"));
    assert!(!outs.is_empty(), "the recycled target has outputs");
    std::fs::remove_file(outs[0].join("bindgen.rs")).unwrap();
    let _ = std::fs::remove_dir(outs[0].clone());
    // Binary dirty (recompiles), script run fresh (build.rs untouched).
    // Run markers go last so they stay the newest file the run tracks.
    touch(&b.path().join("src/main.rs"));
    for f in glob_run_markers(&b.path().join("target")) {
        touch(&f);
    }
    let dir = b.path().to_path_buf();
    (b, dir)
}

fn cp_rec(from: &Path, to: &Path) {
    for entry in walk(from) {
        let rel = entry.strip_prefix(from).unwrap();
        let dest = to.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&dest).unwrap();
        } else if entry.is_file() {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::copy(&entry, &dest).unwrap();
            // The product's copy keeps mtimes on every platform; `fs::copy`
            // only does on macOS, and cargo compares them.
            relay_core::fs::fijar_mtime(&dest, entry.metadata().unwrap().modified().unwrap())
                .unwrap();
        }
    }
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p.clone());
            }
            out.push(p);
        }
    }
    out.sort();
    out
}

fn glob_outs(target: &Path) -> Vec<PathBuf> {
    walk(target)
        .into_iter()
        .filter(|p| {
            p.is_dir()
                && p.file_name().is_some_and(|n| n == "out")
                && p.join("bindgen.rs").is_file()
        })
        .collect()
}

/// Without sanitize, a torn copy from a live seed fails exactly like the
/// incident: `couldn't find file ... out/bindgen.rs`, even though the old
/// tree is alive — fresh fingerprints, missing output.
#[test]
fn torn_copy_from_live_seed_fails_without_sanitize() {
    let (_a, _b, dir) = torn_live_copy();
    let (ok, output) = cargo(&dir, &["build"]);
    assert!(!ok, "the torn build-script state must fail, got: {output}");
    assert!(
        output.contains("couldn't find file") && output.contains("out/bindgen.rs"),
        "the incident signature, got: {output}"
    );
}

/// With sanitize, the same torn copy rebuilds and passes clippy: the
/// missing `out/` reads as stale, the script re-runs, no foreign path is
/// trusted.
#[test]
fn sanitized_torn_copy_builds_and_passes_clippy() {
    let (_a, _b, dir) = torn_live_copy();
    let removed = sanitize_recycled_target(&dir.join("target"));
    assert!(
        !removed.is_empty(),
        "the torn build-script state was dropped, got {removed:?}"
    );
    let (ok, output) = cargo(&dir, &["build"]);
    assert!(ok, "the sanitized target rebuilds: {output}");
    let (ok, output) = cargo(&dir, &["clippy", "--all-targets", "--", "-D", "warnings"]);
    assert!(ok, "clippy passes without the bindgen error: {output}");
}

/// Without sanitize, the recycled target fails exactly like the incident:
/// `couldn't find file ... out/bindgen.rs` on the already-deleted gate.
#[test]
fn recycled_target_without_sanitize_fails_with_missing_bindgen() {
    let (_b, dir) = recycled_broken();
    let (ok, output) = cargo(&dir, &["build"]);
    assert!(!ok, "the stale build-script state must fail, got: {output}");
    assert!(
        output.contains("couldn't find file") && output.contains("out/bindgen.rs"),
        "the incident signature, got: {output}"
    );
}

/// With sanitize, the same recycled target rebuilds and passes clippy: the
/// scripts re-run, `out/` comes back, no foreign path is trusted.
#[test]
fn sanitized_recycled_target_builds_and_passes_clippy() {
    let (_b, dir) = recycled_broken();
    let started = Instant::now();
    let removed = sanitize_recycled_target(&dir.join("target"));
    assert!(!removed.is_empty(), "something foreign was dropped");
    let (ok, output) = cargo(&dir, &["build"]);
    assert!(ok, "the sanitized target rebuilds: {output}");
    let (ok, output) = cargo(&dir, &["clippy", "--all-targets", "--", "-D", "warnings"]);
    assert!(ok, "clippy passes without the bindgen error: {output}");
    let (ok, output) = cargo(&dir, &["run", "-q"]);
    assert!(ok && output.contains("X=1"), "the binary runs: {output}");
    eprintln!(
        "recycled+sanitized build+clippy+run: {:.1}s",
        started.elapsed().as_secs_f64()
    );
}

/// `[estado].piloto = false` declares the seeding but keeps it off: the
/// entries still validate, then the state reads as absent. Absent keeps
/// the historical on behavior.
#[test]
fn a_switched_off_pilot_validates_but_reads_as_absent() {
    let off = State::from_config(Some(&serde_json::json!({
        "caches": ["target"], "clave": ["Cargo.lock"], "piloto": false
    })))
    .unwrap();
    assert!(
        off.caches.is_empty() && off.keys.is_empty() && off.dependencies.is_empty(),
        "off reads as no [estado] at all, got {off:?}"
    );
    assert!(
        State::from_config(Some(
            &serde_json::json!({ "caches": ["/abs"], "piloto": false })
        ))
        .is_err(),
        "malformed entries still fail while off"
    );
    assert!(
        State::from_config(Some(&serde_json::json!({ "piloto": "off" }))).is_err(),
        "piloto must be a boolean"
    );
    let on = State::from_config(Some(&serde_json::json!({ "caches": ["target"] }))).unwrap();
    assert_eq!(
        on.caches,
        ["target"],
        "absent piloto keeps the old behavior"
    );
}

/// `[estado].en_sitio` must be a boolean (false by default), and with
/// the pilot off it keeps only caches/clave for reuse in a fixed slot:
/// no dependencies, no install, and the pilot stays off so nothing is
/// cloned or published.
#[test]
fn en_sitio_must_be_a_boolean_and_with_the_pilot_off_keeps_only_the_caches() {
    let off_on_site = State::from_config(Some(&serde_json::json!({
        "dependencias": ["vendor"],
        "caches": ["target"],
        "clave": ["Cargo.lock"],
        "instalar": "true",
        "piloto": false,
        "en_sitio": true
    })))
    .unwrap();
    assert!(off_on_site.en_sitio);
    assert!(!off_on_site.piloto);
    assert!(
        off_on_site.dependencies.is_empty(),
        "no dependencies: {off_on_site:?}"
    );
    assert!(off_on_site.install.is_none(), "no install: {off_on_site:?}");
    assert_eq!(off_on_site.caches, ["target"]);
    assert_eq!(off_on_site.keys, ["Cargo.lock"]);
    assert_eq!(
        off_on_site.cache_max_bytes,
        relay_gate::tree::EN_SITIO_CACHE_MAX_BYTES
    );

    let on = State::from_config(Some(&serde_json::json!({ "caches": ["target"] }))).unwrap();
    assert!(
        !on.en_sitio && on.piloto,
        "absent en_sitio defaults to false"
    );

    for bad in [
        serde_json::json!("yes"),
        serde_json::json!(1),
        serde_json::json!(["target"]),
    ] {
        assert!(
            State::from_config(Some(&serde_json::json!({ "en_sitio": bad }))).is_err(),
            "en_sitio={bad:?} must be rejected"
        );
    }
    assert!(
        State::from_config(Some(
            &serde_json::json!({ "caches": ["/abs"], "piloto": false, "en_sitio": true })
        ))
        .is_err(),
        "malformed entries still fail while en_sitio reuses the caches"
    );
}

/// The shared cargo home the way the reader resolves it (test mirror):
/// `CARGO_HOME`, else `casa()` plus `.cargo` — on Windows `casa()` finds
/// `USERPROFILE` when `HOME` is unset, which a bare `HOME` read misses.
fn shared_root_like() -> PathBuf {
    std::env::var_os("CARGO_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            relay_core::entorno::casa()
                .unwrap_or_default()
                .join(".cargo")
        })
}

/// Incident #1050, hand fixture: a unit whose dep-info records another
/// tree's sources loses dep-info and fingerprints even though the profile
/// is otherwise whole; a unit whose inputs live only in the shared cargo
/// home (registry, keyed by the lock) stays warm.
#[test]
fn foreign_dep_info_units_are_dropped_shared_ones_stay() {
    let root = tempfile::tempdir().unwrap();
    let origin = tempfile::tempdir().unwrap();
    let target = root.path().join("target");
    let profile = target.join("debug");
    let foreign_src = origin.path().join("src/lib.rs");
    let shared_src = shared_root_like().join("registry/src/x/another-1.0/src/lib.rs");
    for (pkg, hash, src) in [
        ("foo", "111aaa", foreign_src.as_path()),
        ("bar", "222bbb", shared_src.as_path()),
        // A workspace unit records its sources relative to its tree root.
        ("rel", "333ccc", Path::new("src/lib.rs")),
    ] {
        let fingerprint = profile.join(format!(".fingerprint/{pkg}-{hash}"));
        std::fs::create_dir_all(&fingerprint).unwrap();
        std::fs::write(fingerprint.join(format!("lib-{pkg}")), "x").unwrap();
        std::fs::write(
            fingerprint.join(format!("lib-{pkg}.json")),
            format!(r#"{{"local":[{{"DepInfo":"debug/deps/lib{pkg}-{hash}.d"}}]}}"#),
        )
        .unwrap();
        std::fs::create_dir_all(profile.join("deps")).unwrap();
        std::fs::write(
            profile.join(format!("deps/lib{pkg}-{hash}.d")),
            format!(
                "{}: {}\n",
                profile.join(format!("deps/lib{pkg}.rlib")).display(),
                src.display()
            ),
        )
        .unwrap();
    }

    let removed = sanitize_recycled_target(&target);

    assert!(
        !profile.join("deps/libfoo-111aaa.d").exists(),
        "the foreign dep-info goes"
    );
    assert!(
        std::fs::read_dir(profile.join(".fingerprint/foo-111aaa"))
            .unwrap()
            .next()
            .is_none(),
        "the foreign fingerprints go"
    );
    assert!(
        profile.join("deps/libbar-222bbb.d").is_file(),
        "the shared-home dep-info stays"
    );
    assert!(
        profile.join(".fingerprint/bar-222bbb/lib-bar").is_file(),
        "the shared-home unit stays warm"
    );
    assert!(
        !profile.join("deps/librel-333ccc.d").exists(),
        "the relative-input (tree-local) dep-info goes"
    );
    assert!(
        std::fs::read_dir(profile.join(".fingerprint/rel-333ccc"))
            .unwrap()
            .next()
            .is_none(),
        "the tree-local fingerprints go"
    );
    assert!(
        removed.iter().any(|p| p.ends_with("libfoo-111aaa.d")),
        "the drop is reported, got {removed:?}"
    );
}

fn backdate_to_epoch(path: &Path) {
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
        .unwrap();
}

/// Incident #1050 end to end: a script-less fixture builds at A (alive),
/// only its `target/` is seeded into B whose sources differ, and every B
/// source is older than the copied fingerprints — cargo would call the
/// foreign artifacts fresh and run A's code. Sanitizing drops the foreign
/// units, so B builds and runs its own code.
#[test]
fn a_target_seeded_from_another_tree_rebuilds_this_trees_code() {
    const MANIFEST: &str =
        "[package]\nname = \"fx1050\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n";
    const MAIN: &str = "fn main() { println!(\"VAL={} WHERE={}\", fx1050::VAL, fx1050::WHERE); }\n";
    let lib = |v: u32| {
        format!(
            "pub const VAL: u32 = {v};\npub const WHERE: &str = env!(\"CARGO_MANIFEST_DIR\");\n"
        )
    };
    let a = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(a.path().join("src")).unwrap();
    std::fs::write(a.path().join("Cargo.toml"), MANIFEST).unwrap();
    std::fs::write(a.path().join("src/lib.rs"), lib(1)).unwrap();
    std::fs::write(a.path().join("src/main.rs"), MAIN).unwrap();
    let (ok, output) = cargo(a.path(), &["build"]);
    assert!(ok, "the fixture builds at A: {output}");

    let b = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(b.path().join("src")).unwrap();
    cp_rec(&a.path().join("target"), &b.path().join("target"));
    std::fs::write(b.path().join("Cargo.toml"), MANIFEST).unwrap();
    std::fs::write(b.path().join("src/lib.rs"), lib(2)).unwrap();
    std::fs::write(b.path().join("src/main.rs"), MAIN).unwrap();
    // B's sources older than every copied fingerprint: only the foreign
    // dep-info can tell cargo these artifacts are not B's.
    for rel in ["Cargo.toml", "src/lib.rs", "src/main.rs"] {
        backdate_to_epoch(&b.path().join(rel));
    }
    for p in walk(&b.path().join("target")) {
        if p.is_file() {
            touch(&p);
        }
    }

    let removed = sanitize_recycled_target(&b.path().join("target"));
    assert!(
        removed.iter().any(|p| {
            p.extension().is_some_and(|e| e == "d")
                || p.to_string_lossy()
                    .replace('\\', "/")
                    .contains("/fingerprint/")
        }),
        "the foreign units are dropped, got {removed:?}"
    );
    let (ok, output) = cargo(b.path(), &["build"]);
    assert!(ok, "the seeded target rebuilds: {output}");
    let (ok, output) = cargo(b.path(), &["run", "-q"]);
    assert!(ok, "the binary runs: {output}");
    // `WHERE` is the manifest dir as cargo spelled it (short names and
    // verbatim prefixes differ from `canonicalize` on Windows): compare
    // the final segment, which names this temp tree and no other.
    let normalized = output.replace('\\', "/");
    let where_val = normalized
        .split("WHERE=")
        .nth(1)
        .and_then(|t| t.split_whitespace().next())
        .unwrap_or_default()
        .trim_end_matches('/');
    let ends_with = |dir: &Path| {
        dir.file_name()
            .is_some_and(|n| where_val.ends_with(&format!("/{}", n.to_string_lossy())))
    };
    assert!(
        output.contains("VAL=2") && ends_with(b.path()) && !ends_with(a.path()),
        "B runs its own code, not A's: {output}"
    );
}

/// Sanitizing is only ever called on a target recycled from another
/// path, so it drops the tree-local units even when every recorded
/// input still resolves (the old complete-copy fast path — the ≤10 %
/// criterion's premise — is exactly incident #1050's window: freshness
/// by mtime cannot prove this tree's content). The rebuild still passes.
#[test]
fn a_recycled_target_drops_tree_local_units_and_rebuilds() {
    let a = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(a.path().join("src")).unwrap();
    std::fs::write(a.path().join("Cargo.toml"), FIXTURE_MANIFEST).unwrap();
    std::fs::write(a.path().join("build.rs"), FIXTURE_BUILD).unwrap();
    std::fs::write(a.path().join("src/main.rs"), FIXTURE_MAIN).unwrap();
    let (ok, output) = cargo(a.path(), &["build"]);
    assert!(ok, "the fixture builds at A: {output}");

    let dir = a.path().to_path_buf();
    touch(&dir.join("src/main.rs"));

    let removed = sanitize_recycled_target(&dir.join("target"));
    assert!(
        !removed.is_empty(),
        "the tree-local units are dropped, got {removed:?}"
    );

    let started = Instant::now();
    let (ok, output) = cargo(&dir, &["build"]);
    assert!(ok, "the sanitized target rebuilds: {output}");
    let (ok, output) = cargo(&dir, &["clippy", "--all-targets", "--", "-D", "warnings"]);
    assert!(ok, "clippy passes on the sanitized target: {output}");
    eprintln!(
        "recycled build+clippy (tree-local units dropped): {:.1}s",
        started.elapsed().as_secs_f64()
    );
}
