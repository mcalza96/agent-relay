#![forbid(unsafe_code)]
//! Run gate phases in a clean tree of one commit (GATE-FULL-NATIVE).
//!
//! Ports `runner._correr_en_temporal`, `warm_worktree` (GATE-TIBIO) and the
//! gate side of `state._estado`: the tree is a temporary worktree, or a warm
//! slot when the project declares `[estado].dependencias`; the declared
//! dependencies are copied in, the caches come from the store keyed by the
//! `clave` files and are published back after a run that left results.

use crate::delivery::{from_tool, motivo_pr_mergeada, run_phases_con_corte, PhasesRun};
use crate::junit::Summary;
use crate::Error;
use relay_core::GitHub;
use relay_git::arbol::Git;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Warm slots per project: one per simultaneous gate; past them, a temporary tree.
pub const SLOTS: usize = 4;

/// Default size ceiling for caches kept in a fixed slot (`en_sitio`):
/// past 6 GB the kept caches are emptied before the run.
pub const EN_SITIO_CACHE_MAX_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// `[estado]` of the project: dependencies, caches and cache key files.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub dependencies: Vec<String>,
    pub caches: Vec<String>,
    pub keys: Vec<String>,
    /// `[estado].instalar`: run in the tree before the phases when a `clave`
    /// file of the tree differs from the project checkout's (GATE-TIBIO-INSTALAR).
    pub install: Option<String>,
    /// `[estado].en_sitio`: a gate run reuses a fixed warm slot at a
    /// stable path and keeps the declared caches there (GATE-TARGET-EN-SITIO).
    pub en_sitio: bool,
    /// Effective `[estado].piloto`: `false` only when the project declares
    /// it so. With the pilot off nothing is cloned or published; with
    /// `en_sitio` on, only the caches stay for reuse in the fixed slot.
    pub piloto: bool,
    /// Ceiling in bytes for caches kept `en_sitio`; injectable so a test
    /// need not write gigabytes to pass the ceiling.
    pub cache_max_bytes: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            dependencies: Vec::new(),
            caches: Vec::new(),
            keys: Vec::new(),
            install: None,
            en_sitio: false,
            piloto: true,
            cache_max_bytes: EN_SITIO_CACHE_MAX_BYTES,
        }
    }
}

impl State {
    /// Read `[estado]`; every entry must be a relative path inside the tree.
    pub fn from_config(table: Option<&Value>) -> Result<Self, Error> {
        let Some(table) = table.and_then(Value::as_object) else {
            return Ok(Self::default());
        };
        let list = |name: &str| -> Result<Vec<String>, Error> {
            let value = table.get(name).cloned().unwrap_or(Value::Array(vec![]));
            let paths: Option<Vec<String>> = value
                .as_array()
                .map(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or(None);
            match paths {
                Some(p) if p.iter().all(|r| relative(r)) => Ok(p),
                _ => Err(Error::Refused(format!(
                    "estado.{name} debe ser una lista de rutas relativas: {value}"
                ))),
            }
        };
        let dependencies = list("dependencias")?;
        let caches = list("caches")?;
        let keys = list("clave")?;
        let install = match table.get("instalar") {
            None => None,
            Some(Value::String(c)) if !c.trim().is_empty() => Some(c.clone()),
            Some(v) => {
                return Err(Error::Refused(format!(
                    "estado.instalar debe ser un comando no vacío: {v}"
                )))
            }
        };
        // `[estado].piloto = false` declares the seeding but keeps it off
        // (GATE-TARGET-SEMBRADO): the entries above still validate, then
        // the seeding state reads as absent, so nothing clones or
        // publishes — exactly as without the table. Absent or `true`
        // keeps the historical behavior for projects already on.
        // `en_sitio` (GATE-TARGET-EN-SITIO) is the one exception: with
        // the pilot off it keeps only `caches` and `clave` for reuse in
        // a fixed slot — no dependencies, no install, and no copies.
        let piloto = match table.get("piloto") {
            None | Some(Value::Bool(true)) => true,
            Some(Value::Bool(false)) => false,
            Some(v) => {
                return Err(Error::Refused(format!(
                    "estado.piloto debe ser un booleano: {v}"
                )))
            }
        };
        let en_sitio = match table.get("en_sitio") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(v) => {
                return Err(Error::Refused(format!(
                    "estado.en_sitio debe ser un booleano: {v}"
                )))
            }
        };
        if !piloto && !en_sitio {
            return Ok(Self {
                dependencies: Vec::new(),
                caches: Vec::new(),
                keys: Vec::new(),
                install: None,
                en_sitio: false,
                piloto: false,
                cache_max_bytes: EN_SITIO_CACHE_MAX_BYTES,
            });
        }
        Ok(Self {
            dependencies: if piloto { dependencies } else { Vec::new() },
            caches,
            keys,
            install: if piloto { install } else { None },
            en_sitio,
            piloto,
            cache_max_bytes: EN_SITIO_CACHE_MAX_BYTES,
        })
    }

    fn is_empty(&self) -> bool {
        self.dependencies.is_empty() && self.caches.is_empty() && self.keys.is_empty()
    }

    /// True when `tree` must install: `instalar` is declared and some `clave`
    /// file of the tree is missing in the project or differs from it.
    pub fn needs_install(&self, project: &Path, tree: &Path) -> bool {
        self.install.is_some()
            && (self
                .keys
                .iter()
                .any(|k| clave_bytes(&tree.join(k)) != clave_bytes(&project.join(k)))
                || self
                    .dependencies
                    .iter()
                    .any(|r| !tree.join(r).is_dir() || tree.join(r).is_symlink()))
    }
}

/// A `clave` file as the key sees it: line endings normalized, so the same
/// lockfile checked out with CRLF (autocrlf on Windows) and written with LF
/// (an editor, a hand fixture) is still the same key.
fn clave_bytes(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    Some(normalize_line_endings(&String::from_utf8_lossy(&bytes)).into_bytes())
}

fn normalize_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Whether `text` spells an absolute path in either family: `/...` or
/// `\...` rooted, a drive path (`C:\...` / `C:/...`), or a UNC path. A
/// drive-relative `C:foo` is not absolute. String-based on purpose:
/// dep-info text follows the platform that wrote it, and this decision
/// must read Windows text the same on every agent machine.
fn is_absolute_path_text(text: &str) -> bool {
    if text.starts_with('/') || text.starts_with('\\') {
        return true;
    }
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'/' || bytes[2] == b'\\')
}

fn is_windows_path_text(text: &str) -> bool {
    text.starts_with("\\\\")
        || (text.len() >= 2
            && text.as_bytes()[0].is_ascii_alphabetic()
            && text.as_bytes()[1] == b':')
}

/// One spelling for comparing path text: `/` separators, no verbatim
/// prefix, no trailing slash, and lowercased when the text is a Windows
/// path (that family compares case-insensitively).
fn normalized_path_text(text: &str) -> String {
    let mut windows = is_windows_path_text(text);
    let mut normalized = text.replace('\\', "/");
    if let Some(rest) = normalized.strip_prefix("//?/UNC/") {
        normalized = format!("//{rest}");
    } else if let Some(rest) = normalized.strip_prefix("//?/") {
        normalized = rest.to_string();
    } else if let Some(rest) = normalized.strip_prefix("//./") {
        normalized = rest.to_string();
    }
    if is_windows_path_text(&normalized) {
        windows = true;
    }
    while normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    if windows {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

/// Whether the path text `text` is `root` or below it, segment by segment.
fn path_text_under(text: &str, root: &str) -> bool {
    if root.is_empty() {
        return false;
    }
    let input = normalized_path_text(text);
    let root = normalized_path_text(root);
    if root.is_empty() {
        return false;
    }
    input == root
        || input.starts_with(&format!("{root}/"))
        || (root == "/" && input.starts_with('/'))
}

/// Relative path inside the tree: not empty, not absolute, no `..`.
#[must_use]
pub fn relative(path: &str) -> bool {
    !path.is_empty() && !is_absolute_path_text(path) && !path.split(['/', '\\']).any(|p| p == "..")
}

/// Free-disk measurement and floor the gate guard reads.
///
/// The guard never measures the host by itself: the entry point (gate queue
/// or CLI) passes [`Disco::Maquina`]; tests pass [`Disco::Fija`], so no test
/// depends on the free space of the machine (GATE-DISCO-AISLADO). `Default`
/// is the injected form with no limit: a setup that does not say how to
/// measure never refuses for disk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Disco {
    /// The host volume where the build lands ([`donde_compila`]) and the
    /// machine floor: the one `relay_config::topes::disco_min_gb` the
    /// launcher and notice also read.
    Maquina,
    /// Injected free GB and floor (tests): no host read, no relief.
    Fija { libre_gb: f64, min_gb: f64 },
}

impl Disco {
    /// Free GB now on the volume of `donde`: measured on the host, or the
    /// injected value.
    #[must_use]
    pub fn libre_gb(self, donde: &Path) -> f64 {
        match self {
            Self::Maquina => relay_core::fs::free_gb(donde),
            Self::Fija { libre_gb, .. } => libre_gb,
        }
    }

    /// Floor in GB: the machine's single floor, or the injected one.
    #[must_use]
    pub fn min_gb(self) -> f64 {
        match self {
            Self::Maquina => relay_config::topes::disco_min_gb(),
            Self::Fija { min_gb, .. } => min_gb,
        }
    }

    /// Whether the tree may start compiling.
    #[must_use]
    pub fn alcanza(self, donde: &Path) -> bool {
        self.libre_gb(donde) >= self.min_gb()
    }

    /// Whether the low-disk relief applies: trimming the installed skill
    /// target is a host action, never a test side effect.
    #[must_use]
    pub fn es_maquina(self) -> bool {
        matches!(self, Self::Maquina)
    }
}

impl Default for Disco {
    /// No host read: an unset measurement never blocks.
    fn default() -> Self {
        Self::Fija {
            libre_gb: f64::INFINITY,
            min_gb: 0.0,
        }
    }
}

/// One run in a clean tree.
#[derive(Debug, Clone, Default)]
pub struct Setup {
    pub project: PathBuf,
    pub gestion: PathBuf,
    /// Checkout scripts missing from the tree come from (ADAPTER-DESDE-SKILL).
    pub tool: PathBuf,
    pub tip: String,
    pub phases: Vec<String>,
    pub junit: Vec<String>,
    /// `fallos_conocidos` file inside the tree, if declared.
    pub known_failures: Option<String>,
    pub extra: BTreeMap<String, String>,
    pub state: State,
    pub timeout_s: f64,
    pub test_max_s: f64,
    pub failures_max: f64,
    /// Delete the declared JUnit files before running: a report committed in
    /// the tree must never stand for this run (the red run reads only its own).
    pub clean_junit: bool,
    /// Free-disk measurement and floor of the guard (see [`Disco`]).
    pub disco: Disco,
}

/// What a run in a tree leaves: the phases, the merged JUnit and the
/// per-test detail of every case the JUnit files carried.
#[derive(Debug, Clone, Default)]
pub struct Ran {
    pub run: PhasesRun,
    pub summary: Option<Summary>,
    pub detail: Vec<crate::junit::TestDetail>,
    pub no_data: Option<String>,
    pub warnings: Vec<String>,
    /// The tree started seeded: `clone_state` copied at least one declared
    /// dependency or store cache into it (GATE-TARGET-SEMBRADO), or — in a
    /// fixed `en_sitio` slot — a non-empty cache was preserved there
    /// (GATE-TARGET-EN-SITIO). The gate row records it as `sembrado` so
    /// a seeding pilot can be measured.
    pub seeded: bool,
}

fn io(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    }
}

