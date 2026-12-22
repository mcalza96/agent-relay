use std::path::{Path, PathBuf};

use relay_engine_base::cierre_main::sincronizar;

use super::puerta::{git, Snapshot};

/// Queue dir holding `.merge.lock`.
const DIR_COLA: &str = ".lanzar";

/// Merge lock the sweep holds while merging.
const CANDADO_MERGE: &str = ".merge.lock";

/// Main checkout owning `buzon` through the projects registry, if registered.
pub(crate) fn checkout_principal(
    buzon: &Path,
    registro: &relay_config::Registro,
) -> Option<PathBuf> {
    let gestion = relay_config::gestion_de(buzon);
    let gestion = relay_core::fs::canonical(&gestion).unwrap_or_else(|_| gestion.clone());
    registro.lista().into_iter().find_map(|e| {
        let g = relay_core::fs::canonical(std::path::Path::new(&e.gestion))
            .unwrap_or_else(|_| PathBuf::from(&e.gestion));
        (g == gestion && !e.repo.is_empty()).then(|| PathBuf::from(&e.repo))
    })
}

/// True when any registered gestion holds its merge lock: the advance waits
/// for the merge.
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
/// waits for the merge (registry read is best-effort).
pub(crate) fn merge_locked() -> bool {
    let Ok(registro) = relay_config::leer_registro(
        &relay_core::entorno::agent_relay_dir()
            .unwrap_or_else(|| PathBuf::from(".agent-relay"))
            .join("proyectos.toml"),
    ) else {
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
    match sincronizar(&relay_git::GitCli, &repo) {
        Ok(resultado) => Some(resultado.linea()),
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
    if let Some(linea) = linea_avance(
        Path::new(buzon),
        &relay_core::entorno::agent_relay_dir().unwrap_or_else(|| PathBuf::from(".agent-relay")),
    ) {
        println!("{linea}");
    }
}

/// Registered repo authorizing self-hosted mode or sharing the skill remote.
fn source_project(skill: &str) -> Option<String> {
    let registro = relay_config::leer_registro(
        &relay_core::entorno::agent_relay_dir()
            .unwrap_or_else(|| PathBuf::from(".agent-relay"))
            .join("proyectos.toml"),
    )
    .ok()?;
    let repos: Vec<String> = registro.lista().iter().map(|e| e.repo.clone()).collect();
    let hosted = std::env::var("AGENT_RELAY_SELF_HOSTED").unwrap_or_default();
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
    let expected = relay_core::fs::canonical(Path::new(project))
        .unwrap_or_else(|_| PathBuf::from(project))
        .to_string_lossy()
        .into_owned();
    // Colon-separated tokens, but a Windows drive (`C:\...`) carries its
    // own colon: rejoin a one-letter part with the one after it.
    let mut partes: Vec<String> = Vec::new();
    for part in raw.split(':') {
        if let Some(prev) = partes.last_mut() {
            if prev.len() == 1 && prev.as_bytes()[0].is_ascii_alphabetic() {
                prev.push(':');
                prev.push_str(part);
                continue;
            }
        }
        partes.push(part.to_string());
    }
    partes.iter().any(|part| {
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
            relay_core::entorno::casa().unwrap_or_default().join(rest)
        } else {
            PathBuf::from(token)
        };
        relay_core::fs::canonical(&expanded)
            .unwrap_or_else(|_| expanded.clone())
            .to_string_lossy()
            == expected
    })
}

/// Rows of the project in the gate events, each tagged with its gestion.
fn gate_rows(project: &str) -> Vec<serde_json::Value> {
    let name = Path::new(project)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let gestion = relay_config::gestion_de_args(None, Path::new(project));
    relay_log::gate::rows_for(&gestion)
        .into_iter()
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
        relay_core::json::texto(&answer, "destino").to_string(),
        answer
            .get("retenida")
            .and_then(|r| r.as_str())
            .map(str::to_string),
        relay_core::json::texto(&answer, "mensaje").to_string(),
    )
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn buzon_dirige_a_la_gestion() {
        assert_eq!(
            relay_config::gestion_de(Path::new("/g/inbox")),
            PathBuf::from("/g")
        );
        assert_eq!(
            relay_config::gestion_de(Path::new("/g")),
            PathBuf::from("/g")
        );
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
        relay_core::testkit::git::commit_file(&seed, "g.txt", "estable\n", "g").expect("g");
        git(
            &seed,
            &[
                "remote",
                "add",
                "origin",
                &relay_core::fs::url_git_local(&origin),
            ],
        );
        git(&seed, &["push", "-q", "origin", "main"]);
        git(
            base.path(),
            &[
                "clone",
                "-q",
                &relay_core::fs::url_git_local(&origin),
                &relay_core::fs::ruta_externa(&checkout),
            ],
        );
        relay_core::testkit::git::commit_file(&seed, "f.txt", "one\ntwo\n", "second")
            .expect("cometer");
        git(&seed, &["push", "-q", "origin", "main"]);
        git(&checkout, &["fetch", "-q", "origin"]);
        let remoto = cabeza(&checkout, "origin/main");

        let casa = base.path().join("casa");
        std::fs::create_dir_all(&casa).expect("casa");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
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

    /// `--forzar` behind with a local change outside the incoming diff: the
    /// checkout advances and both the tracked and the untracked change stay.
    #[test]
    fn forzar_avanza_conservando_los_cambios_locales_que_no_chocan() {
        let (_base, inbox, checkout, remoto) = postura();
        let casa = checkout.parent().expect("tmp").join("casa");
        std::fs::write(checkout.join("g.txt"), "local\n").expect("g");
        std::fs::create_dir_all(checkout.join(".agent-relay")).expect("dir");
        std::fs::write(checkout.join(".agent-relay/local.toml"), "modelo = 'x'\n").expect("local");
        let linea = linea_avance(&inbox, &casa).expect("avanza");
        assert!(linea.contains("avanzó"), "{linea}");
        assert_eq!(cabeza(&checkout, "HEAD"), remoto);
        assert_eq!(
            std::fs::read_to_string(checkout.join("g.txt")).expect("g"),
            "local\n"
        );
        assert!(checkout.join(".agent-relay/local.toml").exists());
    }

    /// `--forzar` with a local change the incoming diff would overwrite: the
    /// checkout does not move, keeps the change, and the line says why.
    #[test]
    fn forzar_no_avanza_si_un_cambio_local_choca() {
        let (_base, inbox, checkout, _remoto) = postura();
        let casa = checkout.parent().expect("tmp").join("casa");
        let antes = cabeza(&checkout, "HEAD");
        std::fs::write(checkout.join("f.txt"), "mio\n").expect("f");
        let linea = linea_avance(&inbox, &casa).expect("linea");
        assert!(linea.contains("sin sincronizar"), "{linea}");
        assert_eq!(cabeza(&checkout, "HEAD"), antes, "no se avanza");
        assert_eq!(
            std::fs::read_to_string(checkout.join("f.txt")).expect("f"),
            "mio\n"
        );
    }

    /// A checkout on another branch is left alone, main ref included.
    #[test]
    fn forzar_no_toca_un_checkout_fuera_de_main() {
        let (_base, inbox, checkout, _remoto) = postura();
        let casa = checkout.parent().expect("tmp").join("casa");
        git(&checkout, &["checkout", "-qb", "dev"]);
        let head = cabeza(&checkout, "HEAD");
        let main = cabeza(&checkout, "refs/heads/main");
        let linea = linea_avance(&inbox, &casa).expect("linea");
        assert!(linea.contains("no está en main"), "{linea}");
        assert_eq!(cabeza(&checkout, "HEAD"), head);
        assert_eq!(cabeza(&checkout, "refs/heads/dev"), head);
        assert_eq!(cabeza(&checkout, "refs/heads/main"), main);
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
