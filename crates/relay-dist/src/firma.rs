//! Stable build, install and signing of the skill binary
//! (RUST-FIRMA-ESTABLE).
//!
//! macOS remembers privacy (TCC) permissions per signing identity, and every
//! `cargo build --release` used to produce a fresh ad-hoc `cdhash`, so each
//! merge looked like a new app asking for everything again. This module keeps
//! one binary in use (`<skill>/bin/relay`, published with an atomic rename)
//! and signs it with a fixed identifier (`dev.agent-relay.relay`), so the
//! identity survives version changes. The signing identity itself comes from
//! the machine config (`[dist] codesign_identity`, read via `relay-config`);
//! without one the signature is ad-hoc but the identifier stays fixed.
//!
//! Signing is macOS-only: anywhere else, or without `codesign` on `PATH`,
//! the install finishes unsigned with a warning (fail-open). A `codesign`
//! that runs and fails is an error instead: a misconfigured identity must be
//! loud, or every sync would merge and roll back in silence.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;

/// Fixed identifier the installed binary keeps across versions.
pub const STABLE_IDENTIFIER: &str = "dev.agent-relay.relay";

/// Identity used when the machine config names none: ad-hoc signature, same
/// fixed identifier.
pub const AD_HOC_IDENTITY: &str = "-";

/// Bound of one `cargo build --release` (parity with the Python it replaces).
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(600);

/// Burst coalescing lock, in the skill's git dir: a second `publish_binary`
/// arriving mid-build waits here instead of compiling in parallel; when the
/// running build finishes it reuses the binary when the installed binary
/// already declares `HEAD` (`--build-head`), or compiles exactly once at
/// the latest head.
const BLOQUEO_BUILD: &str = "relay-bin-build.lock";

/// Niceness of the build process: low priority, fail-open (without `nice` on
/// `PATH` the build runs as today).
const NICE_BUILD: &str = "10";

/// Sequence numbering concurrent build logs: every `compile_in` call gets
/// its own log, so parallel builds (or tests) never share and delete each
/// other's stderr capture.
static BUILD_SEQ: AtomicU64 = AtomicU64::new(0);

/// Cargo profile of the skill build (`[profile.skill]` in the workspace).
pub const PERFIL: &str = "skill";

/// Set by an interactive caller (`skill_al_dia --forzar`): someone is
/// waiting on this build, so it runs at normal priority.
static SIN_NICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The next builds of this process run without `nice` (interactive caller).
pub fn sin_nice() {
    SIN_NICE.store(true, Ordering::Relaxed);
}

/// Project resources for the build: `[resources.cache]` (shared cache env,
/// e.g. `RUSTC_WRAPPER`) plus `[resources.heavy]` (slot shims first on
/// `PATH`, so a `cargo` found through `PATH` takes a machine slot instead
/// of running parallel to other heavy builds), read from the skill's
/// `proyecto.toml`.
///
/// Empty without `[resources]` (or with an unreadable config): the child
/// then inherits everything exactly as today. Fail-open everywhere: a
/// missing cache program or an unwritable dir only warns, the build runs.
fn entorno_recursos(skill: &Path) -> (BTreeMap<String, String>, Vec<String>) {
    match relay_config::proyecto::leer(skill) {
        Ok(config) => relay_config::proyecto::cache_env(&config),
        Err(_) => (BTreeMap::new(), Vec::new()),
    }
}

/// `nice` on `PATH`, if lowering the build priority is possible.
fn hay_nice() -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("nice"))
            .any(|candidato| candidato.is_file())
    })
}

/// Spawns `cargo build --profile skill --bin relay` in `skill` with `env`: at niceness
/// [`NICE_BUILD`] through `nice -n`, or directly when `nice` is missing
/// (fail-open, same command line as today).
fn desovar(
    cargo: &Path,
    skill: &Path,
    env: &BTreeMap<String, String>,
    salida: File,
    error: File,
) -> Result<std::process::Child, Error> {
    let mut comando = if !SIN_NICE.load(Ordering::Relaxed) && hay_nice() {
        let mut bajo = Command::new("nice");
        bajo.arg("-n").arg(NICE_BUILD).arg(cargo);
        bajo
    } else {
        Command::new(cargo)
    };
    comando
        .args(["build", "--profile", PERFIL, "--bin", "relay"])
        .current_dir(skill)
        .envs(env)
        .stdout(Stdio::from(salida))
        .stderr(Stdio::from(error));
    comando.spawn().map_err(|e| Error::Build {
        step: "spawn",
        detail: format!("cannot run {} ({e})", cargo.display()),
    })
}