fn git_ok(dir: &Path, args: &[&str]) -> Option<String> {
    let out = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether the forge still sees PR `pr` open, through the core forge
/// seam ([`GitHub::pr_view`]: `gh pr view N --json state,mergeCommit` in
/// `relay-git`), never a per-project `gh` (GATE-CANCELA-MERGEADA).
/// `Some(false)` only when the forge says `MERGED` or `CLOSED`; a read
/// failure or an odd shape is doubt (`None`) and the run goes on.
#[must_use]
pub fn pr_abierta(project: &Path, pr: u64) -> Option<bool> {
    let repo = project.to_str()?;
    let crudo = relay_git::GhCli.pr_view(repo, pr).ok()?;
    let vista: Value = serde_json::from_str(&crudo).ok()?;
    match vista.get("state")?.as_str()? {
        "OPEN" => Some(true),
        "MERGED" | "CLOSED" => Some(false),
        _ => None,
    }
}

/// The cutoff detail when PR `pr` (if any) is no longer open, naming it.
pub(crate) fn corte_pr(project: &Path, pr: Option<u64>) -> Option<String> {
    let pr = pr?;
    (pr_abierta(project, pr) == Some(false)).then(|| motivo_pr_mergeada(pr))
}

/// Seal of a dependency: newest mtime of the directory and its direct children.
#[must_use]
pub fn seal(origin: &Path) -> i128 {
    let stamp = |m: std::fs::Metadata| {
        m.modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(-1, |d| d.as_nanos() as i128)
    };
    let Ok(meta) = std::fs::metadata(origin) else {
        return -1;
    };
    let Ok(children) = std::fs::read_dir(origin) else {
        return -1;
    };
    children
        .flatten()
        .filter_map(|c| std::fs::symlink_metadata(c.path()).ok())
        .map(stamp)
        .fold(stamp(meta), i128::max)
}

/// Warm slots root, under the project's (new) worktrees root: a warm
/// slot is a regenerable cache, so it is born in the new folder and
/// the legacy slots are simply left cold.
#[must_use]
pub fn warm_root(project: &Path) -> PathBuf {
    relay_core::fs::worktrees_root(project).join(".gate-tibio")
}

/// A warm slot held for reading (TARGET-CLONADO): the slot lock stays
/// ours until drop, so the gate fails over to another slot (or a temp
/// tree) instead of rewriting the seed mid-clone. The slot is read, never
/// written: devs build in their own worktrees.
pub struct SeedSlot {
    /// The slot directory: a main tree the gate already compiled.
    pub path: PathBuf,
    _lock: std::fs::File,
}

/// First warm slot directory, locked without blocking: `None` when every
/// slot is busy or the project keeps none (no `[estado]` dependencies).
/// The caller holds the guard while cloning; dropping it frees the slot.
#[must_use]
pub fn locked_seed_slot(project: &Path) -> Option<SeedSlot> {
    let base = warm_root(project);
    for i in 0..SLOTS {
        let Ok(lock) = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(base.join(format!("{i}.lock")))
        else {
            continue;
        };
        if relay_core::fs::try_acquire(&lock).is_err() {
            continue;
        }
        let path = base.join(i.to_string());
        if !path.is_dir() {
            continue;
        }
        return Some(SeedSlot { path, _lock: lock });
    }
    None
}

fn common_dir(dir: &Path) -> Option<PathBuf> {
    git_ok(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .map(|p| relay_core::fs::canonical(Path::new(&p)).unwrap_or_else(|_| PathBuf::from(p)))
}

/// Fingerprint of the `clave` files of `tree` at its current checkout:
/// `None` when any of them cannot be read, so the caller cannot check
/// whether the kept caches still belong to this key.
fn huella_clave(tree: &Path, keys: &[String]) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut content = String::new();
    for name in keys {
        let bytes = clave_bytes(&tree.join(name))?;
        content.push_str(name);
        content.push_str(&String::from_utf8_lossy(&bytes));
    }
    Some(
        Sha256::digest(content.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

/// Remember the current `clave` fingerprint of `tree` for the next run
/// of this slot, or forget it when the fingerprint cannot be checked.
/// `en_sitio` is the effective flag for this run (`en_sitio && gate`):
/// a run that does not use `en_sitio` forgets any previous record, so a
/// later `en_sitio` run cannot read it as current.
fn registrar_huella(tree: &Path, state: &State, record: Option<&Path>, en_sitio: bool) {
    let Some(record) = record else {
        return;
    };
    if !en_sitio {
        let _ = std::fs::remove_file(record);
        return;
    }
    match huella_clave(tree, &state.keys) {
        Some(huella) => {
            let _ = std::fs::write(record, huella);
        }
        None => {
            let _ = std::fs::remove_file(record);
        }
    }
}

/// Bytes the declared caches of `tree` occupy, files counted directly
/// and directories by [`tree_bytes`].
fn caches_bytes(tree: &Path, caches: &[String]) -> u64 {
    caches
        .iter()
        .map(|c| {
            let path = tree.join(c);
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_dir() && !meta.file_type().is_symlink() => {
                    tree_bytes(&path)
                }
                Ok(meta) => meta.len(),
                Err(_) => 0,
            }
        })
        .sum()
}

/// Empty the declared caches of `tree` (file or directory each).
fn vaciar_caches(tree: &Path, caches: &[String]) {
    for c in caches {
        let _ = remove_any(&tree.join(c));
    }
}

/// Whether the `en_sitio` caches of a registered slot survive this
/// cleaning: only with `en_sitio` on, a `clave` fingerprint that can be
/// checked and matches the previous run of this slot, and a size at or
/// under the ceiling. Anything else empties them, and the current
/// fingerprint is recorded for the next run either way. `en_sitio` is
/// the effective flag for this run (`en_sitio && gate`): when it is off
/// the record is deleted, so a cache repopulated outside `en_sitio`
/// (cloned/published as today) is never later read as a kept cache of
/// this slot's recorded clave.
fn conservar_caches(tree: &Path, state: &State, record: Option<&Path>, en_sitio: bool) -> bool {
    if !en_sitio {
        if let Some(record) = record {
            let _ = std::fs::remove_file(record);
        }
        return false;
    }
    if state.caches.is_empty() {
        return false;
    }
    let Some(current) = huella_clave(tree, &state.keys) else {
        vaciar_caches(tree, &state.caches);
        if let Some(record) = record {
            let _ = std::fs::remove_file(record);
        }
        return false;
    };
    let previous = record
        .and_then(|r| std::fs::read_to_string(r).ok())
        .map(|t| t.trim().to_string());
    let keep = previous.as_deref() == Some(current.as_str())
        && caches_bytes(tree, &state.caches) <= state.cache_max_bytes;
    if !keep {
        vaciar_caches(tree, &state.caches);
    }
    if let Some(record) = record {
        let _ = std::fs::write(record, &current);
    }
    keep
}

/// Leave `wt` clean at `tip`; keep only the dependencies whose seal held
/// and, with `en_sitio`, the caches [`conservar_caches`] lets through.
fn prepare(
    project: &Path,
    wt: &Path,
    tip: &str,
    state: &State,
    seals: &mut BTreeMap<String, i128>,
    clave_record: Option<&Path>,
    gate: bool,
) -> bool {
    // A non-gate run never uses `en_sitio`, even when the key is on: it
    // behaves as if the key were off (clone/publish as today, and the
    // clave record is forgotten).
    let en_sitio = state.en_sitio && gate;
    let registered =
        wt.is_dir() && common_dir(wt).is_some() && common_dir(wt) == common_dir(project);
    if !registered {
        let _ = std::fs::remove_dir_all(wt);
        let _ = git_ok(project, &["worktree", "prune"]);
        seals.clear();
        let path = wt.display().to_string();
        let added = git_ok(project, &["worktree", "add", "--detach", &path, tip]).is_some();
        if added {
            registrar_huella(wt, state, clave_record, en_sitio);
        }
        return added;
    }
    if git_ok(wt, &["checkout", "-q", "--detach", "-f", tip]).is_none() {
        return false;
    }
    seals.retain(|r, s| state.dependencies.contains(r) && *s == seal(&project.join(r)));
    let keep_caches = conservar_caches(wt, state, clave_record, en_sitio);
    // NOTE (TARGET-SIN-RUTAS-AJENAS): the slot worktree keeps one stable
    // path across runs, so a kept `target/` never goes foreign — no sanitize
    // here. Only a `target/` copied to another path needs
    // `sanitize_recycled_target` (TARGET-CLONADO).
    let mut kept_paths: Vec<&str> = seals.keys().map(String::as_str).collect();
    if keep_caches {
        kept_paths.extend(state.caches.iter().map(String::as_str));
    }
    let mut args = vec!["clean".to_string(), "-ffdxq".to_string()];
    for r in &kept_paths {
        args.push("-e".to_string());
        args.push(format!("/{}", r.trim_matches('/')));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // Everything else must be clean; a kept path is not dirt, ignored or not.
    git_ok(wt, &args).is_some()
        && git_ok(wt, &["status", "--porcelain"]).is_some_and(|s| {
            s.lines().all(|line| {
                let path = line.get(3..).unwrap_or(line).trim().trim_matches('"');
                kept_paths.iter().any(|k| {
                    let k = k.trim_matches('/');
                    path == k
                        || path
                            .strip_prefix(k)
                            .is_some_and(|rest| rest.starts_with('/'))
                })
            })
        })
}

/// A warm slot: the locked file keeps it ours until dropped.
struct Warm {
    path: PathBuf,
    seals: PathBuf,
    _lock: std::fs::File,
}

/// Take the slot lock, spinning briefly on a transient holder before
/// failing over to the next slot: a just-released lock can still read busy
/// for a few ms under parallel load, and failing over would needlessly move
/// the run to another tree. A slot held for real (bien ocupado) still fails
/// over after ~60 ms.
fn lock_with_retries(lock: &std::fs::File) -> bool {
    for _ in 0..4 {
        if lock.try_lock().is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// Take a free warm slot clean at `tip`, or `None` (no deps, no slot, git failed).
/// With no dependencies, only a gate run (`gate`) with `en_sitio` on
/// takes a slot; a busy or absent slot leaves `None` and the caller
/// uses its temporary tree, as today.
fn take_warm(project: &Path, tip: &str, state: &State, gate: bool) -> Option<Warm> {
    if state.dependencies.is_empty() && !(state.en_sitio && gate) {
        return None;
    }
    let base = warm_root(project);
    std::fs::create_dir_all(&base).ok()?;
    for i in 0..SLOTS {
        let Ok(lock) = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(base.join(format!("{i}.lock")))
        else {
            continue;
        };
        if !lock_with_retries(&lock) {
            continue;
        }
        let wt = base.join(i.to_string());
        let seals_path = base.join(format!("{i}.sellos.json"));
        let clave_path = base.join(format!("{i}.clave-en-sitio.txt"));
        let mut seals: BTreeMap<String, i128> = std::fs::read_to_string(&seals_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if !prepare(
            project,
            &wt,
            tip,
            state,
            &mut seals,
            Some(&clave_path),
            gate,
        ) {
            let _ = std::fs::remove_file(&seals_path);
            let _ = std::fs::remove_file(&clave_path);
            return None;
        }
        // Sealed before copying: a source that changes mid-run is copied again next time.
        for r in &state.dependencies {
            seals.insert(r.clone(), seal(&project.join(r)));
        }
        let _ = std::fs::write(
            &seals_path,
            serde_json::to_string(&seals).unwrap_or_default(),
        );
        return Some(Warm {
            path: wt,
            seals: seals_path,
            _lock: lock,
        });
    }
    None
}

/// Before the phases of a fixed `en_sitio` run, drop what a previous
/// run left behind that is not compilation: the `tmp` and `nextest`
/// folders inside each kept cache, and the declared JUnit files.
fn limpiar_restos_previos(tree: &Path, caches: &[String], junit: &[String]) {
    for c in caches {
        for resto in ["tmp", "nextest"] {
            let _ = remove_any(&tree.join(c).join(resto));
        }
    }
    for relative in junit {
        let _ = remove_any(&tree.join(relative));
    }
}

/// Cache store of the current key: `<common-dir>/agent-relay/estado/<sha256>`.
fn store(project: &Path, tree: &Path, keys: &[String]) -> Option<(PathBuf, PathBuf)> {
    use sha2::{Digest, Sha256};
    let root = common_dir(project)?.join("agent-relay").join("estado");
    let mut content = String::new();
    for name in keys {
        content.push_str(name);
        content.push_str(&normalize_line_endings(
            &std::fs::read_to_string(tree.join(name)).unwrap_or_default(),
        ));
    }
    let hex: String = Sha256::digest(content.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = root.join(hex);
    Some((root, dir))
}

/// Whether `unit` ran a build script: its `fingerprint/` carries the run
/// unit's marker (`run-build-script-*`). Only units cargo would trust need
/// sanitizing; a unit without fingerprints rebuilds on its own.
fn is_build_unit(unit: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(unit.join("fingerprint")) else {
        return false;
    };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        name.starts_with("run-build-script") || name.starts_with("run_custom_build_script")
    })
}

/// Removes `path` (file or dir), returning it on success for the caller's log.
fn remove_any(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let ok = if meta.file_type().is_dir() {
        std::fs::remove_dir_all(path).is_ok()
    } else {
        std::fs::remove_file(path).is_ok()
    };
    ok.then(|| path.to_path_buf())
}

/// Sanitize one `target/<profile>/build` of the current cargo layout
/// (`<pkg>/<unit>/fingerprint/`): for every package with a build-script run,
/// drop the run's `out/` and every fingerprint file of that package, so the
/// script re-runs and its dependents recompile. rlibs and script-less
/// packages stay warm.
fn sanitize_new_layout(build: &Path, removed: &mut Vec<PathBuf>) {
    let Ok(packages) = std::fs::read_dir(build) else {
        return;
    };
    for package in packages.flatten() {
        let package = package.path();
        if !package.is_dir() {
            continue;
        }
        let Ok(units) = std::fs::read_dir(&package) else {
            continue;
        };
        let units: Vec<PathBuf> = units
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        if !units.iter().any(|u| is_build_unit(u)) {
            continue;
        }
        for unit in &units {
            if is_build_unit(unit) {
                let out = unit.join("out");
                if out.exists() {
                    removed.extend(remove_any(&out));
                }
            }
            let fingerprints = unit.join("fingerprint");
            let Ok(files) = std::fs::read_dir(&fingerprints) else {
                continue;
            };
            for f in files.flatten() {
                if f.path().is_file() {
                    removed.extend(remove_any(&f.path()));
                }
            }
        }
    }
}

/// Current (`<pkg>/<unit>/fingerprint`) or legacy (flat `build/<pkg>-<hash>`
/// plus `<profile>/.fingerprint`) cargo layout under `build`.
fn is_new_layout(build: &Path) -> bool {
    let Ok(packages) = std::fs::read_dir(build) else {
        return false;
    };
    packages.flatten().any(|package| {
        std::fs::read_dir(package.path())
            .map(|units| {
                units
                    .flatten()
                    .any(|u| u.path().join("fingerprint").is_dir())
            })
            .unwrap_or(false)
    })
}

/// Legacy fallback: the whole `<profile>/build` goes (outputs and run
/// fingerprints together), plus the build-script fingerprint files under
/// `<profile>/.fingerprint`. Dependents rebuild from the surviving rlibs.
fn sanitize_legacy_layout(profile: &Path, build: &Path, removed: &mut Vec<PathBuf>) {
    if build.is_dir() {
        removed.extend(remove_any(build));
    }
    let Ok(units) = std::fs::read_dir(profile.join(".fingerprint")) else {
        return;
    };
    for unit in units.flatten() {
        let Ok(files) = std::fs::read_dir(unit.path()) else {
            continue;
        };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name.contains("build-script")
                || name.contains("build_script")
                || name.starts_with("run-")
                || name.starts_with("run_")
            {
                removed.extend(remove_any(&f.path()));
            }
        }
    }
}

/// Absolute input paths from one make-style dep-info file: one
/// `target: deps...` rule per (continuation-joined) line, `#` comments
/// skipped, `\ ` unescaped. Build-output dep-info carries several rules per
/// file (the `.d` file itself, the output, one empty rule per dep), so each
/// line is split at its own colon — never the whole file at the first one.
/// These are the files rustc read for that unit — sources and, via
/// `include!()`, build-script outputs under some `out/` dir.
fn dep_info_inputs(text: &str) -> Vec<PathBuf> {
    dep_info_tokens(text)
        .into_iter()
        .filter(|p| is_absolute_path_text(p))
        .map(PathBuf::from)
        .collect()
}

/// The deps side of one dep-info line: everything after the rule colon.
/// A drive colon (`C:`) belongs to the path, never to the rule, so the
/// first colon that is not a drive colon separates the rule.
fn dep_info_deps(line: &str) -> &str {
    // A drive colon belongs to the path, never to the rule: at index 1
    // (`C:\...`), or right after a verbatim/device prefix (`\\?\C:\...`,
    // `\\.\C:\...`, `//?/C:/...`, `//./C:/...`), whose drive letter sits
    // after the four-char prefix.
    let drive_colon = (|| {
        let bytes = line.as_bytes();
        let drive_at = |at: usize| {
            (bytes.get(at).is_some_and(|b| b.is_ascii_alphabetic())
                && bytes.get(at + 1) == Some(&b':'))
            .then_some(at + 1)
        };
        if let Some(at) = drive_at(0) {
            return Some(at);
        }
        for prefix in [r"\\?\", r"\\.\", "//?/", "//./"] {
            if line.starts_with(prefix) {
                return drive_at(prefix.len());
            }
        }
        None
    })();
    for (index, ch) in line.char_indices() {
        if ch != ':' {
            continue;
        }
        if Some(index) != drive_colon {
            return &line[index + 1..];
        }
    }
    ""
}

/// Every input token of one make-style dep-info text, absolute or
/// relative (a workspace unit's sources are recorded relative to its
/// tree root, a registry unit's absolute under the shared cargo home).
fn dep_info_tokens(text: &str) -> Vec<String> {
    const SPACE: char = '\u{0}';
    // Join `\`-newline continuations first; escaped spaces become placeholders.
    let mut joined = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            joined.push(c);
            continue;
        }
        match chars.peek() {
            Some('\n') => {
                chars.next();
                joined.push(' ');
            }
            Some('\r') => {
                chars.next();
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                joined.push(' ');
            }
            Some(' ') => {
                chars.next();
                joined.push(SPACE);
            }
            _ => joined.push(c),
        }
    }
    let mut inputs = Vec::new();
    for line in joined.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let deps = dep_info_deps(line);
        inputs.extend(deps.split_whitespace().map(|p| p.replace(SPACE, " ")));
    }
    inputs
}

/// Every absolute input cargo recorded under `profile` (`*.d` dep-info),
/// or `None` when the profile carries no dep-info at all. A `None` reads as
/// stale: with nothing recorded there is nothing proving the copy complete.
fn recorded_inputs(profile: &Path) -> Option<Vec<PathBuf>> {
    let mut stack = vec![profile.to_path_buf()];
    let mut found = false;
    let mut inputs = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "d") {
                found = true;
                let Ok(text) = std::fs::read_to_string(&path) else {
                    return None;
                };
                inputs.extend(dep_info_inputs(&text));
            }
        }
    }
    found.then_some(inputs)
}

