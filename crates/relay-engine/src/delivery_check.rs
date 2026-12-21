//! The content rules of `dev_worktree entregar`. Every rule runs and
//! every failure is reported at once (ENTREGAR-REVISAR). Messages keep
//! their wording: devs and PMs read them, and the tests pin them.

use relay_config::ruta_ticket;
use relay_git::arbol::{Git, GitCli};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One delivery under check.
pub struct Delivery<'a> {
    /// The application repo.
    pub project: &'a Path,
    /// The gestion root (parent of `inbox/`).
    pub gestion: &'a Path,
    /// The request's base commit.
    pub base: &'a str,
    /// The delivered commit.
    pub sha: &'a str,
    /// The request's ticket, if it has one.
    pub ticket: Option<&'a str>,
}

/// Paths the commit changes: three dots over `origin/main`, else the base.
pub fn changed(git: &dyn Git, d: &Delivery) -> Vec<String> {
    let range = format!("origin/main...{}", d.sha);
    git.correr(d.project, &["diff", "--name-only", &range])
        .or_else(|_| git.correr(d.project, &["diff", "--name-only", d.base, d.sha]))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// No changed path is a byte copy of the same path in the gestion (COPIA-POR-HASH).
pub fn no_gestion_copies(git: &dyn Git, d: &Delivery, changed: &[String]) -> Result<(), String> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let gestion = real(d.gestion);
    if gestion == real(d.project) {
        return Ok(());
    }
    let copies: Vec<&str> = changed
        .iter()
        .filter(|p| {
            let path = gestion.join(p);
            path.is_file() && {
                let branch = git.correr(d.project, &["ls-tree", "--object-only", d.sha, "--", p]);
                let local = git.correr(d.project, &["hash-object", &path.to_string_lossy()]);
                matches!((branch, local), (Ok(a), Ok(b)) if a == b)
            }
        })
        .map(String::as_str)
        .take(5)
        .collect();
    if copies.is_empty() {
        return Ok(());
    }
    Err(format!(
        "la rama trae copias de archivos de gestión: {}. Los reportes y capturas viven solo en gestión; sácalos de la rama con git rm.",
        copies.join(", ")
    ))
}

/// The ticket's report path (`<epic>/reports/<ticket>.md`), if the ticket exists.
pub fn report_of(gestion: &Path, ticket: &str) -> Option<PathBuf> {
    let path = ruta_ticket(gestion, ticket)?;
    Some(
        path.parent()?
            .parent()?
            .join("reports")
            .join(path.file_name()?),
    )
}

/// Starter report written when `entregar` finds no report
/// (ENTREGA-REPORTE-DE-UNA): every required section, the delivered short
/// SHA already cited, placeholders only where the dev alone knows the
/// content. BUROCRACIA-DEV (owner 2026-12-21): `## Evidencia` is generated
/// from the delivery (the files of the diff and where the gate records the
/// selection it ran), and `## Qué mirar con sesión` defaults to «Nada.».
/// The caller writes it with `create_new` so an existing report is never
/// overwritten. Fillers come from [`relay_gate::cola::MARCADORES_PLANTILLA`]
/// so the template and the check share the same strings
/// (REPORTE-SIN-PLANTILLA).
#[must_use]
pub fn plantilla(ticket: &str, corto: &str, archivos: &[String]) -> String {
    let marcador = |seccion: &str| {
        relay_gate::cola::MARCADORES_PLANTILLA
            .iter()
            .find(|(s, _)| *s == seccion)
            .map(|(_, m)| *m)
            .unwrap_or("")
    };
    let lista: String = if archivos.is_empty() {
        "- (el diff no cambia archivos)\n".to_string()
    } else {
        archivos.iter().map(|a| format!("- `{a}`\n")).collect()
    };
    format!(
        "# {ticket} · reporte del dev\n\
         \n\
         **SHA entregado:** `{corto}`\n\
         \n\
         ## Cambios\n\
         \n\
         - {cambios}\n\
         \n\
         ## Evidencia\n\
         \n\
         Generada por `entregar`: el gate del pedido corre la selección de tests \
         afectada sobre `{corto}` y la deja en su fila `gate.finished`. Archivos del diff:\n\
         \n\
         {lista}\
         \n\
         ## Transiciones\n\
         \n\
         - {transiciones} -> Entregado -> ARevision\n\
         \n\
         ## Decisiones fuera del ticket\n\
         \n\
         Ninguna.\n\
         \n\
         ## Criterios\n\
         \n\
         <una fila por punto del ticket: `punto | qué lo hace (archivo::símbolo) | test que lo cubre \
         (archivo::nombre)`; un punto fuera a propósito va con `fuera: <motivo>`>\n\
         \n\
         ## Qué mirar con sesión\n\
         \n\
         Nada.\n",
        cambios = marcador("Cambios"),
        transiciones = marcador("Transiciones"),
    )
}

