//! `relay ancla [<proyecto>]`: session-start anchor.
//!
//! Anchor composed here ([`ancla_completa`], the one function behind `relay ancla`
//! and the wake paths); pending block reuses `relay pendientes` child
//! (same binary). Failed child degrades to `[pendientes] no calculado`.

use std::path::{Path, PathBuf};

use relay_board::ancla::{buzon_po, focus_dir, leer, lineas_ancla, raiz_pendientes};
use relay_board::ancla_check::{directivas, revisar};
use relay_core::entorno::{exe_real, Entorno, Sistema};

use super::focus::{aviso_lineas, epica_de, epica_nombrada, gestion_del_foco};

/// Hard cap of the whole `relay ancla` output, in characters (not bytes):
/// Claude Code keeps only a preview of a SessionStart hook over 10,000
/// characters, so the anchor must never reach that.
pub const TOPE_ANCLA_CHARS: usize = 9_500;
const SEPARADOR: &str = "\n\n";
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
        // No kept line fits: never hand back the tail alone, not even a
        // truncated slice of it. A headless fragment reads as content.
        if visibles.is_empty() {
            return String::new();
        }
        let faltan = lineas.len() - visibles.len();
        let cola = COLA.replace("{n}", &faltan.to_string());
        let mut propuesta = visibles.clone();
        propuesta.push(&cola);
        if propuesta.join("\n").len() <= tope {
            return propuesta.join("\n");
        }
        visibles.pop();
    }
}

/// One directive in force, ready to print as a single compact line.
struct FilaAncla {
    id: String,
    ambito: String,
    texto: String,
    ruta: PathBuf,
    fecha: String,
    linea: usize,
    archivo: usize,
}

impl FilaAncla {
    fn linea_visible(&self) -> String {
        let linea = if self.ambito.is_empty() {
            format!("- {}: {}", self.id, self.texto)
        } else {
            format!("- {} ({}): {}", self.id, self.ambito, self.texto)
        };
        linea.trim_end().to_string()
    }
}

fn caracteres(texto: &str) -> usize {
    texto.chars().count()
}

/// Characters of `secciones` joined with the blank-line separator.
fn total_secciones(secciones: &[String]) -> usize {
    if secciones.is_empty() {
        return 0;
    }
    secciones.iter().map(|s| caracteres(s)).sum::<usize>()
        + SEPARADOR.chars().count() * (secciones.len() - 1)
}

/// Extra characters a trailing `pie` costs over `base` (its separator too).
fn costo_pie(base: usize, pie: &str) -> usize {
    if pie.is_empty() {
        0
    } else if base == 0 {
        caracteres(pie)
    } else {
        SEPARADOR.chars().count() + caracteres(pie)
    }
}

