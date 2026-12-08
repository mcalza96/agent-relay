//! `relay pr_watch <repo>` (RUST-66-PR-WATCH-SCAN, MD-4 paso 2): the sweep's
//! PR scan. It tells the PO about every open, ready PR once per repository,
//! PR and head SHA, with the token `[pr:<name>#<n>@<sha>]`.
//!
//! One output line per outcome, exit 0: a soft failure (missing mailbox,
//! forge unreachable, invalid state) is a retryable message, never an error
//! exit, and it creates no mailbox.

use relay_avisos::envio::{enviar, Envio};
use relay_engine::avisos_real::{buzon_de_rol, EntornoReal};
use relay_engine::lanzamiento::gestion_de;
use relay_git::github::GhCli;
use relay_git::{abiertas, PullResumida};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const ESTADO: &str = ".pr-watch.json";
const CANDADO: &str = ".pr-watch.lock";

fn aviso_de(pr: &PullResumida, token: &str) -> String {
    format!(
        "[encargo] PR listo para revisión: {} — {}. HEAD {}. Revisa checks y evidencia, \
         prepara localhost y explica los cambios si es revisable en navegador. \
         Este aviso no autoriza el merge. {token}",
        pr.url,
        pr.titulo,
        pr.head.as_str()
    )
}

/// `remote.origin.url` of `repo`: `None` when the repo has no origin (local
/// repos, including the sweep's fixtures), an error for any other failure.
fn origen(repo: &Path) -> Result<Option<String>, String> {
    let salida = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["config", "--get", "remote.origin.url"])
        .output()
        .map_err(|e| e.to_string())?;
    match salida.status.code() {
        Some(1) => Ok(None),
        Some(0) => {
            let url = String::from_utf8_lossy(&salida.stdout).trim().to_string();
            Ok((!url.is_empty()).then_some(url))
        }
        _ => Err(format!(
            "no se pudo consultar origin: {}",
            String::from_utf8_lossy(&salida.stderr).trim()
        )),
    }
}

/// The notified tokens of `.pr-watch.json`; a missing file is an empty set,
/// anything else than `{"notified": [str, ...]}` is kept untouched.
fn leer_estado(ruta: &Path) -> Result<BTreeSet<String>, String> {
    if !ruta.exists() {
        return Ok(BTreeSet::new());
    }
    let texto = std::fs::read_to_string(ruta).map_err(|e| format!("{}: {e}", ruta.display()))?;
    let estado: Value = serde_json::from_str(&texto).map_err(|e| e.to_string())?;
    let invalido =
        || "estado de notificaciones de PR inválido; se conserva para revisión".to_string();
    let claves = estado
        .get("notified")
        .and_then(Value::as_array)
        .ok_or_else(invalido)?;
    claves
        .iter()
        .map(|k| k.as_str().map(str::to_string).ok_or_else(invalido))
        .collect()
}

/// `write_request`: temp file + rename, the JSON `json.dump` writes.
fn escribir_estado(ruta: &Path, vistos: &BTreeSet<String>) -> Result<(), String> {
    let lista: Vec<String> = vistos
        .iter()
        .map(|k| Value::String(k.clone()).to_string())
        .collect();
    let cuerpo = format!("{{\"notified\": [{}]}}", lista.join(", "));
    let tmp = PathBuf::from(format!("{}.tmp", ruta.display()));
    let io = |e: std::io::Error| format!("{}: {e}", ruta.display());
    std::fs::write(&tmp, cuerpo).map_err(io)?;
    std::fs::rename(&tmp, ruta).map_err(io)
}

fn barrer(repo: &Path, root: &Path) -> Result<Vec<String>, String> {
    let mut candado = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(root.join(CANDADO))
        .map_err(|e| e.to_string())?;
    candado.lock().map_err(|e| e.to_string())?;
    let _ = candado.flush();
    let repo_s = repo.to_string_lossy();
    // `abiertas` checks that origin and the forge name the same repository,
    // like the Python `_pulls(repo, _origin_name(origin))`.
    let (nombre, pulls) = abiertas(&GhCli, &repo_s).map_err(|e| e.to_string())?;
    let ruta = root.join(ESTADO);
    let mut vistos = leer_estado(&ruta)?;
    let entorno = EntornoReal {
        root: root.to_path_buf(),
        relay: std::env::current_exe().ok(),
    };
    let po =
        buzon_de_rol(root, "po").unwrap_or_else(|| relay_config::roles::PO_POR_DEFECTO.to_string());
    let mut hecho = Vec::new();
    for pr in &pulls {
        let sha = pr.head.as_str();
        let token = format!("[pr:{nombre}#{}@{sha}]", pr.numero);
        if vistos.contains(&token) {
            continue;
        }
        // AVISO-ACCIONABLE: a head already announced by registrar-pr (to any
        // signature mailbox) is not sent twice; one never registered is rescued.
        let ya = relay_notify::mailbox::token_delivered(root, &po, &token, true)
            .map_err(|e| e.to_string())?;
        if ya {
            hecho.push(format!(
                "PR #{} {sha}: aviso previo recuperado; sin duplicar",
                pr.numero
            ));
        } else {
            let texto = aviso_de(pr, &token);
            let mid = enviar(
                root,
                &Envio {
                    clase: "decision",
                    remitente: "pr-watch",
                    texto: &texto,
                    ..Envio::default()
                },
                &entorno,
            )?;
            hecho.push(format!(
                "PR #{} {sha}: PO avisado ({})",
                pr.numero,
                mid.unwrap_or_else(|| "None".to_string())
            ));
        }
        vistos.insert(token);
        escribir_estado(&ruta, &vistos)?;
    }
    Ok(hecho)
}

/// The sweep's lines for `repo`. Never creates a mailbox; a failure is
/// reported and retried on the next sweep.
#[must_use]
pub fn scan(repo: &Path) -> Vec<String> {
    let root = gestion_de(repo).join("inbox");
    if !root.is_dir() {
        return vec![format!("PRs: buzón ausente: {}", root.display())];
    }
    let resultado = origen(repo).and_then(|url| match url {
        None => Ok(Vec::new()),
        Some(_) => barrer(repo, &root),
    });
    resultado.unwrap_or_else(|e| vec![format!("PRs: consulta/aviso falló; se reintentará: {e}")])
}

/// `relay pr_watch <repo>`: prints the lines of [`scan`].
pub fn run(args: &[String]) -> i32 {
    let Some(repo) = args.first() else {
        eprintln!("usage: relay pr_watch <repo>");
        return 2;
    };
    for linea in scan(Path::new(repo)) {
        println!("{linea}");
    }
    0
}
