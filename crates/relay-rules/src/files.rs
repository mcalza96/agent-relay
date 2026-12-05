//! Repo-file rules: neto, renames and core listing (pure half).
//!
//! Ports the git-free decisions of `worktree/pr_boundary.py` (`_neto_python`,
//! `renames_de_movidos`, the `R`-rename scan inside `_frontera_en`) and
//! `gate/boundary.py` (`archivos_nucleo` / `_versionados`). The caller gathers:
//! numstat text, `--name-status` text, the `MODULES` table and the tree.
//! Only [`nucleo`] touches the outside, through the injected
//! [`relay_git::Git`] trait (same seam the other crates use); the ls-files
//! filter itself ([`versionados_desde_ls`]) stays pure and tested.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::Error;

/// Net Python lines of code outside `tests/` (`_neto_python`).
///
/// `numstat` is `git diff --numstat --no-renames` output. Binary rows (`-`),
/// non-`.py` rows and anything under a `tests/` path component stay out,
/// exactly like the Python loop.
pub fn neto_python(numstat: &str) -> i64 {
    let mut neto = 0i64;
    for linea in numstat.lines() {
        let partes: Vec<&str> = linea.split('\t').collect();
        if partes.len() != 3 || !partes[2].ends_with(".py") {
            continue;
        }
        if partes[0].contains('-') || partes[1].contains('-') {
            continue;
        }
        if partes[2].split('/').any(|p| p == "tests") {
            continue;
        }
        let (Ok(altas), Ok(bajas)) = (partes[0].parse::<i64>(), partes[1].parse::<i64>()) else {
            continue;
        };
        neto += altas - bajas;
    }
    neto
}

/// `{old: new}` renames from `--name-status` (`R<NNN>` rows only).
///
/// Copies (`C`) do not count: the original still exists, so its new row is
/// new debt. Mirrors the inline scan in `_frontera_en`.
pub fn renames_por_git(name_status: &str) -> BTreeMap<String, String> {
    let mut renames = BTreeMap::new();
    for linea in name_status.lines() {
        let partes: Vec<&str> = linea.split('\t').collect();
        if partes.len() == 3
            && partes[0].starts_with('R')
            && !partes[0][1..].is_empty()
            && partes[0][1..].chars().all(|c| c.is_ascii_digit())
        {
            renames.insert(partes[1].to_string(), partes[2].to_string());
        }
    }
    renames
}

/// `{old: new}` of moved modules behind a bridge (`renames_de_movidos`).
///
/// A MOVER leaves a bridge at the old path, so git sees no rename: the new
/// path is added while `MODULES` still declares it and the old one is still
/// present. `tabla` is `dotted old -> (package, new)`; only two-column
/// status rows feed the sets (an `A` row counts as added, anything else as
/// present), exactly like the Python version.
pub fn renames_de_movidos(
    name_status: &str,
    tabla: &BTreeMap<String, (String, String)>,
) -> BTreeMap<String, String> {
    let mut agregados = BTreeSet::new();
    let mut presentes = BTreeSet::new();
    for linea in name_status.lines() {
        let partes: Vec<&str> = linea.split('\t').collect();
        if partes.len() == 2 {
            if partes[0] == "A" {
                agregados.insert(partes[1].to_string());
            } else {
                presentes.insert(partes[1].to_string());
            }
        }
    }
    let mut out = BTreeMap::new();
    for (viejo, (paquete, nuevo)) in tabla {
        let vieja = format!("scripts/{}.py", viejo.replace('.', "/"));
        let nombre = if nuevo == "__init__" {
            "__init__"
        } else {
            nuevo.as_str()
        };
        let nueva = format!("scripts/{paquete}/{nombre}.py");
        if agregados.contains(&nueva) && presentes.contains(&vieja) {
            out.insert(vieja, nueva);
        }
    }
    out
}

/// Git renames win; movidos fill the gaps (`_frontera_en` composition).
pub fn combinar_renames(
    mut base: BTreeMap<String, String>,
    movidos: BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    for (vieja, nueva) in movidos {
        base.entry(vieja).or_insert(nueva);
    }
    base
}

/// `scripts/...` versioned `.py` paths outside `tests/` (`_versionados`).
///
/// `ls_files` is `git -C scripts ls-files` output (paths relative to
/// `scripts/`). Pure: the subprocess lives in [`nucleo`].
pub fn versionados_desde_ls(ls_files: &str) -> Vec<String> {
    let mut rels = vec![];
    for linea in ls_files.lines() {
        let linea = linea.trim();
        if !linea.ends_with(".py") {
            continue;
        }
        if linea == "tests" || linea.starts_with("tests/") {
            continue;
        }
        rels.push(format!("scripts/{linea}"));
    }
    rels.sort();
    rels
}

