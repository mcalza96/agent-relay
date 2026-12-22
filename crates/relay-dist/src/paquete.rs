//! Release package built by `relay dist build --binario`
//! (RELEASE-PAQUETE-COMPLETO): one `.tar.gz` per platform carrying the
//! installed-skill tree — `bin/relay` plus [`CONTENIDO`] — so a download
//! installs the skill without a clone. The loose platform binaries the
//! workflow already publishes stay as they are: `dist update` of the
//! current release downloads those.
//!
//! The archive is deterministic: fixed zero mtime/uid/gid and stored
//! (uncompressed) deflate blocks inside the gzip wrapper, the same
//! approach as [`super::stored_zip`] for the legacy `relay.pyz`. No
//! Rust sources, tests, `.agent-relay/` or machine data travel: the
//! allowlist below plus the exclusions in [`es_de_paquete`] are the
//! only way in.

use relay_git::Git;
use std::path::{Path, PathBuf};

use super::build::{self, Error};

/// Top-level entries of the installed skill that travel in the package,
/// next to `bin/relay`. One list, one place: the binary reads
/// `SKILL.md` (version and root detection), `adapters/` (harness
/// plugins and hooks), `references/` (launcher extracts), `templates/`
/// (project templates) and `.claude-plugin/marketplace.json` (the
/// Claude plugin catalog) from the skill root at runtime; `LICENSE`,
/// `README.md` and `schemas/` are the public contract a download
/// carries.
pub const CONTENIDO: &[&str] = &[
    "SKILL.md",
    "LICENSE",
    "README.md",
    "adapters",
    "references",
    "templates",
    "schemas",
    ".claude-plugin",
];

/// Entries a package without them is not a skill: [`build::construye`]
/// for the release refuses to ship until every one is present.
pub const REQUERIDOS: &[&str] = &["SKILL.md", "LICENSE", "adapters", "references", "templates"];

/// Mode of the staged binary inside the package.
pub const MODO_BINARIO: u32 = 0o755;
/// Mode of every other file; directories get [`MODO_BIN_DIR`].
pub const MODO_FICHERO: u32 = 0o644;
/// Mode of directory entries.
pub const MODO_BIN_DIR: u32 = 0o755;

/// Whether a repo-relative tracked path travels in the release package.
///
/// Allowlist first ([`CONTENIDO`] at the top level), then exclusions:
/// Rust sources, `tests/` and `*.test.*` files, `__pycache__`, and
/// dot-segments — except `.claude-plugin`, which carries the plugin
/// catalog at the root and `plugin.json` inside the Claude adapter.
#[must_use]
pub fn es_de_paquete(ruta: &str) -> bool {
    if ruta.is_empty() || ruta.starts_with('/') || ruta.ends_with(".rs") {
        return false;
    }
    let partes: Vec<&str> = ruta.split('/').collect();
    if partes[0].is_empty() {
        return false;
    }
    if !CONTENIDO.contains(&partes[0]) {
        return false;
    }
    if partes
        .iter()
        .any(|p| *p == "tests" || *p == "__pycache__" || *p == ".agent-relay")
    {
        return false;
    }
    if partes
        .iter()
        .any(|p| p.starts_with('.') && *p != ".claude-plugin")
    {
        return false;
    }
    match partes.last() {
        Some(nombre) => !nombre.contains(".test."),
        None => false,
    }
}

/// Repo-relative packaged paths, sorted.
pub fn listar(git: &impl Git, repo: &Path) -> Result<Vec<String>, Error> {
    let crudo = git.correr(repo, &["ls-files"]).map_err(build::git_falla)?;
    let mut rutas: Vec<String> = crudo
        .lines()
        .map(str::trim)
        .filter(|l| es_de_paquete(l))
        .map(str::to_string)
        .collect();
    rutas.sort();
    rutas.dedup();
    Ok(rutas)
}

/// Asset name of the package for `plataforma` (`relay-<plataforma>.tar.gz`).
///
/// Only `[a-z0-9_-]` so a platform can never become a path.
pub fn nombre_paquete(plataforma: &str) -> Result<String, Error> {
    let valido = !plataforma.is_empty()
        && plataforma
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if !valido {
        return Err(Error::Git {
            detalle: format!("invalid platform name: {plataforma:?}"),
        });
    }
    Ok(format!("relay-{plataforma}.tar.gz"))
}