/// Creates the report from [`plantilla`] when it does not exist yet and
/// returns its path; an existing report is never touched (`create_new`
/// settles the race). `None` when the ticket has no report path or the
/// report already existed. Shared by the launcher (ENTREGAR-UNA-PASADA:
/// the report exists before the dev starts) and by `entregar` as fallback.
pub fn crear_reporte_si_falta(
    gestion: &Path,
    ticket: &str,
    corto: &str,
    archivos: &[String],
) -> Result<Option<PathBuf>, String> {
    let Some(report) = report_of(gestion, ticket) else {
        return Ok(None);
    };
    if report.exists() {
        return Ok(None);
    }
    if let Some(padre) = report.parent() {
        std::fs::create_dir_all(padre).map_err(|e| e.to_string())?;
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&report)
    {
        Ok(mut creado) => {
            use std::io::Write as _;
            creado
                .write_all(plantilla(ticket, corto, archivos).as_bytes())
                .map_err(|e| e.to_string())?;
            Ok(Some(report))
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// The report exists, cites the delivered SHA, has the decisions section
/// and — when the project requires it — a valid `## Transiciones`
/// (ENTREGA-REPORTE-DE-UNA). Every problem is reported at once: the single
/// check lives in [`relay_gate::cola::report_problems`] and this only joins
/// its verdict so `--revisar` lists one problem per line.
pub fn report_cites(git: &dyn Git, d: &Delivery) -> Result<(), String> {
    let Some(report) = d.ticket.and_then(|t| report_of(d.gestion, t)) else {
        return Ok(());
    };
    let short: String = d.sha.chars().take(8).collect();
    let shown = report.display().to_string();
    let bytes = std::fs::read(&report).ok();
    let text = bytes
        .as_ref()
        .map(|raw| String::from_utf8_lossy(raw).into_owned());
    let maquina = relay_git::arbol::maquina_del_commit(git, d.project, d.sha);
    let problems = relay_gate::cola::report_problems(
        text.as_deref(),
        &shown,
        Some(&short),
        relay_config::project_requires_transitions(d.project),
        maquina.as_deref(),
    );
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

/// Report section carrying one evidence row per ticket point.
pub const CRITERIOS: &str = "Criterios";

/// One point the criteria table must cover: a numbered `## Qué hacer` /
/// `## What to do` item (`id` `"1"`, `"2"`, ...) or a `## Criterio de
/// cierre` / `## Close` / `## Done when` bullet (`id` `"C1"`, `"C2"`, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Punto {
    /// `"1"` for a task point, `"C1"` for a closing-criterion bullet.
    pub id: String,
    /// The point's first line, for messages and the launcher prompt.
    pub titulo: String,
}

/// Heading level (1-4) and title of a markdown heading line, if any.
/// Same `##`-scan shape as `proyeccion::tickets::partes_de` and
/// `decisiones_entrega::secciones`, reused here instead of a new parser.
fn encabezado(linea: &str) -> Option<(usize, String)> {
    let nivel = linea.chars().take_while(|c| *c == '#').count();
    let resto = linea.get(nivel..)?;
    if !(1..=4).contains(&nivel) || !resto.starts_with(char::is_whitespace) {
        return None;
    }
    Some((nivel, resto.trim().to_string()))
}

/// Ticket section kind carrying points: numbered task items (`"hacer"`)
/// or closing-criterion bullets (`"cierre"`). Spanish and English
/// headings both count, case-insensitively: `Qué hacer` / `What to do`,
/// `Criterio de cierre` / `Close` / `Done when` (plus `Close criteria`,
/// `Closing criteria`). Anything else is not a point section.
fn seccion_puntos(titulo: &str) -> &'static str {
    let normal: String = titulo
        .trim()
        .trim_end_matches(':')
        .trim_end()
        .to_lowercase();
    match normal.as_str() {
        "qué hacer" | "que hacer" | "what to do" => "hacer",
        "criterio de cierre"
        | "criterios de cierre"
        | "close"
        | "close criteria"
        | "closing criteria"
        | "done when"
        | "done" => "cierre",
        _ => "",
    }
}

/// `(number, title)` of a numbered task line (`1. ...`, `2) ...`), if any.
/// The separator needs whitespace after it, so a decimal like `1.7` is not a point.
fn punto_numerado(linea: &str) -> Option<(String, String)> {
    let texto = linea.trim_start();
    let digitos = texto.chars().take_while(char::is_ascii_digit).count();
    if digitos == 0 {
        return None;
    }
    let resto = texto.get(digitos..)?;
    let titulo = resto
        .strip_prefix('.')
        .or_else(|| resto.strip_prefix(')'))?;
    if !titulo.starts_with(char::is_whitespace) {
        return None;
    }
    let titulo: String = titulo.trim().chars().take(160).collect();
    let titulo = titulo.trim().to_string();
    if titulo.is_empty() {
        return None;
    }
    Some((texto[..digitos].to_string(), titulo))
}

/// Title of a closing-criterion bullet (`- ...`, `* ...`), if any.
fn vineta(linea: &str) -> Option<String> {
    let texto = linea.trim_start();
    let resto = texto
        .strip_prefix("- ")
        .or_else(|| texto.strip_prefix("* "))?;
    let titulo: String = resto.trim().chars().take(160).collect();
    let titulo = titulo.trim().to_string();
    if titulo.is_empty() {
        None
    } else {
        Some(titulo)
    }
}

/// Every point the ticket asks the criteria table to cover, in order: the
/// numbered items of `## Qué hacer` / `## What to do` (`"1"`, `"2"`, ...)
/// then the bullets of `## Criterio de cierre` / `## Close` / `## Done when`
/// (`"C1"`, `"C2"`, ...). Headings match case-insensitively. An unknown
/// layout yields no points and the check below stays quiet.
#[must_use]
pub fn puntos_del_ticket(texto: &str) -> Vec<Punto> {
    puntos_con_estado(texto).0
}

/// The ticket's points plus whether a task section (`## Qué hacer` /
/// `## What to do`) and a closing section (`## Criterio de cierre` /
/// `## Close` / `## Done when`) were seen at all, so the check can refuse
/// a ticket section left without parseable points instead of going quiet.
fn puntos_con_estado(texto: &str) -> (Vec<Punto>, bool, bool) {
    let mut puntos = Vec::new();
    let mut seccion = "";
    let mut cierre = 0_usize;
    let mut vio_hacer = false;
    let mut vio_cierre = false;
    for linea in texto.lines() {
        if let Some((_, titulo)) = encabezado(linea) {
            seccion = seccion_puntos(&titulo);
            if seccion == "hacer" {
                vio_hacer = true;
            } else if seccion == "cierre" {
                vio_cierre = true;
            }
            continue;
        }
        if seccion == "hacer" {
            if let Some((id, titulo)) = punto_numerado(linea) {
                puntos.push(Punto { id, titulo });
            }
        } else if seccion == "cierre" {
            if let Some(titulo) = vineta(linea) {
                cierre += 1;
                puntos.push(Punto {
                    id: format!("C{cierre}"),
                    titulo,
                });
            }
        }
    }
    (puntos, vio_hacer, vio_cierre)
}

/// One data row of the report's `## Criterios` table.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FilaCriterio {
    punto: String,
    /// Cells after the point: `[qué lo hace, test que lo cubre, ...]`.
    celdas: Vec<String>,
}

/// Data rows of the report's `## Criterios` table (`None` without the
/// section). The header row (first cell `punto`) and `---` separators do
/// not count; every other `| ... |` line is one row.
fn filas_criterios(informe: &str) -> Option<Vec<FilaCriterio>> {
    let mut dentro = false;
    let mut filas = Vec::new();
    for linea in informe.lines() {
        if let Some((_, titulo)) = encabezado(linea) {
            if dentro {
                break;
            }
            if titulo.trim().eq_ignore_ascii_case(CRITERIOS) {
                dentro = true;
            }
            continue;
        }
        if !dentro {
            continue;
        }
        let texto = linea.trim();
        if !texto.starts_with('|') {
            continue;
        }
        let mut celdas: Vec<String> = texto
            .split('|')
            .map(|c| c.trim().trim_matches('`').trim().to_string())
            .collect();
        if celdas.first().is_some_and(String::is_empty) {
            celdas.remove(0);
        }
        if celdas.last().is_some_and(String::is_empty) {
            celdas.pop();
        }
        if celdas.is_empty() {
            continue;
        }
        let separador = celdas.iter().all(|c| {
            !c.is_empty()
                && c.chars()
                    .all(|ch| ch == '-' || ch == ':' || ch.is_whitespace())
        });
        if separador {
            continue;
        }
        if celdas[0].eq_ignore_ascii_case("punto") || celdas[0].eq_ignore_ascii_case("point") {
            continue;
        }
        let mut celdas = celdas.into_iter();
        let Some(punto) = celdas.next() else {
            continue;
        };
        filas.push(FilaCriterio {
            punto,
            celdas: celdas.collect(),
        });
    }
    dentro.then_some(filas)
}

/// Whether a table cell deliberately leaves the point out
/// (`fuera: <motivo>`).
fn es_fuera(celda: &str) -> bool {
    celda.trim_start().to_lowercase().starts_with("fuera:")
}

/// `file::symbol` of a table cell, split at the first `::`.
fn partir_cita(celda: &str) -> Option<(String, String)> {
    let (archivo, simbolo) = celda.split_once("::")?;
    let limpia = |s: &str| s.trim().trim_matches('`').trim().to_string();
    let (archivo, simbolo) = (limpia(archivo), limpia(simbolo));
    if archivo.is_empty() || simbolo.is_empty() || archivo.chars().any(char::is_whitespace) {
        return None;
    }
    Some((archivo, simbolo))
}

/// Whether `archivo` exists in the tree of `rev`.
fn existe_en(git: &dyn Git, proyecto: &Path, rev: &str, archivo: &str) -> bool {
    git.correr(proyecto, &["cat-file", "-e", &format!("{rev}:{archivo}")])
        .is_ok()
}

/// Whether `texto` appears in `archivo` at `rev`.
fn contiene(git: &dyn Git, proyecto: &Path, rev: &str, archivo: &str, texto: &str) -> bool {
    git.correr(proyecto, &["show", &format!("{rev}:{archivo}")])
        .is_ok_and(|contenido| contenido.contains(texto))
}

/// The criteria-table rule of `entregar`: the report carries `## Criterios`
/// with one row per ticket point (`## Qué hacer` / `## What to do` items,
/// then `## Criterio de cierre` / `## Close` / `## Done when` bullets),
/// every cited `archivo::símbolo` and test exists in the delivered
/// commit's tree, and every cited test is either in the diff or already
/// existed at the base (no unrelated tests). A `fuera: <motivo>` row
/// passes without checks. Tickets without ticket points pass. A ticket
/// section left without parseable points is refused naming the section,
/// instead of going quiet. Every failure is one closed-form line naming
/// its point: the check never judges whether the code is correct.
pub fn criterios(git: &dyn Git, d: &Delivery) -> Result<(), String> {
    let ticket = d.ticket.filter(|t| !t.is_empty()).unwrap_or("");
    if ticket.is_empty() {
        return Ok(());
    }
    let ticket_texto = ruta_ticket(d.gestion, ticket)
        .and_then(|ruta| std::fs::read_to_string(ruta).ok())
        .unwrap_or_default();
    let (esperados, vio_hacer, vio_cierre) = puntos_con_estado(&ticket_texto);
    let hay_hacer = esperados.iter().any(|p| !p.id.starts_with('C'));
    let hay_cierre = esperados.iter().any(|p| p.id.starts_with('C'));
    if vio_hacer && !hay_hacer {
        return Err(
            "el ticket trae `## Qué hacer` / `## What to do` sin puntos numerados (`1. ...`): \
             escribe un punto numerado por tarea o quita la sección; \
             `entregar` no puede pedir la tabla `## Criterios` sin puntos"
                .to_string(),
        );
    }
    if vio_cierre && !hay_cierre {
        return Err(
            "el ticket trae `## Criterio de cierre` / `## Close` / `## Done when` sin viñetas (`- ...`): \
             escribe una viñeta por criterio o quita la sección; \
             `entregar` no puede pedir la tabla `## Criterios` sin puntos"
                .to_string(),
        );
    }
    if esperados.is_empty() {
        return Ok(());
    }
    let Some(ruta) = report_of(d.gestion, ticket) else {
        return Ok(());
    };
    let shown = ruta.display().to_string();
    let Ok(informe) = std::fs::read_to_string(&ruta) else {
        return Ok(());
    };
    let Some(filas) = filas_criterios(&informe) else {
        let primero = &esperados[0];
        return Err(format!(
            "el reporte {shown} no trae `## {CRITERIOS}`: falta la fila del punto {} ({}): \
             una fila por punto del ticket con `punto | qué lo hace (archivo::símbolo) | test que lo cubre \
             (archivo::nombre)`, o `fuera: <motivo>`",
            primero.id, primero.titulo
        ));
    };
    let cambiados = changed(git, d);
    let corto: String = d.sha.chars().take(8).collect();
    let mut problemas = Vec::new();
    for punto in &esperados {
        let Some(fila) = filas
            .iter()
            .find(|f| f.punto.eq_ignore_ascii_case(&punto.id))
        else {
            problemas.push(format!(
                "el reporte {shown} no trae la fila del punto {} ({}) en `## {CRITERIOS}`: \
                 una fila por punto, o `fuera: <motivo>`",
                punto.id, punto.titulo
            ));
            continue;
        };
        if fila.celdas.iter().any(|c| es_fuera(c)) {
            continue;
        }
        if fila.celdas.len() < 2 {
            problemas.push(format!(
                "la fila del punto {} en `## {CRITERIOS}` no cita `archivo::símbolo` y test: \
                 escribe `{} | qué lo hace (archivo::símbolo) | test que lo cubre (archivo::nombre)`, \
                 o `fuera: <motivo>`",
                punto.id, punto.id
            ));
            continue;
        }
        let (hace, test) = (fila.celdas[0].clone(), fila.celdas[1].clone());
        let Some((archivo_hace, simbolo)) = partir_cita(&hace) else {
            problemas.push(format!(
                "la fila del punto {} en `## {CRITERIOS}` no cita `archivo::símbolo` en «{hace}»",
                punto.id
            ));
            continue;
        };
        if !existe_en(git, d.project, d.sha, &archivo_hace) {
            problemas.push(format!(
                "el punto {} cita {archivo_hace}, que no existe en el árbol del commit {corto}",
                punto.id
            ));
            continue;
        }
        if !contiene(git, d.project, d.sha, &archivo_hace, &simbolo) {
            problemas.push(format!(
                "el punto {} cita {archivo_hace}::{simbolo}, que no aparece en {archivo_hace} del commit {corto}",
                punto.id
            ));
            continue;
        }
        let Some((archivo_test, nombre)) = partir_cita(&test) else {
            problemas.push(format!(
                "la fila del punto {} en `## {CRITERIOS}` no cita el test como `archivo::nombre` en «{test}»",
                punto.id
            ));
            continue;
        };
        if !existe_en(git, d.project, d.sha, &archivo_test) {
            problemas.push(format!(
                "el punto {} cita el test {archivo_test}, que no existe en el árbol del commit {corto}",
                punto.id
            ));
            continue;
        }
        if !contiene(git, d.project, d.sha, &archivo_test, &nombre) {
            problemas.push(format!(
                "el punto {} cita el test {archivo_test}::{nombre}, que no aparece en {archivo_test} del commit {corto}",
                punto.id
            ));
            continue;
        }
        let en_diff = cambiados.iter().any(|c| c == &archivo_test);
        if !en_diff && !contiene(git, d.project, d.base, &archivo_test, &nombre) {
            problemas.push(format!(
                "el punto {} cita el test {archivo_test}::{nombre}, que no está en el diff ni existía en la base: \
                 no cites tests ajenos sin relación",
                punto.id
            ));
        }
    }
    if problemas.is_empty() {
        Ok(())
    } else {
        Err(problemas.join("\n"))
    }
}

/// The ticket's points as `- <id>: <title>` lines for the dev prompt
/// (`None` without a ticket file or without points).
#[must_use]
pub fn puntos_para_prompt(gestion: &Path, ticket: &str) -> Option<String> {
    let ruta = ruta_ticket(gestion, ticket)?;
    let texto = std::fs::read_to_string(ruta).ok()?;
    let puntos = puntos_del_ticket(&texto);
    if puntos.is_empty() {
        return None;
    }
    Some(
        puntos
            .iter()
            .map(|p| format!("- {}: {}", p.id, p.titulo))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// The report's `## Criterios` table as one line for the `registrar-pr`
/// notice to the PO (`None` without the section or without rows): `fuera:`
/// rows come first so the PO reviews them and the cited tests first.
/// Whitespace-collapsed and capped like `decisiones_entrega::contenido`.
#[must_use]
pub fn tabla_criterios(informe: Option<&str>) -> Option<String> {
    let filas = filas_criterios(informe?)?;
    if filas.is_empty() {
        return None;
    }
    let mut filas: Vec<&FilaCriterio> = filas.iter().collect();
    filas.sort_by_key(|f| !f.celdas.iter().any(|c| es_fuera(c)));
    let una: String = filas
        .iter()
        .map(|f| format!("{} | {}", f.punto, f.celdas.join(" | ")))
        .collect::<Vec<_>>()
        .join(" · ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let una: String = una.chars().take(600).collect();
    if una.is_empty() {
        None
    } else {
        Some(una)
    }
}

/// Every blocking content rule, in order; one error line per
/// failure. Each line names its rule (`[regla:…]`) and the exact action, so
/// no generic trailer hides the cause.
pub fn rules(git: &dyn Git, d: &Delivery) -> Vec<String> {
    let changed = changed(git, d);
    [
        ("contenido-copias", no_gestion_copies(git, d, &changed)),
        ("contenido-reporte", report_cites(git, d)),
        ("contenido-criterios", criterios(git, d)),
    ]
    .into_iter()
    .flat_map(|(regla, resultado)| {
        resultado.err().into_iter().flat_map(move |motivo| {
            motivo
                .lines()
                .map(move |linea| format!("[regla:{regla}] {linea}"))
                .collect::<Vec<_>>()
        })
    })
    .collect()
}

/// Suffix of every worktree delivery refusal.
const SUFIJO_REGLAS: &str =
    "corrige en este worktree, haz commit y vuelve a entregar; no es una ronda nueva";
/// Tailed lines of a red rules output.
const COLA_REGLAS: usize = 20;

/// Failing `modulo.test` of a unittest run (`FAIL: test (module)`), kept
/// only when the `FAILED (...)` summary counts them all (`fallos` is set
/// only when the summary exists and the count covers it).
fn fallos_reglas(salida: &str) -> Option<Vec<String>> {
    let mut hallados = Vec::new();
    for linea in salida.lines() {
        let Some(resto) = linea
            .strip_prefix("FAIL: ")
            .or_else(|| linea.strip_prefix("ERROR: "))
        else {
            continue;
        };
        let (test, modulo) = resto.split_once(" (")?;
        let modulo = modulo.split(')').next()?;
        if test.split_whitespace().next() != Some(test) || test.is_empty() {
            continue;
        }
        if modulo.is_empty()
            || !modulo
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        {
            continue;
        }
        hallados.push(format!("{modulo}.{test}"));
    }
    let resumen = salida
        .lines()
        .filter_map(|l| l.strip_prefix("FAILED ("))
        .next()?
        .split(')')
        .next()?;
    let mut suma = 0usize;
    let mut visto = false;
    for parte in resumen.split(", ") {
        let (k, n) = parte.split_once('=')?;
        if k == "failures" || k == "errors" {
            suma += n.parse::<usize>().ok()?;
            visto = true;
        }
    }
    (visto && hallados.len() >= suma).then_some(hallados)
}

/// Outcome of the delivery content rules ([`reglas`]).
#[derive(Debug)]
pub enum Reglas {
    /// Both checks pass (no `gate_reglas` configured: presign only).
    Pasa { avisos: Vec<String> },
    /// `gate_reglas` exceeded its tope: a timeout is not a red, the
    /// delivery is queued for re-check.
    Expiro { avisos: Vec<String>, tope_s: f64 },
    /// A refusal with its user-facing text and the named failing tests
    /// (empty outside a red `gate_reglas` run).
    Rechazo {
        motivo: String,
        fallos: Vec<String>,
        avisos: Vec<String>,
    },
}

/// The delivery content rules over `project`: presign first, then the
/// configured `gate_reglas` command in `directory` (the project by
/// default). A presign red, a runner error or a red command refuses.
pub fn reglas(
    project: &Path,
    base: &str,
    sha: &str,
    directory: Option<&Path>,
) -> Result<Reglas, String> {
    fn need<'a>(s: &'a str, k: &str) -> Result<&'a str, String> {
        if s.is_empty() {
            Err(format!("reglas: falta `{k}`"))
        } else {
            Ok(s)
        }
    }
    let base = need(base, "base")?;
    let sha = need(sha, "sha")?;
    let dir = directory.unwrap_or(project);
    let firma = crate::prefirma::chequear(&GitCli, project, base, sha, &[sha.to_string()]);
    if !firma.devoluciones.is_empty() {
        let detalle = firma.devoluciones.join("; ");
        let detalle = detalle.split("; ").take(5).collect::<Vec<_>>().join("; ");
        return Ok(Reglas::Rechazo {
            motivo: format!(
                "[regla:prefirma] entrega rechazada: prefirma en rojo: {detalle}. {SUFIJO_REGLAS}"
            ),
            fallos: Vec::new(),
            avisos: firma.avisos,
        });
    }
    let config = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    let comando = config.gate_reglas.unwrap_or_default();
    if comando.trim().is_empty() {
        return Ok(Reglas::Pasa {
            avisos: firma.avisos,
        });
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let extra = relay_gate::tree::con_entorno_dev(project, &BTreeMap::new());
    let allow: Vec<String> = relay_gate::runner::ENTORNO_SUITE
        .iter()
        .map(|s| s.to_string())
        .collect();
    let shell = match relay_core::proceso::shell() {
        Ok(shell) => shell.to_string_lossy().into_owned(),
        Err(e) => {
            return Ok(Reglas::Rechazo {
                motivo: format!("[regla:gate-reglas] entrega rechazada: reglas no corrieron ({e}); revisa `gate_reglas` en `.agent-relay/proyecto.toml` y repite. {SUFIJO_REGLAS}"),
                fallos: Vec::new(),
                avisos: firma.avisos,
            });
        }
    };
    let argv = [shell, "-c".to_string(), comando];
    let tope = config.topes.reglas_entrega_s;
    let corrida = match relay_gate::runner::correr(
        &argv,
        dir,
        &env,
        &allow,
        &extra,
        &std::env::temp_dir(),
        Some(tope),
    ) {
        Ok(c) => c,
        Err(e) => {
            return Ok(Reglas::Rechazo {
                motivo: format!("[regla:gate-reglas] entrega rechazada: reglas no corrieron ({e}); revisa `gate_reglas` en `.agent-relay/proyecto.toml` y repite. {SUFIJO_REGLAS}"),
                fallos: Vec::new(),
                avisos: firma.avisos,
            });
        }
    };
    if corrida.expiro {
        return Ok(Reglas::Expiro {
            avisos: firma.avisos,
            tope_s: tope,
        });
    }
    if corrida.codigo.unwrap_or(1) != 0 {
        let lineas: Vec<&str> = corrida
            .salida
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect();
        let cola = lineas
            .iter()
            .rev()
            .take(COLA_REGLAS)
            .rev()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(Reglas::Rechazo {
            motivo: format!(
                "[regla:gate-reglas] entrega rechazada: reglas en rojo: {cola}. {SUFIJO_REGLAS}"
            ),
            fallos: fallos_reglas(&corrida.salida).unwrap_or_default(),
            avisos: firma.avisos,
        });
    }
    Ok(Reglas::Pasa {
        avisos: firma.avisos,
    })
}

/// Outcome of the quick phases of `gate_entrega`.
pub struct Quick {
    pub ok: bool,
    pub output: String,
    pub timeout: bool,
    pub phase: Option<String>,
}

/// The quick delivery phases (`gate_entrega` entries with `quick = true`)
/// in `directory` of `project`: stops at the first red like the gate
/// (fail-fast). The quick gate phases run first and the declared tree tests
/// (`tests_arbol`) after them: a cheap static red (fmt, locks, clippy) shows
/// before any test spends minutes (ENTREGA-SIN-REPETIR-SUITE). A project
/// with neither runs nothing and answers ok. The caller rejects at once
/// with the output; the gate still runs every phase on the queued tree.
///
/// The phases come from the judged tree's own `proyecto.toml` (`HEAD` of
/// `directory`), like the gate: main's checkout once asked a branch cut
/// before `tests_arbol` grew an entry for a test it did not have yet, and
/// refused the delivery with `no tests to run` (#1939, 2026-12-16).
pub fn quick(project: &Path, directory: &Path) -> Result<Quick, String> {
    let (config, _) =
        relay_gate::delivery::config_del_arbol(&relay_git::arbol::GitCli, directory, "HEAD")
            .map_err(|e| e.to_string())?;
    let command = serde_json::to_value(&config.gate_entrega).unwrap_or(Value::Null);
    let mut quick = relay_gate::delivery::quick_phases(&command);
    quick.extend(relay_gate::delivery::tests_arbol_phases(&config));
    if quick.is_empty() {
        return Ok(Quick {
            ok: true,
            output: String::new(),
            timeout: false,
            phase: None,
        });
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let extra = relay_gate::tree::con_entorno_dev(project, &BTreeMap::new());
    let tmp = relay_gate::tree::DevRunTmp::new().map_err(|e| e.to_string())?;
    // The quick phases are dev runs: they hold no gate slot and carry no
    // gate priority (a heavy one waits as a dev through its shim).
    let run = relay_gate::delivery::run_phases(
        &quick,
        directory,
        &env,
        &extra,
        tmp.dir(),
        config.topes.gate_tope_s,
        false,
    )
    .map_err(|e| e.to_string())?;
    if run.code == 0 && !run.timed_out {
        return Ok(Quick {
            ok: true,
            output: run.output,
            timeout: false,
            phase: None,
        });
    }
    Ok(Quick {
        ok: false,
        phase: relay_gate::verdict::fase_roja(&run.output).map(str::to_string),
        output: run.output,
        timeout: run.timed_out,
    })
}