/// True when `profile` is a complete copy: every recorded input still
/// exists, so every foreign absolute path still resolves and the next cargo
/// builds exactly what the warm tree would. A recycled `target/` from an
/// already-deleted gate fails here — that is the incident shape — and only
/// then does the profile need the wipe below. A torn copy from a live seed
/// passes the input check with a missing `out/`, so completeness also
/// requires every build-script unit to still own its output. And an input
/// recorded by another tree fails it even when that tree still exists
/// (incident #1050): aliveness is not belonging — cargo would trust the
/// other tree's unchanged mtimes and test its code, not this tree's.
fn profile_is_complete(profile: &Path) -> bool {
    let tree = tree_root(profile);
    recorded_inputs(profile).is_some_and(|inputs| {
        inputs
            .iter()
            .all(|p| p.exists() && !foreign_input(p, &tree))
    }) && build_outputs_whole(&profile.join("build"))
}

/// The tree a profile belongs to (`<tree>/target/<profile>`), canonicalized
/// when it exists: recorded dep-info paths are canonical (`/private/...`
/// on macOS), the tree path as handed in may not be.
fn tree_root(profile: &Path) -> PathBuf {
    let tree = profile.parent().and_then(Path::parent).unwrap_or(profile);
    relay_core::fs::canonical(tree).unwrap_or_else(|_| tree.to_path_buf())
}

/// Shared roots whose files are identical in every tree — keyed by the
/// lock, never by a tree: the cargo home (registry and git checkouts),
/// the rustup home, and the `/rustc/<commit>/` sysroot sources dep-info
/// may record. Anything else absolute recorded outside this tree was
/// recorded by another tree.
fn shared_input_text(text: &str) -> bool {
    let (cargo_home, rustup_home) = shared_roots();
    let cargo = cargo_home
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    let rustup = rustup_home
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    shared_input_text_with_roots(text, cargo.as_deref(), rustup.as_deref())
}

/// The shared roots resolved from the environment: the variable when set
/// and non-empty, else `casa()` plus its suffix, else `None`. A missing
/// root stays `None` — never an empty path, which prefixes every
/// absolute path and would mark foreign inputs shared (#1050).
fn shared_roots() -> (Option<PathBuf>, Option<PathBuf>) {
    let home = |var: &str, suffix: &str| -> Option<PathBuf> {
        std::env::var_os(var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| relay_core::entorno::casa().map(|h| h.join(suffix)))
    };
    (home("CARGO_HOME", ".cargo"), home("RUSTUP_HOME", ".rustup"))
}

/// Pure shared-root decision over roots already resolved: a missing (or
/// empty) root never counts as shared. Text-based, so a Windows path
/// (`C:\...`, `C:/...`) reads the same on every platform: on Windows a
/// `Path` built from `/otro` is rooted but not absolute, and a token that
/// never starts with `/` would never be classified at all.
fn shared_input_text_with_roots(
    text: &str,
    cargo_home: Option<&str>,
    rustup_home: Option<&str>,
) -> bool {
    let key = normalized_path_text(text);
    if key == "/rustc" || key.starts_with("/rustc/") {
        return true;
    }
    let under = |root: Option<&str>| root.is_some_and(|r| path_text_under(text, r));
    under(cargo_home) || under(rustup_home)
}

/// An absolute dep-info input that belongs to another tree: not under
/// this tree and not under a shared root (see [`shared_input_text`]).
fn foreign_input(input: &Path, tree: &Path) -> bool {
    let (cargo_home, rustup_home) = shared_roots();
    foreign_input_with_roots(input, tree, cargo_home.as_deref(), rustup_home.as_deref())
}

/// [`foreign_input`] over roots already resolved, so the decision is
/// testable without mutating the process environment.
fn foreign_input_with_roots(
    input: &Path,
    tree: &Path,
    cargo_home: Option<&Path>,
    rustup_home: Option<&Path>,
) -> bool {
    let text = input.to_string_lossy().into_owned();
    let tree = tree.to_string_lossy().into_owned();
    let cargo = cargo_home.map(|p| p.to_string_lossy().into_owned());
    let rustup = rustup_home.map(|p| p.to_string_lossy().into_owned());
    foreign_input_text_with_roots(&text, &tree, cargo.as_deref(), rustup.as_deref())
}

