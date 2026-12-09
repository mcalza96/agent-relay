//! `relay ancla [<proyecto>]`: session-start anchor, natively (RUST-ANCLA).
//!
//! The anchor (project/line/PM focus text plus `[ancla]` flags) is composed
//! natively by `relay-board::ancla`. The pending block reuses the still
//! unmigrated `relay pendientes` command as a child process until its own
//! ticket migrates it: same code, same bytes, no twin module and no new
//! bridge (the strangler pattern of PLAN 6.3). A failed child degrades to
//! `[pendientes] no calculado`, exactly like the Python deadline path.

use std::path::PathBuf;

use relay_board::ancla::{
    buzon_po, focus_dir, leer, lineas_pm, raiz_pendientes, texto_ancla, texto_turno,
};
use relay_board::ancla_check::revisar;
use relay_core::entorno::{Entorno, Sistema};

/// `[pendientes]` block framing (`board/pending.py`, ANCLA-CON-PENDIENTES).
pub const TOPE_BLOQUE_BYTES: usize = 2 * 1024;
pub const ETIQUETA: &str = "[pendientes]";
pub const NO_CALCULADO: &str = "[pendientes] no calculado";
pub const COLA: &str = "… y {n} más: `relay pendientes`";

fn uso() -> i32 {
    eprintln!("uso: relay ancla [<proyecto>]");
    2
}

/// Head of `texto` trimmed to `tope` BYTES; the tail names how many lines
/// are missing (`board/pending.py::_recorta`, byte-exact).
#[must_use]
pub fn recorta(texto: &str, tope: usize) -> String {
    let lineas: Vec<&str> = texto.lines().collect();
    let mut visibles: Vec<&str> = Vec::new();
    for linea in &lineas {
        let mut propuesta = visibles.clone();
        propuesta.push(linea);
        if propuesta.join("\n").len() > tope {
            break;
        }
        visibles = propuesta;
    }
    if visibles.len() == lineas.len() {
        return visibles.join("\n");
    }
    loop {
        let faltan = lineas.len() - visibles.len();
        let cola = COLA.replace("{n}", &faltan.to_string());
        let mut propuesta = visibles.clone();
        propuesta.push(&cola);
        if propuesta.join("\n").len() <= tope {
            return propuesta.join("\n");
        }
        if visibles.is_empty() {
            let mut fin = tope.min(cola.len());
            while !cola.is_char_boundary(fin) {
                fin -= 1;
            }
            return cola[..fin].to_string();
        }
        visibles.pop();
    }
}