/// What can fail while building, installing or signing the skill binary.
#[derive(Debug, Error)]
pub enum Error {
    /// `cargo build --release` failed, timed out or left no binary.
    #[error("build {step}: {detail}")]
    Build {
        /// Step being performed (`spawn`, `build`, `timeout`).
        step: &'static str,
        /// First stderr line, or the OS detail.
        detail: String,
    },
    /// The atomic publish of `bin/relay` failed.
    #[error("install {step}: {detail}")]
    Install {
        /// Step being performed (`copy`, `mode`, `publish`).
        step: &'static str,
        /// OS detail.
        detail: String,
    },
    /// `codesign` ran and refused the binary.
    #[error("sign {binary}: {detail}")]
    Sign {
        /// Binary `codesign` refused.
        binary: String,
        /// First stderr line, or the OS detail.
        detail: String,
    },
}

/// How the signing of one binary ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signature {
    /// `codesign` ran: the identity it signed with.
    Signed {
        /// Configured identity, or [`AD_HOC_IDENTITY`].
        identity: String,
    },
    /// No signature: the install still finished (fail-open).
    Skipped {
        /// Why nothing was signed (no macOS, no `codesign`).
        reason: String,
    },
}

/// The published skill binary and how its signing ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    /// Installed `<skill>/bin/relay`.
    pub binary: PathBuf,
    /// Signing outcome.
    pub signature: Signature,
}

/// Builds the skill (`cargo build --profile skill --bin relay` in `skill`) with [`BUILD_TIMEOUT`].
pub fn compile(skill: &Path) -> Result<PathBuf, Error> {
    compile_in(skill, Path::new("cargo"), BUILD_TIMEOUT)
}

/// Slot a skill build pre-takes before compiling: slot dir and budget.
/// `None` (production) resolves the machine slot dir; tests pass their own.
#[derive(Debug, Clone)]
pub struct BuildSlot {
    /// Slot lock dir ([`relay_gate::ranuras::dir_ranuras`] in production).
    pub dir: PathBuf,
    /// Slot budget ([`relay_gate::ranuras::limite_maquina`] in production).
    pub limit: usize,
}

/// Whether `cargo` resolves through `PATH` (a bare name): only then can the
/// slot shims intercept it; an absolute or `./`-relative path bypasses them.
fn cargo_por_path(cargo: &Path) -> bool {
    cargo.components().count() == 1
}

/// Whether the child `cargo` runs through the slot shims: its `PATH` names
/// the shim dir, so without a pre-taken slot the shim would wait inside the
/// build timeout.
fn cargo_por_ranura(env: &BTreeMap<String, String>) -> bool {
    let por_env = env.get("PATH").map(String::as_str).unwrap_or("");
    if por_env.contains(relay_config::pesado::SHIMS) {
        return true;
    }
    std::env::var_os("PATH")
        .is_some_and(|path| path.to_string_lossy().contains(relay_config::pesado::SHIMS))
}

/// Slot the build pre-takes with skill priority (SKILL-INSTALA-SIN-COLA):
/// the machine slot when the child `cargo` would wait in a shim, the given
/// one in tests, `None` when no slot applies. The wait happens here, before
/// the clock starts, so [`BUILD_TIMEOUT`] bounds only the compilation — a
/// slot wait longer than the limit never cuts the build.
fn tomar_ranura(
    cargo: &Path,
    env: &BTreeMap<String, String>,
    slot: Option<&BuildSlot>,
) -> Result<Option<relay_gate::ranuras::Ranura>, Error> {
    let (dir, limite) = match slot {
        Some(dado) => (dado.dir.clone(), dado.limit),
        None => {
            if !cargo_por_path(cargo) || !cargo_por_ranura(env) {
                return Ok(None);
            }
            let Some(casa) = relay_core::entorno::casa() else {
                return Ok(None);
            };
            (
                relay_gate::ranuras::dir_ranuras(&casa),
                relay_gate::ranuras::limite_maquina(&casa),
            )
        }
    };
    let mut aviso = |_: usize| {
        eprintln!("relay: esperando una ranura pesada para compilar la skill");
    };
    match relay_gate::ranuras::take_slot_skill(&dir, limite, Duration::from_millis(500), &mut aviso)
    {
        Ok(ranura) => Ok(Some(ranura)),
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Err(Error::Build {
            step: "slot",
            detail: "slot wait abandoned: launcher gone".to_string(),
        }),
        Err(e) => {
            // Fail open like the shim: without a slot the build still runs.
            eprintln!("relay: sin ranura ({e}); compila sin esperar");
            Ok(None)
        }
    }
}

