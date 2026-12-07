//! Doble comun para tests: un solo reloj y entorno falsos en todo el crate.
//! Un modulo por costado: `git` levanta repos fixture reales; `github`
//! escribe la forja que las semillas RETRY-* repiten.
#![forbid(unsafe_code)]

pub mod github;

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
    use std::process::Command;

    /// What can fail while building a fixture repo.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ErrorFixture(pub String);

    impl std::fmt::Display for ErrorFixture {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "fixture git: {}", self.0)
        }
    }

    fn correr(repo: &Path, args: &[&str]) -> Result<String, ErrorFixture> {
        let salida = Command::new("git")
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
            &["remote", "add", "origin", &bare.to_string_lossy()],
        )?;
        correr(&semilla, &["push", "-q", "origin", "main"])?;
        let _ = main;
        correr(
            base,
            &[
                "clone",
                "-q",
                &bare.to_string_lossy(),
                &clon.to_string_lossy(),
            ],
        )?;
        Ok((bare, clon))
    }

    fn escribir(repo: &Path, archivo: &str, contenido: &str) -> Result<(), ErrorFixture> {
        std::fs::write(repo.join(archivo), contenido).map_err(|e| ErrorFixture(e.to_string()))
    }
}

use crate::entorno::Puertos;
use std::collections::BTreeMap;

/// One fake process of [`FalsosPuertos`].
#[derive(Clone, Debug)]
pub struct FalsoPid {
    /// `ps -o lstart=` text.
    pub inicio: String,
    /// Resolved cwd.
    pub cwd: String,
    /// Process group.
    pub grupo: u32,
    /// Ports it listens on, with the listen name (`127.0.0.1:3100`).
    pub escucha: Vec<(u16, String)>,
    /// Ignores SIGTERM: stays alive after `terminar`.
    pub terco: bool,
}

/// Fake `ps`/`lsof`/`kill`: a table of processes; SIGTERM removes them.
/// `esperar` only adds to `esperado`, never sleeps.
#[derive(Default)]
pub struct FalsosPuertos {
    /// Live processes by pid.
    pub pids: BTreeMap<u32, FalsoPid>,
    /// Signals sent: (pid, to the group).
    pub senales: Vec<(u32, bool)>,
    /// Seconds the code under test waited.
    pub esperado: f64,
}

impl FalsosPuertos {
    /// Adds a process.
    pub fn con(mut self, pid: u32, proceso: FalsoPid) -> Self {
        self.pids.insert(pid, proceso);
        self
    }
}

impl Puertos for FalsosPuertos {
    fn inicio(&self, pid: u32) -> Result<Option<String>, String> {
        Ok(self.pids.get(&pid).map(|p| p.inicio.clone()))
    }
    fn cwds(&self, pid: u32) -> Result<Vec<String>, String> {
        Ok(self
            .pids
            .get(&pid)
            // An empty cwd stands for one lsof cannot see (deleted directory).
            .filter(|p| !p.cwd.is_empty())
            .map(|p| vec![p.cwd.clone()])
            .unwrap_or_default())
    }
    fn escuchas(&self, puerto: u16) -> Result<Vec<u32>, String> {
        Ok(self
            .pids
            .iter()
            .filter(|(_, p)| p.escucha.iter().any(|(n, _)| *n == puerto))
            .map(|(pid, _)| *pid)
            .collect())
    }
    fn direcciones(&self, pid: u32, puerto: u16) -> Result<Vec<String>, String> {
        Ok(self
            .pids
            .get(&pid)
            .map(|p| {
                p.escucha
                    .iter()
                    .filter(|(n, _)| *n == puerto)
                    .map(|(_, d)| d.clone())
                    .collect()
            })
            .unwrap_or_default())
    }
    fn grupo(&self, pid: u32) -> Option<u32> {
        self.pids.get(&pid).map(|p| p.grupo)
    }
    fn terminar(&mut self, pid: u32, grupo: bool) -> Result<bool, String> {
        let Some(g) = self.grupo(pid) else {
            return Ok(false);
        };
        self.senales.push((pid, grupo));
        let blanco: Vec<u32> = self
            .pids
            .iter()
            .filter(|(p, d)| if grupo { d.grupo == g } else { **p == pid })
            .filter(|(_, d)| !d.terco)
            .map(|(p, _)| *p)
            .collect();
        for p in blanco {
            self.pids.remove(&p);
        }
        Ok(true)
    }
    fn esperar(&mut self, segundos: f64) {
        self.esperado += segundos;
    }
}
