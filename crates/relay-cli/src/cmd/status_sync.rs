//! Native board sync: lagging rows, guarded writes and class headers.
//!
//! Rust half of `_diferencias`, `sincronizar`, `migrar` and the `alta`
//! class-header check (`scripts/board/status.py`). Commits reuse the board
//! lock discipline from `relay-board`.
#![forbid(unsafe_code)]

use relay_board::archivo;
use relay_board::status::{self, Error as TableroError};
use relay_config::{proyecto, roles};
use relay_core::entorno::{Entorno, Reloj};
use relay_git::Git;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::status_eval::{
    ahora_fmt, derivar_ticket, fecha_de, inbox_de, repo_de, Diferencia, MENSAJE_SINCRONIZAR,
};

/// Writes of one board file: ticket to decided cell and timestamp.
type PlanValue = BTreeMap<String, (String, String)>;
/// Pending writes grouped by board file.
type Plan = BTreeMap<PathBuf, PlanValue>;

/// A business rejection with the ticket context.
fn reject(texto: impl Into<String>) -> TableroError {
    TableroError::Rechazo(texto.into())
}

pub fn diferencias(
    git: &impl Git,
    gestion: &Path,
    entorno: &dyn Entorno,
    forja: &BTreeMap<String, String>,
) -> Result<Vec<Diferencia>, TableroError> {
    let root = inbox_de(gestion);
    let mut salida = Vec::new();
    let mut ascendientes = super::status_eval::Ascendientes::new();
    for ruta in archivo::tableros(gestion) {
        let contenido = archivo::leer(&ruta)?;
        for candidata in status::candidatas(&contenido) {
            let ticket = candidata.ticket.clone();
            let escrito = status::estado_de(&candidata.celdas[3]);
            let (derivado, motivo) = derivar_ticket(
                git,
                gestion,
                &root,
                &ticket,
                &candidata.celdas[3],
                entorno,
                &mut ascendientes,
                forja.get(&ticket).map(String::as_str),
            )?;
            if Some(derivado.as_str()) == escrito.as_deref() {
                continue;
            }
            salida.push(Diferencia {
                ruta: ruta.clone(),
                ticket,
                celdas: candidata.celdas,
                derivado,
                motivo,
            });
        }
    }
    salida.sort_by(|a, b| a.ruta.cmp(&b.ruta).then(a.ticket.cmp(&b.ticket)));
    Ok(salida)
}

/// Report line of a lagging row (`migrar`).
#[must_use]
pub fn linea_migrar(d: &Diferencia) -> String {
    let epica = d
        .ruta
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("?");
    let escrito = status::estado_de(&d.celdas[3]).unwrap_or_else(|| "?".to_string());
    format!(
        "{epica}/{}: {escrito} → {}: {}",
        d.ticket, d.derivado, d.motivo
    )
}

/// Commit only `rutas` in the gestion repo (`commitear`, lock included).
pub fn comprometer(
    git: &impl Git,
    gestion: &Path,
    rutas: &[String],
    mensaje: &str,
) -> Result<Option<String>, TableroError> {
    if !gestion.join(".git").exists() || rutas.is_empty() {
        return Ok(None);
    }
    let mut limpias: Vec<String> = Vec::new();
    for ruta in rutas {
        if ruta.trim().is_empty() || ruta == "." || ruta.starts_with("../") {
            continue;
        }
        if !limpias.contains(ruta) {
            limpias.push(ruta.clone());
        }
    }
    if limpias.is_empty() {
        return Ok(None);
    }
    let texto = mensaje.trim();
    let texto = if texto.is_empty() {
        "gestion: snapshot automatico"
    } else {
        texto
    };
    let gitdir = git
        .correr(gestion, &["rev-parse", "--absolute-git-dir"])
        .map_err(|_| reject(format!("{}: sin git dir", gestion.display())))?;
    let candado_ruta = Path::new(gitdir.trim()).join("commitear.lock");
    let _candado = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&candado_ruta)
        .ok()
        .and_then(|f| nix::fcntl::Flock::lock(f, nix::fcntl::FlockArg::LockExclusive).ok());
    let refs: Vec<&str> = limpias.iter().map(String::as_str).collect();
    for _ in 0..8 {
        let mut args = vec!["add", "-N", "--"];
        args.extend(refs.iter());
        if git.correr(gestion, &args).is_err() {
            continue;
        }
        let mut args = vec!["commit", "--only", "-m", texto, "--"];
        args.extend(refs.iter());
        match git.correr(gestion, &args) {
            Ok(salida) => {
                return Ok(extrae_sha(&salida));
            }
            Err(e) => {
                let detalle = e.to_string().to_lowercase();
                if detalle.contains("lock") {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    continue;
                }
                if detalle.contains("nothing to commit") || detalle.contains("no changes added") {
                    return Ok(None);
                }
                return Ok(None);
            }
        }
    }
    Ok(None)
}

