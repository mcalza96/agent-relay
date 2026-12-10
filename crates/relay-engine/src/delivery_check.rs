//! RUST-60: the content rules of `dev_worktree entregar`, ported from
//! `worktree/delivery.py`. Every rule runs and every failure is reported at
//! once (ENTREGAR-REVISAR). Messages keep the Python wording: devs and PMs
//! read them, and the Python tests pin them.

use crate::lanzables::glob_match;
use crate::proyeccion::rutas::ruta_relativa;
use crate::proyeccion::tickets::{archivos_ticket, ruta_ticket};
use relay_git::arbol::{Git, GitCli};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Report section where a dev names what it decided outside the ticket.
pub const DECISIONS: &str = "Decisiones fuera del ticket";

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
    /// The ticket's `## Files`, relative to the repo.
    pub declared: Vec<String>,
}

/// Files the commit changes: three dots over `origin/main`, else the base.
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

/// The report exists, cites the delivered SHA and has the decisions section.
pub fn report_cites(d: &Delivery) -> Result<(), String> {
    let Some(report) = d.ticket.and_then(|t| report_of(d.gestion, t)) else {
        return Ok(());
    };
    let short: String = d.sha.chars().take(8).collect();
    let shown = report.display();
    let Ok(bytes) = std::fs::read(&report) else {
        return Err(format!(
            "falta el reporte {shown}: escríbelo con el SHA {short} antes de entregar"
        ));
    };
    let text = String::from_utf8_lossy(&bytes);
    if !text.contains(&short) {
        return Err(format!(
            "el reporte {shown} no cita el SHA entregado {short}"
        ));
    }
    if section(&text, DECISIONS).is_none() {
        return Err(format!(
            "el reporte {shown} no trae `## {DECISIONS}`: lista lo que decidiste sin que el ticket lo pidiera (dependencias, compatibilidad, alcance) o escribe «Ninguna»."
        ));
    }
    Ok(())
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

/// Paths the diff touches outside the ticket's `## Files` estimate and not
/// named in the decisions section: informative only, never blocking
/// (FILES-SOLO-SOLAPE). The launch overlap still reads `## Files`; delivery,
/// registration and merge proceed and print this list for the owning PM.
#[must_use]
pub fn off_estimate_paths(d: &Delivery, changed: &[String]) -> Vec<String> {
    let Some(ticket) = d.ticket.filter(|_| !d.declared.is_empty()) else {
        return Vec::new();
    };
    let text = report_of(d.gestion, ticket)
        .and_then(|r| std::fs::read(r).ok())
        .and_then(|b| section(&String::from_utf8_lossy(&b), DECISIONS))
        .unwrap_or_default();
    let relative = |p: &str| ruta_relativa(p, d.project);
    let named: BTreeSet<String> = named(&text).iter().map(|p| relative(p)).collect();
    changed
        .iter()
        .map(|p| relative(p))
        .filter(|p| !named.contains(p) && !d.declared.iter().any(|g| glob_match(g, p)))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The informative notice for the owning PM, or `None` when the diff stays
/// inside the estimate. Delivery is never blocked by it.
#[must_use]
pub fn estimate_notice(d: &Delivery, changed: &[String]) -> Option<String> {
    let missing = off_estimate_paths(d, changed);
    (!missing.is_empty()).then(|| {
        format!(
            "Files estimate note: paths outside Files not named in `## {DECISIONS}`: {}",
            missing.join(", ")
        )
    })
}

/// Every blocking content rule, in the Python order; one error line per
/// failure. Off-estimate Files paths are not a rule: they go to `avisos`.
pub fn rules(git: &dyn Git, d: &Delivery) -> Vec<String> {
    let changed = changed(git, d);
    [no_gestion_copies(git, d, &changed), report_cites(d)]
        .into_iter()
        .filter_map(Result::err)
        .collect()
}

/// `request.check_delivery`: `{project, gestion, base, sha, ticket?, casa?}` →
/// `{errors, avisos}`. `avisos` lists the off-estimate Files paths for the
/// owning PM; it never blocks.
pub fn op_check_delivery(payload: &Value) -> Result<Value, String> {
    let text = |k: &str| payload.get(k).and_then(Value::as_str);
    let need = |k: &str| text(k).ok_or_else(|| format!("request.check_delivery: missing `{k}`"));
    let (project, gestion) = (Path::new(need("project")?), Path::new(need("gestion")?));
    let ticket = text("ticket").filter(|t| !t.is_empty());
    let declared = ticket
        .map(|t| archivos_ticket(gestion, text("casa").map(Path::new), t))
        .unwrap_or_default();
    let delivery = Delivery {
        project,
        gestion,
        base: need("base")?,
        sha: need("sha")?,
        ticket,
        declared,
    };
    let git = &GitCli;
    let changed_paths = changed(git, &delivery);
    let avisos: Vec<String> = estimate_notice(&delivery, &changed_paths)
        .into_iter()
        .collect();
    Ok(json!({"errors": rules(git, &delivery), "avisos": avisos}))
}

/// Suffix of every worktree delivery refusal (same literal as the Python step).
const SUFIJO_REGLAS: &str =
    "corrige en este worktree, haz commit y vuelve a entregar; no es una ronda nueva";
/// Tailed lines of a red rules output (Python's `ULTIMAS_LINEAS`).
const COLA_REGLAS: usize = 20;

/// Failing `modulo.test` of a unittest run (`FAIL: test (module)`), kept
/// only when the `FAILED (...)` summary counts them all (like Python:
/// `fallos` is set only when the summary exists and the count covers it).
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

/// `delivery.reglas`: `{project, base, sha, directory?}` → the early rules.
///
/// The presign over `base...sha` plus the project's `gate_reglas` under
/// `reglas_entrega_s` (DELIVER-NATIVE-UNBLOCK C3):
/// - `{ok: true, avisos}` when both pass (no `gate_reglas`: presign only);
/// - `{ok: false, refusal, fallos}` on red;
/// - `{ok: false, timeout: true, tope_s}` when `gate_reglas` exceeds the
///   tope: a timeout is not a red, the delivery is queued for re-check.
pub fn op_reglas(payload: &Value) -> Result<Value, String> {
    let text = |k: &str| payload.get(k).and_then(Value::as_str);
    let need = |k: &str| {
        text(k)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("delivery.reglas: missing `{k}`"))
    };
    let (project, base, sha) = (Path::new(need("project")?), need("base")?, need("sha")?);
    let dir = text("directory")
        .filter(|s| !s.is_empty())
        .map_or(project, Path::new);
    let firma = crate::prefirma::chequear(&GitCli, project, base, sha, &[sha.to_string()]);
    if !firma.devoluciones.is_empty() {
        let detalle = firma.devoluciones.join("; ");
        let detalle = detalle
            .split("; ")
            .take(5)
            .collect::<Vec<_>>()
            .join("; ");
        return Ok(json!({
            "ok": false,
            "refusal": format!("entrega rechazada: prefirma en rojo: {detalle}. {SUFIJO_REGLAS}"),
            "fallos": Value::Null,
            "avisos": firma.avisos,
        }));
    }
    let config = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    let comando = config.gate_reglas.unwrap_or_default();
    if comando.trim().is_empty() {
        return Ok(json!({"ok": true, "avisos": firma.avisos}));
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
            return Ok(json!({
                "ok": false,
                "refusal": format!("entrega rechazada: reglas no corrieron ({e}). {SUFIJO_REGLAS}"),
                "fallos": Value::Null,
                "avisos": firma.avisos,
            }));
        }
    };
    if corrida.expiro {
        return Ok(json!({"ok": false, "timeout": true, "tope_s": tope}));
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
        return Ok(json!({
            "ok": false,
            "refusal": format!("entrega rechazada: reglas en rojo: {cola}. {SUFIJO_REGLAS}"),
            "fallos": fallos_reglas(&corrida.salida).map(|f| json!(f)).unwrap_or(Value::Null),
            "avisos": firma.avisos,
        }));
    }
    Ok(json!({"ok": true, "avisos": firma.avisos}))
}