/// [`compile`] with its program and bound injected (tests).
///
/// The child runs with the skill's `[resources]` env ([`entorno_recursos`])
/// at niceness [`NICE_BUILD`] (fail-open without `nice`). The machine slot
/// (when the shims route `cargo` through one) is pre-taken here with skill
/// priority, before the clock starts: `timeout` bounds only the compilation.
/// See [`compile_in_with_slot`] for the slot-injecting variant.
pub fn compile_in(skill: &Path, cargo: &Path, timeout: Duration) -> Result<PathBuf, Error> {
    compile_in_with_slot(skill, cargo, timeout, None)
}

/// [`compile_in`] with the pre-taken slot's dir and budget injected (tests):
/// `Some` pre-takes there with skill priority, `None` resolves the machine
/// slot like production.
pub fn compile_in_with_slot(
    skill: &Path,
    cargo: &Path,
    timeout: Duration,
    slot: Option<&BuildSlot>,
) -> Result<PathBuf, Error> {
    if !skill.is_dir() {
        return Err(Error::Build {
            step: "spawn",
            detail: format!("not a skill checkout: {}", skill.display()),
        });
    }
    let (mut env, avisos) = entorno_recursos(skill);
    for aviso in &avisos {
        eprintln!("warning: {aviso}");
    }
    // The binary declares the HEAD it was built from (`relay --build-head`):
    // a separate mark file could advance without the binary changing, so
    // the only truth is baked in here. Without a resolvable HEAD the empty
    // value still overrides any inherited one (fail closed: `--build-head`
    // prints nothing and the next freshness check recompiles).
    env.insert(
        "RELAY_BUILD_HEAD".to_string(),
        cabeza(skill).unwrap_or_default(),
    );
    // The slot is already held when one applies (skill priority, taken
    // above): the child inherits the hold and its shim runs straight
    // through instead of waiting for a second slot. The skill marker is
    // always set for a shim-routed child, so a fail-open pre-take (no slot
    // held) still waits with skill priority instead of as a dev.
    let ranura = tomar_ranura(cargo, &env, slot)?;
    if ranura.is_some() {
        env.insert(relay_gate::ranuras::HELD_ENV.to_string(), "1".to_string());
    }
    if cargo_por_path(cargo) && cargo_por_ranura(&env) {
        env.insert(relay_core::entorno::SLOT_SKILL.to_string(), "1".to_string());
    }
    let log = std::env::temp_dir().join(format!(
        "relay-build-{}-{}.log",
        std::process::id(),
        BUILD_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let salida = std::fs::File::create(&log).map_err(|e| Error::Build {
        step: "spawn",
        detail: e.to_string(),
    })?;
    let error = salida.try_clone().map_err(|e| Error::Build {
        step: "spawn",
        detail: e.to_string(),
    })?;
    let mut hijo = desovar(cargo, skill, &env, salida, error)?;
    // The clock starts at slot acquisition (here): a slot wait longer than
    // `timeout` never cuts the build, only the compilation is bounded.
    let inicio = Instant::now();
    let estado = loop {
        match hijo.try_wait().map_err(|e| Error::Build {
            step: "build",
            detail: e.to_string(),
        })? {
            Some(estado) => break estado,
            None => {
                if inicio.elapsed() >= timeout {
                    // Kill the whole tree, not the direct child: the build
                    // may run under `nice` or a shim, and killing only the
                    // wrapper orphans the compile over the same directory.
                    if let Ok(pid) = i32::try_from(hijo.id()) {
                        relay_core::proceso::terminar_arbol(pid);
                    }
                    let _ = hijo.wait();
                    let _ = std::fs::remove_file(&log);
                    return Err(Error::Build {
                        step: "timeout",
                        detail: format!(
                            "cargo build --profile {PERFIL} past {}s",
                            timeout.as_secs()
                        ),
                    });
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    };
    drop(ranura);
    let texto = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    if !estado.success() {
        return Err(Error::Build {
            step: "build",
            detail: primera_linea(&texto),
        });
    }
    let binario = skill.join("target").join(PERFIL).join("relay");
    if !binario.is_file() {
        return Err(Error::Build {
            step: "build",
            detail: format!("no built binary: {}", binario.display()),
        });
    }
    Ok(binario)
}

/// First non-blank log line, or `failed` when the log says nothing.
fn primera_linea(texto: &str) -> String {
    texto
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("failed")
        .to_string()
}

/// Publishes `source` as `<skill>/bin/relay` with an atomic rename: a reader
/// never sees a half-written binary.
///
/// The copy lands on `relay.tmp` in the same directory and swaps in with one
/// rename; any failure removes the temp and leaves the previous binary (or
/// its absence) untouched.
pub fn install(source: &Path, skill: &Path) -> Result<PathBuf, Error> {
    let destino = skill.join("bin").join("relay");
    let temporal = destino.with_extension("tmp");
    let instalar = |step: &'static str| move |detail: String| Error::Install { step, detail };
    if let Some(padre) = destino.parent() {
        std::fs::create_dir_all(padre)
            .map_err(|e| instalar("copy")(format!("{} ({e})", padre.display())))?;
    }
    let copiado = std::fs::copy(source, &temporal).map_err(|e| {
        let _ = std::fs::remove_file(&temporal);
        instalar("copy")(format!("{} ({e})", source.display()))
    });
    let _copiado = copiado?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temporal, std::fs::Permissions::from_mode(0o755)).map_err(
            |e| {
                let _ = std::fs::remove_file(&temporal);
                instalar("mode")(e.to_string())
            },
        )?;
    }
    if let Err(e) = std::fs::rename(&temporal, &destino) {
        let _ = std::fs::remove_file(&temporal);
        return Err(instalar("publish")(e.to_string()));
    }
    Ok(destino)
}

/// Signs `binary` with `identity` (or ad-hoc), always under
/// [`STABLE_IDENTIFIER`]; skips with a reason off macOS or without
/// `codesign` (fail-open, the install continues).
pub fn sign(binary: &Path, identity: Option<&str>) -> Result<Signature, Error> {
    sign_with(
        binary,
        identity,
        find_codesign().as_deref(),
        cfg!(target_os = "macos"),
    )
}

/// [`sign`] with its `codesign` lookup and platform injected (tests).
pub fn sign_with(
    binary: &Path,
    identity: Option<&str>,
    codesign: Option<&Path>,
    macos: bool,
) -> Result<Signature, Error> {
    if !macos {
        return Ok(Signature::Skipped {
            reason: "not macOS: installed unsigned".to_string(),
        });
    }
    let Some(codesign) = codesign else {
        return Ok(Signature::Skipped {
            reason: "codesign not on PATH: installed unsigned".to_string(),
        });
    };
    let identidad = identity
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(AD_HOC_IDENTITY);
    let salida = Command::new(codesign)
        .args([
            "--force",
            "--sign",
            identidad,
            "--identifier",
            STABLE_IDENTIFIER,
        ])
        .arg(binary)
        .output()
        .map_err(|e| Error::Sign {
            binary: binary.to_string_lossy().into_owned(),
            detail: e.to_string(),
        })?;
    if !salida.status.success() {
        return Err(Error::Sign {
            binary: binary.to_string_lossy().into_owned(),
            detail: primera_linea(&String::from_utf8_lossy(&salida.stderr)),
        });
    }
    Ok(Signature::Signed {
        identity: identidad.to_string(),
    })
}

/// `codesign` on `PATH`, if any.
fn find_codesign() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join("codesign"))
        .find(|candidato| candidato.is_file())
}

/// Builds, installs and signs the skill binary in one step (the bridge op).
///
/// `identity` is the machine `[dist] codesign_identity` (`None` signs
/// ad-hoc); the binary is signed after the install, so the file macOS
/// remembers is exactly `bin/relay`.
///
/// One build per burst: concurrent calls serialize on a lock in the
/// skill's git dir. A waiter reuses the installed binary when it already
/// declares `HEAD` (`--build-head`), or compiles exactly once at the
/// latest head; without a git dir (or an unusable lock) it builds
/// directly, as today.
pub fn publish(skill: &Path, identity: Option<&str>) -> Result<Published, Error> {
    publish_in(skill, identity, Path::new("cargo"), BUILD_TIMEOUT)
}

/// [`publish`] with its program and bound injected (tests).
pub fn publish_in(
    skill: &Path,
    identity: Option<&str>,
    cargo: &Path,
    timeout: Duration,
) -> Result<Published, Error> {
    let Some(gitdir) = git_dir(skill) else {
        return publicar(skill, identity, cargo, timeout);
    };
    let Ok(candado) = File::create(gitdir.join(BLOQUEO_BUILD)) else {
        return publicar(skill, identity, cargo, timeout);
    };
    // One build per burst: the second concurrent publish waits on the first
    // up to `timeout`, then exits with «instalación en curso» instead of
    // compiling twice or hanging forever. A lock that cannot be probed
    // builds directly, as today (fail open).
    let tope = Instant::now() + timeout;
    loop {
        match relay_core::fs::try_acquire(&candado) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= tope {
                    return Err(Error::Install {
                        step: "lock",
                        detail: "instalación en curso".to_string(),
                    });
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return publicar(skill, identity, cargo, timeout),
        }
    }
    let _dueño = candado;
    if let Some(vigente) = binario_vigente(skill) {
        let signature = sign(&vigente, identity)?;
        return Ok(Published {
            binary: vigente,
            signature,
        });
    }
    publicar(skill, identity, cargo, timeout)
}

/// Compiles, installs and signs: the single build path every publish uses.
fn publicar(
    skill: &Path,
    identity: Option<&str>,
    cargo: &Path,
    timeout: Duration,
) -> Result<Published, Error> {
    let fuente = compile_in(skill, cargo, timeout)?;
    let binary = install(&fuente, skill)?;
    let signature = sign(&binary, identity)?;
    Ok(Published { binary, signature })
}

/// Git dir of the skill checkout: `.git` itself, or the linked dir a
/// worktree `.git` file points at.
fn git_dir(skill: &Path) -> Option<PathBuf> {
    let entrada = skill.join(".git");
    if entrada.is_dir() {
        return Some(entrada);
    }
    let texto = std::fs::read_to_string(&entrada).ok()?;
    let resto = texto.trim().strip_prefix("gitdir: ")?;
    let ruta = PathBuf::from(resto);
    Some(if ruta.is_absolute() {
        ruta
    } else {
        skill.join(ruta)
    })
}

/// Current `HEAD` of the skill checkout, if git resolves it.
fn cabeza(skill: &Path) -> Option<String> {
    let salida = relay_core::entorno::entorno_git()
        .arg("rev-parse")
        .arg("HEAD")
        .current_dir(skill)
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

/// HEAD the installed `<skill>/bin/relay` declares (`--build-head`):
/// `None` when it fails, prints nothing, or is not runnable (an old binary
/// without the flag) — every caller fails closed towards recompiling.
pub fn build_head(skill: &Path) -> Option<String> {
    let binario = skill.join("bin").join("relay");
    let salida = Command::new(&binario).arg("--build-head").output().ok()?;
    if !salida.status.success() {
        return None;
    }
    let texto = String::from_utf8_lossy(&salida.stdout).trim().to_string();
    (!texto.is_empty()).then_some(texto)
}

/// Installed `<skill>/bin/relay` when it declares `HEAD`: a publish
/// arriving right after a finished build reuses it instead of compiling
/// the same head twice.
fn binario_vigente(skill: &Path) -> Option<PathBuf> {
    let head = cabeza(skill)?;
    if build_head(skill).as_deref() != Some(head.as_str()) {
        return None;
    }
    let binario = skill.join("bin").join("relay");
    binario.is_file().then_some(binario)
}

/// Reads an optional string field from a bridge payload.
fn texto_de(carga: &Value, clave: &str) -> String {
    carga
        .get(clave)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Serves the `skill.publish_binary` bridge call; `Err` is a usage error.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "skill: payload carries {\"op\": …}".to_string())?;
    match op {
        "skill.publish_binary" => {
            let skill = texto_de(payload, "skill");
            if skill.trim().is_empty() {
                return Err("skill: payload carries {\"skill\": …}".to_string());
            }
            let skill = Path::new(&skill);
            let identity = relay_config::codesign_identity();
            let hecho = publish(skill, identity.as_deref()).map_err(|e| e.to_string())?;
            let (signed, notice) = match &hecho.signature {
                Signature::Signed { identity } => (true, format!("signed as {identity}")),
                Signature::Skipped { reason } => (false, reason.clone()),
            };
            Ok(serde_json::json!({
                "binary": hecho.binary.to_string_lossy(),
                "signed": signed,
                "identity": match &hecho.signature {
                    Signature::Signed { identity } => identity.clone(),
                    Signature::Skipped { .. } => AD_HOC_IDENTITY.to_string(),
                },
                "notice": notice,
            }))
        }
        _ => Err(format!("skill: unknown op ({op})")),
    }
}