/// Short sha of a `git commit` report line (`[main abc1234] mensaje`).
fn extrae_sha(salida: &str) -> Option<String> {
    let abre = salida.find('[')?;
    let cierra = salida[abre..].find(']')? + abre;
    let dentro = &salida[abre + 1..cierra];
    let ultimo = dentro.split_whitespace().last()?;
    (ultimo.len() >= 7 && ultimo.len() <= 40 && ultimo.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| ultimo.to_string())
}

/// Write lagging rows and commit once (`sincronizar`).
///
/// Returns the report lines plus the committed board relpaths (the bridge
/// replays the commit so the mocked `gmod.commitear` stays observable).
pub fn sincronizar(
    git: &impl Git,
    gestion: &Path,
    entorno: &dyn Entorno,
    reloj: &dyn Reloj,
    hoy_dado: Option<&str>,
) -> Result<(Vec<String>, Vec<String>), TableroError> {
    let ahora_reloj = ahora_fmt(reloj);
    let (actualizado, hoy) = match hoy_dado {
        Some(h) => (h.to_string(), h.get(..10).unwrap_or(h).to_string()),
        None => (ahora_reloj.clone(), fecha_de(&ahora_reloj)),
    };
    let mut escritos: Vec<String> = Vec::new();
    let mut informes: Vec<String> = Vec::new();
    let mut vueltas = 0;
    loop {
        let diff = diferencias(git, gestion, entorno, &BTreeMap::new())?;
        if diff.is_empty() {
            break;
        }
        vueltas += 1;
        if vueltas > 8 {
            return Err(reject(
                "sincronizar: otro proceso movió el STATUS, reintenta",
            ));
        }
        let mut planes: Plan = BTreeMap::new();
        let mut lineas: Vec<String> = Vec::new();
        for d in &diff {
            let texto = status::texto_auto(&d.derivado, &d.motivo, &hoy, &d.celdas[3])?;
            planes
                .entry(d.ruta.clone())
                .or_default()
                .insert(d.ticket.clone(), (texto, actualizado.clone()));
            lineas.push(linea_migrar(d));
        }
        let mut cambio = false;
        let mut rutas: Vec<(&PathBuf, &PlanValue)> = planes.iter().collect();
        rutas.sort_by(|a, b| a.0.cmp(b.0));
        for (ruta, por_ticket) in rutas {
            let contenido = archivo::leer(ruta)?;
            let nuevo = status::escribir_celdas(&contenido, por_ticket);
            let nuevo = match nuevo {
                Ok(n) => n,
                Err(TableroError::Cambio) => {
                    cambio = true;
                    break;
                }
                Err(e) => return Err(e),
            };
            match archivo::guardar(
                ruta,
                &contenido,
                &nuevo.split('\n').map(str::to_string).collect::<Vec<_>>(),
            ) {
                Ok(()) => {
                    let rel = ruta
                        .strip_prefix(gestion)
                        .map_or(ruta.display().to_string(), |r| r.display().to_string());
                    if !escritos.contains(&rel) {
                        escritos.push(rel);
                    }
                }
                Err(TableroError::Cambio) => {
                    cambio = true;
                    break;
                }
                Err(_) => {
                    return Err(reject(format!(
                        "sincronizar: no se pudo escribir {}",
                        ruta.display()
                    )));
                }
            }
        }
        if !cambio {
            informes.extend(lineas);
            break;
        }
    }
    if !escritos.is_empty() {
        comprometer(git, gestion, &escritos, MENSAJE_SINCRONIZAR)?;
    }
    Ok((informes, escritos))
}