/// Tar entry of the installed program for `plataforma`
/// (`windows-x86_64` → `bin/relay.exe`, every other platform →
/// `bin/relay`): the one installed-program path
/// ([`relay_core::fs::ruta_programa_instalado_para`]) over the
/// platform's `os`, normalized to `/` separators for the archive.
fn ruta_en_paquete(plataforma: &str) -> String {
    let os = plataforma.split('-').next().unwrap_or("");
    relay_core::fs::ruta_programa_instalado_para(Path::new(""), os)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The built release package and its sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SalidaPaquete {
    /// Staged `relay-<plataforma>.tar.gz`.
    pub paquete: PathBuf,
    /// Its `.sha256` sidecar.
    pub sha: PathBuf,
    /// Platform suffix (`macos-universal`, `linux-x86_64`).
    pub plataforma: String,
    /// Short version.
    pub version: String,
    /// Full head.
    pub head: String,
}

fn fs(paso: &'static str, e: std::io::Error) -> Error {
    Error::Fs {
        paso,
        detalle: e.to_string(),
    }
}

/// Fails when a [`REQUERIDOS`] entry is absent from `rutas`.
fn exigir_requeridos(rutas: &[String]) -> Result<(), Error> {
    let falta: Vec<&str> = REQUERIDOS
        .iter()
        .filter(|req| {
            !rutas
                .iter()
                .any(|r| r == *req || r.starts_with(&format!("{req}/")))
        })
        .copied()
        .collect();
    if falta.is_empty() {
        Ok(())
    } else {
        Err(Error::Git {
            detalle: format!(
                "release package is missing required entries: {}",
                falta.join(", ")
            ),
        })
    }
}

/// The validations the real build applies before staging anything:
/// required entries present, platform name legal, binary present.
/// `--seco --binario` runs the same check, so a dry run that reports
/// success is a build that would succeed (and vice versa).
///
/// Returns the package asset name.
pub fn validar_armado(rutas: &[String], binario: &Path, plataforma: &str) -> Result<String, Error> {
    exigir_requeridos(rutas)?;
    let nombre = nombre_paquete(plataforma)?;
    if !binario.is_file() {
        return Err(Error::Git {
            detalle: format!("binary does not exist: {}", binario.display()),
        });
    }
    Ok(nombre)
}

/// Builds `relay-<plataforma>.tar.gz` plus its `.sha256` in `salida`.
///
/// `binario` is staged as the platform's installed program
/// (`bin/relay.exe` for `windows-x86_64`, `bin/relay` elsewhere; mode
/// [`MODO_BINARIO`]); the rest
/// comes from the tracked files of `repo`, whose tree [`build::prepara`]
/// already proved clean, so worktree bytes equal `HEAD`.
pub fn construye(
    git: &impl Git,
    repo: &Path,
    binario: &Path,
    plataforma: &str,
    salida: &Path,
) -> Result<SalidaPaquete, Error> {
    let version = build::prepara(git, repo)?;
    let rutas = listar(git, repo)?;
    let nombre = validar_armado(&rutas, binario, plataforma)?;
    let bytes_binario = std::fs::read(binario).map_err(|e| fs("package", e))?;
    let mut archivos: Vec<(String, Vec<u8>, u32)> =
        vec![(ruta_en_paquete(plataforma), bytes_binario, MODO_BINARIO)];
    for ruta in &rutas {
        let contenido = std::fs::read(repo.join(ruta)).map_err(|e| fs("package", e))?;
        archivos.push((ruta.clone(), contenido, MODO_FICHERO));
    }
    let datos = gzip(&tarifa(&archivos)?);
    std::fs::create_dir_all(salida).map_err(|e| fs("package", e))?;
    let paquete = salida.join(&nombre);
    std::fs::write(&paquete, &datos).map_err(|e| fs("package", e))?;
    let digest = super::stored_zip::sha256_hex(&datos);
    let sha = salida.join(format!("{nombre}.sha256"));
    std::fs::write(&sha, format!("{digest}  {nombre}\n")).map_err(|e| fs("package", e))?;
    Ok(SalidaPaquete {
        paquete,
        sha,
        plataforma: plataforma.to_string(),
        version: version.corta,
        head: version.larga,
    })
}

/// The three `relay dist build --binario` report lines.
#[must_use]
pub fn informe(salida: &SalidaPaquete) -> String {
    format!(
        "{}: {}\nsha256: {}\nversion: {} (commit {})\n",
        salida
            .paquete
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        salida.paquete.display(),
        salida.sha.display(),
        salida.version,
        salida.head
    )
}

/// The `--seco` manifest of the package: what `construye` would stage.
#[must_use]
pub fn manifiesto(rutas: &[String], version: &build::Version, plataforma: &str) -> String {
    let nombre = nombre_paquete(plataforma).unwrap_or_else(|_| "relay-?.tar.gz".to_string());
    let mut texto = format!(
        "paquete: {nombre} {} (commit {})\n  {}\n",
        version.corta,
        version.larga,
        ruta_en_paquete(plataforma)
    );
    for ruta in rutas {
        texto.push_str(&format!("  {ruta}\n"));
    }
    texto
}

fn octal(campo: &mut [u8], valor: u64) {
    // Numeric field: zero-padded octal digits, NUL-terminated.
    let digitos = campo.len() - 1;
    let texto = format!("{:0>width$o}", valor, width = digitos);
    let recortado = if texto.len() > digitos {
        &texto[texto.len() - digitos..]
    } else {
        &texto
    };
    campo[..recortado.len()].copy_from_slice(recortado.as_bytes());
    campo[recortado.len()] = 0;
}

/// One ustar header block for `nombre` (the caller pads the data).
fn cabecera(nombre: &str, modo: u32, tamano: u64, es_dir: bool) -> Result<Vec<u8>, Error> {
    let (corto, prefijo): (&str, &str) = if nombre.len() <= 100 {
        (nombre, "")
    } else {
        // Split at the last '/' that fits both fields (ustar prefix).
        let mut corte = None;
        for (i, b) in nombre.bytes().enumerate() {
            if b == b'/' && i <= 155 && nombre.len() - i - 1 <= 100 && i > 0 {
                corte = Some(i);
            }
        }
        match corte {
            Some(i) => {
                let (pre, resto) = nombre.split_at(i);
                (resto.strip_prefix('/').unwrap_or(resto), pre)
            }
            None => {
                return Err(Error::Git {
                    detalle: format!("path does not fit a tar header: {nombre}"),
                })
            }
        }
    };
    if tamano > 0o77777777777 {
        return Err(Error::Git {
            detalle: format!("file too large for a tar header: {nombre}"),
        });
    }
    let mut h = vec![0u8; 512];
    h[..corto.len()].copy_from_slice(corto.as_bytes());
    octal(&mut h[100..108], modo as u64);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], tamano);
    octal(&mut h[136..148], 0);
    for casilla in h[148..156].iter_mut() {
        *casilla = b' ';
    }
    h[156] = if es_dir { b'5' } else { b'0' };
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    octal(&mut h[329..337], 0);
    octal(&mut h[337..345], 0);
    h[345..345 + prefijo.len()].copy_from_slice(prefijo.as_bytes());
    let suma: u32 = h.iter().map(|b| u32::from(*b)).sum();
    let marca = format!("{:06o}", suma);
    h[148..154].copy_from_slice(marca.as_bytes());
    h[154] = 0;
    h[155] = b' ';
    Ok(h)
}

