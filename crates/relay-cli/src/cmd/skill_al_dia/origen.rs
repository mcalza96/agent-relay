use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::checkout::{advance, Outcome};

use super::puerta::{git, Snapshot};
use super::rutas::{gestion_of, real};

/// Queue dir holding `.merge.lock` (`scripts/core/paths.py QUEUE_DIRNAME`).
const DIR_COLA: &str = ".lanzar";

/// Merge lock the sweep holds while merging (`skill_sync._merge_en_curso`).
const CANDADO_MERGE: &str = ".merge.lock";

/// The gestion owning `buzon`: `<gestion>/inbox` → `gestion`, else itself
/// (mirrors `skill_sync._checkout_principal`).
fn gestion_de_buzon(buzon: &Path) -> PathBuf {
    if buzon.file_name().is_some_and(|n| n == "inbox") {
        buzon
            .parent()
            .map_or_else(|| buzon.to_path_buf(), Path::to_path_buf)
    } else {
        buzon.to_path_buf()
    }
}

/// Home of the projects registry (`AGENT_RELAY_DIR`, else `~/.agent-relay`):
/// the same resolution `status::repo_de` uses.
pub(crate) fn casa() -> PathBuf {
    Sistema
        .var("AGENT_RELAY_DIR")
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || {
                let home = Sistema.var("HOME").unwrap_or_default();
                Path::new(&home).join(".agent-relay")
            },
            PathBuf::from,
        )
}

/// Main checkout owning `buzon` through the projects registry, if registered.
pub(crate) fn checkout_principal(
    buzon: &Path,
    registro: &relay_config::Registro,
) -> Option<PathBuf> {
    let gestion = real(&gestion_de_buzon(buzon));
    registro.lista().into_iter().find_map(|e| {
        let g = real(Path::new(&e.gestion));
        (g == gestion && !e.repo.is_empty()).then(|| PathBuf::from(&e.repo))
    })
}

/// True when any registered gestion holds its merge lock
/// (mirrors `skill_sync._merge_en_curso`): the advance waits for the merge.
fn merge_en_curso(registro: &relay_config::Registro) -> bool {
    registro.lista().into_iter().any(|e| {
        let ruta = Path::new(&e.gestion).join(DIR_COLA).join(CANDADO_MERGE);
        let Ok(archivo) = std::fs::File::open(&ruta) else {
            return false;
        };
        archivo.try_lock().is_err()
    })
}

/// True when any registered gestion holds its merge lock: the consumer
/// waits for the merge (registry read is best-effort like Python).
pub(crate) fn merge_locked() -> bool {
    let Ok(registro) = relay_config::leer_registro(&casa().join("proyectos.toml")) else {
        return false;
    };
    merge_en_curso(&registro)
}

/// Advances the owning checkout, returning the line to print.
///
/// `None` means nothing to report (no registered checkout or a merge in
/// course): the delegation below runs unchanged. A refusal (dirty, another
/// branch, diverged, offline) is a notice line, never an error: the sync
/// must not block on it.
fn linea_avance(buzon: &Path, casa: &Path) -> Option<String> {
    let registro = relay_config::leer_registro(&casa.join("proyectos.toml")).ok()?;
    if merge_en_curso(&registro) {
        return None;
    }
    let repo = checkout_principal(buzon, &registro)?;
    match advance(&relay_git::GitCli, &repo) {
        Ok(Outcome::Current) => Some("checkout principal al día".to_string()),
        Ok(Outcome::Advanced(cabeza)) => Some(format!(
            "checkout principal avanzó a {}",
            cabeza.get(..12).unwrap_or(&cabeza)
        )),
        Err(aviso) => Some(aviso),
    }
}

/// `skill_al_dia` pre-step: with `--forzar`, advance the owning checkout in
/// Rust before the sync below runs. Prints at most one line; best-effort,
/// never fails.
pub fn avanzar_si_forzar(args: &[String]) {
    if !args.iter().any(|a| a == "--forzar") {
        return;
    }
    let Some(buzon) = args.iter().find(|a| !a.starts_with('-')) else {
        return;
    };
    if let Some(linea) = linea_avance(Path::new(buzon), &casa()) {
        println!("{linea}");
    }
}

/// Registered repo authorizing self-hosted mode or sharing the skill remote.
fn source_project(skill: &str) -> Option<String> {
    let registro = relay_config::leer_registro(&casa().join("proyectos.toml")).ok()?;
    let repos: Vec<String> = registro.lista().iter().map(|e| e.repo.clone()).collect();
    let hosted = std::env::var("SCRUM_SELF_HOSTED").unwrap_or_default();
    for repo in &repos {
        if self_hosted(repo, &hosted) {
            return Some(repo.clone());
        }
    }
    let url = git(skill, &["config", "--get", "remote.origin.url"]).ok()?;
    if url.is_empty() {
        return None;
    }
    repos.into_iter().find(|repo| {
        git(repo, &["config", "--get", "remote.origin.url"])
            .map(|u| u == url)
            .unwrap_or(false)
    })
}

/// Only the launcher local configuration authorizes self-hosted mode.
fn self_hosted(project: &str, raw: &str) -> bool {
    let expected = real(Path::new(project)).to_string_lossy().into_owned();
    raw.split(':').any(|part| {
        let token = part.trim().trim_matches(|c| c == '"' || c == '\'');
        if token.is_empty()
            || matches!(
                token.to_lowercase().as_str(),
                "true" | "false" | "1" | "0" | "si" | "sí" | "no"
            )
        {
            return false;
        }
        let expanded = if let Some(rest) = token.strip_prefix("~/") {
            Path::new(&std::env::var("HOME").unwrap_or_default()).join(rest)
        } else {
            PathBuf::from(token)
        };
        real(&expanded).to_string_lossy() == expected
    })
}