/// `delivery.quick`: `{project, directory}` → `{ok, output, phase?}`.
///
/// Runs the `{ cmd, quick = true }` phases of `gate_entrega` in the
/// worktree, stopping at the first red like the gate (fail-fast). A project
/// with only plain-string phases runs nothing and answers ok. `entregar`
/// (and `--revisar`) call this before queueing and reject at once with the
/// output; the gate still runs every phase on the queued tree.
pub fn op_quick(payload: &Value) -> Result<Value, String> {    let text = |k: &str| payload.get(k).and_then(Value::as_str);
    let need = |k: &str| text(k).ok_or_else(|| format!("delivery.quick: missing `{k}`"));
    let (project, dir) = (Path::new(need("project")?), Path::new(need("directory")?));
    let config = relay_config::proyecto::leer(project).map_err(|e| e.to_string())?;
    let command = serde_json::to_value(config.gate_entrega).unwrap_or(Value::Null);
    let quick = relay_gate::delivery::quick_phases(&command);
    if quick.is_empty() {
        return Ok(json!({"ok": true, "output": ""}));
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let extra = relay_gate::tree::con_entorno_dev(project, &BTreeMap::new());
    let run = relay_gate::delivery::run_phases(
        &quick,
        dir,
        &env,
        &extra,
        &std::env::temp_dir(),
        config.topes.gate_tope_s,
    )
    .map_err(|e| e.to_string())?;
    if run.code == 0 && !run.timed_out {
        return Ok(json!({"ok": true, "output": run.output}));
    }
    Ok(json!({
        "ok": false,
        "output": run.output,
        "timeout": run.timed_out,
        "phase": relay_gate::verdict::fase_roja(&run.output).unwrap_or("?"),
    }))
}

/// `delivery.boundary`: `{violaciones: [...], base: [...]}` →
/// `{inherited: [...], nuevas: [...]}`.
///
/// The reconcile decision of `entregar` (DELIVER-NATIVE-UNBLOCK C1): a
/// violation set that is a subset of the base's passes — the delivery notes
/// the inherited ones in the receipt instead of rejecting; any new
/// violation rejects. The AST gathering stays caller-side (Python).
pub fn op_boundary(payload: &Value) -> Result<Value, String> {
    let lista = |k: &str| {
        payload
            .get(k)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .ok_or_else(|| format!("delivery.boundary: missing `{k}`"))
    };
    let (violaciones, base) = (lista("violaciones")?, lista("base")?);
    let en_base: BTreeSet<String> = base.into_iter().collect();
    let (inherited, nuevas) = relay_gate::heredado::conciliar(&violaciones, &en_base);
    Ok(json!({"inherited": inherited, "nuevas": nuevas}))
}
