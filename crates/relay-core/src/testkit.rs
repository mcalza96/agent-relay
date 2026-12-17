//! Doble comun para tests: un solo reloj y entorno falsos en todo el crate.
//! Un modulo por costado: `git` levanta repos fixture reales; `github`
//! escribe la forja que las semillas RETRY-* repiten.
#![forbid(unsafe_code)]

pub mod github;
pub mod repo;

pub use repo::git;

use crate::entorno::{Entorno, Reloj};
use crate::evento::Instante;
use std::collections::HashMap;

/// Reloj fijo: siempre la misma hora.
pub struct FalsoReloj(pub &'static str);

impl Reloj for FalsoReloj {
    fn ahora(&self) -> Instante {
        // Hora fija del doble: si alguien la escribe mal, el test lo
        // ve como época en vez de tumbar el harness (M-79, sin `expect`).
        Instante::nuevo(self.0).unwrap_or_else(|_| Instante::epoca())
    }
}

/// Entorno de mapa en memoria.
#[derive(Default)]
pub struct FalsoEntorno {
    vars: HashMap<String, String>,
}

impl FalsoEntorno {
    /// Con una variable prepuesta.
    pub fn con(nombre: &str, valor: &str) -> Self {
        let mut vars = HashMap::new();
        vars.insert(nombre.to_string(), valor.to_string());
        Self { vars }
    }
}

impl Entorno for FalsoEntorno {
    fn var(&self, nombre: &str) -> Option<String> {
        self.vars.get(nombre).cloned()
    }
}

use crate::entorno::{Criador, Proceso};

/// Fake supervised child: a scheduled `sleep` with no process behind it.
///
/// Liveness is a deadline over the fake clock: the test advances `ahora`
/// past `fin` and the child reads as finished, exactly like a `sleep`
/// that ran out. `matar` finishes it at once. Never spawns, never sleeps.
pub struct FalsoProceso {
    pid: u32,
    /// Epoch seconds when the fake sleep ends.
    pub fin: f64,
    /// The test's now; advance it instead of sleeping.
    pub ahora: f64,
    matado: bool,
}

impl FalsoProceso {
    /// A child that runs until killed.
    pub fn nuevo(pid: u32) -> Self {
        Self {
            pid,
            fin: f64::INFINITY,
            ahora: 0.0,
            matado: false,
        }
    }

    /// A fake `sleep` ending at `fin` (epoch seconds of the fake clock).
    pub fn dormido(pid: u32, fin: f64) -> Self {
        Self {
            pid,
            fin,
            ahora: 0.0,
            matado: false,
        }
    }

    /// Advances the fake clock; past `fin` the child reads as finished.
    pub fn avanzar(&mut self, ahora: f64) {
        self.ahora = ahora;
    }
}

impl Proceso for FalsoProceso {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn viva(&self) -> bool {
        !self.matado && self.ahora < self.fin
    }

    fn matar(&mut self) {
        self.matado = true;
    }

    fn fijar_ahora(&mut self, ahora: f64) {
        self.ahora = ahora;
    }
}

/// Fake spawner: hands out `FalsoProceso` handles, counts launches.
///
/// Adopting on restart must not launch (criterion 1): the count proves it.
#[derive(Default)]
pub struct FalsoCriador {
    siguiente: u32,
    /// How many children were spawned so far.
    pub lanzados: u32,
}

impl FalsoCriador {
    /// Spawner yielding pids from `desde`.
    pub fn nuevo(desde: u32) -> Self {
        Self {
            siguiente: desde,
            lanzados: 0,
        }
    }
}

impl Criador for FalsoCriador {
    type Hijo = FalsoProceso;

    fn lanzar(&mut self, _programa: &str, _args: &[&str]) -> Result<FalsoProceso, String> {
        self.lanzados += 1;
        let hijo = FalsoProceso::nuevo(self.siguiente);
        self.siguiente += 1;
        Ok(hijo)
    }
}

/// Fixture repos: real `git` in a caller-owned tempdir, never the checkout.
///
/// The sanctioned git double of the workspace (RUST-42): criterion 2
/// runs the merge queue over these repos (a lagging PR with no overlap
/// integrates without sync; a conflicting one waits with reason).
pub mod git {
    use std::path::{Path, PathBuf};

    /// What can fail while building a fixture repo.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ErrorFixture(pub String);

    impl std::fmt::Display for ErrorFixture {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "fixture git: {}", self.0)
        }
    }

    fn correr(repo: &Path, args: &[&str]) -> Result<String, ErrorFixture> {
        let salida = crate::entorno::entorno_git()
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@local")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@local")
            .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00+00:00")
            .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00+00:00")
            .output()
            .map_err(|e| ErrorFixture(e.to_string()))?;
        if !salida.status.success() {
            return Err(ErrorFixture(
                String::from_utf8_lossy(&salida.stderr).trim().to_string(),
            ));
        }
        Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
    }

    /// `git -C repo args` for a test: panics with git's stderr on failure,
    /// returns trimmed stdout. Commits carry a fixture identity, so a test
    /// repo needs no `user.name` of its own.
    ///
    /// # Panics
    /// When git cannot start or exits non-zero.
    pub fn run(repo: &Path, args: &[&str]) -> String {
        let salida = crate::entorno::entorno_git()
            .arg("-C")
            .arg(repo)
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@local")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@local")
            .output()
            .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
        assert!(
            salida.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&salida.stderr)
        );
        String::from_utf8_lossy(&salida.stdout).trim().to_string()
    }

    /// `git init -b main` plus one committed file; returns the head sha.
    pub fn init(repo: &Path, archivo: &str, contenido: &str) -> Result<String, ErrorFixture> {
        std::fs::create_dir_all(repo).map_err(|e| ErrorFixture(e.to_string()))?;
        correr(repo, &["init", "-q", "-b", "main"])?;
        escribir(repo, archivo, contenido)?;
        correr(repo, &["add", "-A"])?;
        correr(repo, &["commit", "-qm", "base"])?;
        correr(repo, &["rev-parse", "HEAD"])
    }

    /// Overwrite `archivo`, commit; returns the new head sha.
    pub fn cometer(
        repo: &Path,
        archivo: &str,
        contenido: &str,
        mensaje: &str,
    ) -> Result<String, ErrorFixture> {
        escribir(repo, archivo, contenido)?;
        correr(repo, &["add", "-A"])?;
        correr(repo, &["commit", "-qm", mensaje])?;
        correr(repo, &["rev-parse", "HEAD"])
    }

    /// Create and checkout `rama` from HEAD.
    pub fn rama(repo: &Path, rama: &str) -> Result<(), ErrorFixture> {
        correr(repo, &["checkout", "-qb", rama]).map(|_| ())
    }

    /// Checkout an existing branch or ref.
    pub fn ir(repo: &Path, destino: &str) -> Result<(), ErrorFixture> {
        correr(repo, &["checkout", "-q", destino]).map(|_| ())
    }

    /// Tree hash of `rev`.
    pub fn arbol(repo: &Path, rev: &str) -> Result<String, ErrorFixture> {
        correr(repo, &["rev-parse", &format!("{rev}^{{tree}}")])
            .map(|s| s.lines().next().unwrap_or("").to_string())
    }

    /// Commit sha of `rev`.
    pub fn commit(repo: &Path, rev: &str) -> Result<String, ErrorFixture> {
        correr(repo, &["rev-parse", rev]).map(|s| s.lines().next().unwrap_or("").to_string())
    }

    /// Bare remote with `main` pushed, plus a clone; returns `(bare, clon)`.
    pub fn con_remoto(base: &Path, nombre: &str) -> Result<(PathBuf, PathBuf), ErrorFixture> {
        let bare = base.join(format!("{nombre}-origin"));
        let clon = base.join(format!("{nombre}-clone"));
        std::fs::create_dir_all(&bare).map_err(|e| ErrorFixture(e.to_string()))?;
        correr(&bare, &["init", "-q", "--bare", "-b", "main"])?;
        let semilla = base.join(format!("{nombre}-semilla"));
        let main = init(&semilla, "f.txt", "base\n")?;
        correr(
            &semilla,
            &["remote", "add", "origin", &crate::fs::url_git_local(&bare)],
        )?;
        correr(&semilla, &["push", "-q", "origin", "main"])?;
        let _ = main;
        correr(
            base,
            &[
                "clone",
                "-q",
                &crate::fs::url_git_local(&bare),
                &crate::fs::ruta_externa(&clon),
            ],
        )?;
        Ok((bare, clon))
    }

    fn escribir(repo: &Path, archivo: &str, contenido: &str) -> Result<(), ErrorFixture> {
        std::fs::write(repo.join(archivo), contenido).map_err(|e| ErrorFixture(e.to_string()))
    }
}