/// `[ancla]` flags over the same files the anchor included
/// (`cli/relay.py::ancla_flags`).
fn banderas(
    ent: &dyn Entorno,
    proyecto: &std::path::Path,
    buzon: &str,
    linea: Option<&str>,
) -> Vec<String> {
    let Ok(foco) = focus_dir(ent, proyecto) else {
        return Vec::new();
    };
    let mut rutas = vec![foco.join("PROJECT.md")];
    if let Some(linea) = linea {
        rutas.push(foco.join("lines").join(format!("{linea}.md")));
    } else if !buzon.is_empty() {
        rutas.extend(
            lineas_pm(&foco, buzon)
                .iter()
                .map(|l| foco.join("lines").join(format!("{l}.md"))),
        );
    }
    let mut flags = Vec::new();
    for ruta in rutas {
        if !ruta.is_file() {
            continue;
        }
        match leer(&ruta) {
            Ok(Some(texto)) => {
                for f in revisar(&texto, 60, 12000) {
                    flags.push(format!(
                        "[ancla] {}: {f}",
                        ruta.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
            }
            Ok(None) => {}
            Err(e) => flags.push(format!(
                "[ancla] {}: no verificable: {e}",
                ruta.file_name().unwrap_or_default().to_string_lossy()
            )),
        }
    }
    flags
}

/// Pending block through the unmigrated `relay pendientes` child.
fn bloque(ent: &dyn Entorno, proyecto: &std::path::Path, buzon: &str) -> String {
    let raiz = raiz_pendientes(ent, proyecto).unwrap_or_else(|_| proyecto.to_path_buf());
    let cuerpo = hijo_pendientes(&raiz, buzon);
    match cuerpo {
        None => NO_CALCULADO.to_string(),
        Some(texto) => recorta(&format!("{ETIQUETA}\n{}", texto.trim()), TOPE_BLOQUE_BYTES),
    }
}

/// Runs `board/pending.py <raiz> [--buzon <b>]`, capturing stdout.
///
/// Direct module exec, not `cli/relay.py pendientes`: the router entry
/// demands a registered session and the hook has none. `PYTHONPATH` mirrors
/// the router (`enrutador::comando_en`); the module has no `sys.path`
/// bootstrap of its own.
fn hijo_pendientes(raiz: &std::path::Path, buzon: &str) -> Option<String> {
    let repo = crate::enrutador::raiz_repo()?;
    let script = repo.join("scripts").join("board").join("pending.py");
    if !script.is_file() {
        return None;
    }
    let mut cmd = std::process::Command::new(crate::enrutador::INTERPRETE);
    cmd.arg(&script).arg(raiz);
    if !buzon.is_empty() {
        cmd.arg("--buzon").arg(buzon);
    }
    let scripts = repo.join("scripts");
    let pasado = std::env::var("PYTHONPATH").unwrap_or_default();
    let junto = if pasado.is_empty() {
        scripts.to_string_lossy().into_owned()
    } else {
        format!("{}:{pasado}", scripts.display())
    };
    cmd.env("PYTHONPATH", junto);
    let salida = cmd.output().ok()?;
    if !salida.status.success() {
        return None;
    }
    String::from_utf8(salida.stdout).ok()
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let mut proyecto: Option<&str> = None;
    for arg in args {
        if arg.starts_with('-') || proyecto.is_some() {
            return uso();
        }
        proyecto = Some(arg);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let raiz = match &proyecto {
        Some(p) => {
            let rel = PathBuf::from(p);
            if rel.is_absolute() {
                rel
            } else {
                cwd.join(rel)
            }
        }
        None => cwd,
    };
    let raiz = std::fs::canonicalize(&raiz).unwrap_or(raiz);
    let sistema = Sistema;
    let buzon = sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    let linea = sistema.var("PM_LINE").unwrap_or_default();
    let linea = linea.trim().to_string();
    let linea = if linea.is_empty() { None } else { Some(linea) };
    let po = match buzon_po(&raiz) {
        Ok(po) => po,
        Err(e) => {
            eprintln!("relay ancla: {e}");
            return 1;
        }
    };
    let ancla = match texto_turno(&sistema, &raiz, buzon, linea.as_deref(), &po) {
        Ok(texto) => texto,
        Err(e) => {
            eprintln!("relay ancla: {e}");
            return 1;
        }
    };
    let cuerpo = bloque(&sistema, &raiz, buzon);
    println!("{ancla}\n\n{cuerpo}");
    for flag in banderas(&sistema, &raiz, buzon, linea.as_deref()) {
        println!("{flag}");
    }
    0
}

/// `core/turn.py::ancla_texto` over the native focus composition.

/// Visible for tests: the non-UTF-8 focus path also matters.
pub fn _texto_para_prueba(path: &std::path::Path, texto: &str) -> String {
    texto_ancla(path, texto)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn etiqueta(cuerpo: &str) -> String {
        recorta(&format!("{ETIQUETA}\n{}", cuerpo.trim()), TOPE_BLOQUE_BYTES)
    }

    #[test]
    fn bloque_corto_pasa_intacto() {
        assert_eq!(etiqueta("a\nb\nc"), "[pendientes]\na\nb\nc");
    }

    #[test]
    fn bloque_largo_recorta_por_bytes_con_cola() {
        let cuerpo = "línea con tildes áéíóú\n".repeat(100);
        let salida = etiqueta(&cuerpo);
        assert!(salida.as_bytes().len() <= TOPE_BLOQUE_BYTES, "cabe en 2 KB");
        assert!(
            salida.ends_with("`relay pendientes`"),
            "la cola nombra el comando"
        );
        assert!(
            salida.starts_with("[pendientes]\nlínea"),
            "conserva la cabeza"
        );
    }

    #[test]
    fn borde_exactamente_al_tope_no_recorta() {
        let cuerpo = format!(
            "{}\n{}",
            "x".repeat(100),
            "y".repeat(TOPE_BLOQUE_BYTES - "[pendientes]\n".len() - 100 - 1)
        );
        assert_eq!(
            etiqueta(&cuerpo),
            format!("[pendientes]\n{}", cuerpo.trim())
        );
    }
}
