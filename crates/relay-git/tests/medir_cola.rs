//! Step 1 of COLA-MERGE-MECANICA: how many of the text-conflict fusions of a
//! history window are fully mechanical. It reads a local repository through
//! `RELAY_MEDIR_REPO` and is ignored by default (it is a measurement over
//! history, not a suite test):
//!
//! ```text
//! RELAY_MEDIR_REPO=<repo> cargo test -p relay-git --test medir_cola -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::entorno::{entorno_git, Entorno, Sistema};
use relay_git::arbol::{arbol_fusion, GitCli};
use relay_git::fusion::fusion_mecanica;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn git(repo: &Path, args: &[&str]) -> String {
    let out = entorno_git()
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("git");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
#[ignore = "measurement over local history, not part of the suite"]
fn cuenta_las_fusiones_de_la_ventana() {
    let repo = Sistema.var("RELAY_MEDIR_REPO").expect("RELAY_MEDIR_REPO");
    let repo = Path::new(&repo);
    let lista = git(
        repo,
        &[
            "log",
            "--all",
            "--merges",
            "--since=2026-12-14",
            "--until=2026-12-19",
            "--format=%H",
        ],
    );
    let mut vistos = BTreeSet::new();
    let mut total = 0usize;
    let mut conflictivos = 0usize;
    let mut mecanicos = 0usize;
    let mut reglas: BTreeMap<String, usize> = BTreeMap::new();
    let mut pendientes = Vec::new();
    for m in lista.lines() {
        if !vistos.insert(m.to_string()) {
            continue;
        }
        let padres = git(repo, &["rev-list", "--parents", "-n", "1", m]);
        let ids: Vec<&str> = padres.split_whitespace().collect();
        if ids.len() != 3 {
            continue;
        }
        total += 1;
        let (p1, p2) = (ids[1], ids[2]);
        if arbol_fusion(&GitCli, repo, p1, p2).is_ok() {
            continue;
        }
        conflictivos += 1;
        match fusion_mecanica(&GitCli, repo, p1, p2) {
            Ok(Some(m)) => {
                mecanicos += 1;
                for r in &m.reglas {
                    *reglas.entry(r.nombre().to_string()).or_default() += 1;
                }
            }
            _ => pendientes.push(m[..10].to_string()),
        }
    }
    eprintln!("merges={total} conflictivos={conflictivos} mecanicos={mecanicos}");
    eprintln!("reglas={reglas:?}");
    eprintln!("pendientes={}", pendientes.len());
    for p in pendientes {
        eprintln!("  {p}");
    }
}