/// Every versioned `scripts/` `.py` outside `tests/`, as absolute paths.
///
/// `git ls-files` first (the verdict must be a function of the tree, not of
/// stray files a test left on disk); the disk walk when git fails, exactly
/// like `archivos_nucleo`. `scripts` is the `scripts/` directory itself.
pub fn nucleo<G: relay_git::Git>(git: &G, scripts: &Path) -> Result<Vec<PathBuf>, Error> {
    if let Ok(salida) = git.correr(scripts, &["ls-files"]) {
        let base = scripts
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        return Ok(versionados_desde_ls(&salida)
            .into_iter()
            .map(|rel| base.join(rel))
            .collect());
    }
    let mut out = vec![];
    pasear(scripts, &mut out).map_err(|e| Error::Nucleo(e.to_string()))?;
    out.sort();
    Ok(out)
}

/// Sorted walk: skips `tests`, dot-dirs and `__pycache__`, keeps `.py`.
fn pasear(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut dirs = vec![];
    let mut ficheros = vec![];
    for entrada in std::fs::read_dir(dir)? {
        let entrada = entrada?;
        let nombre = entrada.file_name().to_string_lossy().into_owned();
        if entrada.file_type()?.is_dir() {
            if nombre != "tests" && nombre != "__pycache__" && !nombre.starts_with('.') {
                dirs.push(entrada.path());
            }
        } else if nombre.ends_with(".py") {
            ficheros.push(entrada.path());
        }
    }
    dirs.sort();
    ficheros.sort();
    for d in dirs {
        pasear(&d, out)?;
    }
    out.extend(ficheros);
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod pruebas {
    use super::*;

    #[test]
    fn neto_ignora_tests_y_binarios() {
        let numstat = "4\t0\tscripts/worktree/nuevo.py\n\
                       5\t0\tscripts/tests/test_a.py\n\
                       -\t-\tbinario.py\n\
                       1\t0\tfuera.txt\n";
        assert_eq!(neto_python(numstat), 4);
    }

    #[test]
    fn renames_solo_r() {
        let estado = "R100\ta.py\tb.py\nC100\tc.py\td.py\nM\te.py\n";
        let r = renames_por_git(estado);
        assert_eq!(r.len(), 1);
        assert_eq!(r["a.py"], "b.py");
    }

    #[test]
    fn movidos_puente() {
        let tabla = BTreeMap::from([(
            "worktree.viejo".to_string(),
            ("worktree".to_string(), "nuevo".to_string()),
        )]);
        let estado = "A\tscripts/worktree/nuevo.py\nM\tscripts/worktree/viejo.py\n";
        let r = renames_de_movidos(estado, &tabla);
        assert_eq!(
            r.get("scripts/worktree/viejo.py").map(String::as_str),
            Some("scripts/worktree/nuevo.py")
        );
    }

    #[test]
    fn ls_filtra_tests() {
        let ls = "nucleo/a.py\ntests/test_a.py\nnota.txt\n";
        assert_eq!(versionados_desde_ls(ls), vec!["scripts/nucleo/a.py"]);
    }

    #[test]
    fn nucleo_por_git_y_por_walk() {
        use relay_git::arbol::FalsoGit;
        let tmp = std::env::temp_dir().join(format!("relay-rules-nucleo-{}", std::process::id()));
        let scripts = tmp.join("scripts");
        std::fs::create_dir_all(scripts.join("tests")).expect("dirs");
        std::fs::write(scripts.join("a.py"), "x = 1\n").expect("a");
        std::fs::write(scripts.join("tests").join("t.py"), "x = 1\n").expect("t");
        let git = FalsoGit::default().con("ls-files", Ok("a.py\ntests/t.py\n"));
        let por_git = nucleo(&git, &scripts).expect("git");
        assert_eq!(por_git, vec![tmp.join("scripts/a.py")]);
        let caido = FalsoGit::default().con("ls-files", Err("sin git"));
        let por_walk = nucleo(&caido, &scripts).expect("walk");
        assert_eq!(por_walk, vec![scripts.join("a.py")]);
        std::fs::remove_dir_all(&tmp).expect("limpia");
    }
}
