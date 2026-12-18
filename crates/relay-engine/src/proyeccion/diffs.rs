//! File effects the gather needs from git (CLI `git`, typed outputs).

#![forbid(unsafe_code)]

use std::path::Path;

use relay_git::Git;

/// File effects the gather needs from git (CLI `git`, typed outputs).
pub trait Diffs {
    /// `git diff --name-only --no-renames <rango>` (empty when git fails).
    fn nombres(&self, repo: &str, rango: &str) -> Vec<String>;
    /// Worktree paths of `git status --porcelain` (rename destinations).
    fn trabajo(&self, dir: &str) -> Vec<String>;
    /// Whether `sha` is an ancestor of the remote main (False without git).
    fn is_on_main(&self, repo: &str, sha: &str) -> bool;
}

/// The real CLI git.
pub struct CliDiffs;

impl Diffs for CliDiffs {
    fn nombres(&self, repo: &str, rango: &str) -> Vec<String> {
        relay_git::GitCli
            .correr(
                Path::new(repo),
                &["diff", "--name-only", "--no-renames", rango],
            )
            .map(|s| {
                s.lines()
                    .filter_map(|l| {
                        let t = l.trim().trim_matches('"');
                        if t.is_empty() {
                            None
                        } else {
                            Some(t.split(" -> ").last().unwrap_or(t).to_string())
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn trabajo(&self, dir: &str) -> Vec<String> {
        relay_git::GitCli
            .correr(Path::new(dir), &["status", "--porcelain"])
            .map(|s| {
                s.lines()
                    .filter_map(|l| {
                        let ruta = l.get(3..)?.split(" -> ").last()?.trim().trim_matches('"');
                        if ruta.is_empty() {
                            None
                        } else {
                            Some(ruta.to_string())
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn is_on_main(&self, repo: &str, sha: &str) -> bool {
        relay_git::en_main(&relay_git::GitCli, Path::new(repo), sha)
    }
}

/// [`CliDiffs`] with `origin/main` read once per repo; build one per
/// reading. [`CacheDiffs::persistente`] adds the on-disk git memo
/// (`relay_git::MemoGit`): SHAs already seen in `origin/main` answer
/// without git.
#[derive(Default)]
pub struct CacheDiffs(
    std::cell::RefCell<
        std::collections::HashMap<String, Option<std::collections::BTreeSet<String>>>,
    >,
    std::cell::RefCell<Option<relay_git::MemoGit>>,
);

impl CacheDiffs {
    /// Memo-backed gather: positives persist under `<base>/.relay/`
    /// (`base` is the `inbox` or the gestion itself).
    pub fn persistente(base: &Path) -> Self {
        CacheDiffs(
            std::cell::RefCell::new(std::collections::HashMap::new()),
            std::cell::RefCell::new(Some(relay_git::MemoGit::cargar(base))),
        )
    }
}

impl CacheDiffs {
    /// Every commit of `origin/main` in `repo`, read once (`rev-list`).
    fn main_de(&self, repo: &str) -> Option<std::collections::BTreeSet<String>> {
        if let Some(c) = self.0.borrow().get(repo) {
            return c.clone();
        }
        let leidos = relay_git::GitCli
            .correr(Path::new(repo), &["rev-list", "origin/main"])
            .ok()
            .map(|s| s.lines().map(|l| l.trim().to_ascii_lowercase()).collect());
        self.0.borrow_mut().insert(repo.to_string(), leidos.clone());
        leidos
    }
}

impl Diffs for CacheDiffs {
    fn nombres(&self, repo: &str, rango: &str) -> Vec<String> {
        CliDiffs.nombres(repo, rango)
    }
    fn trabajo(&self, dir: &str) -> Vec<String> {
        CliDiffs.trabajo(dir)
    }
    fn is_on_main(&self, repo: &str, sha: &str) -> bool {
        // Con memo persistente el positivo sale del disco: `origin/main`
        // se lee una vez por instancia y lo comparten todos los lectores.
        if let Some(memo) = self.1.borrow_mut().as_mut() {
            return memo.sabe_en_main(&relay_git::GitCli, Path::new(repo), sha);
        }
        // `merge-base --is-ancestor sha origin/main` is membership in its
        // rev-list; a short sha matches by unique prefix, else asks git.
        let Some(main) = self.main_de(repo) else {
            return CliDiffs.is_on_main(repo, sha);
        };
        let sha = sha.to_ascii_lowercase();
        let mut con_prefijo = main
            .range(sha.clone()..)
            .take_while(|c| c.starts_with(&sha));
        match (con_prefijo.next(), con_prefijo.next()) {
            (Some(_), None) => true,
            (None, _) => false,
            (Some(_), Some(_)) => CliDiffs.is_on_main(repo, &sha),
        }
    }
}
