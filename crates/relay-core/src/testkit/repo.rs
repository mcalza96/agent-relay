//! Test git repos: one template per binary and a cheap copy per test.
//! It is the only way to create a test repo: `primitivas_unicas` fails if a
//! test runs `git init` outside this file.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Error while building or copying a test repo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorFixture(pub String);

impl std::fmt::Display for ErrorFixture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "fixture git: {}", self.0)
    }
}

impl std::error::Error for ErrorFixture {}

type FixtureResult<T> = Result<T, ErrorFixture>;

fn failure(e: impl std::fmt::Display) -> ErrorFixture {
    ErrorFixture(e.to_string())
}

/// A path as a quoted TOML basic-string / JSON string literal: the
/// slash-spelled form of `crate::fs::ruta_externa`, escaped by the JSON
/// serializer. A hand-written `"{path}"` breaks on Windows, where `\U`
/// is not a valid escape in either format.
#[must_use]
pub fn quoted_path(path: &Path) -> String {
    serde_json::to_string(&crate::fs::ruta_externa(path)).unwrap_or_default()
}

/// The escaped content of [`quoted_path`] (no surrounding quotes), for
/// embedding a path inside an already-quoted TOML/JSON string, such as a
/// shell command in a `gate = "..."` value.
#[must_use]
pub fn escaped_path(path: &Path) -> String {
    let quoted = quoted_path(path);
    quoted
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or_default()
        .to_string()
}

/// One entry of the template tree: a directory (including empty ones, which
/// git needs: `refs/heads`, `objects/pack`, ...) or a file.
enum Entry {
    Dir(PathBuf),
    File(PathBuf, Vec<u8>),
}

/// The already-built template, in memory: it is built once and the temp dir
/// is removed. Only the bytes and the initial commit sha remain.
struct Template {
    entries: Vec<Entry>,
    head: String,
}

static TEMPLATE: OnceLock<Result<Template, String>> = OnceLock::new();
static BUILDS: AtomicUsize = AtomicUsize::new(0);

/// How many times the template was built in this process: never more than once.
#[doc(hidden)]
pub fn template_build_count() -> usize {
    BUILDS.load(Ordering::SeqCst)
}

fn template() -> FixtureResult<&'static Template> {
    TEMPLATE
        .get_or_init(|| {
            BUILDS.fetch_add(1, Ordering::SeqCst);
            build_template().map_err(|e| e.0)
        })
        .as_ref()
        .map_err(|e| ErrorFixture(e.clone()))
}

/// Unique temp dir under the system temp dir.
fn unique_dir(prefix: &str) -> FixtureResult<PathBuf> {
    static NEXT_INDEX: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT_INDEX.fetch_add(1, Ordering::Relaxed);
    let path = crate::fs::short_temp_dir().join(format!(
        "relay-testkit-repo-{prefix}-{}-{n}",
        std::process::id()
    ));
    if path.exists() {
        std::fs::remove_dir_all(&path).map_err(failure)?;
    }
    std::fs::create_dir_all(&path).map_err(failure)?;
    // Canonical: git compares paths and `/tmp` is an alias of `/private/tmp`.
    crate::fs::canonical(&path).map_err(failure)
}

/// Guard of a temp dir: removes it when it goes out of scope. Shared by
/// this module's fixtures and the binary constructor (`testkit::bin`),
/// which needs a temp machine registry per test.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(prefix: &str) -> FixtureResult<Self> {
        unique_dir(prefix).map(Self)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Fixture identity: pinned per call by [`run`] and persisted in every
/// repo this module creates, so bare `git commit` calls without that
/// environment (product code, local helpers) also find an identity.
const FIXTURE_NAME: &str = "fixture";
const FIXTURE_EMAIL: &str = "fixture@local";