/// Rows of the project in `gates.jsonl`, each tagged with its gestion like
/// `gate.runner._filas_gate` (the only other reader).
fn gate_rows(project: &str) -> Vec<serde_json::Value> {
    let name = Path::new(project)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let gestion = gestion_of(Path::new(project));
    let path = gestion.join(".sesiones/gates.jsonl");
    std::fs::read_to_string(&path)
        .map(|text| {
            text.lines()
                .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                .filter(|f| f.get("proyecto").and_then(|p| p.as_str()) == Some(name))
                .map(|mut f| {
                    if let Some(obj) = f.as_object_mut() {
                        obj.insert(
                            "gestion".to_string(),
                            serde_json::Value::String(gestion.to_string_lossy().into_owned()),
                        );
                    }
                    f
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `(sha to advance to, held sha or None, hold notice)`. P1 without a readable book.
pub(crate) fn destination(
    skill: &str,
    foto: &Snapshot,
    force: bool,
) -> (String, Option<String>, String) {
    let mut chain: Vec<String> = Vec::new();
    let mut rows: Vec<serde_json::Value> = Vec::new();
    if !force {
        if let Some(project) = source_project(skill) {
            chain = git(
                skill,
                &[
                    "rev-list",
                    "--first-parent",
                    &format!("{}..{}", foto.head, foto.remote),
                ],
            )
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default();
            if !chain.is_empty() {
                rows = gate_rows(&project);
            }
        }
    }
    let answer = relay_dist::skill::atender(&serde_json::json!({
        "op": "skill.destino",
        "head": foto.head,
        "remoto": foto.remote,
        "forzar": force,
        "cadena": chain,
        "filas": rows,
    }))
    .unwrap_or(serde_json::Value::Null);
    (
        answer
            .get("destino")
            .and_then(|d| d.as_str())
            .unwrap_or("")
            .to_string(),
        answer
            .get("retenida")
            .and_then(|r| r.as_str())
            .map(str::to_string),
        answer
            .get("mensaje")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string(),
    )
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn buzon_dirige_a_la_gestion() {
        assert_eq!(gestion_de_buzon(Path::new("/g/inbox")), PathBuf::from("/g"));
        assert_eq!(gestion_de_buzon(Path::new("/g")), PathBuf::from("/g"));
    }

    fn git(repo: &Path, args: &[&str]) {
        std::fs::create_dir_all(repo).expect("mkdir");
        let salida = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git runs");
        assert!(
            salida.status.success(),
            "{}",
            String::from_utf8_lossy(&salida.stderr)
        );
    }

    fn cabeza(repo: &Path, rev: &str) -> String {
        relay_core::testkit::git::commit(repo, rev).expect("rev-parse")
    }

    /// Behind checkout, origin, seed, inbox and registry under one tempdir.
    /// Returns `(base, inbox, checkout, remote_head)`; the registry lives at
    /// `base/casa/proyectos.toml`.
    fn postura() -> (tempfile::TempDir, PathBuf, PathBuf, String) {
        let base = tempfile::tempdir().expect("tempdir");
        let origin = base.path().join("origin");
        let seed = base.path().join("seed");
        let checkout = base.path().join("checkout");
        let gestion = base.path().join("gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        relay_core::testkit::git::init(&seed, "f.txt", "one\n").expect("init");
        git(
            &seed,
            &["remote", "add", "origin", &origin.to_string_lossy()],
        );
        git(&seed, &["push", "-q", "origin", "main"]);
        git(
            base.path(),
            &[
                "clone",
                "-q",
                &origin.to_string_lossy(),
                &checkout.to_string_lossy(),
            ],
        );
        relay_core::testkit::git::cometer(&seed, "f.txt", "one\ntwo\n", "second").expect("cometer");
        git(&seed, &["push", "-q", "origin", "main"]);
        git(&checkout, &["fetch", "-q", "origin"]);
        let remoto = cabeza(&checkout, "origin/main");

        let casa = base.path().join("casa");
        std::fs::create_dir_all(&casa).expect("casa");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = \"{}\"\ngestion = \"{}\"\n",
                checkout.display(),
                gestion.display()
            ),
        )
        .expect("registro");
        (base, inbox, checkout, remoto)
    }

    /// `--forzar` behind the origin: the checkout ends at `origin/main`.
    #[test]
    fn forzar_lleva_el_checkout_a_origin_main() {
        let (_base, inbox, checkout, remoto) = postura();
        let casa = checkout.parent().expect("tmp").join("casa");
        assert_ne!(cabeza(&checkout, "HEAD"), remoto, "empieza atrasado");
        let linea = linea_avance(&inbox, &casa).expect("avanza");
        assert!(linea.contains("avanzó"), "{linea}");
        assert_eq!(cabeza(&checkout, "HEAD"), remoto);
    }

    #[test]
    fn self_hosted_matches_resolved_paths() {
        let dir = std::env::temp_dir();
        let raw = dir.to_string_lossy().into_owned();
        assert!(self_hosted(&raw, &raw));
        assert!(!self_hosted(&raw, ""));
        assert!(!self_hosted(&raw, "true"));
    }
}
