//! Delivery rules of `dev_worktree entregar` (RUST-60), ported from
//! `worktree/delivery.py::_validar_entrega`: every rule runs and every
//! failure is reported at once (ENTREGAR-REVISAR). Messages keep the
//! Python wording: devs and PMs read them.

use relay_engine::lanzables::glob_match;
use relay_engine::proyeccion::rutas::ruta_relativa;
use relay_engine::proyeccion::tickets::ruta_ticket;
use relay_git::arbol::Git;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Report section where a dev names what it decided outside the ticket.
pub const DECISIONES: &str = "Decisiones fuera del ticket";

/// Short spelling of the main ref (`core/main.py::REMOTO`).
pub const REMOTO: &str = "origin/main";

/// One delivery under check.
pub struct Entrega<'a> {
    /// The application repo.
    pub project: &'a Path,
    /// The request's worktree.
    pub directory: &'a Path,
    /// The gestion root (parent of `inbox/`).
    pub gestion: &'a Path,
    /// The request's base commit.
    pub base: &'a str,
    /// The delivered commit.
    pub sha: &'a str,
    /// The request's ticket, if it has one.
    pub ticket: Option<&'a str>,
    /// The ticket's `## Files`, relative to the repo.
    pub declarados: Vec<String>,
}

/// Files the commit changes: three dots over `origin/main`, else the base.
pub fn cambiados(git: &impl Git, e: &Entrega) -> Vec<String> {
    let rango = format!("{REMOTO}...{}", e.sha);
    let salida = git
        .correr(e.project, &["diff", "--name-only", &rango])
        .or_else(|_| git.correr(e.project, &["diff", "--name-only", e.base, e.sha]))
        .unwrap_or_default();
    salida.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// The worktree has nothing uncommitted or untracked.
pub fn limpio(git: &impl Git, directory: &Path) -> Result<(), String> {
    let sucios = git
        .correr(directory, &["status", "--porcelain", "--untracked-files=all"])
        .map_err(|e| e.to_string())?;
    if sucios.is_empty() {
        return Ok(());
    }
    let lista: Vec<String> = sucios
        .lines()
        .map(|l| l.chars().skip(3).collect::<String>().trim().to_string())
        .collect();
    Err(format!(
        "el worktree tiene cambios sin commit o archivos sin seguimiento: {}",
        lista.join(", ")
    ))
}

/// No changed path is a byte copy of the same path in the gestion.
pub fn sin_copias(git: &impl Git, e: &Entrega, cambiados: &[String]) -> Result<(), String> {
    let gestion = e.gestion.canonicalize().unwrap_or_else(|_| e.gestion.to_path_buf());
    let proyecto = e.project.canonicalize().unwrap_or_else(|_| e.project.to_path_buf());
    if gestion == proyecto {
        return Ok(());
    }
    let copias: Vec<&String> = cambiados
        .iter()
        .filter(|p| {
            let ruta = gestion.join(p);
            ruta.is_file() && {
                let en_rama = git.correr(e.project, &["ls-tree", "--object-only", e.sha, "--", p]);
                let en_gestion = git.correr(e.project, &["hash-object", &ruta.to_string_lossy()]);
                matches!((en_rama, en_gestion), (Ok(a), Ok(b)) if a == b)
            }
        })
        .collect();
    if copias.is_empty() {
        return Ok(());
    }
    let primeras: Vec<&str> = copias.iter().take(5).map(|s| s.as_str()).collect();
    Err(format!(
        "la rama trae copias de archivos de gestión: {}. Los reportes y capturas viven solo en gestión; sácalos de la rama con git rm.",
        primeras.join(", ")
    ))
}

/// The ticket's report path (`<epic>/reports/<ticket>.md`), if the ticket exists.
pub fn reporte_de(gestion: &Path, ticket: &str) -> Option<PathBuf> {
    let tk = ruta_ticket(gestion, ticket)?;
    let nombre = tk.file_name()?.to_owned();
    Some(tk.parent()?.parent()?.join("reports").join(nombre))
}

/// `## <titulo>` of a text on one line; `None` without the section.
pub fn seccion(texto: &str, titulo: &str) -> Option<String> {
    let mut lineas = texto.lines();
    loop {
        let linea = lineas.next()?;
        let Some(resto) = linea.strip_prefix("##") else { continue };
        if resto.trim_start().strip_prefix(titulo).is_some_and(|c| c.trim().is_empty()) {
            break;
        }
    }
    let cuerpo: Vec<&str> = lineas
        .take_while(|l| !(l.starts_with("##") && l[2..].chars().next().map_or(true, char::is_whitespace)))
        .collect();
    Some(cuerpo.join(" ").split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The report exists, cites the delivered SHA and has the decisions section.
pub fn reporte_cita(e: &Entrega) -> Result<(), String> {
    let Some(ticket) = e.ticket else { return Ok(()) };
    let Some(reporte) = reporte_de(e.gestion, ticket) else { return Ok(()) };
    let corto: String = e.sha.chars().take(8).collect();
    let r = reporte.display();
    let Ok(bytes) = std::fs::read(&reporte) else {
        return Err(format!("falta el reporte {r}: escríbelo con el SHA {corto} antes de entregar"));
    };
    let texto = String::from_utf8_lossy(&bytes);
    if !texto.contains(&corto) {
        return Err(format!("el reporte {r} no cita el SHA entregado {corto}"));
    }
    if seccion(&texto, DECISIONES).is_none() {
        return Err(format!(
            "el reporte {r} no trae `## {DECISIONES}`: lista lo que decidiste sin que el ticket lo pidiera (dependencias, compatibilidad, alcance) o escribe «Ninguna»."
        ));
    }
    Ok(())
}

/// Paths a decisions text names: backtick spans, or tokens with an inner `/`.
pub fn nombrados(texto: &str) -> Vec<String> {
    let c: Vec<char> = texto.chars().collect();
    let corte = |ch: char| ch.is_whitespace() || ",;:".contains(ch);
    let (mut i, mut salida) = (0, Vec::new());
    while i < c.len() {
        if c[i] == '`' {
            if let Some(j) = c[i + 1..].iter().position(|&x| x == '`').filter(|&j| j > 0) {
                salida.push(c[i + 1..i + 1 + j].iter().collect());
                i += j + 2;
                continue;
            }
        }
        let fin = (i..c.len()).find(|&k| corte(c[k])).unwrap_or(c.len());
        if fin > i && (i + 1..fin.saturating_sub(1)).any(|k| c[k] == '/') {
            salida.push(c[i..fin].iter().collect());
            i = fin;
        } else {
            i = if fin > i { fin } else { i + 1 };
        }
    }
    salida
}

/// FILES-ESTIMACION: outside Files only what the decisions section names.
pub fn files_vs_decisiones(e: &Entrega, cambiados: &[String]) -> Result<(), String> {
    if e.ticket.is_none() || e.declarados.is_empty() {
        return Ok(());
    }
    let texto = e
        .ticket
        .and_then(|t| reporte_de(e.gestion, t))
        .and_then(|r| std::fs::read(r).ok())
        .and_then(|b| seccion(&String::from_utf8_lossy(&b), DECISIONES))
        .unwrap_or_default();
    let relativa = |p: &str| ruta_relativa(p, e.project);
    let nombrados: BTreeSet<String> = nombrados(&texto).iter().map(|p| relativa(p)).collect();
    let faltan: BTreeSet<String> = cambiados
        .iter()
        .map(|p| relativa(p))
        .filter(|p| !nombrados.contains(p) && !e.declarados.iter().any(|d| glob_match(d, p)))
        .collect();
    if faltan.is_empty() {
        return Ok(());
    }
    Err(format!(
        "el diff trae rutas fuera de Files sin nombrar en `## {DECISIONES}`: {}",
        faltan.into_iter().collect::<Vec<_>>().join(", ")
    ))
}

/// Every content rule, in the Python order; one error line per failure.
pub fn reglas(git: &impl Git, e: &Entrega) -> Vec<String> {
    let cambiados = cambiados(git, e);
    [
        limpio(git, e.directory),
        sin_copias(git, e, &cambiados),
        reporte_cita(e),
        files_vs_decisiones(e, &cambiados),
    ]
    .into_iter()
    .filter_map(Result::err)
    .collect()
}