/// Runs `git` in `dir` with the workspace's hermetic environment: the only
/// git process constructor is `entorno_git`.
fn run(dir: &Path, args: &[&str]) -> FixtureResult<String> {
    let output = crate::entorno::entorno_git()
        .arg("-C")
        .arg(dir)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", FIXTURE_NAME)
        .env("GIT_AUTHOR_EMAIL", FIXTURE_EMAIL)
        .env("GIT_COMMITTER_NAME", FIXTURE_NAME)
        .env("GIT_COMMITTER_EMAIL", FIXTURE_EMAIL)
        .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+00:00")
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00+00:00")
        .output()
        .map_err(failure)?;
    if !output.status.success() {
        return Err(ErrorFixture(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Persists the fixture identity in `dir`'s local config. [`run`] pins the
/// identity per call, but that does not survive into the repo handed to
/// other helpers or to product code that runs its own `git` without the
/// fixture environment: without this, those commits fail wherever no
/// global identity exists.
fn persist_identity(dir: &Path) -> FixtureResult<()> {
    run(dir, &["config", "user.email", FIXTURE_EMAIL])?;
    run(dir, &["config", "user.name", FIXTURE_NAME])?;
    Ok(())
}

fn build_template() -> FixtureResult<Template> {
    let temp = TempDir::new("template")?;
    let base = temp.path();
    let origin = base.join("origin.git");
    let app = base.join("app");
    std::fs::create_dir_all(&origin).map_err(failure)?;
    std::fs::create_dir_all(&app).map_err(failure)?;
    run(&origin, &["init", "-q", "--bare", "-b", "main"])?;
    run(&app, &["init", "-q", "-b", "main"])?;
    // The bare origin never commits; the checkout carries the identity.
    persist_identity(&app)?;
    let remote = crate::fs::url_git_local(&origin);
    for args in [
        &["config", "commit.gpgsign", "false"][..],
        &["config", "core.hooksPath", "/dev/null"],
        &["remote", "add", "origin", &remote],
        &["commit", "-q", "--allow-empty", "-m", "base"],
        &["push", "-q", "origin", "main"],
    ] {
        run(&app, args)?;
    }
    let head = run(&app, &["rev-parse", "HEAD"])?;
    let entries = read_tree(base)?;
    Ok(Template { entries, head })
}

fn read_tree(root: &Path) -> FixtureResult<Vec<Entry>> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<Entry>) -> FixtureResult<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(failure)?
            .filter_map(|e| e.ok())
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(root).map_err(failure)?.to_path_buf();
            let meta = entry.metadata().map_err(failure)?;
            if meta.is_dir() {
                out.push(Entry::Dir(rel));
                walk(&path, root, out)?;
            } else if meta.is_file() {
                out.push(Entry::File(rel, std::fs::read(&path).map_err(failure)?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    Ok(out)
}

fn write_tree(entries: &[Entry], dest: &Path) -> FixtureResult<()> {
    for entry in entries {
        match entry {
            Entry::Dir(rel) => std::fs::create_dir_all(dest.join(rel)).map_err(failure)?,
            Entry::File(rel, bytes) => {
                let path = dest.join(rel);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(failure)?;
                }
                std::fs::write(&path, bytes).map_err(failure)?;
            }
        }
    }
    Ok(())
}

/// Per-test copy builder: initial files, `proyecto.toml`, extra branches
/// and extra commits, in that order.
#[derive(Default, Clone)]
pub struct Builder {
    files: Vec<(String, String)>,
    config: Option<String>,
    branches: Vec<String>,
    commits: Vec<String>,
}

impl Builder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Initial file, relative to the checkout root.
    #[must_use]
    pub fn file(mut self, path: impl Into<String>, content: impl Into<String>) -> Self {
        self.files.push((path.into(), content.into()));
        self
    }

    /// Several initial files.
    #[must_use]
    pub fn files(mut self, files: &[(&str, &str)]) -> Self {
        for (path, content) in files {
            self = self.file(*path, *content);
        }
        self
    }

    /// The test project's `.agent-relay/proyecto.toml`.
    #[must_use]
    pub fn config(mut self, text: impl Into<String>) -> Self {
        self.config = Some(text.into());
        self
    }

    /// Extra branch (local and pushed to `origin`) at the current head.
    #[must_use]
    pub fn branch(mut self, name: impl Into<String>) -> Self {
        self.branches.push(name.into());
        self
    }

    /// One more commit (empty tree allowed) with that message.
    #[must_use]
    pub fn commit(mut self, message: impl Into<String>) -> Self {
        self.commits.push(message.into());
        self
    }

    /// Materializes a cheap copy of its own in a new dir.
    ///
    /// Pins the process `AGENT_RELAY_DIR` at `<base>/.agent-relay`:
    /// the registry dir `relay_in` hands spawned binaries, so the
    /// in-process path spellings (`worktrees_root`, which resolves
    /// through that same variable) and the spawned relay agree on
    /// where this test's worktrees live, each test in its own base.
    /// A test that needs another registry pins it again itself.
    pub fn build(self) -> FixtureResult<Repo> {
        let template = template()?;
        let base = unique_dir("test")?;
        std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
        write_tree(&template.entries, &base)?;
        let app = base.join("app");
        let origin = base.join("origin.git");
        run(
            &app,
            &[
                "remote",
                "set-url",
                "origin",
                &crate::fs::url_git_local(&origin),
            ],
        )?;
        let mut repo = Repo {
            base,
            app,
            origin,
            head: template.head.clone(),
        };
        if let Some(config) = &self.config {
            repo.write(".agent-relay/proyecto.toml", config)?;
        }
        for (path, content) in &self.files {
            repo.write(path, content)?;
        }
        if self.config.is_some() || !self.files.is_empty() {
            let head = repo.commit("inicial")?;
            run(&repo.app, &["push", "-q", "origin", "main"])?;
            repo.head = head;
        }
        for branch in &self.branches {
            repo.branch(branch)?;
        }
        for message in &self.commits {
            let head = repo.commit(message)?;
            run(&repo.app, &["push", "-q", "origin", "main"])?;
            repo.head = head;
        }
        Ok(repo)
    }
}

/// A test repo: bare `origin` and the `app` checkout on `main`,
/// materialized from the process template into its own dir.
///
/// Removed on drop; the test keeps it alive while it uses its paths.
pub struct Repo {
    base: PathBuf,
    app: PathBuf,
    origin: PathBuf,
    head: String,
}

impl Repo {
    /// Copies the template with the initial commit: `main` pushed to `origin`.
    pub fn new() -> FixtureResult<Self> {
        Builder::new().build()
    }

    /// Copies the template and applies the [`Builder`] (initial files,
    /// config, extra branches, one more commit).
    pub fn with(builder: Builder) -> FixtureResult<Self> {
        builder.build()
    }

    /// Copy root (`app` and `origin.git` live there); the equivalent of the
    /// `TempDir` tests already had.
    pub fn base(&self) -> &Path {
        &self.base
    }

    /// Same as [`base`](Self::base), under the name the `TempDir`s use.
    pub fn path(&self) -> &Path {
        &self.base
    }

    /// Application checkout, on `main`.
    pub fn app(&self) -> &Path {
        &self.app
    }

    /// Bare remote `origin` points to.
    pub fn origin(&self) -> &Path {
        &self.origin
    }

    /// Head sha of `main` in the checkout.
    pub fn head(&self) -> &str {
        &self.head
    }

    /// Runs `git` in the checkout (the operations that do not create the repo).
    pub fn git(&self, args: &[&str]) -> FixtureResult<String> {
        run(&self.app, args)
    }

    /// Writes `path` (creating parents) inside the checkout.
    pub fn write(&self, path: &str, content: &str) -> FixtureResult<()> {
        let dest = self.app.join(path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(failure)?;
        }
        std::fs::write(dest, content).map_err(failure)
    }

    /// Adds everything and commits (`--allow-empty`); updates [`head`](Self::head).
    pub fn commit(&mut self, message: &str) -> FixtureResult<String> {
        run(&self.app, &["add", "-A"])?;
        run(&self.app, &["commit", "-q", "--allow-empty", "-m", message])?;
        self.head = run(&self.app, &["rev-parse", "HEAD"])?;
        Ok(self.head.clone())
    }

    /// Creates `name` at the current head and pushes it to `origin`.
    pub fn branch(&mut self, name: &str) -> FixtureResult<()> {
        run(&self.app, &["branch", name])?;
        run(&self.app, &["push", "-q", "origin", name]).map(|_| ())
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// `git init` in an existing dir, for the loose fixture that only needs a
/// git tree (never a remote): prefer [`Repo`].
pub fn init(dir: &Path) -> FixtureResult<()> {
    run(dir, &["init", "-q", "-b", "main"])?;
    persist_identity(dir)
}

/// Low-level fixture repos: real `git` in the caller's dir.
///
/// The workspace's sanctioned git double (RUST-42): criterion 2 runs the
/// merge queue over these repos. Prefer [`Repo`], which builds the template
/// once per binary.
pub mod git {
    use super::{ErrorFixture, FIXTURE_EMAIL, FIXTURE_NAME};
    use std::path::{Path, PathBuf};

    /// Runs `git` in `dir` with the workspace's hermetic environment and
    /// returns its trimmed stdout; panics if the command fails, like test
    /// helpers. It is the sanctioned loose command (RUST-42): local helpers
    /// are replaced by it. To create a repo, [`super::Repo`].
    pub fn run(dir: &Path, args: &[&str]) -> String {
        match super::run(dir, args) {
            Ok(output) => output,
            Err(e) => panic!("git {args:?}: {e}"),
        }
    }

    /// Like [`run`], with the commit date at now: for fixtures that measure
    /// a time window (e.g. `relay control`). Kept apart from [`run`] on
    /// purpose: `run` pins the date so tests are deterministic, and this is
    /// the explicit exception.
    pub fn run_now(dir: &Path, args: &[&str]) -> String {
        let output = crate::entorno::entorno_git()
            .arg("-C")
            .arg(dir)
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", FIXTURE_NAME)
            .env("GIT_AUTHOR_EMAIL", FIXTURE_EMAIL)
            .env("GIT_COMMITTER_NAME", FIXTURE_NAME)
            .env("GIT_COMMITTER_EMAIL", FIXTURE_EMAIL)
            .env_remove("GIT_AUTHOR_DATE")
            .env_remove("GIT_COMMITTER_DATE")
            .output();
        let output = match output {
            Ok(s) => s,
            Err(e) => panic!("git {args:?}: {e}"),
        };
        if !output.status.success() {
            panic!(
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// `git init -b main` plus a committed file; returns the head sha.
    pub fn init(repo: &Path, file: &str, content: &str) -> Result<String, ErrorFixture> {
        std::fs::create_dir_all(repo).map_err(|e| ErrorFixture(e.to_string()))?;
        super::run(repo, &["init", "-q", "-b", "main"])?;
        super::persist_identity(repo)?;
        write(repo, file, content)?;
        super::run(repo, &["add", "-A"])?;
        super::run(repo, &["commit", "-qm", "base"])?;
        super::run(repo, &["rev-parse", "HEAD"])
    }

    /// Overwrites `file`, commits; returns the new sha.
    pub fn commit_file(
        repo: &Path,
        file: &str,
        content: &str,
        message: &str,
    ) -> Result<String, ErrorFixture> {
        write(repo, file, content)?;
        super::run(repo, &["add", "-A"])?;
        super::run(repo, &["commit", "-qm", message])?;
        super::run(repo, &["rev-parse", "HEAD"])
    }

    /// Creates `branch` from HEAD and switches to it.
    pub fn branch(repo: &Path, branch: &str) -> Result<(), ErrorFixture> {
        super::run(repo, &["checkout", "-qb", branch]).map(|_| ())
    }

    /// Switches to an existing branch or ref.
    pub fn checkout(repo: &Path, dest: &str) -> Result<(), ErrorFixture> {
        super::run(repo, &["checkout", "-q", dest]).map(|_| ())
    }

    /// Tree hash of `rev`.
    pub fn tree(repo: &Path, rev: &str) -> Result<String, ErrorFixture> {
        super::run(repo, &["rev-parse", &format!("{rev}^{{tree}}")])
            .map(|s| s.lines().next().unwrap_or("").to_string())
    }

    /// Commit sha of `rev`.
    pub fn commit(repo: &Path, rev: &str) -> Result<String, ErrorFixture> {
        super::run(repo, &["rev-parse", rev]).map(|s| s.lines().next().unwrap_or("").to_string())
    }

    /// Bare remote with `main` pushed, plus a clone; returns `(bare, clone)`.
    pub fn with_remote(base: &Path, name: &str) -> Result<(PathBuf, PathBuf), ErrorFixture> {
        let bare = base.join(format!("{name}-origin"));
        let clone = base.join(format!("{name}-clone"));
        std::fs::create_dir_all(&bare).map_err(|e| ErrorFixture(e.to_string()))?;
        super::run(&bare, &["init", "-q", "--bare", "-b", "main"])?;
        let seed = base.join(format!("{name}-seed"));
        let main = init(&seed, "f.txt", "base\n")?;
        super::run(
            &seed,
            &["remote", "add", "origin", &crate::fs::url_git_local(&bare)],
        )?;
        super::run(&seed, &["push", "-q", "origin", "main"])?;
        let _ = main;
        super::run(
            base,
            &[
                "clone",
                "-q",
                &crate::fs::url_git_local(&bare),
                &crate::fs::ruta_externa(&clone),
            ],
        )?;
        // A clone does not inherit the seed's local config.
        super::persist_identity(&clone)?;
        Ok((bare, clone))
    }

    fn write(repo: &Path, file: &str, content: &str) -> Result<(), ErrorFixture> {
        let path = repo.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| ErrorFixture(e.to_string()))?;
        }
        std::fs::write(path, content).map_err(|e| ErrorFixture(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::{escaped_path, quoted_path, template_build_count, Builder, Repo};
    use std::path::Path;

    #[test]
    fn two_repos_are_independent() {
        let a = Repo::new().unwrap();
        let b = Repo::new().unwrap();
        std::fs::write(a.app().join("solo-a.txt"), "a").unwrap();
        assert!(a.app().join("solo-a.txt").exists());
        assert!(
            !b.app().join("solo-a.txt").exists(),
            "each test gets its copy"
        );
    }

    #[test]
    fn template_is_built_once_per_binary() {
        let _a = Repo::new().unwrap();
        let _b = Repo::new().unwrap();
        assert_eq!(
            template_build_count(),
            1,
            "the template is built once per process"
        );
    }

    #[test]
    fn builder_writes_config_files_branch_and_commit() {
        let repo = Repo::with(
            Builder::new()
                .config("gate = \"true\"\n")
                .file("a.txt", "a")
                .branch("extra")
                .commit("more"),
        )
        .unwrap();
        assert!(repo.app().join(".agent-relay/proyecto.toml").is_file());
        assert_eq!(
            std::fs::read_to_string(repo.app().join("a.txt")).unwrap(),
            "a"
        );
        assert!(repo.git(&["rev-parse", "--verify", "extra"]).is_ok());
        assert!(repo.git(&["rev-parse", "--verify", "origin/main"]).is_ok());
        let head = repo.git(&["rev-parse", "HEAD"]).unwrap();
        assert_eq!(head, repo.head());
        assert!(repo.git(&["log", "--format=%s"]).unwrap().contains("more"));
    }

    #[test]
    fn quoted_path_round_trips_a_windows_shaped_path_in_toml_and_json() {
        // A synthetic drive-shaped path (not a real temp dir): on Windows
        // `ruta_externa` spells it with slashes; elsewhere the serializer
        // escapes every backslash. Either way both formats read it back.
        let path = Path::new("C:\\Users\\someone\\Temp\\con \"comillas\"\\ficha");
        let expected = crate::fs::ruta_externa(path);
        let parsed: String = serde_json::from_str(&quoted_path(path)).unwrap();
        assert_eq!(parsed, expected);
        let toml: toml::Value = toml::from_str(&format!("ruta = {}\n", quoted_path(path))).unwrap();
        assert_eq!(toml["ruta"].as_str(), Some(expected.as_str()));
        assert_eq!(
            escaped_path(path),
            quoted_path(path)[1..quoted_path(path).len() - 1]
        );
        assert!(escaped_path(path).contains("\\\""), "inner quotes escaped");
    }

    #[test]
    fn repo_is_removed_on_drop() {
        let path = {
            let repo = Repo::new().unwrap();
            repo.base().to_path_buf()
        };
        assert!(!path.exists(), "the copy does not stay in the temp dir");
    }

    /// Commits with a bare `git` (no fixture environment, no global
    /// config): only the repo's persisted local identity can satisfy it.
    fn bare_commit(dir: &std::path::Path) {
        std::fs::write(dir.join("bare.txt"), "x").unwrap();
        for args in [&["add", "-A"][..], &["commit", "-qm", "bare"][..]] {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", dir.join("absent-global-config"))
                .env_remove("GIT_AUTHOR_NAME")
                .env_remove("GIT_AUTHOR_EMAIL")
                .env_remove("GIT_COMMITTER_NAME")
                .env_remove("GIT_COMMITTER_EMAIL")
                .env_remove("GIT_AUTHOR_DATE")
                .env_remove("GIT_COMMITTER_DATE")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "bare git {args:?} in {}: {}",
                dir.display(),
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    fn persisted_identity(dir: &std::path::Path) -> (String, String) {
        let get = |key: &str| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["config", "--get", key])
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", dir.join("absent-global-config"))
                .output()
                .unwrap()
        };
        let email = get("user.email");
        let name = get("user.name");
        assert!(email.status.success() && name.status.success());
        (
            String::from_utf8_lossy(&name.stdout).trim().to_string(),
            String::from_utf8_lossy(&email.stdout).trim().to_string(),
        )
    }

    fn assert_fixture_identity(dir: &std::path::Path) {
        assert_eq!(
            persisted_identity(dir),
            (
                super::FIXTURE_NAME.to_string(),
                super::FIXTURE_EMAIL.to_string()
            ),
            "the fixture identity is persisted in the local config of {}",
            dir.display()
        );
        bare_commit(dir);
    }

    #[test]
    fn template_repo_persists_the_fixture_identity() {
        let repo = Repo::new().unwrap();
        assert_fixture_identity(repo.app());
    }

    #[test]
    fn loose_inits_persist_the_fixture_identity() {
        let loose = super::TempDir::new("loose-init").unwrap();
        super::init(loose.path()).unwrap();
        assert_fixture_identity(loose.path());

        let low = super::TempDir::new("loose-git-init").unwrap();
        let dir = low.path().join("repo");
        super::git::init(&dir, "a.txt", "a\n").unwrap();
        assert_fixture_identity(&dir);

        let remote_base = super::TempDir::new("loose-remote").unwrap();
        let (_bare, clone) = super::git::with_remote(remote_base.path(), "r").unwrap();
        assert_fixture_identity(&clone);
    }
}