/// The single-integration-binary layout every `autotests = false` crate keeps:
/// one `tests/it/main.rs` binary, so a stray `tests/*.rs` (or a `tests/it/*.rs`
/// without its `mod` line) would silently neither compile nor run.
pub mod layout {
    use std::collections::BTreeSet;
    use std::path::Path;

    fn names(dir: &Path) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in
            std::fs::read_dir(dir).map_err(|e| format!("cannot list {}: {e}", dir.display()))?
        {
            let entry =
                entry.map_err(|e| format!("cannot read entry in {}: {e}", dir.display()))?;
            out.push(entry.file_name().to_string_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }

    fn mod_lines(main_rs: &str) -> BTreeSet<String> {
        main_rs
            .lines()
            .filter_map(|l| l.trim().strip_prefix("mod ")?.strip_suffix(';'))
            .map(|s| s.trim().to_owned())
            .collect()
    }

    /// `Err` names the drift under `tests_dir`: a root `.rs` other than
    /// `standalone` (a binary declared on purpose), a `tests/it` file without
    /// its `mod` line, or a `mod` line without its file; `fix` is the command
    /// that repairs it.
    pub fn single_binary(tests_dir: &Path, standalone: &[&str], fix: &str) -> Result<(), String> {
        let strays: Vec<String> = names(tests_dir)?
            .into_iter()
            .filter(|n| n.ends_with(".rs") && !standalone.contains(&n.as_str()))
            .collect();
        if !strays.is_empty() {
            return Err(format!(
                "stray test file(s) at {}: {strays:?}; they are NOT built (autotests = false). \
                 For each stray: move it to tests/it/ and add mod <stem>; to tests/it/main.rs \
                 (or run {fix} to do both).",
                tests_dir.display()
            ));
        }
        let it = tests_dir.join("it");
        let files: BTreeSet<String> = names(&it)?
            .into_iter()
            .filter(|n| n.ends_with(".rs") && n != "main.rs")
            .map(|n| n.trim_end_matches(".rs").to_owned())
            .collect();
        let main_rs = std::fs::read_to_string(it.join("main.rs"))
            .map_err(|e| format!("cannot read {}: {e}", it.join("main.rs").display()))?;
        let declared = mod_lines(&main_rs);
        let missing_mod: Vec<&String> = files.difference(&declared).collect();
        let missing_file: Vec<&String> = declared.difference(&files).collect();
        if missing_mod.is_empty() && missing_file.is_empty() {
            return Ok(());
        }
        Err(format!(
            "tests/it/ layout drift: file(s) without `mod` line: {missing_mod:?}, \
             `mod` line(s) without file: {missing_file:?}; regenerate with: {fix}"
        ))
    }
}