fn foreign_input_text_with_roots(
    text: &str,
    tree: &str,
    cargo_home: Option<&str>,
    rustup_home: Option<&str>,
) -> bool {
    is_absolute_path_text(text)
        && !path_text_under(text, tree)
        && !shared_input_text_with_roots(text, cargo_home, rustup_home)
}

/// Drop every compile unit that is not provably tree-independent
/// (incident #1050): dep-info and fingerprint files go, so the unit
/// rebuilds from this tree's sources instead of trusting foreign mtimes
/// and baked-in foreign paths (`CARGO_MANIFEST_DIR`). A unit survives
/// only when every recorded input is absolute under a shared root
/// (registry, git checkouts, sysroot — content keyed by the lock, the
/// same in every tree). Tree-local units record their sources relative
/// to their tree root (or absolute under whichever tree built them):
/// a recycled copy cannot tell this tree's content from the origin's
/// by mtimes alone — a fingerprint newer than this tree's checkout
/// (a plain copy, a publish landing between checkout and seeding)
/// would otherwise pass the origin's artifacts off as this tree's.
/// Both cargo layouts are covered: the current one keeps each unit's
/// dep-info under `build/<pkg>/<unit>/out/` with its fingerprints in
/// the sibling `fingerprint/` (and a copy at the profile root); the
/// legacy one keeps dep-info in `deps/` with fingerprints under
/// `.fingerprint/<pkg>-<hash>/`, matched by stem (minus a `lib`
/// prefix) or by a fingerprint JSON naming the `.d` file.
fn drop_recycled_units(profile: &Path, removed: &mut Vec<PathBuf>) {
    drop_recycled_build_units(profile, removed);
    drop_recycled_deps_units(profile, removed);
}

/// True when every token is absolute under a shared root (and there is
/// at least one): the only units a recycled copy may keep warm.
fn only_shared(tokens: &[String]) -> bool {
    !tokens.is_empty()
        && tokens
            .iter()
            .all(|t| is_absolute_path_text(t) && shared_input_text(t))
}

/// Current layout: one unit per `build/<pkg>/<unit>/` directory.
fn drop_recycled_build_units(profile: &Path, removed: &mut Vec<PathBuf>) {
    let Ok(packages) = std::fs::read_dir(profile.join("build")) else {
        return;
    };
    for package in packages.flatten() {
        let pkg = package.path();
        if !pkg.is_dir() {
            continue;
        }
        let pkg_name = package.file_name().to_string_lossy().into_owned();
        let Ok(units) = std::fs::read_dir(&pkg) else {
            continue;
        };
        for unit in units.flatten() {
            let unit = unit.path();
            if !unit.is_dir() {
                continue;
            }
            let mut tokens: Vec<String> = Vec::new();
            let mut dep_infos: Vec<PathBuf> = Vec::new();
            if let Ok(outs) = std::fs::read_dir(unit.join("out")) {
                for entry in outs.flatten() {
                    let path = entry.path();
                    if path.extension().is_some_and(|e| e == "d") {
                        if let Ok(text) = std::fs::read_to_string(&path) {
                            tokens.extend(dep_info_tokens(&text));
                            dep_infos.push(path);
                        }
                    }
                }
            }
            if dep_infos.is_empty() || only_shared(&tokens) {
                continue;
            }
            if let Ok(files) = std::fs::read_dir(unit.join("fingerprint")) {
                for f in files.flatten() {
                    removed.extend(remove_any(&f.path()));
                }
            }
            for path in dep_infos {
                removed.extend(remove_any(&path));
            }
            for top in [format!("{pkg_name}.d"), format!("lib{pkg_name}.d")] {
                let path = profile.join(top);
                if path.is_file() {
                    removed.extend(remove_any(&path));
                }
            }
        }
    }
}

/// Legacy layout: dep-info in `deps/`, fingerprints in `.fingerprint/`.
fn drop_recycled_deps_units(profile: &Path, removed: &mut Vec<PathBuf>) {
    let Ok(deps) = std::fs::read_dir(profile.join("deps")) else {
        return;
    };
    for dep in deps.flatten() {
        let path = dep.path();
        if !path.extension().is_some_and(|e| e == "d") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if only_shared(&dep_info_tokens(&text)) {
            continue;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        removed.extend(remove_any(&path));
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let bare = stem.strip_prefix("lib").unwrap_or(&stem).to_string();
        let Ok(units) = std::fs::read_dir(profile.join(".fingerprint")) else {
            continue;
        };
        for unit in units.flatten() {
            let uname = unit.file_name().to_string_lossy().into_owned();
            let referenced = std::fs::read_dir(unit.path()).is_ok_and(|files| {
                files.flatten().any(|f| {
                    f.path().extension().is_some_and(|e| e == "json")
                        && std::fs::read_to_string(f.path()).is_ok_and(|t| t.contains(&name))
                })
            });
            if uname == stem || uname == bare || referenced {
                if let Ok(files) = std::fs::read_dir(unit.path()) {
                    for f in files.flatten() {
                        removed.extend(remove_any(&f.path()));
                    }
                }
            }
        }
    }
}

/// True when no new-layout build-script unit lost its `out/`: a torn copy
/// from a live seed (TARGET-CLONADO) keeps fresh fingerprints with a
/// missing output — cargo trusts them and dies on the missing
/// `out/bindgen.rs`, exactly like the deleted-gate shape. A missing output
/// reads as stale even when every recorded input still exists. Only the
/// current layout is gated here; legacy layouts carry no per-unit `out/`.
fn build_outputs_whole(build: &Path) -> bool {
    if !is_new_layout(build) {
        return true;
    }
    let Ok(packages) = std::fs::read_dir(build) else {
        return true;
    };
    for package in packages.flatten() {
        let Ok(units) = std::fs::read_dir(package.path()) else {
            continue;
        };
        for unit in units.flatten() {
            let path = unit.path();
            if path.is_dir() && is_build_unit(&path) && !path.join("out").is_dir() {
                return false;
            }
        }
    }
    true
}

/// Drop the unsafe half of a `target/` recycled from another tree
/// (TARGET-SIN-RUTAS-AJENAS): build-script outputs embed the old tree's
/// absolute path, and cargo trusts a fresh fingerprint without re-running
/// the script — the next compile then dies with `couldn't find file ...
/// out/bindgen.rs` on an already-deleted gate.
///
/// Only incomplete profiles pay: when every recorded input still exists
/// in this tree (or a shared root) and every build-script unit kept its
/// `out/`, the copy builds exactly what the warm tree would, so it is
/// kept as is (a full wipe costs a build-script cascade — libsqlite3-sys
/// plus every reverse dep — measured at +85 % on a no-change rebuild).
/// Tree-local units are dropped either way (see `drop_recycled_units`);
/// only shared-root units stay warm. A torn
/// copy from a live seed
/// (TARGET-CLONADO) keeps resolvable inputs with a missing output, and reads
/// as stale the same way. Otherwise, for every package with a build-script
/// run, removes the run's `out/` and every fingerprint file of that package,
/// so the script re-runs and its
/// dependents recompile; rlibs and script-less packages stay warm. Warm
/// slots need no call: the slot worktree keeps one stable path, so its
/// outputs never go foreign. Any clone of a `target/` across paths
/// (TARGET-CLONADO) must call this on the copy.
///
/// Returns every removed path.
#[must_use]
pub fn sanitize_recycled_target(target: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(profiles) = std::fs::read_dir(target) else {
        return removed;
    };
    for profile in profiles.flatten() {
        let profile = profile.path();
        if !profile.is_dir() {
            continue;
        }
        if !profile_is_complete(&profile) {
            let build = profile.join("build");
            if is_new_layout(&build) {
                sanitize_new_layout(&build, &mut removed);
            } else {
                sanitize_legacy_layout(&profile, &build, &mut removed);
            }
        }
        // Even a complete copy drops its tree-local units: this function
        // only runs on targets recycled from another path, and only
        // shared-root units provably belong to every tree (#1050).
        drop_recycled_units(&profile, &mut removed);
    }
    removed
}

/// Copies a tree through the one clone primitive: copy-on-write where the
/// platform has it, a plain copy on Windows (never a bare `cp`).
fn copy_tree(from: &Path, to: &Path) -> bool {
    matches!(
        relay_core::fs::clone_dir_cow(from, to),
        Ok(relay_core::fs::CowClone::Cloned)
    )
}

/// Seed `tree` with the project's `[estado]`: dependencies cloned, caches
/// from the store of the current key. Only git-ignored paths are touched.
///
/// Never a link into the project: a linked dependency made the tree's
/// install write into the project's own checkout (costos, 2026-12-14: a
/// `node_modules/node_modules` self-link in the checkout broke every gate
/// build). A failed clone leaves the path absent, and
/// [`State::needs_install`] then installs it; a link left by an older
/// version is removed and recloned.
///
/// Returns whether anything was copied in: the tree started seeded
/// (GATE-TARGET-SEMBRADO), which the gate row records to measure pilots.
pub fn clone_state(project: &Path, tree: &Path, state: &State) -> bool {
    if state.is_empty() || !state.piloto {
        return false;
    }
    let cached = store(project, tree, &state.keys).map(|(_, dir)| dir);
    let mut sources: Vec<(PathBuf, &String)> = state
        .dependencies
        .iter()
        .map(|r| (project.join(r), r))
        .collect();
    if let Some(dir) = &cached {
        sources.extend(state.caches.iter().map(|r| (dir.join(r), r)));
    }
    let mut copied_target = false;
    let mut copied = false;
    for (origin, relative) in sources {
        let target = tree.join(relative);
        if target.is_symlink() {
            let _ = std::fs::remove_file(&target);
        }
        if !origin.exists() || target.exists() {
            continue;
        }
        if !is_ignored(tree, relative) {
            continue;
        }
        if !copy_tree(&origin, &target) {
            let _ = std::fs::remove_dir_all(&target);
            continue;
        }
        copied = true;
        copied_target = copied_target || relative == "target" || relative.starts_with("target/");
    }
    // A copied `target/` was built at another path (TARGET-SIN-RUTAS-AJENAS):
    // its build-script outputs point at the old tree. Sanitize the copy so
    // the next cargo re-runs the scripts instead of trusting foreign paths.
    // A pre-existing `target/` is never touched here: at its own stable path
    // (warm slot) its outputs are still valid.
    if copied_target {
        let _ = sanitize_recycled_target(&tree.join("target"));
    }
    copied
}

/// Whether `relative` is git-ignored in `tree`: seeding only ever touches
/// ignored paths.
fn is_ignored(tree: &Path, relative: &str) -> bool {
    relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(tree)
        .args(["check-ignore", "-q", &format!("{relative}/")])
        .status()
        .is_ok_and(|s| s.success())
}

/// Deposit root of a project's reusable dependency folders: beside the
/// warm gate slots ([`warm_root`]), on the same volume as the worktrees,
/// so handing a folder over is a `rename`, never a copy across volumes.
#[must_use]
pub fn deposit_root(project: &Path) -> PathBuf {
    relay_core::fs::worktrees_root(project).join(".deps-pool")
}

fn deposit_entries(root: &Path) -> PathBuf {
    root.join("entries")
}

fn deposit_seeds(root: &Path) -> PathBuf {
    root.join("seeds")
}

/// One entry of a dependency folder's fingerprint: path relative to the
/// folder root (`""` for the root itself), kind (`dir`/`file`/`link`/
/// `other`), size, mtime in epoch nanoseconds (-1 when unreadable) and the
/// destination when it is a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PrintEntry {
    path: String,
    kind: String,
    size: u64,
    mtime_nanos: i128,
    link: Option<String>,
}

