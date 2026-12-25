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

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use thiserror::Error;

/// Fixed identifier the installed binary keeps across versions.
pub const STABLE_IDENTIFIER: &str = "dev.agent-relay.relay";

/// Identity used when the machine config names none: ad-hoc signature, same
/// fixed identifier.
pub const AD_HOC_IDENTITY: &str = "-";

/// Bound of one `cargo build --release` (parity with the Python it replaces).
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(600);

/// Burst coalescing lock, in the skill's git dir: a second [`publish`]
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
        // SKILL-COMPILA-MENOS: an inherited `CARGO_INCREMENTAL=0` overrides
        // `[profile.skill]` outright (the profile's `incremental = true`
        // never reaches rustc), and the generic wrapper variable would
        // re-enable a wrapper the env map below disables. Removed here so
        // the profile governs every skill build, whoever spawned it.
        .env_remove("CARGO_INCREMENTAL")
        .env_remove("CARGO_BUILD_RUSTC_WRAPPER")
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

/// Program that builds the skill binary: [`relay_core::entorno::CARGO`] when
/// set and non-blank (tests inject a fake `cargo` double there), else `cargo`
/// on `PATH` — the production default, so the real build only runs in
/// production.
fn programa_cargo() -> PathBuf {
    match std::env::var(relay_core::entorno::CARGO) {
        Ok(valor) if !valor.trim().is_empty() => PathBuf::from(valor.trim()),
        _ => PathBuf::from("cargo"),
    }
}

/// Builds the skill (`cargo build --profile skill --bin relay` in `skill`) with [`BUILD_TIMEOUT`].
pub fn compile(skill: &Path) -> Result<PathBuf, Error> {
    compile_in(skill, &programa_cargo(), BUILD_TIMEOUT)
}

/// [`compile`] with its program and bound injected (tests).
///
/// The child inherits the caller's environment plus the marks added
/// below (`BUILD_HEAD`, `SLOT_HELD`) and two normalizations
/// (SKILL-COMPILA-MENOS: the inherited rustc wrapper is emptied and
/// `CARGO_INCREMENTAL` is removed in [`desovar`], so an `entorno_dev`
/// wrapper or a gate's `CARGO_INCREMENTAL=0` cannot defeat the profile's
/// incremental build), at niceness [`NICE_BUILD`]
/// (fail-open without `nice`). It does not read the skill's `[resources]`:
/// the installed copy has no `local.toml`, so applying its
/// `[resources.cache]` env would restart the shared cache server without
/// the machine's declared size, and the `skill` profile is incremental
/// with its own `target` anyway. It never queues for
/// the heavy slot (SKILL-SIN-RANURA, dueño 2026-12-15): the incremental
/// build takes seconds, and waiting behind the gate queue made every
/// install time out, so merged fixes never reached the skill. `timeout`
/// bounds the compilation alone; past it the whole tree is ended, so no
/// descendant outlives the attempt.
pub fn compile_in(skill: &Path, cargo: &Path, timeout: Duration) -> Result<PathBuf, Error> {
    if !skill.is_dir() {
        return Err(Error::Build {
            step: "spawn",
            detail: format!("not a skill checkout: {}", skill.display()),
        });
    }
    // Only the marks and the wrapper normalization below are added;
    // everything else is inherited.
    let mut env = BTreeMap::new();
    // The binary declares the HEAD it was built from (`relay --build-head`):
    // a separate mark file could advance without the binary changing, so
    // the only truth is baked in here. Without a resolvable HEAD the empty
    // value still overrides any inherited one (fail closed: `--build-head`
    // prints nothing and the next freshness check recompiles).
    env.insert(
        relay_core::entorno::BUILD_HEAD.to_string(),
        cabeza(skill).unwrap_or_default(),
    );
    // The shim under `cargo` sees a slot already held and runs straight
    // through: the skill build is outside the slot queue.
    env.insert(
        relay_core::entorno::SLOT_HELD.to_string(),
        "skill".to_string(),
    );
    // SKILL-COMPILA-MENOS: no rustc wrapper in the skill build, whatever
    // the caller (or this tree's `.cargo/config.toml`) declares. Through
    // the shared cache, each dirty crate recompiles in full instead of
    // reusing this target's incremental state — measured per merge, that
    // turns a seconds-long rebuild into minutes of CPU. The empty value
    // disables the wrapper from env and config alike (the generic
    // `CARGO_BUILD_RUSTC_WRAPPER` is removed in [`desovar`]); with no
    // wrapper, `[profile.skill] incremental = true` governs.
    env.insert("RUSTC_WRAPPER".to_string(), String::new());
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
    let inicio = std::time::Instant::now();
    let estado = loop {
        match hijo.try_wait().map_err(|e| Error::Build {
            step: "build",
            detail: e.to_string(),
        })? {
            Some(estado) => break estado,
            None => {
                if inicio.elapsed() >= timeout {
                    let detencion = relay_core::proceso::terminar_arbol(hijo.id() as i32);
                    let _ = hijo.kill();
                    let _ = hijo.wait();
                    let _ = std::fs::remove_file(&log);
                    let razon = detencion
                        .razon()
                        .map(|r| format!("; detención sin prueba: {r}"))
                        .unwrap_or_default();
                    return Err(Error::Build {
                        step: "timeout",
                        detail: format!(
                            "cargo build --profile {PERFIL} past {}s{razon}",
                            timeout.as_secs()
                        ),
                    });
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    };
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
    let destino = relay_core::fs::ruta_programa_instalado(skill);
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

/// Builds, installs and signs the skill binary in one step.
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
///
/// An empty path is refused here: every lookup below would resolve against
/// the current directory.
pub fn publish(skill: &Path, identity: Option<&str>) -> Result<Published, Error> {
    if skill.as_os_str().is_empty() {
        return Err(Error::Build {
            step: "spawn",
            detail: "not a skill checkout: empty path".to_string(),
        });
    }
    publish_in(skill, identity, &programa_cargo(), BUILD_TIMEOUT)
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
    if candado.lock().is_err() {
        return publicar(skill, identity, cargo, timeout);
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
    // INSTALAR-SIN-RESTOS: only once compile, install and signing all
    // succeeded (still under the build lock when there is a git dir),
    // drop the stale incremental dirs of previous builds. Best-effort:
    // `trim_incremental_restos` never errors, so a failed removal here
    // can never fail the installation.
    let _ = relay_core::fs::trim_incremental_restos(&skill.join("target").join(PERFIL));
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
    let binario = relay_core::fs::ruta_programa_instalado(skill);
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
    let binario = relay_core::fs::ruta_programa_instalado(skill);
    binario.is_file().then_some(binario)
}
