//! RUST-60: the content rules of `dev_worktree entregar`, ported from
//! `worktree/delivery.py`. Every rule runs and every failure is reported at
//! once (ENTREGAR-REVISAR). Messages keep the Python wording: devs and PMs
//! read them, and the Python tests pin them.

use crate::lanzables::glob_match;
use crate::proyeccion::rutas::ruta_relativa;
use crate::proyeccion::tickets::{archivos_ticket, ruta_ticket};
use relay_git::arbol::{Git, GitCli};
use serde_json::{json, Value};
use std::collections::BTreeSet;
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
