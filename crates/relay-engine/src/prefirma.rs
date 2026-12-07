//! The git side of the PR presign (RUST-66 B): ports `prefirma.chequear`
//! and `lock_scan.borrados_por_shas`. The seven checks themselves are
//! `relay_rules::presign::chequear`.

use crate::registro_git::previa_fusion;
use relay_git::arbol::Git;
use relay_rules::presign::{self, Entrada, Salida, TextoRev};
use std::collections::BTreeSet;
use std::path::Path;

/// Nothing to measure (no repo, unknown commits): passes with no details.
fn vacio() -> Salida {
    Salida {
        ok: true,
        detalles: Vec::new(),
        devoluciones: Vec::new(),
        avisos: Vec::new(),
    }
}

/// The project's test globs (`receipt_contract.tests_glob`).
pub fn globs_de(project: &Path) -> String {
    relay_config::proyecto::leer(project)
        .ok()
        .and_then(|c| c.tests_glob)
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string())
}

/// `(sha, path, line)` of every assertion line the commits remove.
pub fn borrados_por_shas(
    git: &dyn Git,
    project: &Path,
    shas: &[String],
    globs: &str,
) -> Vec<relay_gate::candados::Hallazgo> {
    let mut out = Vec::new();
    for sha in shas {
        let Ok(diff) = git.correr(project, &["show", "--format=", "--unified=3", sha]) else {
            continue;
        };
        let pruebas: BTreeSet<String> = relay_rules::red::pruebas_en_diff(&diff, globs)
            .into_iter()
            .collect();
        if !pruebas.is_empty() {
            out.extend(relay_gate::candados::borrados_en_diff(&diff, sha, &pruebas));
        }
    }
    out
}

fn texto(git: &dyn Git, project: &Path, rev: &str, ruta: &str) -> Option<String> {
    git.correr(project, &["show", &format!("{rev}:{ruta}")])
        .ok()
}

/// The seven presign checks over `base...head`; `commits` defaults to head.
pub fn chequear(
    git: &dyn Git,
    project: &Path,
    base: &str,
    head: &str,
    commits: &[String],
) -> Salida {
    if !project.join(".git").exists() {
        return vacio();
    }
    for r in [base, head] {
        if git
            .correr(
                project,
                &["rev-parse", "--verify", &format!("{r}^{{commit}}")],
            )
            .is_err()
        {
            return vacio();
        }
    }
    let bruto = git
        .correr(
            project,
            &["diff", "--unified=3", &format!("{base}...{head}"), "--"],
        )
        .unwrap_or_default();
    let archivos = relay_rules::diff::parse_diff(&bruto);
    let globs = globs_de(project);
    let commits: Vec<String> = if commits.is_empty() {
        vec![head.to_string()]
    } else {
        commits.to_vec()
    };
    let borrados = borrados_por_shas(git, project, &commits, &globs);
    let conflictos = match previa_fusion(git, project, base, head) {
        Ok((_, archivos)) => archivos,
        Err(_) => vec!["no se pudo pre-chequear la fusión".to_string()],
    };
    let modulos = texto(git, project, head, "scripts/core/layout.py")
        .map(|f| relay_rules::layout_py::modulos(&f))
        .unwrap_or_default();
    let entrada = Entrada {
        textos: archivos
            .keys()
            .map(|r| {
                let par = TextoRev {
                    base: texto(git, project, base, r),
                    head: texto(git, project, head, r),
                };
                (r.clone(), par)
            })
            .collect(),
        es_test: archivos
            .keys()
            .map(|r| (r.clone(), relay_rules::red::es_test(r, &globs)))
            .collect(),
        deuda_txt: texto(git, project, head, "scripts/frontera.txt").unwrap_or_default(),
        conflictos,
        borrados_resumen: relay_gate::candados::resumen(&borrados, 3),
        borrados: borrados
            .into_iter()
            .map(|h| (h.referencia, h.ruta, h.linea))
            .collect(),
        modulos,
        archivos,
    };
    presign::chequear(&entrada)
}

fn campo<'a>(v: &'a serde_json::Value, k: &str) -> Option<&'a str> {
    v.get(k)
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
}

/// `approvals.prefirma_de_pr`: what the PR does to main (`origin/main`, else
/// the receipt base) over the registered head; the delivery commit is the
/// one scanned for removed assertions. Without a real repo it passes empty.
pub fn prefirma_de_pr(
    git: &dyn Git,
    entry: &serde_json::Value,
    data: &serde_json::Value,
) -> Salida {
    let Some(project) = campo(entry, "project").or_else(|| campo(data, "project")) else {
        return vacio();
    };
    let project = Path::new(project);
    let head = campo(data, "pr_head").or_else(|| campo(data, "commit"));
    let base = git
        .correr(project, &["rev-parse", "--verify", "origin/main^{commit}"])
        .ok()
        .filter(|_| project.join(".git").exists())
        .or_else(|| {
            campo(data, "base")
                .or_else(|| campo(entry, "base"))
                .map(str::to_string)
        });
    let (Some(head), Some(base)) = (head, base) else {
        return vacio();
    };
    let commits = vec![campo(data, "commit").unwrap_or(head).to_string()];
    chequear(git, project, &base, head, &commits)
}

/// `lock_scan.borrados_de_pr`: assertions the net diff against `origin/main`
/// (else `base_recibo`) removes. Fail-closed: no git, no refs, no finding.
pub fn borrados_de_pr(
    git: &dyn Git,
    project: &Path,
    base_recibo: &str,
    head: &str,
    globs: &str,
) -> Vec<relay_gate::candados::Hallazgo> {
    let base = git
        .correr(project, &["rev-parse", "--verify", "origin/main^{commit}"])
        .unwrap_or_else(|_| base_recibo.to_string());
    if base.is_empty() {
        return Vec::new();
    }
    let Ok(neto) = git.correr(project, &["merge-base", &base, head]) else {
        return Vec::new();
    };
    let Ok(diff) = git.correr(project, &["diff", "--unified=3", neto.trim(), head, "--"]) else {
        return Vec::new();
    };
    let pruebas: BTreeSet<String> = relay_rules::red::pruebas_en_diff(&diff, globs)
        .into_iter()
        .collect();
    if pruebas.is_empty() {
        return Vec::new();
    }
    relay_gate::candados::borrados_en_diff(&diff, head, &pruebas)
}
