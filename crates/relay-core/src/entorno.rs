//! Entorno y reloj como traits inyectables: nada de `std::env` ni reloj real
//! fuera de este modulo. Un solo doble comun en [`testkit`].

use crate::evento::Instante;

/// Reloj monotono del motor: descuenta el reposo, lo pone quien lo inyecta.
pub trait Reloj {
    /// Momento actual en RFC 3339.
    fn ahora(&self) -> Instante;
}

/// Entorno (variables, casa, sesion): se inyecta, no se hereda.
pub trait Entorno {
    /// Una variable del entorno del lanzador.
    fn var(&self, nombre: &str) -> Option<String>;
}

/// Entorno real del proceso. El unico punto con `std::env` del workspace.
pub struct Sistema;

impl Entorno for Sistema {
    fn var(&self, nombre: &str) -> Option<String> {
        std::env::var(nombre).ok()
    }
}

impl Reloj for Sistema {
    fn ahora(&self) -> Instante {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // Dias a fecha civil (algoritmo de Hinnant): sin reloj externo.
        let dias = (secs / 86_400) as i64 + 719_468;
        let era = dias.div_euclid(146_097);
        let dia_era = dias.rem_euclid(146_097);
        let anyo_era = (dia_era - dia_era / 1_460 + dia_era / 36_524 - dia_era / 146_096) / 365;
        let dia_anyo = dia_era - (365 * anyo_era + anyo_era / 4 - anyo_era / 100);
        let mes_p = (5 * dia_anyo + 2) / 153;
        let dia = (dia_anyo - (153 * mes_p + 2) / 5 + 1) as u32;
        let mes = if mes_p < 10 { mes_p + 3 } else { mes_p - 9 } as u32;
        let anyo = (era * 400 + anyo_era + i64::from(mes <= 2)) as u32;
        let resto = (secs % 86_400) as u32;
        // Válido por construcción (ASCII de 20 caracteres con `T`): la reserva
        // solo existe porque el reloj no puede fallar (M-79, sin `expect`).
        Instante::nuevo(format!(
            "{anyo:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}Z",
            resto / 3_600,
            resto % 3_600 / 60,
            resto % 60,
        ))
        .unwrap_or_else(|_| Instante::epoca())
    }
}

/// A supervised child process: a live handle with an owner, never a bare pid.
///
/// The engine spawns every dev session as a child in its own process group;
/// dropping or stopping it kills the whole group. Pid files on disk only
/// serve to adopt sessions on restart (see `relay-engine::adoptar`).
/// Unit tests use [`testkit::FalsoProceso`]: a scheduled fake `sleep` with
/// no process behind it, driven by the fake clock.
pub trait Proceso {
    /// Operating-system pid, for pid-file adoption only.
    fn pid(&self) -> u32;
    /// Still running. A zombie counts as finished: the owner reaps it.
    fn viva(&self) -> bool;
    /// Kills the whole process group; a noop when already finished.
    fn matar(&mut self);
    /// Advances the liveness clock of the handle; the live child ignores it,
    /// the double moves its fake `sleep` forward. The engine tick calls it.
    fn fijar_ahora(&mut self, _ahora: f64) {}
}

/// Spawns supervised children. The live engine wires `tokio::process` here
/// (RUST-54/55); the quota and adoption already run on this trait.
pub trait Criador {
    /// The child handle this spawner owns.
    type Hijo: Proceso;
    /// Spawns `programa` as a supervised child of the engine.
    fn lanzar(&mut self, programa: &str, args: &[&str]) -> Result<Self::Hijo, String>;
}
/// Doble comun para tests: un solo reloj y entorno falsos en todo el crate.
pub mod testkit {
    use super::{Entorno, Reloj};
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

    use super::{Criador, Proceso};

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
}
