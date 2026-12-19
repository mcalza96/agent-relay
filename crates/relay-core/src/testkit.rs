//! Doble comun para tests: un solo reloj y entorno falsos en todo el crate.
//! Un modulo por costado: `repo` arma los repos git de los tests (plantilla
//! una vez por binario y copia por test) y reexporta el `git` de bajo nivel;
//! `github` escribe la forja que las semillas RETRY-* repiten.
#![forbid(unsafe_code)]

pub mod github;
pub mod repo;

pub use repo::git;

use std::path::PathBuf;

/// Ruta del binario `relay` bajo prueba.
///
/// Cargo define `CARGO_BIN_EXE_relay` al compilar los tests de integración de
/// `relay-cli`, no los de este crate: se lee en ejecución y, si el test corre
/// a mano sin esa variable, se usa el `relay` hermano del directorio `deps/`
/// donde vive el binario de test.
pub fn binario() -> PathBuf {
    if let Some(ruta) = std::env::var_os("CARGO_BIN_EXE_relay") {
        return PathBuf::from(ruta);
    }
    crate::entorno::exe_real()
        .and_then(|exe| {
            exe.parent()
                .and_then(std::path::Path::parent)
                .map(std::path::Path::to_path_buf)
        })
        .map_or_else(|| PathBuf::from("relay"), |dir| dir.join("relay"))
}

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
