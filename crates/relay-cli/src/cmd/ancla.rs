//! `relay ancla [<proyecto>]`: session-start anchor.
//!
//! Anchor composed by `relay-board::ancla`; pending block reuses `relay
//! pendientes` child (same binary). Failed child degrades to
//! `[pendientes] no calculado`.

use std::path::PathBuf;

use relay_board::ancla::{buzon_po, focus_dir, leer, raiz_pendientes};
use relay_board::ancla_check::revisar;
use relay_core::entorno::{exe_real, Entorno, Sistema};

use super::focus::{ancla_en_foco, epica_de, epica_nombrada, gestion_del_foco};

pub const TOPE_BLOQUE_BYTES: usize = 2 * 1024;
pub const ETIQUETA: &str = "[pendientes]";
pub const NO_CALCULADO: &str = "[pendientes] no calculado";
pub const COLA: &str = "… y {n} más: `relay pendientes`";

fn uso() -> i32 {
    eprintln!("uso: relay ancla [<proyecto>] [--epic EPIC]");
    2
}

/// Head of `texto` trimmed to `tope` BYTES; tail names missing lines.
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

/// `[ancla]` flags over the same files the anchor included.
fn banderas(
    ent: &dyn Entorno,
    proyecto: &std::path::Path,
    epica: Option<&std::path::Path>,
) -> Vec<String> {
    let Ok(foco) = focus_dir(ent, proyecto) else {
        return Vec::new();
    };
    let mut rutas = vec![foco.join("PROJECT.md")];
    if let Some(epica) = epica {
        rutas.push(epica.to_path_buf());
    }
    let mut flags = Vec::new();
    for ruta in rutas {
        if !ruta.is_file() {
            continue;
        }
        match leer(&ruta) {
            Ok(Some(texto)) => {
                // A real EPIC.md is prose plus a directive table, not a focus
                // file: only a focus-shaped epic is linted.
                let es_epica = ruta.file_name().is_some_and(|n| n == "EPIC.md");
                let tiene_forma = texto.contains("**Level:**") || texto.contains("**State:**");
                if es_epica && !tiene_forma {
                    continue;
                }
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

/// Pending block via `relay pendientes` child.
pub(crate) fn bloque(ent: &dyn Entorno, proyecto: &std::path::Path, buzon: &str) -> String {
    let raiz = raiz_pendientes(ent, proyecto).unwrap_or_else(|_| proyecto.to_path_buf());
    let cuerpo = hijo_pendientes(&raiz, buzon);
    match cuerpo {
        None => NO_CALCULADO.to_string(),
        Some(texto) => recorta(&format!("{ETIQUETA}\n{}", texto.trim()), TOPE_BLOQUE_BYTES),
    }
}

/// Pending block via `relay pendientes` child. Same binary ([`exe_real`]:
/// canonical path, so a symlinked `relay` spawns the real one). Failed
/// child degrades to `NO_CALCULADO`.
fn hijo_pendientes(raiz: &std::path::Path, buzon: &str) -> Option<String> {
    let binario = exe_real()?;
    let mut cmd = std::process::Command::new(binario);
    cmd.arg("pendientes").arg(raiz);
    if !buzon.is_empty() {
        cmd.arg("--buzon").arg(buzon);
    }
    let salida = cmd.output().ok()?;
    if !salida.status.success() {
        return None;
    }
    String::from_utf8(salida.stdout).ok()
}

/// Open commitments of the mailbox, one short line each (best effort: an
/// unreadable inbox never blocks the anchor).
fn compromisos(ent: &dyn Entorno, proyecto: &std::path::Path, buzon: &str) -> Vec<String> {
    if buzon.is_empty() {
        return Vec::new();
    }
    let Ok(inbox) = raiz_pendientes(ent, proyecto) else {
        return Vec::new();
    };
    crate::compromiso::mios_lines(&inbox, buzon).unwrap_or_default()
}

pub fn run(args: &[String]) -> i32 {
    let mut proyecto: Option<&str> = None;
    let mut epica_arg: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--epic" => {
                let Some(nombre) = args.get(i + 1) else {
                    return uso();
                };
                epica_arg = Some(nombre.clone());
                i += 2;
            }
            a if a.starts_with('-') => return uso(),
            a => {
                if proyecto.is_some() {
                    return uso();
                }
                proyecto = Some(a);
                i += 1;
            }
        }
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
    let raiz = relay_core::fs::canonical(&raiz).unwrap_or(raiz);
    let sistema = Sistema;
    let buzon = sistema.var("AGENT_RELAY_BUZON").unwrap_or_default();
    let buzon = buzon.trim();
    let foco = match focus_dir(&sistema, &raiz) {
        Ok(foco) => foco,
        Err(e) => {
            eprintln!("relay ancla: {e}");
            return 1;
        }
    };
    let epica = match epica_arg {
        Some(nombre) => Some(epica_nombrada(&gestion_del_foco(&foco), &nombre)),
        None => epica_de(&raiz),
    };
    let mut partes = vec![ancla_en_foco(&foco, epica.as_deref())];
    // The supervisor is the PO: without a mailbox in the environment, its
    // commitments are still the ones to show.
    let titular = if buzon.is_empty() {
        buzon_po(&raiz).unwrap_or_default()
    } else {
        buzon.to_string()
    };
    let comprometidos = compromisos(&sistema, &raiz, &titular);
    if !comprometidos.is_empty() {
        partes.push(format!("[compromiso]\n{}", comprometidos.join("\n")));
    }
    partes.push(bloque(&sistema, &raiz, buzon));
    println!("{}", partes.join("\n\n"));
    for flag in banderas(&sistema, &raiz, epica.as_deref()) {
        println!("{flag}");
    }
    0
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
        assert!(salida.len() <= TOPE_BLOQUE_BYTES, "cabe en 2 KB");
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