/// The overflow footer: one line per file naming the ids that did not fit,
/// with the path where to read them whole. Empty when everything fit.
fn pie_sin_caber(restantes: &[&FilaAncla]) -> String {
    let mut rutas: Vec<&Path> = Vec::new();
    let mut por_ruta: Vec<Vec<&str>> = Vec::new();
    for fila in restantes {
        match rutas.iter().position(|r| *r == fila.ruta.as_path()) {
            Some(i) => por_ruta[i].push(fila.id.as_str()),
            None => {
                rutas.push(fila.ruta.as_path());
                por_ruta.push(vec![fila.id.as_str()]);
            }
        }
    }
    rutas
        .iter()
        .zip(por_ruta.iter())
        .map(|(ruta, ids)| {
            format!(
                "Sin caber en la salida: {} — {}",
                ids.join(", "),
                ruta.display()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The objective of one focus file: its `## Objective` section whole, else
/// its first blockquote, else its first prose paragraph (real epic files
/// carry the objective as a paragraph, with no section of their own).
fn objetivo_de_foco(texto: &str) -> String {
    let lineas = lineas_ancla(texto);
    let es_titulo = |l: &str| l.trim().starts_with('#');
    for (i, linea) in lineas.iter().enumerate() {
        let t = linea.trim();
        let titulo = t.trim_start_matches('#').trim();
        if t.starts_with("##") && !t.starts_with("###") && titulo.eq_ignore_ascii_case("Objective")
        {
            let cuerpo: Vec<&str> = lineas[i + 1..]
                .iter()
                .take_while(|l| !es_titulo(l))
                .copied()
                .collect();
            let objetivo = cuerpo.join("\n").trim().to_string();
            if !objetivo.is_empty() {
                return objetivo;
            }
        }
    }
    let mut cita: Vec<&str> = Vec::new();
    for linea in &lineas {
        if linea.trim_start().starts_with('>') {
            cita.push(linea);
        } else if !cita.is_empty() {
            break;
        }
    }
    if !cita.is_empty() {
        return cita.join("\n").trim().to_string();
    }
    let mut parrafo: Vec<&str> = Vec::new();
    for linea in &lineas {
        let t = linea.trim();
        if parrafo.is_empty()
            && (t.is_empty()
                || es_titulo(t)
                || t.starts_with('|')
                || t.starts_with("**Level:**")
                || t.starts_with("**State:**")
                || t.starts_with("**PM:**")
                || t.starts_with("**PO:**"))
        {
            continue;
        }
        if t.is_empty() || es_titulo(t) || t.starts_with('|') {
            break;
        }
        parrafo.push(linea);
    }
    parrafo.join("\n").trim().to_string()
}

/// The in-force directives of one focus file, as visible rows.
fn filas_de_foco(ruta: &Path, texto: &str, archivo: usize) -> Vec<FilaAncla> {
    directivas(&lineas_ancla(texto))
        .into_iter()
        .filter(|d| d.estado.trim() == "in force")
        .map(|d| FilaAncla {
            id: d.id,
            ambito: d.ambito,
            texto: d.texto,
            ruta: ruta.to_path_buf(),
            fecha: d.fecha,
            linea: d.linea,
            archivo,
        })
        .collect()
}

/// The whole anchor under [`TOPE_ANCLA_CHARS`]: warnings, the project
/// objective, the epic objective, then the in-force directives newest
/// first (never cut in half; the rest are named in the final footer),
/// then the bounded commitments/pending blocks. The trailing newline
/// `run` prints is part of the cap, so the content stops one short.
fn salida_ancla_acotada(
    avisos: &[String],
    objetivos: &[(PathBuf, String)],
    mut filas: Vec<FilaAncla>,
    banderas: &[String],
    compromisos: &[String],
    pendientes: Option<String>,
) -> String {
    let limite = TOPE_ANCLA_CHARS.saturating_sub(1);
    filas.sort_by(|a, b| {
        b.fecha
            .cmp(&a.fecha)
            .then(a.archivo.cmp(&b.archivo))
            .then(b.linea.cmp(&a.linea))
    });
    let pie_todas = pie_sin_caber(&filas.iter().collect::<Vec<_>>());
    let objetivos_seccion: Vec<String> = objetivos
        .iter()
        .filter(|(_, objetivo)| !objetivo.trim().is_empty())
        .map(|(ruta, objetivo)| format!("<!-- {} -->\n{}", ruta.display(), objetivo.trim_end()))
        .collect();
    // Warnings first; each `[ancla]` flag joins only if the objectives and
    // the overflow footer for every directive still fit after it.
    let mut lineas_aviso: Vec<String> = avisos.to_vec();
    for bandera in banderas {
        let mut prueba = lineas_aviso.clone();
        prueba.push(bandera.clone());
        let mut secciones_prueba = vec![prueba.join("\n")];
        secciones_prueba.extend(objetivos_seccion.clone());
        let total = total_secciones(&secciones_prueba);
        if total + costo_pie(total, &pie_todas) <= limite {
            lineas_aviso = prueba;
        }
    }
    let mut secciones: Vec<String> = Vec::new();
    if !lineas_aviso.is_empty() {
        secciones.push(lineas_aviso.join("\n"));
    }
    secciones.extend(objetivos_seccion);
    // Directives newest first, whole or not at all: the first one that does
    // not fit (with the footer for the rest) sends itself and every older
    // one to the footer.
    let mut visibles: Vec<String> = Vec::new();
    let mut corte = filas.len();
    for (i, fila) in filas.iter().enumerate() {
        let pie = pie_sin_caber(&filas[i + 1..].iter().collect::<Vec<_>>());
        let mut prueba = visibles.clone();
        prueba.push(fila.linea_visible());
        let mut secciones_prueba = secciones.clone();
        secciones_prueba.push(prueba.join("\n"));
        let total = total_secciones(&secciones_prueba);
        if total + costo_pie(total, &pie) <= limite {
            visibles = prueba;
        } else {
            corte = i;
            break;
        }
    }
    if !visibles.is_empty() {
        secciones.push(visibles.join("\n"));
    }
    let pie = pie_sin_caber(&filas[corte..].iter().collect::<Vec<_>>());
    // Commitments fill whole lines into whatever room is left.
    let mut aceptados: Vec<String> = Vec::new();
    for linea in compromisos {
        let mut prueba = aceptados.clone();
        prueba.push(linea.clone());
        let mut secciones_prueba = secciones.clone();
        secciones_prueba.push(format!("[compromiso]\n{}", prueba.join("\n")));
        let total = total_secciones(&secciones_prueba);
        if total + costo_pie(total, &pie) <= limite {
            aceptados = prueba;
        } else {
            break;
        }
    }
    if !aceptados.is_empty() {
        secciones.push(format!("[compromiso]\n{}", aceptados.join("\n")));
    }
    // Pending block, trimmed by lines to the room that remains.
    let candidato = match pendientes {
        Some(cuerpo) => format!("{ETIQUETA}\n{}", cuerpo.trim()),
        None => NO_CALCULADO.to_string(),
    };
    let ocupado = total_secciones(&secciones);
    let separador = if secciones.is_empty() {
        0
    } else {
        SEPARADOR.chars().count()
    };
    let reserva = separador + costo_pie(ocupado + separador, &pie);
    if ocupado + reserva < limite {
        let disponible = limite - ocupado - reserva;
        // The header plus one whole line must fit, or the block is
        // omitted: `recorta` alone would otherwise return the tail
        // without the `[pendientes]` header. Byte lengths, because
        // `disponible` is spent as a byte budget below.
        let mut lineas_candidato = candidato.lines();
        let cabecera = lineas_candidato.next().unwrap_or_default();
        let minimo = match lineas_candidato.next() {
            Some(primera) => cabecera.len() + 1 + primera.len(),
            None => candidato.len(),
        };
        if disponible >= minimo {
            // `recorta` caps bytes; bytes are never fewer than characters,
            // so a byte budget of `disponible` also bounds the characters.
            let ajustado = recorta(&candidato, disponible);
            if ajustado.starts_with(ETIQUETA) && !ajustado.trim().is_empty() {
                secciones.push(ajustado);
            }
        }
    }
    if !pie.is_empty() {
        secciones.push(pie);
    }
    let mut salida = secciones.join(SEPARADOR);
    // Pathological head (warnings + objectives alone over the cap): keep
    // whole lines up to the cap rather than ever exceed it.
    if caracteres(&salida) > limite {
        let hasta: String = salida.chars().take(limite).collect();
        salida = hasta
            .rsplit_once('\n')
            .map(|(cabeza, _)| cabeza.to_string())
            .unwrap_or(hasta);
        while salida.ends_with('\n') {
            salida.pop();
        }
    }
    salida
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
    let buzon = buzon.trim().to_string();
    match ancla_completa(&sistema, &raiz, &buzon, epica_arg.as_deref()) {
        Ok(salida) => {
            println!("{salida}");
            0
        }
        Err(e) => {
            eprintln!("relay ancla: {e}");
            1
        }
    }
}

/// The whole anchor text for `raiz` and mailbox `buzon`: the one composition
/// behind `relay ancla` and every wake path, so a waking session gets the
/// very same focus text the command prints. `epica` names an epic under the
/// gestion; without it the epic of `raiz` itself applies when there is one.
pub(crate) fn ancla_completa(
    ent: &dyn Entorno,
    raiz: &Path,
    buzon: &str,
    epica: Option<&str>,
) -> Result<String, relay_board::ancla::Error> {
    let foco = focus_dir(ent, raiz)?;
    let epica = match epica {
        Some(nombre) => Some(epica_nombrada(&gestion_del_foco(&foco), nombre)),
        None => epica_de(raiz),
    };
    let mut avisos: Vec<String> = Vec::new();
    if let Some(aviso) = aviso_lineas(&foco) {
        avisos.push(aviso);
    }
    let mut objetivos: Vec<(PathBuf, String)> = Vec::new();
    let mut filas: Vec<FilaAncla> = Vec::new();
    let proyecto_ruta = foco.join("PROJECT.md");
    match std::fs::read_to_string(&proyecto_ruta) {
        Ok(texto) => {
            objetivos.push((proyecto_ruta.clone(), objetivo_de_foco(&texto)));
            filas.extend(filas_de_foco(&proyecto_ruta, &texto, 0));
        }
        Err(_) => avisos.push(format!(
            "[focus] no {}: the project objective is not written down. Ask the PO for it.",
            proyecto_ruta.display()
        )),
    }
    if let Some(ruta_epica) = epica.as_deref() {
        match std::fs::read_to_string(ruta_epica) {
            Ok(texto) => {
                let estado_epica = relay_board::focus::header(&texto, "State").unwrap_or_default();
                if estado_epica != "active" {
                    let estado_txt = if estado_epica.is_empty() {
                        "without state"
                    } else {
                        &estado_epica
                    };
                    avisos.push(format!(
                        "[focus] epic {:?} is {estado_txt}, not active.",
                        ruta_epica
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ));
                }
                objetivos.push((ruta_epica.to_path_buf(), objetivo_de_foco(&texto)));
                filas.extend(filas_de_foco(ruta_epica, &texto, 1));
            }
            Err(_) => avisos.push(format!(
                "[focus] no {}: the epic anchor is not written down.",
                ruta_epica.display()
            )),
        }
    }
    // The supervisor is the PO: without a mailbox in the environment, its
    // commitments are still the ones to show.
    let titular = if buzon.is_empty() {
        buzon_po(raiz).unwrap_or_default()
    } else {
        buzon.to_string()
    };
    let comprometidos = compromisos(ent, raiz, &titular);
    let raiz_pendientes = raiz_pendientes(ent, raiz).unwrap_or_else(|_| raiz.to_path_buf());
    let pendientes = hijo_pendientes(&raiz_pendientes, buzon);
    let banderas = banderas(ent, raiz, epica.as_deref());
    Ok(salida_ancla_acotada(
        &avisos,
        &objetivos,
        filas,
        &banderas,
        &comprometidos,
        pendientes,
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn etiqueta(cuerpo: &str) -> String {
        recorta(&format!("{ETIQUETA}\n{}", cuerpo.trim()), 2 * 1024)
    }

    #[test]
    fn bloque_corto_pasa_intacto() {
        assert_eq!(etiqueta("a\nb\nc"), "[pendientes]\na\nb\nc");
    }

    #[test]
    fn bloque_largo_recorta_por_bytes_con_cola() {
        let cuerpo = "línea con tildes áéíóú\n".repeat(100);
        let salida = etiqueta(&cuerpo);
        assert!(salida.len() <= 2 * 1024, "cabe en 2 KB");
        assert!(
            salida.ends_with("`relay pendientes`"),
            "la cola nombra el comando"
        );
        assert!(
            salida.starts_with("[pendientes]\nlínea"),
            "conserva la cabeza"
        );
    }

    fn fila(id: &str, texto: &str, fecha: &str, linea: usize) -> FilaAncla {
        FilaAncla {
            id: id.to_string(),
            ambito: "project".to_string(),
            texto: texto.to_string(),
            ruta: PathBuf::from("foco").join("PROJECT.md"),
            fecha: fecha.to_string(),
            linea,
            archivo: 0,
        }
    }

    #[test]
    fn salida_acotada_ordenada_por_fecha_y_sin_pie_si_cabe() {
        let filas = vec![
            fila("D-1", "primera instrucción", "2026-01-01", 1),
            fila("D-2", "segunda instrucción", "2026-01-03", 2),
            fila("D-3", "tercera instrucción", "2026-01-02", 3),
        ];
        let salida = salida_ancla_acotada(
            &["[focus] aviso".to_string()],
            &[(
                PathBuf::from("foco").join("PROJECT.md"),
                "> el objetivo".to_string(),
            )],
            filas,
            &[],
            &[],
            Some("PO: nada".to_string()),
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe: {}",
            caracteres(&salida)
        );
        let p2 = salida
            .find("- D-2 (project): segunda instrucción")
            .expect("D-2 visible");
        let p3 = salida
            .find("- D-3 (project): tercera instrucción")
            .expect("D-3 visible");
        let p1 = salida
            .find("- D-1 (project): primera instrucción")
            .expect("D-1 visible");
        assert!(p2 < p3 && p3 < p1, "la más nueva primero:\n{salida}");
        assert!(
            salida.find("[focus] aviso").expect("aviso") < p2,
            "avisos primero"
        );
        assert!(
            !salida.contains("Sin caber"),
            "sin pie cuando cabe todo:\n{salida}"
        );
    }

    #[test]
    fn salida_acotada_nunca_supera_el_tope_y_nombra_el_resto() {
        let texto = "instrucción larga con tildes áéíóú ".repeat(12);
        let filas: Vec<FilaAncla> = (1..=60)
            .map(|n| fila(&format!("D-{n}"), &texto, "2026-01-01", n))
            .collect();
        let salida = salida_ancla_acotada(
            &[],
            &[(
                PathBuf::from("foco").join("PROJECT.md"),
                "> el objetivo entero del proyecto".to_string(),
            )],
            filas,
            &[],
            &[],
            Some("PO: algo".to_string()),
        );
        assert!(
            caracteres(&salida) <= TOPE_ANCLA_CHARS,
            "cabe: {}",
            caracteres(&salida)
        );
        assert!(
            salida.contains("> el objetivo entero del proyecto"),
            "objetivo entero"
        );
        let pie = salida
            .rsplit("Sin caber en la salida:")
            .next()
            .expect("pie presente");
        assert!(
            pie.contains(
                &PathBuf::from("foco")
                    .join("PROJECT.md")
                    .display()
                    .to_string()
            ),
            "el pie nombra la ruta"
        );
        let linea60 = format!("- D-60 (project): {}", texto.trim());
        assert!(salida.contains(&linea60), "la más nueva sale entera");
        assert!(!pie.contains("- D-60"), "D-60 no se repite en el pie");
    }

    #[test]
    fn el_objetivo_sin_seccion_salta_al_primer_parrafo() {
        let texto = "# Épica real\n\nEl objetivo va en este párrafo suelto, sin sección propia.\n\n## Resultados\n\n| Id | Resultado |\n|---|---|\n| R1 | nada |\n";
        assert!(
            objetivo_de_foco(texto).contains("El objetivo va en este párrafo suelto"),
            "sin sección, el primer párrafo es el objetivo"
        );
    }

    #[test]
    fn una_instruccion_con_pipe_escapado_sale_entera() {
        let texto = "# Foco\n\n## Objective\n\n> objetivo\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | project | texto con \\| pipe adentro | 2026-12-01 | — | in force |\n";
        let filas = filas_de_foco(&PathBuf::from("foco").join("PROJECT.md"), texto, 0);
        assert_eq!(filas.len(), 1, "la fila se lee como una sola");
        assert_eq!(filas[0].texto, "texto con | pipe adentro");
        assert_eq!(
            filas[0].linea_visible(),
            "- D-1 (project): texto con | pipe adentro"
        );
    }

    #[test]
    fn borde_exactamente_al_tope_no_recorta() {
        let cuerpo = format!(
            "{}\n{}",
            "x".repeat(100),
            "y".repeat(2 * 1024 - "[pendientes]\n".len() - 100 - 1)
        );
        assert_eq!(
            etiqueta(&cuerpo),
            format!("[pendientes]\n{}", cuerpo.trim())
        );
    }

    #[test]
    fn recorta_sin_espacio_para_cabecera_y_linea_devuelve_vacio() {
        // Hueco de 12 a 43 bytes: ni la cabecera mas una linea entera
        // caben, asi que no hay cola huerfana ni trozo truncado de ella.
        assert_eq!(recorta("[pendientes] no calculado", 20), "");
        assert_eq!(recorta("[pendientes] no calculado", 12), "");
        assert_eq!(recorta("[pendientes]\nPO: nada", 20), "");
        assert_eq!(recorta("[pendientes]\nPO: nada", 12), "");
    }

    #[test]
    fn sin_hueco_para_pendientes_el_bloque_se_omite() {
        // Deja exactamente 20 de hueco para el bloque: cabe la etiqueta
        // sola, pero no la cabecera mas una linea entera (25 en el caso
        // `no calculado`; 21 con cuerpo `PO: nada`).
        let ruta = PathBuf::from("foco").join("PROJECT.md");
        let prefijo = format!("<!-- {} -->\n", ruta.display());
        let limite = TOPE_ANCLA_CHARS - 1;
        // (hueco, pendientes, el bloque cabe entero?)
        let casos: [(usize, Option<String>, bool); 5] = [
            (20, None, false),
            (12, None, false),
            (24, None, false),
            (20, Some("PO: nada".to_string()), false),
            (12, Some("PO: nada".to_string()), false),
        ];
        for (disponible, pendientes, cabe) in casos {
            let cuerpo = "x".repeat(limite - disponible - 2 - caracteres(&prefijo));
            let objetivos = vec![(ruta.clone(), cuerpo)];
            let salida = salida_ancla_acotada(&[], &objetivos, vec![], &[], &[], pendientes);
            assert_eq!(
                salida.contains(ETIQUETA),
                cabe,
                "hueco {disponible}: bloque presente = {cabe}"
            );
            if !cabe {
                assert!(
                    !salida.contains("relay pendientes"),
                    "hueco {disponible}: sin cola huerfana"
                );
            }
            assert!(caracteres(&salida) <= TOPE_ANCLA_CHARS, "cabe en el tope");
        }
        // Con 25 justos, `no calculado` entra entero y el bloque sale.
        let cuerpo = "x".repeat(limite - 25 - 2 - caracteres(&prefijo));
        let salida = salida_ancla_acotada(&[], &[(ruta, cuerpo)], vec![], &[], &[], None);
        assert!(
            salida.contains(NO_CALCULADO),
            "con el hueco justo el bloque sale entero"
        );
    }
}
