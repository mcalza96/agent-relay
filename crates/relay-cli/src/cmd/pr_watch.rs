//! `relay pr_watch <repo>` (RUST-66-PR-WATCH-SCAN): tells the PO about open PRs,
//! once per repository, PR and head sha (was `pr_watch.scan`).
//!
//! Never creates mailboxes; a failure is reported and retried next sweep.
//! State: `<inbox>/.pr-watch.json` (`notified`), lock `<inbox>/.pr-watch.lock`.

use relay_avisos::envio::{enviar, Envio};
use relay_config::roles::PO_POR_DEFECTO;
use relay_engine::avisos_real::{buzon_de_rol, EntornoReal};
use relay_engine::lanzamiento::gestion_de;
use relay_git::{abiertas, GhCli};
use relay_notify::mailbox::token_delivered;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// One output line per notice (what `scan` returned as a list).
pub fn run(args: &[String]) -> i32 {
    let Some(repo) = args.first() else {
        eprintln!("usage: relay pr_watch <repo>");
        return 2;
    };
    for linea in escanear(Path::new(repo)) {
        println!("{linea}");
    }
    0
}

/// The sweep notices; a failure is one retryable line, not an error.
fn escanear(repo: &Path) -> Vec<String> {
    let root = gestion_de(repo).join("inbox");
    if !root.is_dir() {
        return vec![format!("PRs: buzón ausente: {}", root.display())];
    }
    barrer(repo, &root)
        .unwrap_or_else(|e| vec![format!("PRs: consulta/aviso falló; se reintentará: {e}")])
}

fn barrer(repo: &Path, root: &Path) -> Result<Vec<String>, String> {
    let origin = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["config", "--get", "remote.origin.url"])
        .output()
        .map_err(|e| e.to_string())?;
    match origin.status.code() {
        Some(1) => return Ok(Vec::new()), // local repos, fixtures included
        Some(0) if !origin.stdout.trim_ascii().is_empty() => {}
        Some(0) => return Ok(Vec::new()),
        _ => {
            let err = String::from_utf8_lossy(&origin.stderr);
            return Err(format!("no se pudo consultar origin: {}", err.trim()));
        }
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(root.join(".pr-watch.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let (name, pulls) = abiertas(&GhCli, &repo.to_string_lossy()).map_err(|e| e.to_string())?;
    let path = root.join(".pr-watch.json");
    let mut seen = notificados(&path)?;
    let po = buzon_de_rol(root, "po").unwrap_or_else(|| PO_POR_DEFECTO.to_string());
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay: std::env::current_exe().ok(),
    };
    let mut done = Vec::new();
    for pr in pulls {
        let sha = pr.head.as_str();
        let token = format!("[pr:{name}#{}@{sha}]", pr.numero);
        if seen.contains(&token) {
            continue;
        }
        // The head already told by registrar-pr is not announced twice.
        if token_delivered(root, &po, &token, true).map_err(|e| e.to_string())? {
            done.push(format!(
                "PR #{} {sha}: aviso previo recuperado; sin duplicar",
                pr.numero
            ));
        } else {
            let texto = format!(
                "[encargo] PR listo para revisión: {} — {}. HEAD {sha}. Revisa checks y evidencia, \
                 prepara localhost y explica los cambios si es revisable en navegador. \
                 Este aviso no autoriza el merge. {token}",
                pr.url, pr.titulo
            );
            let envio = Envio {
                clase: "decision",
                remitente: "pr-watch",
                texto: &texto,
                ..Envio::default()
            };
            let mid = enviar(root, &envio, &entorno)?;
            done.push(format!(
                "PR #{} {sha}: PO avisado ({})",
                pr.numero,
                mid.as_deref().unwrap_or("None")
            ));
        }
        seen.insert(token);
        guardar(&path, &seen)?;
    }
    Ok(done)
}

/// The `notified` tokens; a corrupt state is kept for review, not rewritten.
fn notificados(path: &Path) -> Result<BTreeSet<String>, String> {
    if !path.exists() {
        return Ok(BTreeSet::new());
    }
    let texto = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let estado: Value = serde_json::from_str(&texto).map_err(|e| e.to_string())?;
    let invalido = || "estado de notificaciones de PR inválido; se conserva para revisión";
    let claves = estado.get("notified").and_then(Value::as_array);
    claves
        .ok_or_else(invalido)?
        .iter()
        .map(|k| k.as_str().map(str::to_string).ok_or_else(invalido))
        .collect::<Result<_, _>>()
        .map_err(str::to_string)
}

/// Same bytes as the Python writer: `{"notified": [...]}`, tmp + rename.
fn guardar(path: &Path, seen: &BTreeSet<String>) -> Result<(), String> {
    let claves: Vec<String> = seen
        .iter()
        .map(|k| Value::from(k.as_str()).to_string())
        .collect();
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{{\"notified\": [{}]}}", claves.join(", ")))
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| e.to_string())
}
