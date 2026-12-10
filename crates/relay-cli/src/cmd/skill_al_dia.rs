//! `skill_al_dia --forzar` also advances the owning checkout
//! (CHECKOUT-TRAS-MERGE-MANO).
//!
//! The binary calls [`relay_dist::checkout::advance`] in Rust before
//! delegating to `scripts/sweep/skill_sync.py`: the checkout owning the
//! inbox (inbox `<gestion>/inbox` → repo registered with the same gestion)
//! is brought to `origin/main` with `merge --ff-only` only. Best-effort: an
//! unresolvable checkout, a merge in course or a refusal never blocks the
//! skill sync below. No Python is touched on this path.

use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use relay_dist::checkout::{advance, Outcome};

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

fn real(ruta: &Path) -> PathBuf {
    std::fs::canonicalize(ruta).unwrap_or_else(|_| ruta.to_path_buf())
}

/// Home of the projects registry (`AGENT_RELAY_DIR`, else `~/.agent-relay`):
/// the same resolution `status::repo_de` uses.
fn casa() -> PathBuf {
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
fn checkout_principal(buzon: &Path, registro: &relay_config::Registro) -> Option<PathBuf> {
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
/// Rust before the delegation to `scripts/sweep/skill_sync.py` runs.
/// Prints at most one line; best-effort, never fails.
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

#[cfg(test)]
mod pruebas {
    #![allow(clippy::expect_used)]
    #![allow(clippy::unwrap_used)]

    use super::*;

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

    #[test]
    fn buzon_dirige_a_la_gestion() {
        assert_eq!(gestion_de_buzon(Path::new("/g/inbox")), PathBuf::from("/g"));
        assert_eq!(gestion_de_buzon(Path::new("/g")), PathBuf::from("/g"));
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

    /// A dirty checkout stays exactly where it was, with its notice.
    #[test]
    fn sucio_no_se_toca_y_avisa() {
        let (_base, inbox, checkout, _remoto) = postura();
        let casa = checkout.parent().expect("tmp").join("casa");
        let antes = cabeza(&checkout, "HEAD");
        std::fs::write(checkout.join("f.txt"), "edición local\n").expect("ensuciar");
        let linea = linea_avance(&inbox, &casa).expect("avisa");
        assert!(linea.contains("cambios sin commit"), "{linea}");
        assert_eq!(cabeza(&checkout, "HEAD"), antes);
    }

    /// An inbox without a registered gestion resolves to nothing.
    #[test]
    fn sin_registro_no_hay_checkout() {
        let base = tempfile::tempdir().expect("tempdir");
        let inbox = base.path().join("gestion").join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        let casa = base.path().join("casa");
        std::fs::create_dir_all(&casa).expect("casa");
        std::fs::write(casa.join("proyectos.toml"), "").expect("registro vacío");
        assert_eq!(linea_avance(&inbox, &casa), None);
    }

    /// A held merge lock skips the advance: the merge owns the checkout.
    #[test]
    fn merge_en_curso_omite_el_avance() {
        let (_base, inbox, checkout, remoto) = postura();
        let casa = checkout.parent().expect("tmp").join("casa");
        let gestion = inbox.parent().expect("gestion").to_path_buf();
        let dir_cola = gestion.join(DIR_COLA);
        std::fs::create_dir_all(&dir_cola).expect("cola");
        let candado = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir_cola.join(CANDADO_MERGE))
            .expect("candado");
        candado.try_lock().expect("retiene el candado");
        assert_ne!(cabeza(&checkout, "HEAD"), remoto, "empieza atrasado");
        assert_eq!(linea_avance(&inbox, &casa), None);
        assert_ne!(cabeza(&checkout, "HEAD"), remoto, "el merge en curso manda");
    }
}
