//! STATUS.md files on disk: discovery, row lookup, guarded rewrites.
//!
//! File half of `scripts/board/status.py`. The Python side folds its writers
//! into one-line bridges; every read-modify-write of a board file happens
//! here, with the same directory lock the Python writers hold (`flock` on the
//! directory, so both implementations exclude each other during the cut).
#![forbid(unsafe_code)]

use super::status::{celdas, reject, Error};
use std::path::{Path, PathBuf};

/// One parsed row of a board file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hallazgo {
    /// Board file holding the row.
    pub ruta: PathBuf,
    /// Line index inside the file.
    pub indice: usize,
    /// Parsed cells of the row.
    pub celdas: Vec<String>,
}

/// Board files of a gestion: `epic-*/STATUS.md`, sorted.
#[must_use]
pub fn tableros(gestion: &Path) -> Vec<PathBuf> {
    let mut rutas = Vec::new();
    let entradas = match std::fs::read_dir(gestion) {
        Ok(rd) => rd,
        Err(_) => return rutas,
    };
    for entrada in entradas.filter_map(Result::ok) {
        let nombre = entrada.file_name().to_string_lossy().into_owned();
        if !nombre.starts_with("epic-") {
            continue;
        }
        let tablero = entrada.path().join("STATUS.md");
        if tablero.is_file() {
            rutas.push(tablero);
        }
    }
    rutas.sort();
    rutas
}

/// Rows of `contenido` for `ticket` (`None` = every row), with the table
/// padding of `_filas` (short tables still expose the state cell).
#[must_use]
pub fn filas_de(contenido: &str, ticket: Option<&str>) -> Vec<(usize, Vec<String>)> {
    let mut salida = Vec::new();
    for (i, linea) in contenido.split('\n').enumerate() {
        let Some(mut cs) = celdas(linea) else {
            continue;
        };
        if cs.len() < 2 {
            continue;
        }
        let coincide = match ticket {
            None => true,
            Some(t) => cs[0] == t || cs[0].starts_with(&format!("{t} ")),
        };
        if coincide {
            cs.resize(4, String::new());
            salida.push((i, cs));
        }
    }
    salida
}

/// Find the rows of `ticket` in every board file (`archivo` selects the file
/// name, usually `STATUS.md` or `STATUS-archivo.md`).
pub fn hallar(gestion: &Path, ticket: &str, archivo: &str) -> Result<Vec<Hallazgo>, Error> {
    let mut salida = Vec::new();
    for ruta in tableros(gestion) {
        if ruta.file_name().and_then(|n| n.to_str()) != Some(archivo) {
            continue;
        }
        let contenido = leer(&ruta)?;
        for (indice, celdas) in filas_de(&contenido, Some(ticket)) {
            salida.push(Hallazgo {
                ruta: ruta.clone(),
                indice,
                celdas,
            });
        }
    }
    salida.sort_by(|a, b| a.ruta.cmp(&b.ruta).then(a.indice.cmp(&b.indice)));
    Ok(salida)
}

/// Read a board-adjacent file; a missing file is a rejection, never a panic.
pub fn leer(ruta: &Path) -> Result<String, Error> {
    std::fs::read_to_string(ruta)
        .map_err(|e| reject(format!("{}: no se pudo leer ({e})", ruta.display())))
}

/// Guarded rewrite: re-read under the directory lock, refuse on concurrent
/// moves (`Cambio`), then replace atomically (`_escribir_atomico`).
pub fn guardar(ruta: &Path, antes: &str, lineas: &[String]) -> Result<(), Error> {
    let directorio = ruta
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let carpeta = std::fs::File::open(&directorio)
        .map_err(|e| reject(format!("{}: sin candado ({e})", directorio.display())))?;
    let _candado = nix::fcntl::Flock::lock(carpeta, nix::fcntl::FlockArg::LockExclusive)
        .map_err(|(_, e)| reject(format!("{}: sin candado ({e})", directorio.display())))?;
    let actual = leer(ruta)?;
    if actual != antes {
        return Err(Error::Cambio);
    }
    let unico = format!("tmp-tablero-{}", std::process::id());
    let temporal = directorio.join(unico);
    std::fs::write(&temporal, lineas.join("\n"))
        .map_err(|e| reject(format!("{}: no se pudo reemplazar ({e})", ruta.display())))?;
    if let Ok(origen) = std::fs::metadata(ruta) {
        use std::os::unix::fs::PermissionsExt;
        let modo = origen.permissions().mode() & 0o777;
        let _ = std::fs::set_permissions(&temporal, std::fs::Permissions::from_mode(modo));
    }
    std::fs::rename(&temporal, ruta).map_err(|e| {
        let _ = std::fs::remove_file(&temporal);
        reject(format!("{}: no se pudo reemplazar ({e})", ruta.display()))
    })?;
    Ok(())
}

/// Create a board file with just its header (`_crear_tablero`); a rival
/// creation wins silently.
pub fn crear_tablero(ruta: &Path, epica: &str) -> Result<(), Error> {
    use std::io::Write;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(ruta)
    {
        Ok(mut f) => {
            write!(
                f,
                "# STATUS · {epica}\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n"
            )
            .map_err(|e| {
                reject(format!("{}: no se pudo crear ({e})", ruta.display()))
            })?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(reject(format!(
            "{}: no se pudo crear ({e})",
            ruta.display()
        ))),
    }
}

/// Append one row before the trailing newline (`alta`); the guarded write
/// rejects concurrent moves so the caller retries from zero.
pub fn anexar_fila(ruta: &Path, antes: &str, fila: &str) -> Result<(), Error> {
    let mut lineas: Vec<String> = antes.split('\n').map(str::to_string).collect();
    if lineas.last().is_some_and(|l| l.is_empty()) {
        lineas.insert(lineas.len() - 1, fila.to_string());
    } else {
        lineas.push(fila.to_string());
    }
    guardar(ruta, antes, &lineas)
}

/// Directory lock for multi-step callers; the lock frees on drop.
pub struct Candado {
    _candado: Option<nix::fcntl::Flock<std::fs::File>>,
}

impl Candado {
    /// Lock `directorio` exclusively, like the Python writers.
    pub fn tomar(directorio: &Path) -> Result<Self, Error> {
        let carpeta = std::fs::File::open(directorio)
            .map_err(|e| reject(format!("{}: sin candado ({e})", directorio.display())))?;
        let candado = nix::fcntl::Flock::lock(carpeta, nix::fcntl::FlockArg::LockExclusive)
            .map_err(|(_, e)| reject(format!("{}: sin candado ({e})", directorio.display())))?;
        Ok(Self {
            _candado: Some(candado),
        })
    }
}