/// Valid class header of a ticket file (`errores_cabecera`); the valid set
/// for `clase-validada` comes from the project roles, defaulting to the
/// historical mailboxes exactly like `roles.buzones_del_rol`.
pub fn errores_cabecera(texto: &str, validos: &[String]) -> Vec<String> {
    let mut campos: BTreeMap<String, String> = BTreeMap::new();
    let mut flags = Vec::new();
    let mut cuerpo = texto.trim_start();
    if let Some(resto) = cuerpo.strip_prefix("# ") {
        cuerpo = resto.split_once('\n').map_or("", |(_, r)| r).trim_start();
    }
    for linea in cuerpo.lines() {
        if linea.trim().is_empty()
            || linea.starts_with('#')
            || linea.starts_with("```")
            || linea.starts_with("~~~")
        {
            break;
        }
        let Some((clave, valor)) = clave_cabecera(linea) else {
            continue;
        };
        let admitidos: Vec<&str> = if clave == "clase" {
            vec!["bug", "mejora"]
        } else {
            validos.iter().map(String::as_str).collect()
        };
        if campos.contains_key(&clave) {
            flags.push(format!("cabecera {clave}: clave repetida"));
        }
        if !admitidos.contains(&valor.as_str()) {
            let mut ordenados = admitidos.clone();
            ordenados.sort();
            flags.push(format!(
                "cabecera {clave}: {valor:?}, se admite {}",
                ordenados.join(" o ")
            ));
        }
        campos.insert(clave, valor);
    }
    flags
}

/// A `clase:`/`**clase:**` header line (`CABECERA_TICKET` fullmatch on the
/// raw line: the key opens the line, the value trails blanks).
fn clave_cabecera(linea: &str) -> Option<(String, String)> {
    let cuerpo = linea
        .strip_prefix("**")
        .and_then(|r| {
            let fin = r.find(":**")?;
            Some(r[..fin].to_string() + "\x00" + &r[fin + 3..])
        })
        .or_else(|| {
            let (k, v) = linea.split_once(':')?;
            Some(k.to_string() + "\x00" + v)
        })?;
    let (clave, valor) = cuerpo.split_once('\x00')?;
    if clave != "clase" && clave != "clase-validada" {
        return None;
    }
    Some((clave.to_string(), valor.trim().to_string()))
}

/// Mailboxes allowed for `clase-validada` (`buzones_del_rol`).
#[must_use]
pub fn validos_de_rol(gestion: &Path, entorno: &dyn Entorno) -> Vec<String> {
    let repo = repo_de(gestion, entorno);
    let roles = repo
        .as_deref()
        .and_then(|r| proyecto::leer(r).ok())
        .map(|p| {
            let vigentes = p.roles_vigentes();
            (
                roles::buzon_de_rol(&vigentes, "po").map(str::to_string),
                roles::buzon_de_rol(&vigentes, "tecnica").map(str::to_string),
            )
        });
    match roles {
        Some((po, tecnica)) => {
            let po = po.unwrap_or_else(|| "PO".to_string());
            let tecnica = tecnica.unwrap_or_else(|| "claude".to_string());
            if po == tecnica {
                vec![po]
            } else {
                vec![po, tecnica]
            }
        }
        None => vec!["PO".to_string(), "claude".to_string()],
    }
}