/// Ustar archive over `(name, bytes, mode)`: directory entries first
/// (sorted with the files), two zero blocks at the end, mtime zero.
pub fn tarifa(archivos: &[(String, Vec<u8>, u32)]) -> Result<Vec<u8>, Error> {
    let mut dirs: Vec<String> = Vec::new();
    for (nombre, _, _) in archivos {
        let mut actual = nombre.as_str();
        while let Some(corte) = actual.rfind('/') {
            actual = &actual[..corte];
            let dir = format!("{actual}/");
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    let mut entradas: Vec<(String, Vec<u8>, u32, bool)> = archivos
        .iter()
        .map(|(n, b, m)| (n.clone(), b.clone(), *m, false))
        .collect();
    for dir in dirs {
        entradas.push((dir, Vec::new(), MODO_BIN_DIR, true));
    }
    entradas.sort_by(|a, b| a.0.cmp(&b.0));
    let mut fuera = Vec::new();
    for (nombre, contenido, modo, es_dir) in &entradas {
        fuera.extend_from_slice(&cabecera(nombre, *modo, contenido.len() as u64, *es_dir)?);
        if !es_dir {
            fuera.extend_from_slice(contenido);
            let resto = (512 - contenido.len() % 512) % 512;
            fuera.extend(std::iter::repeat_n(0, resto));
        }
    }
    fuera.extend(std::iter::repeat_n(0, 1024));
    Ok(fuera)
}

/// Gzip wrapper with stored (uncompressed) deflate blocks: valid gzip,
/// byte-deterministic, no compression library needed.
#[must_use]
pub fn gzip(datos: &[u8]) -> Vec<u8> {
    let mut fuera = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    if datos.is_empty() {
        fuera.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    } else {
        for (i, trozo) in datos.chunks(65_535).enumerate() {
            let ultimo = (i + 1) * 65_535 >= datos.len();
            fuera.push(u8::from(ultimo));
            let largo = trozo.len() as u16;
            fuera.extend_from_slice(&largo.to_le_bytes());
            fuera.extend_from_slice(&(!largo).to_le_bytes());
            fuera.extend_from_slice(trozo);
        }
    }
    fuera.extend_from_slice(&super::stored_zip::crc32(datos).to_le_bytes());
    fuera.extend_from_slice(&(datos.len() as u32).to_le_bytes());
    fuera
}