/// What the deposit remembers about one held dependency folder: its path
/// relative to the tree, the key it was seeded under, the seal of its
/// origin folder and the fingerprint taken when it was seeded.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DepositItem {
    relative: String,
    key: String,
    seal: i128,
    fingerprint: Vec<PrintEntry>,
}

/// What seeding one tree deposited or copied: the tree it belongs to (the
/// spelling whose existence the stale-seed prune checks), the `clave`
/// files the key was computed from and one item per dependency placed.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SeedRecord {
    tree: String,
    keys: Vec<String>,
    items: Vec<DepositItem>,
}

/// The current key of `tree`: the store directory name for its `clave`
/// contents ([`store`]), `None` when the store cannot be resolved.
fn key_hex(project: &Path, tree: &Path, keys: &[String]) -> Option<String> {
    store(project, tree, keys)?
        .1
        .file_name()?
        .to_str()
        .map(str::to_string)
}

/// Tag of a tree path for its seed record: sha256 of the canonical
/// spelling (the raw spelling when it does not resolve).
fn tree_tag(tree: &Path) -> String {
    use sha2::{Digest, Sha256};
    let spelling = relay_core::fs::canonical(tree).unwrap_or_else(|_| tree.to_path_buf());
    Sha256::digest(spelling.to_string_lossy().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn seed_file(root: &Path, tree: &Path) -> PathBuf {
    deposit_seeds(root).join(format!("{}.json", tree_tag(tree)))
}

fn read_seed(root: &Path, tree: &Path) -> Option<SeedRecord> {
    serde_json::from_str(&std::fs::read_to_string(seed_file(root, tree)).ok()?).ok()
}

/// Fingerprint of the folder at `root`: every entry below it (links are
/// leaves, never followed). `None` on any unreadable entry.
fn fingerprint(root: &Path) -> Option<Vec<PrintEntry>> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((path, rel)) = stack.pop() {
        let meta = std::fs::symlink_metadata(&path).ok()?;
        let ft = meta.file_type();
        let kind = if ft.is_symlink() {
            "link"
        } else if ft.is_dir() {
            "dir"
        } else if ft.is_file() {
            "file"
        } else {
            "other"
        };
        let link = (kind == "link")
            .then(|| std::fs::read_link(&path).ok())
            .flatten()
            .map(|t| t.to_string_lossy().into_owned());
        out.push(PrintEntry {
            path: rel.clone(),
            kind: kind.to_string(),
            size: meta.len(),
            mtime_nanos: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(-1, |d| d.as_nanos() as i128),
            link,
        });
        if kind == "dir" {
            let mut children: Vec<PathBuf> = std::fs::read_dir(&path)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .collect();
            children.sort();
            for child in children.into_iter().rev() {
                let name = child.file_name()?.to_string_lossy().into_owned();
                let child_rel = if rel.is_empty() {
                    name
                } else {
                    format!("{rel}/{name}")
                };
                stack.push((child, child_rel));
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Some(out)
}

fn depth(path: &str) -> usize {
    path.split('/').filter(|p| !p.is_empty()).count()
}

/// Whether one saved entry still matches its current counterpart.
/// Directory sizes are not compared (filesystems grow them on entry
/// churn that a removal does not shrink back); directory mtimes are
/// compared only when `dir_mtime` holds, i.e. after a return restored
/// them.
fn print_entry_matches(saved: &PrintEntry, current: &PrintEntry, dir_mtime: bool) -> bool {
    current.kind == saved.kind
        && if saved.kind == "dir" {
            !dir_mtime || current.mtime_nanos == saved.mtime_nanos
        } else {
            current.size == saved.size
                && current.mtime_nanos == saved.mtime_nanos
                && current.link == saved.link
        }
}

/// Whether `current` still matches `saved` entry by entry.
fn fingerprint_matches(saved: &[PrintEntry], current: &[PrintEntry], dir_mtime: bool) -> bool {
    if saved.len() != current.len() {
        return false;
    }
    let by_path: BTreeMap<&str, &PrintEntry> =
        current.iter().map(|e| (e.path.as_str(), e)).collect();
    saved.iter().all(|s| {
        by_path
            .get(s.path.as_str())
            .is_some_and(|c| print_entry_matches(s, c, dir_mtime))
    })
}

/// Whether the payload of a deposit entry is a real folder (never a
/// link into a checkout or another worktree).
fn payload_is_held(payload: &Path) -> bool {
    std::fs::symlink_metadata(payload).is_ok_and(|m| !m.file_type().is_symlink())
}

fn read_entry_meta(entry: &Path) -> Option<DepositItem> {
    serde_json::from_str(&std::fs::read_to_string(entry.join("meta.json")).ok()?).ok()
}

/// The deposit lock, held by the returned file: taking and returning
/// folders are serialized across processes, so two launches never rename
/// the same held folder into two trees.
fn deposit_lock(root: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(root).ok()?;
    let file = relay_core::fs::open_lock(&root.join(".lock")).ok()?;
    relay_core::fs::acquire(&file).ok()?;
    Some(file)
}

/// Drop every held entry that no longer answers to the current key or to
/// the current seal of its origin, every unreadable entry, the oldest
/// past `max_entries`, and seed records whose tree is gone. The caller
/// holds the deposit lock.
fn prune_deposit(project: &Path, root: &Path, current_key: &str, max_entries: usize) {
    let mut kept: Vec<(PathBuf, SystemTime)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(deposit_entries(root)) {
        for entry in rd.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let fresh = read_entry_meta(&dir).is_some_and(|m| {
                m.key == current_key
                    && m.seal == seal(&project.join(&m.relative))
                    && payload_is_held(&dir.join("payload"))
            });
            if fresh {
                let stamp = std::fs::metadata(&dir)
                    .and_then(|m| m.modified())
                    .unwrap_or(UNIX_EPOCH);
                kept.push((dir, stamp));
            } else {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }
    kept.sort_by_key(|(_, stamp)| *stamp);
    while kept.len() > max_entries {
        let (oldest, _) = kept.remove(0);
        let _ = std::fs::remove_dir_all(oldest);
    }
    if let Ok(rd) = std::fs::read_dir(deposit_seeds(root)) {
        for entry in rd.flatten() {
            let path = entry.path();
            let stale = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| v.get("tree").and_then(Value::as_str).map(str::to_string))
                .is_none_or(|tree| !Path::new(&tree).exists());
            if stale {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// A fresh entry directory in the deposit, created exclusively so no two
/// returns ever share one.
fn new_entry_dir(root: &Path) -> Option<PathBuf> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let _ = std::fs::create_dir_all(deposit_entries(root));
    for _ in 0..16 {
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = deposit_entries(root).join(format!("{}-{nanos}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Some(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Take a held folder for `relative` whose key and seal match, renaming
/// it into the tree (the caller holds no lock; this takes it). `None`
/// when nothing matches or the rename fails: the caller copies instead.
fn take_from_deposit(
    project: &Path,
    tree: &Path,
    relative: &str,
    key: &str,
    origin_seal: i128,
    max_entries: usize,
) -> Option<DepositItem> {
    let root = deposit_root(project);
    let _lock = deposit_lock(&root)?;
    prune_deposit(project, &root, key, max_entries);
    let rd = std::fs::read_dir(deposit_entries(&root)).ok()?;
    for entry in rd.flatten() {
        let dir = entry.path();
        let Some(meta) = read_entry_meta(&dir) else {
            continue;
        };
        if meta.relative != relative || meta.key != key || meta.seal != origin_seal {
            continue;
        }
        let payload = dir.join("payload");
        if !payload_is_held(&payload) {
            continue;
        }
        let dest = tree.join(relative);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        std::fs::rename(&payload, &dest).ok()?;
        let _ = std::fs::remove_dir_all(&dir);
        return Some(meta);
    }
    None
}

/// Seed a dev worktree: caches exactly as [`clone_state`], dependencies
/// through the deposit — a held folder with the same key and seal is
/// renamed in, anything else is cloned as today and its fingerprint
/// recorded so the retire can hand it back. Every deposit failure falls
/// back to the plain clone; this never fails the launch.
pub fn seed_worktree(project: &Path, tree: &Path, state: &State, max_entries: usize) -> bool {
    if state.dependencies.is_empty() {
        return clone_state(project, tree, state);
    }
    let key = key_hex(project, tree, &state.keys);
    let mut placed: Vec<DepositItem> = Vec::new();
    let mut saw_target = false;
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for relative in &state.dependencies {
        if !seen.insert(relative.as_str()) {
            continue;
        }
        let origin = project.join(relative);
        let dest = tree.join(relative);
        if dest.is_symlink() {
            let _ = std::fs::remove_file(&dest);
        }
        if dest.exists() || std::fs::symlink_metadata(&origin).is_err() {
            continue;
        }
        if !is_ignored(tree, relative) {
            continue;
        }
        let origin_seal = seal(&origin);
        let mut item = key
            .as_ref()
            .and_then(|k| take_from_deposit(project, tree, relative, k, origin_seal, max_entries));
        if item.is_none() {
            if !copy_tree(&origin, &dest) {
                let _ = std::fs::remove_dir_all(&dest);
                continue;
            }
            item = key.as_ref().and_then(|k| {
                fingerprint(&dest).map(|fp| DepositItem {
                    relative: relative.clone(),
                    key: k.clone(),
                    seal: origin_seal,
                    fingerprint: fp,
                })
            });
        }
        if let Some(item) = item {
            saw_target = saw_target || relative == "target" || relative.starts_with("target/");
            placed.push(item);
        }
    }
    if saw_target {
        let _ = sanitize_recycled_target(&tree.join("target"));
    }
    let seeded = !placed.is_empty();
    if seeded {
        let root = deposit_root(project);
        let record = SeedRecord {
            tree: relay_core::fs::canonical(tree)
                .unwrap_or_else(|_| tree.to_path_buf())
                .to_string_lossy()
                .into_owned(),
            keys: state.keys.clone(),
            items: placed,
        };
        if let Ok(text) = serde_json::to_string(&record) {
            let _ = relay_core::fs::write_atomic(&seed_file(&root, tree), text);
        }
    }
    let caches_only = State {
        dependencies: Vec::new(),
        caches: state.caches.clone(),
        keys: state.keys.clone(),
        install: state.install.clone(),
        en_sitio: state.en_sitio,
        piloto: state.piloto,
        cache_max_bytes: state.cache_max_bytes,
    };
    let caches_seeded = clone_state(project, tree, &caches_only);
    seeded || caches_seeded
}

/// Make the folder at `dest` ready to hand back: entries the fingerprint
/// never had are deleted and directory mtimes restored, so only a folder
/// whose originals all still match can return. `false` leaves it in the
/// tree to be deleted with the worktree, as today.
fn clean_for_return(dest: &Path, item: &DepositItem) -> bool {
    let held = std::fs::symlink_metadata(dest).is_ok_and(|m| !m.file_type().is_symlink());
    if !held {
        return false;
    }
    let Some(current) = fingerprint(dest) else {
        return false;
    };
    let saved_paths: BTreeSet<&str> = item.fingerprint.iter().map(|e| e.path.as_str()).collect();
    let current_by_path: BTreeMap<&str, &PrintEntry> =
        current.iter().map(|e| (e.path.as_str(), e)).collect();
    // Every original must still be there untouched (directory mtimes may
    // have churned from additions alone; they are restored below).
    let intact = item.fingerprint.iter().all(|s| {
        current_by_path
            .get(s.path.as_str())
            .is_some_and(|c| print_entry_matches(s, c, false))
    });
    if !intact {
        return false;
    }
    let mut added: Vec<&PrintEntry> = current
        .iter()
        .filter(|c| !saved_paths.contains(c.path.as_str()))
        .collect();
    added.sort_by(|a, b| {
        depth(&b.path)
            .cmp(&depth(&a.path))
            .then_with(|| b.path.cmp(&a.path))
    });
    for entry in added {
        let path = dest.join(&entry.path);
        let removed = std::fs::symlink_metadata(&path).is_ok_and(|m| {
            if m.is_dir() && !m.file_type().is_symlink() {
                std::fs::remove_dir_all(&path).is_ok()
            } else {
                std::fs::remove_file(&path).is_ok()
            }
        });
        if !removed && std::fs::symlink_metadata(&path).is_ok() {
            return false;
        }
    }
    let mut dirs: Vec<&PrintEntry> = item
        .fingerprint
        .iter()
        .filter(|e| e.kind == "dir")
        .collect();
    dirs.sort_by_key(|a| std::cmp::Reverse(depth(&a.path)));
    for dir in dirs {
        if dir.mtime_nanos >= 0 {
            let when = UNIX_EPOCH + Duration::from_nanos(dir.mtime_nanos as u64);
            let _ = relay_core::fs::fijar_mtime(&dest.join(&dir.path), when);
        }
    }
    fingerprint(dest).is_some_and(|after| fingerprint_matches(&item.fingerprint, &after, true))
}

/// Hand a retiring worktree's seeded dependency folders back to the
/// deposit, before the worktree itself is removed: folders whose files
/// moved or vanished, or whose tree key is no longer the seeded one,
/// stay and are deleted with the worktree. Best-effort end to end: any
/// failure just loses the reuse, never the retire.
pub fn return_worktree_dependencies(project: &Path, tree: &Path, max_entries: usize) {
    let root = deposit_root(project);
    let Some(record) = read_seed(&root, tree) else {
        return;
    };
    let current_key = key_hex(project, tree, &record.keys);
    let mut ready: Vec<(DepositItem, PathBuf)> = Vec::new();
    if let Some(key) = &current_key {
        for item in &record.items {
            if item.key != *key {
                continue;
            }
            let dest = tree.join(&item.relative);
            if clean_for_return(&dest, item) {
                ready.push((item.clone(), dest));
            }
        }
    }
    if let Some(_lock) = deposit_lock(&root) {
        for (item, dest) in &ready {
            if let Some(entry) = new_entry_dir(&root) {
                let meta = serde_json::to_string(item).unwrap_or_default();
                let written = relay_core::fs::write_atomic(&entry.join("meta.json"), meta).is_ok();
                let moved = written && std::fs::rename(dest, entry.join("payload")).is_ok();
                if !moved {
                    let _ = std::fs::remove_dir_all(&entry);
                }
            }
        }
        if let Some(key) = &current_key {
            prune_deposit(project, &root, key, max_entries);
        }
    }
    let _ = std::fs::remove_file(seed_file(&root, tree));
}

/// Publish the caches of `tree` under the current key; older keys are dropped.
fn publish_state(project: &Path, tree: &Path, state: &State) {
    if state.is_empty() || !state.piloto {
        return;
    }
    let Some((root, dir)) = store(project, tree, &state.keys) else {
        return;
    };
    if std::fs::create_dir_all(&root).is_err() {
        return;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let name = dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let staging = root.join(format!("{name}.{:08x}", nanos ^ std::process::id()));
    for r in &state.caches {
        let origin = tree.join(r);
        if origin.is_dir() {
            if let Some(parent) = staging.join(r).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            copy_tree(&origin, &staging.join(r));
        }
    }
    if let Ok(entries) = std::fs::read_dir(&root) {
        for old in entries.flatten() {
            if old.path() != staging && old.path().is_dir() {
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
    }
    if std::fs::rename(&staging, &dir).is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
}

/// Where the gate's build output lands, for the disk guard (#2004): the
/// configured `CARGO_TARGET_DIR` (same precedence as [`target_para`]), else
/// the temp root the tree is created under; the nearest existing ancestor,
/// so a target not yet created is measured on its volume.
#[must_use]
pub fn donde_compila(
    usuario: Option<&str>,
    explicito: Option<&str>,
    declarado: Option<&str>,
    temp: &Path,
) -> PathBuf {
    let mut ruta = PathBuf::from(target_para(usuario, explicito, declarado, temp));
    while !ruta.exists() {
        if !ruta.pop() {
            return temp.to_path_buf();
        }
    }
    ruta
}

/// Which `CARGO_TARGET_DIR` a Rust gate child compiles with
/// (TARGET-COMPARTIDO): the user's own value first (what the user set
/// still wins), then the run's explicit one, then the project's declared
/// `[entorno_dev]` one, then the tree's own `target` (today's default:
/// without the key nothing changes).
#[must_use]
pub fn target_para(
    usuario: Option<&str>,
    explicito: Option<&str>,
    declarado: Option<&str>,
    tree: &Path,
) -> String {
    usuario
        .filter(|v| !v.is_empty())
        .or_else(|| explicito.filter(|v| !v.is_empty()))
        .or_else(|| declarado.filter(|v| !v.is_empty()))
        .map(str::to_string)
        .unwrap_or_else(|| relay_core::fs::ruta_externa(&tree.join("target")))
}

/// The project's `[entorno_dev]` merged under an explicit per-run `extra`:
/// the explicit entries win, the file only fills the gaps (the core is
/// agnostic to the language: keys pass through as is). This machine's
/// `[gate_entorno]` wins over both. The non-interactive session editor is
/// pinned on top: a gate child runs headless, so no phase under it may hang
/// on an editor.
#[must_use]
pub fn con_entorno_dev(
    project: &Path,
    extra: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut salida = extra.clone();
    let config = relay_config::proyecto::leer(project).ok();
    for (k, v) in config
        .as_ref()
        .map(relay_config::proyecto::dev_env)
        .unwrap_or_default()
    {
        salida.entry(k).or_insert(v);
    }
    let (jobs, threads) = config
        .and_then(|c| c.gate_entorno)
        .map(|g| (g.build_jobs, g.test_threads))
        .unwrap_or_default();
    if let Some(v) = threads {
        salida.insert("NEXTEST_TEST_THREADS".to_string(), v);
    }
    if let Some(v) = jobs {
        salida.insert("CARGO_BUILD_JOBS".to_string(), v);
    }
    for (k, v) in relay_core::entorno::SESSION_NO_EDITOR {
        salida.insert(k.to_string(), v.to_string());
    }
    salida
}

/// The environment of one phase run, gate and dev pre-run alike: the
/// process environment (the runner filters it to
/// [`crate::runner::ENTORNO_SUITE`]) and the `extra` every phase inherits:
/// the project `[entorno_dev]` and the cargo target of `tree`. One source: no caller assembles its own copy.
#[must_use]
pub fn entorno_de_fases(
    project: &Path,
    extra: &BTreeMap<String, String>,
    tree: &Path,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let explicito = extra.get("CARGO_TARGET_DIR").cloned();
    let mut extra = con_entorno_dev(project, extra);
    if tree.join("Cargo.toml").is_file() {
        let target = target_para(
            env.get("CARGO_TARGET_DIR").map(String::as_str),
            explicito.as_deref(),
            extra.get("CARGO_TARGET_DIR").map(String::as_str),
            tree,
        );
        extra.insert("CARGO_TARGET_DIR".to_string(), target);
    }
    (env, extra)
}

/// Turns cargo's incremental state off for a gate that builds into the
/// throwaway tree's own `target`: it is deleted with the tree, so nobody
/// reads that state, writing it costs CPU and disk, and a compiler cache
/// skips incremental units. A dev worktree keeps cargo's own default (on):
/// it rebuilds the same tree after every edit. A shared `CARGO_TARGET_DIR`
/// or a declared `CARGO_INCREMENTAL` keeps what the project set.
fn skip_incremental_in_throwaway_target(extra: &mut BTreeMap<String, String>, tree: &Path) {
    let own = relay_core::fs::ruta_externa(&tree.join("target"));
    if extra.get("CARGO_TARGET_DIR") == Some(&own) {
        extra
            .entry("CARGO_INCREMENTAL".to_string())
            .or_insert_with(|| "0".to_string());
    }
}

/// Temporary directory this machine declares (`[resources] tmp_dir`), if
/// any: [`relay_config::tmp_dir_maquina_en`] already requires it absolute
/// and existing.
fn tmp_dir_maquina() -> Option<PathBuf> {
    relay_core::entorno::agent_relay_dir().and_then(|casa| relay_config::tmp_dir_maquina_en(&casa))
}

/// The short root of a `g-…` run tree named `name`: the machine-declared
/// temp dir when the full root stays within the 60 chars [`temp_root`]
/// allows and no ancestor of it is a tree (`.git`, or a project recognised
/// by `.agent-relay/proyecto.toml` — the machine house itself,
/// `~/.agent-relay`, carries no such file, so a declared dir under home
/// stays usable; a tree above would leak its project config into the
/// phases, see [`DevRunTmp`]); otherwise
/// [`relay_core::fs::short_temp_dir`] as always.
fn raiz_corta(name: &str) -> PathBuf {
    raiz_corta_en(name, tmp_dir_maquina().as_deref())
}

/// [`raiz_corta`] with the declared dir injected (tests).
fn raiz_corta_en(name: &str, declarada: Option<&Path>) -> PathBuf {
    if let Some(base) = declarada {
        let candidate = base.join(name);
        let fuera_de_arboles = base.ancestors().all(|ancestor| {
            !ancestor.join(".git").exists()
                && !ancestor.join(".agent-relay/proyecto.toml").is_file()
        });
        if candidate.as_os_str().len() <= 60 && fuera_de_arboles {
            return candidate;
        }
    }
    relay_core::fs::short_temp_dir().join(name)
}

/// A short temporary root: the warnings quote report paths (AVISOS-CORTOS).
fn temp_root() -> PathBuf {
    let name = temp_name();
    let base = std::env::temp_dir().join(&name);
    if base.as_os_str().len() > 60 {
        raiz_corta(&name)
    } else {
        base
    }
}

/// The `g-<pid>-<nanos>-<n>` name of a run's temporary root: the orphan
/// sweep ([`orphan_pid`]) retires it once its process is dead.
fn temp_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    // The clock may tick in ms (macOS): two runs of one process would share it.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("g-{}-{nanos}-{n}", std::process::id())
}

/// `TMPDIR` of a dev-side phase run (`entregar --probar`, the quick
/// phases), removed on drop. A dev's own `TMPDIR` lives inside its
/// worktree's build dir (#2016): handing it to the phases put every
/// `tempfile::tempdir()` of the tests inside a git tree whose
/// `.agent-relay/` config the code under test then found, so the dev
/// selection went red on tests the gate passes (28 times on 2026-12-20).
/// The gate's phases never see a tree above their temp dir; this gives the
/// dev runs the same: a `g-*` root under the short root [`raiz_corta`]
/// decides (the machine-declared temp dir when it is short and outside
/// every tree, else the short system temp dir), never the caller's
/// `TMPDIR`.
pub struct DevRunTmp {
    base: PathBuf,
    dir: PathBuf,
}

impl DevRunTmp {
    /// Creates the root and its `tmp/` child.
    ///
    /// # Errors
    /// The IO error creating the directory.
    pub fn new() -> Result<Self, Error> {
        let base = raiz_corta(&temp_name());
        let dir = base.join("tmp");
        std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
        Ok(Self { base, dir })
    }

    /// The directory to pass as the phases' `tmpdir`.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for DevRunTmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// Dead pid of a `g-<pid>-*` temporary tree name; `None` when the name is
/// outside the pattern or the pid is unreadable (the sweep never doubts).
fn orphan_pid(name: &str) -> Option<i32> {
    let (pid, tail) = name.strip_prefix("g-")?.split_once('-')?;
    if pid.is_empty() || tail.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match pid.parse::<i32>() {
        Ok(pid) if pid > 0 => Some(pid),
        _ => None,
    }
}

/// Bytes under `path`, without following symlinks.
fn tree_bytes(path: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(entry.path()),
                Ok(_) => {
                    if let Ok(meta) = std::fs::symlink_metadata(entry.path()) {
                        total += meta.len();
                    }
                }
                Err(_) => {}
            }
        }
    }
    total
}

/// Worktrees registered in `project`, as `(as listed, canonical)`.
fn registered_worktrees(project: &Path, git: &dyn Git) -> Vec<(PathBuf, PathBuf)> {
    let Ok(list) = git.correr(project, &["worktree", "list", "--porcelain"]) else {
        return Vec::new();
    };
    list.lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(|p| {
            let listed = PathBuf::from(p);
            let canon = relay_core::fs::canonical(&listed).unwrap_or_else(|_| listed.clone());
            (listed, canon)
        })
        .collect()
}

/// Retire pass over `roots`: dead `g-<pid>-*` trees go whole with their
/// worktree entries; trees of live pids, unreadable pids and foreign names
/// stay. Returns `(retired, freed bytes)`.
fn retire_in(
    roots: &[PathBuf],
    registered: &[(PathBuf, PathBuf)],
    project: &Path,
    git: &dyn Git,
) -> (usize, u64) {
    let mut seen_roots: Vec<PathBuf> = Vec::new();
    let mut removed: usize = 0;
    let mut freed: u64 = 0;
    for root in roots {
        let key = relay_core::fs::canonical(root).unwrap_or_else(|_| root.clone());
        if seen_roots.contains(&key) {
            continue;
        }
        seen_roots.push(key.clone());
        let Ok(entries) = std::fs::read_dir(&key) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().map_or(true, |kind| !kind.is_dir()) {
                continue;
            }
            let path = entry.path();
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            let Some(pid) = orphan_pid(&name) else {
                continue;
            };
            if relay_core::proceso::viva(pid) {
                continue;
            }
            let bytes = tree_bytes(&path);
            let canon = relay_core::fs::canonical(&path).unwrap_or_else(|_| path.clone());
            for (listed, wt) in registered {
                if wt == &canon || wt.starts_with(&canon) {
                    let text = listed.display().to_string();
                    let _ = git.correr(project, &["worktree", "remove", "--force", &text]);
                }
            }
            let _ = std::fs::remove_dir_all(&path);
            if std::fs::symlink_metadata(&path).is_err() {
                removed += 1;
                freed += bytes;
            }
        }
    }
    (removed, freed)
}

/// One line for a retire pass (MAQUINA-DESPIERTA-DISCO): retired count and
/// freed MB, the same words the gate logs at start.
fn retire_line(removed: usize, freed: u64) -> String {
    format!(
        "[gate] barrido de árboles huérfanos: retiró {removed}, liberó {:.1} MB",
        freed as f64 / 1_048_576.0
    )
}

/// Retire the temporary trees of dead gate processes before this run
/// creates its own (GATE-ARBOL-HUERFANO): a process killed mid-run leaves
/// its `g-<pid>-*` tree — `target/` included — and its `git worktree list`
/// entry behind. Trees of live pids, unreadable pids and foreign names
/// are never touched; the prune runs last.
fn sweep_orphan_trees(project: &Path, git: &dyn Git) {
    let registered = registered_worktrees(project, git);
    // The machine-declared temp dir too (TMP-DE-LA-MAQUINA): `g-*` roots
    // born there ([`raiz_corta`]) are orphans of the same sweep; `retire_in`
    // dedups it against `temp_roots` when both name the same place.
    let mut roots = relay_core::fs::temp_roots();
    if let Some(dir) = tmp_dir_maquina() {
        roots.push(dir);
    }
    let (removed, freed) = retire_in(&roots, &registered, project, git);
    let _ = git.correr(project, &["worktree", "prune"]);
    crate::runner::anotar_en_vivo(&retire_line(removed, freed));
}

/// Retire pass over `roots` (MAQUINA-DESPIERTA-DISCO): the same dead
/// `g-<pid>-*` retire the gate runs at start, reusable by the disk relief
/// without starting a gate. Only relay-created temp names go; owner
/// checkouts and live trees are never touched. Returns `(retired, freed)`.
#[must_use]
pub fn retire_orphans(project: &Path, git: &dyn Git, roots: &[PathBuf]) -> (usize, u64) {
    let registered = registered_worktrees(project, git);
    let (removed, freed) = retire_in(roots, &registered, project, git);
    let _ = git.correr(project, &["worktree", "prune"]);
    (removed, freed)
}

/// Run `setup.phases` in a clean tree of `setup.tip` and retire it.
///
/// `gate` marks a gate phase run: it holds one gate-priority slot for the
/// whole run and exports the gate marker to its phases. Dev runs (the
/// `registrar-pr` checks) pass `false`: they hold no slot and a heavy
/// command under them waits as a dev, with no gate marker.
///
/// Errors are git or filesystem failures before running: nothing ran.
pub fn run(setup: &Setup, git: &dyn Git, gate: bool) -> Result<Ran, Error> {
    run_con_corte(setup, git, gate, &|| None)
}

/// [`run`] with a cutoff asked before each phase: `Some(detail)` aborts
/// the run at that phase boundary, with the detail in `run.cancelled`.
pub fn run_con_corte(
    setup: &Setup,
    git: &dyn Git,
    gate: bool,
    corte: &dyn Fn() -> Option<String>,
) -> Result<Ran, Error> {
    sweep_orphan_trees(&setup.project, git);
    // Low disk trims before giving up (MAQUINA-DESPIERTA-DISCO): dead
    // trees already retired above, foreign skill-target profiles go next;
    // a still-full disk refuses cleanly instead of dying mid-compile. The
    // measurement is the setup's (GATE-DISCO-AISLADO): only a real host
    // reading trims or refuses, so tests never depend on the machine disk.
    let declarado = relay_config::proyecto::dev_env_en(&setup.project);
    let donde = donde_compila(
        std::env::var("CARGO_TARGET_DIR").ok().as_deref(),
        setup.extra.get("CARGO_TARGET_DIR").map(String::as_str),
        declarado.get("CARGO_TARGET_DIR").map(String::as_str),
        &std::env::temp_dir(),
    );
    if !setup.disco.alcanza(&donde) {
        if setup.disco.es_maquina() {
            let freed = relay_core::fs::trim_target_profile(
                &relay_core::fs::skill_dir().join("target"),
                relay_core::fs::SKILL_PROFILE,
            );
            if freed > 0 {
                crate::runner::anotar_en_vivo(&format!(
                    "[gate] disco bajo: target de la skill recortado, liberó {:.1} MB",
                    freed as f64 / 1_048_576.0
                ));
            }
        }
        if !setup.disco.alcanza(&donde) {
            return Err(Error::DiscoBajo {
                donde: donde.display().to_string(),
                libre_gb: setup.disco.libre_gb(&donde),
                min_gb: setup.disco.min_gb(),
            });
        }
    }
    let base = temp_root();
    let tmpdir = base.join("tmp");
    std::fs::create_dir_all(&tmpdir).map_err(|e| io(&tmpdir, e))?;
    let warm = take_warm(&setup.project, &setup.tip, &setup.state, gate);
    let tree = warm
        .as_ref()
        .map_or_else(|| base.join("wt"), |w| w.path.clone());
    let wt = tree.display().to_string();
    let result = (|| -> Result<Ran, Error> {
        if warm.is_none() {
            git.correr(
                &setup.project,
                &["worktree", "add", "--detach", &wt, &setup.tip],
            )
            .map_err(|e| Error::Payload(e.to_string()))?;
            // A fresh tree builds its own `target/`; a pre-existing one is
            // foreign by definition (leftover or collision) and its
            // build-script outputs would false-red the phases below
            // (TARGET-SIN-RUTAS-AJENAS). Sanitize it before running.
            let recycled = tree.join("target");
            if recycled.is_dir() {
                let _ = sanitize_recycled_target(&recycled);
            }
        }
        // In a fixed `en_sitio` slot the caches are already there (or
        // were emptied by `prepare`): no clone or publish for them, only
        // the dependencies may still be copied into a fresh slot.
        let fija_en_sitio = warm.is_some() && setup.state.en_sitio && gate;
        let mut seeded = if fija_en_sitio {
            let mut deps_only = setup.state.clone();
            deps_only.caches = Vec::new();
            deps_only.keys = Vec::new();
            deps_only.install = None;
            deps_only.en_sitio = false;
            let _ = clone_state(&setup.project, &tree, &deps_only);
            false
        } else {
            clone_state(&setup.project, &tree, &setup.state)
        };
        let install = setup.state.needs_install(&setup.project, &tree);
        if install {
            if let Some(w) = &warm {
                let _ = std::fs::remove_file(&w.seals);
            }
        }
        if fija_en_sitio {
            limpiar_restos_previos(&tree, &setup.state.caches, &setup.junit);
            // `sembrado` only when a non-empty cache was preserved.
            seeded = caches_bytes(&tree, &setup.state.caches) > 0;
        }
        for relative in &setup.junit {
            if let Some(dir) = Path::new(relative).parent() {
                let _ = std::fs::create_dir_all(tree.join(dir));
            }
            if setup.clean_junit {
                let _ = std::fs::remove_file(tree.join(relative));
            }
        }
        let (env, mut extra) = entorno_de_fases(&setup.project, &setup.extra, &tree);
        skip_incremental_in_throwaway_target(&mut extra, &tree);
        let phases: Vec<String> = setup
            .state
            .install
            .iter()
            .filter(|_| install)
            .cloned()
            .chain(
                setup
                    .phases
                    .iter()
                    .map(|p| from_tool(p, &tree, &setup.tool)),
            )
            .collect();
        let run = run_phases_con_corte(
            &phases,
            &tree,
            &env,
            &extra,
            &tmpdir,
            setup.timeout_s,
            gate,
            corte,
        )?;
        if !fija_en_sitio && (run.code == 0 || setup.junit.iter().any(|j| tree.join(j).is_file())) {
            publish_state(&setup.project, &tree, &setup.state);
        }
        let (summary, detail, no_data, warnings) = crate::delivery::read_junits(
            &tree,
            &setup.junit,
            setup.known_failures.as_deref(),
            (setup.test_max_s, setup.failures_max),
        );
        Ok(Ran {
            run,
            summary,
            detail,
            no_data,
            warnings,
            seeded,
        })
    })();
    if warm.is_none() {
        let _ = git.correr(&setup.project, &["worktree", "unlock", &wt]);
        let _ = git.correr(&setup.project, &["worktree", "remove", "--force", &wt]);
    }
    let _ = std::fs::remove_dir_all(&base);
    drop(warm);
    result
}

/// Runs the phases in the project checkout itself, with no tree of `tip`: the
/// legacy `scripts/verificar-commit.sh <sha>` gate of projects that declare no
/// `gate`. The declared JUnit is read from the project root.
///
/// `gate` marks a gate phase run (see [`run`]); `corte` is the
/// phase-boundary cutoff of [`run_con_corte`].
pub fn in_place_con_corte(
    setup: &Setup,
    gate: bool,
    corte: &dyn Fn() -> Option<String>,
) -> Result<Ran, Error> {
    let base = temp_root();
    let tmpdir = base.join("tmp");
    std::fs::create_dir_all(&tmpdir).map_err(|e| io(&tmpdir, e))?;
    let (env, extra) = entorno_de_fases(&setup.project, &setup.extra, &setup.project);
    let run = run_phases_con_corte(
        &setup.phases,
        &setup.project,
        &env,
        &extra,
        &tmpdir,
        setup.timeout_s,
        gate,
        corte,
    );
    let _ = std::fs::remove_dir_all(&base);
    let run = run?;
    let (summary, detail, no_data, warnings) = crate::delivery::read_junits(
        &setup.project,
        &setup.junit,
        setup.known_failures.as_deref(),
        (setup.test_max_s, setup.failures_max),
    );
    Ok(Ran {
        run,
        summary,
        detail,
        no_data,
        warnings,
        // In place in the project checkout: nothing was seeded.
        seeded: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_tree_absolute_path_is_foreign_without_shared_roots() {
        let other = Path::new("/otro-arbol/src/lib.rs");
        let tree = Path::new("/este-arbol");
        // No casa and no CARGO_HOME/RUSTUP_HOME: the roots are None, so
        // nothing outside this tree counts as shared.
        assert!(!shared_input_text_with_roots(
            "/otro-arbol/src/lib.rs",
            None,
            None
        ));
        assert!(foreign_input_with_roots(other, tree, None, None));
        // An empty root (e.g. an empty variable) is not shared either.
        let empty = Path::new("");
        assert!(!shared_input_text_with_roots(
            "/otro-arbol/src/lib.rs",
            Some(""),
            Some("")
        ));
        assert!(foreign_input_with_roots(
            other,
            tree,
            Some(empty),
            Some(empty)
        ));
        // A present root still marks its own inputs shared.
        let cargo = Path::new("/compartido/registry");
        let shared = Path::new("/compartido/registry/src/lib.rs");
        assert!(shared_input_text_with_roots(
            "/compartido/registry/src/lib.rs",
            Some("/compartido/registry"),
            None
        ));
        assert!(!foreign_input_with_roots(shared, tree, Some(cargo), None));
    }

    #[test]
    fn windows_dep_info_text_is_classified_on_any_platform() {
        // Windows cargo dep-info: drive-letter target and deps, `\`
        // separators, a CRLF continuation, and a forward-slash shared
        // input. The same text must classify identically everywhere.
        let text = concat!(
            r"C:\Users\synthetic\trees\alpha\target\debug\deps\libsynthetic-1abc.rlib: C:\Users\synthetic\trees\alpha\src\lib.rs \",
            "\r\n",
            r"C:/Users/Synthetic/.cargo/registry/src/libsynthetic/lib.rs src\relative.rs",
            "\n",
        );
        let alpha_src = r"C:\Users\synthetic\trees\alpha\src\lib.rs";
        let shared_src = "C:/Users/Synthetic/.cargo/registry/src/libsynthetic/lib.rs";
        assert_eq!(
            dep_info_tokens(text),
            vec![
                alpha_src.to_string(),
                shared_src.to_string(),
                r"src\relative.rs".to_string(),
            ]
        );
        let inputs = dep_info_inputs(text);
        assert_eq!(inputs.len(), 2, "only the absolute inputs: {inputs:?}");
        assert!(is_absolute_path_text(alpha_src));
        assert!(is_absolute_path_text(shared_src));
        assert!(!is_absolute_path_text(r"src\relative.rs"));
        assert!(!is_absolute_path_text("C:relative.rs"));
        let beta = r"C:\Users\synthetic\trees\beta";
        let cargo = r"c:\users\synthetic\.cargo";
        assert!(foreign_input_text_with_roots(
            alpha_src,
            beta,
            Some(cargo),
            None
        ));
        assert!(!foreign_input_text_with_roots(
            shared_src,
            beta,
            Some(cargo),
            None
        ));
        assert!(!foreign_input_text_with_roots(
            r"C:\Users\synthetic\trees\beta\src\lib.rs",
            beta,
            Some(cargo),
            None
        ));
        assert!(shared_input_text_with_roots(shared_src, Some(cargo), None));
        assert!(!shared_input_text_with_roots(alpha_src, Some(cargo), None));
        // Verbatim-prefixed spellings (`\\?\C:\...`) classify exactly like
        // the same path without the prefix: foreign stays foreign, shared
        // stays shared, and this tree's own sources stay inside the tree.
        let alpha_verbatim = r"\\?\C:\Users\synthetic\trees\alpha\src\lib.rs";
        assert_eq!(
            foreign_input_text_with_roots(alpha_verbatim, beta, Some(cargo), None),
            foreign_input_text_with_roots(alpha_src, beta, Some(cargo), None)
        );
        assert!(foreign_input_text_with_roots(
            alpha_verbatim,
            beta,
            Some(cargo),
            None
        ));
        let shared_verbatim = r"\\?\C:\Users\Synthetic\.cargo\registry\src\libsynthetic\lib.rs";
        assert_eq!(
            shared_input_text_with_roots(shared_verbatim, Some(cargo), None),
            shared_input_text_with_roots(shared_src, Some(cargo), None)
        );
        assert!(!foreign_input_text_with_roots(
            shared_verbatim,
            beta,
            Some(cargo),
            None
        ));
        assert!(!foreign_input_text_with_roots(
            r"\\?\C:\Users\synthetic\trees\beta\src\lib.rs",
            beta,
            Some(cargo),
            None
        ));
        // A verbatim-prefixed target: the colon after its drive letter is
        // not the rule separator, so the rule yields only its deps.
        let verbatim_text = concat!(
            r"\\?\C:\Users\synthetic\trees\alpha\target\debug\deps\libsynthetic-1abc.rlib: ",
            r"\\?\C:\Users\synthetic\trees\alpha\src\lib.rs ",
            r"C:\Users\synthetic\trees\alpha\src\other.rs",
            "\n",
        );
        assert_eq!(
            dep_info_deps(verbatim_text.trim()),
            concat!(
                " ",
                r"\\?\C:\Users\synthetic\trees\alpha\src\lib.rs ",
                r"C:\Users\synthetic\trees\alpha\src\other.rs"
            )
        );
        assert_eq!(
            dep_info_tokens(verbatim_text),
            vec![
                alpha_verbatim.to_string(),
                r"C:\Users\synthetic\trees\alpha\src\other.rs".to_string(),
            ]
        );
        assert_eq!(dep_info_inputs(verbatim_text).len(), 2);
    }

    #[test]
    fn clave_files_with_different_line_endings_are_the_same_key() {
        let project = tempfile::tempdir().unwrap();
        let tree = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tree.path().join("vendor")).unwrap();
        std::fs::write(tree.path().join("lock.txt"), "v2\r\n").unwrap();
        std::fs::write(project.path().join("lock.txt"), "v2\n").unwrap();
        let state = State {
            dependencies: vec!["vendor".to_string()],
            caches: Vec::new(),
            keys: vec!["lock.txt".to_string()],
            install: Some("true".to_string()),
            en_sitio: false,
            piloto: true,
            cache_max_bytes: EN_SITIO_CACHE_MAX_BYTES,
        };
        assert!(!state.needs_install(project.path(), tree.path()));
        std::fs::write(project.path().join("lock.txt"), "v1\n").unwrap();
        assert!(state.needs_install(project.path(), tree.path()));
        assert_eq!(normalize_line_endings("a\r\nb\rc\n"), "a\nb\nc\n");
    }

    #[test]
    fn the_dependency_deposit_lives_beside_the_warm_slots() {
        let guard = relay_core::testkit::IsolatedHome::new().with_registry_dir();
        let Some(home) = guard.path() else {
            panic!("the isolated home has a path");
        };
        let casa = home.join(".agent-relay");
        let project = Path::new("/x/app");
        assert_eq!(deposit_root(project), casa.join("worktrees/app/.deps-pool"));
        assert_eq!(deposit_root(project).parent(), warm_root(project).parent());
    }

    /// A short fixture dir straight under the short temp dir (no long
    /// `tempfile` suffix), removed on drop: the 60-char budget of
    /// [`raiz_corta_en`] leaves little room on some platforms.
    struct FixtureCorto(PathBuf);

    impl FixtureCorto {
        fn new(tag: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path =
                relay_core::fs::short_temp_dir().join(format!("{tag}{}-{}", std::process::id(), n));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for FixtureCorto {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn raiz_corta_uses_machine_tmp_dir_when_short_and_outside_trees() {
        let root = FixtureCorto::new("t");
        let declarada = root.path().join("t");
        std::fs::create_dir_all(&declarada).unwrap();
        let name = "g-1-1-1";
        if declarada.join(name).as_os_str().len() > 60 {
            // The platform temp base alone busts the budget; the branch is
            // covered wherever the base is shorter.
            return;
        }
        assert_eq!(raiz_corta_en(name, Some(&declarada)), declarada.join(name));
    }

    #[test]
    fn raiz_corta_falls_back_to_short_temp_dir_when_long_or_in_a_tree() {
        let name = "g-1-1-1";
        let short = relay_core::fs::short_temp_dir().join(name);
        // Undeclared: nothing changes.
        assert_eq!(raiz_corta_en(name, None), short);
        // Too long: the full `g-…` root passes the 60 chars.
        let root = FixtureCorto::new("l");
        let larga = root.path().join("a".repeat(30)).join("b".repeat(30));
        std::fs::create_dir_all(&larga).unwrap();
        assert!(larga.join(name).as_os_str().len() > 60);
        assert_eq!(raiz_corta_en(name, Some(&larga)), short);
        // Inside a git tree: an ancestor carries `.git`.
        let repo = FixtureCorto::new("g");
        std::fs::create_dir_all(repo.path().join(".git")).unwrap();
        let en_repo = repo.path().join("t");
        std::fs::create_dir_all(&en_repo).unwrap();
        assert_eq!(raiz_corta_en(name, Some(&en_repo)), short);
        // Inside a relay project: an ancestor carries
        // `.agent-relay/proyecto.toml` (the file that marks a project).
        let proyecto = FixtureCorto::new("p");
        let relay_dir = proyecto.path().join(".agent-relay");
        std::fs::create_dir_all(&relay_dir).unwrap();
        std::fs::write(relay_dir.join("proyecto.toml"), "").unwrap();
        let en_proyecto = proyecto.path().join("t");
        std::fs::create_dir_all(&en_proyecto).unwrap();
        assert_eq!(raiz_corta_en(name, Some(&en_proyecto)), short);
    }

    #[test]
    fn raiz_corta_uses_machine_tmp_dir_below_house_without_proyecto_toml() {
        // The machine house is `~/.agent-relay` itself: an ancestor with
        // `.agent-relay/config.toml` but no `proyecto.toml` is the house,
        // not a project, so a declared dir under home (e.g. `~/tmp`) is
        // used instead of falling back.
        let casa = FixtureCorto::new("h");
        let relay_dir = casa.path().join(".agent-relay");
        std::fs::create_dir_all(&relay_dir).unwrap();
        std::fs::write(relay_dir.join("config.toml"), "[resources]\n").unwrap();
        assert!(!relay_dir.join("proyecto.toml").exists());
        let declarada = casa.path().join("t");
        std::fs::create_dir_all(&declarada).unwrap();
        let name = "g-1-1-1";
        if declarada.join(name).as_os_str().len() > 60 {
            return;
        }
        assert_eq!(raiz_corta_en(name, Some(&declarada)), declarada.join(name));
    }

    #[test]
    fn warm_slots_are_born_in_the_new_worktrees_root() {
        let guard = relay_core::testkit::IsolatedHome::new().with_registry_dir();
        let Some(home) = guard.path() else {
            panic!("the isolated home has a path");
        };
        let casa = home.join(".agent-relay");
        assert_eq!(
            warm_root(Path::new("/x/app")),
            casa.join("worktrees/app/.gate-tibio")
        );
    }
}
