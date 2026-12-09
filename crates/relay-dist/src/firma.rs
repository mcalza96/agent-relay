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
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use thiserror::Error;

/// Fixed identifier the installed binary keeps across versions.
pub const STABLE_IDENTIFIER: &str = "dev.agent-relay.relay";

/// Identity used when the machine config names none: ad-hoc signature, same
/// fixed identifier.
pub const AD_HOC_IDENTITY: &str = "-";

/// Bound of one `cargo build --release` (parity with the Python it replaces).
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(600);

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

/// Builds the skill (`cargo build --release` in `skill`) with [`BUILD_TIMEOUT`].
pub fn compile(skill: &Path) -> Result<PathBuf, Error> {
    compile_in(skill, Path::new("cargo"), BUILD_TIMEOUT)
}

/// [`compile`] with its program and bound injected (tests).
pub fn compile_in(skill: &Path, cargo: &Path, timeout: Duration) -> Result<PathBuf, Error> {
    if !skill.is_dir() {
        return Err(Error::Build {
            step: "spawn",
            detail: format!("not a skill checkout: {}", skill.display()),
        });
    }
    let log = std::env::temp_dir().join(format!("relay-build-{}.log", std::process::id()));
    let salida = std::fs::File::create(&log).map_err(|e| Error::Build {
        step: "spawn",
        detail: e.to_string(),
    })?;
    let error = salida.try_clone().map_err(|e| Error::Build {
        step: "spawn",
        detail: e.to_string(),
    })?;
    let mut hijo = Command::new(cargo)
        .arg("build")
        .arg("--release")
        .current_dir(skill)
        .stdout(Stdio::from(salida))
        .stderr(Stdio::from(error))
        .spawn()
        .map_err(|e| Error::Build {
            step: "spawn",
            detail: format!("cannot run {} ({e})", cargo.display()),
        })?;
    let inicio = std::time::Instant::now();
    let estado = loop {
        match hijo.try_wait().map_err(|e| Error::Build {
            step: "build",
            detail: e.to_string(),
        })? {
            Some(estado) => break estado,
            None => {
                if inicio.elapsed() >= timeout {
                    let _ = hijo.kill();
                    let _ = hijo.wait();
                    let _ = std::fs::remove_file(&log);
                    return Err(Error::Build {
                        step: "timeout",
                        detail: format!("cargo build --release past {}s", timeout.as_secs()),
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
    let binario = skill.join("target").join("release").join("relay");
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
pub fn publish(skill: &Path, identity: Option<&str>) -> Result<Published, Error> {
    let fuente = compile(skill)?;
    let binary = install(&fuente, skill)?;
    let signature = sign(&binary, identity)?;
    Ok(Published { binary, signature })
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
