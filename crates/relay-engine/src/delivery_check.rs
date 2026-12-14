//! The content rules of `dev_worktree entregar`. Every rule runs and
//! every failure is reported at once (ENTREGAR-REVISAR). Messages keep
//! their wording: devs and PMs read them, and the tests pin them.

use relay_config::ruta_ticket;
use relay_git::arbol::{Git, GitCli};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Report section where a dev names what it decided outside the ticket.
/// Single source: [`relay_gate::cola::DECISIONES`], so the engine and the
/// gate refuse with the same words.
pub const DECISIONS: &str = relay_gate::cola::DECISIONES;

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

/// The body of `## <title>` on one line; `None` without the section.
pub fn section(text: &str, title: &str) -> Option<String> {
    let mut lines = text.lines();
    loop {
        let line = lines.next()?;
        let Some(rest) = line.strip_prefix("##") else {
            continue;
        };
        if rest
            .trim_start()
            .strip_prefix(title)
            .is_some_and(|c| c.trim().is_empty())
        {
            break;
        }
    }
    let body: Vec<&str> = lines
        .take_while(|l| {
            !(l.starts_with("##") && l[2..].chars().next().is_none_or(char::is_whitespace))
        })
        .collect();
    Some(
        body.join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Starter report written when `entregar` finds no report
/// (ENTREGA-REPORTE-DE-UNA): every required section, the delivered short
/// SHA already cited, placeholders elsewhere. The caller writes it with
/// `create_new` so an existing report is never overwritten. Fillers come
/// from [`relay_gate::cola::MARCADORES_PLANTILLA`] so the template and the
/// check share the same strings (REPORTE-SIN-PLANTILLA).
#[must_use]
pub fn plantilla(ticket: &str, corto: &str) -> String {
    let marcador = |seccion: &str| {
        relay_gate::cola::MARCADORES_PLANTILLA
            .iter()
            .find(|(s, _)| *s == seccion)
            .map(|(_, m)| *m)
            .unwrap_or("")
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
         {evidencia}\n\
         \n\
         ## Transiciones\n\
         \n\
         - {transiciones} -> Entregado -> ARevision\n\
         \n\
         ## Decisiones fuera del ticket\n\
         \n\
         Ninguna.\n\
         \n\
         ## Qué mirar con sesión\n\
         \n\
         {sesion}\n",
        cambios = marcador("Cambios"),
        evidencia = marcador("Evidencia"),
        transiciones = marcador("Transiciones"),
        sesion = marcador("Qué mirar con sesión"),
    )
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

/// Paths a decisions text names: backtick spans, or tokens with an inner `/`.
pub fn named(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let cut = |ch: char| ch.is_whitespace() || ",;:".contains(ch);
    let (mut i, mut out) = (0, Vec::new());
    while i < c.len() {
        if c[i] == '`' {
            if let Some(j) = c[i + 1..].iter().position(|&x| x == '`').filter(|&j| j > 0) {
                out.push(c[i + 1..i + 1 + j].iter().collect());
                i += j + 2;
                continue;
            }
        }
        let end = (i..c.len()).find(|&k| cut(c[k])).unwrap_or(c.len());
        if end > i && (i + 1..end.saturating_sub(1)).any(|k| c[k] == '/') {
            out.push(c[i..end].iter().collect());
        }
        i = end.max(i + 1);
    }
    out
}

/// Every blocking content rule, in order; one error line per
/// failure.
pub fn rules(git: &dyn Git, d: &Delivery) -> Vec<String> {
    let changed = changed(git, d);
    [no_gestion_copies(git, d, &changed), report_cites(git, d)]
        .into_iter()
        .filter_map(Result::err)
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
                "entrega rechazada [regla:prefirma]: prefirma en rojo: {detalle}. \
                 Corrige los archivos que nombra el detalle y repite con --revisar. {SUFIJO_REGLAS}"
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
    let argv = ["sh".to_string(), "-c".to_string(), comando];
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
                motivo: format!(
                    "entrega rechazada [regla:reglas]: reglas no corrieron ({e}) en {} con el comando \
                     [gate_reglas] de .agent-relay/proyecto.toml. Revisa esa sección y el flag \
                     --commit, corrige y repite con --revisar. {SUFIJO_REGLAS}",
                    dir.display()
                ),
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
        // LA-REGLA-QUE-MAS-SE-REPITE: el rojo de `gate_reglas` era una cola
        // de 20 líneas sin nombrar qué corregir; ahora nombra la regla, el
        // comando y los tests fallidos para que el reintento vaya al archivo.
        let fallos = fallos_reglas(&corrida.salida).unwrap_or_default();
        let que = if fallos.is_empty() {
            "sin lista de tests; mira la cola".to_string()
        } else {
            format!("tests fallidos: {}", fallos.join(", "))
        };
        return Ok(Reglas::Rechazo {
            motivo: format!(
                "entrega rechazada [regla:reglas]: reglas en rojo (comando [gate_reglas] de \
                 .agent-relay/proyecto.toml en {}): {cola}. {que}. Corrige esos archivos/tests \
                 y repite con --revisar. {SUFIJO_REGLAS}",
                dir.display()
            ),
            fallos,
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
/// (fail-fast). A project with only plain-string phases runs nothing and
/// answers ok. The caller rejects at once with the output; the gate still
/// runs every phase on the queued tree.
pub fn quick(project: &Path, directory: &Path) -> Result<Quick, String> {
    let config = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    let command = serde_json::to_value(config.gate_entrega).unwrap_or(Value::Null);
    let quick = relay_gate::delivery::quick_phases(&command);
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
    let run = relay_gate::delivery::run_phases(
        &quick,
        directory,
        &env,
        &extra,
        &std::env::temp_dir(),
        config.topes.gate_tope_s,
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
