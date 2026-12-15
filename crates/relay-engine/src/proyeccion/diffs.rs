//! File effects the gather needs from git (CLI `git`, typed outputs).

#![forbid(unsafe_code)]

use std::path::Path;

use relay_git::Git;
use relay_request::lineas::{GitCliLinea, GitLinea};

/// File effects the gather needs from git (CLI `git`, typed outputs).
pub trait Diffs {
    /// `git diff --name-only --no-renames <rango>` (empty when git fails).
    fn nombres(&self, repo: &str, rango: &str) -> Vec<String>;
    /// Worktree paths of `git status --porcelain` (rename destinations).
    fn trabajo(&self, dir: &str) -> Vec<String>;
    /// `rev-parse --verify <rev>^{commit}` (None when the ref is missing).
    fn revision(&self, repo: &str, rev: &str) -> Option<String>;
    /// Whether `sha` is an ancestor of the remote main (False without git).
    fn is_on_main(&self, repo: &str, sha: &str) -> bool;
    /// Whether `head` is already merged (`merge-base --is-ancestor`).
    fn is_ancestor(&self, repo: &str, head: &str, main: &str) -> bool;
    /// `rev-parse --verify origin/main` (None without git).
    fn principal(&self, repo: &str) -> Option<String>;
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

    fn revision(&self, repo: &str, rev: &str) -> Option<String> {
        GitCliLinea.revision(repo, rev)
    }

    fn is_on_main(&self, repo: &str, sha: &str) -> bool {
        relay_git::en_main(&relay_git::GitCli, Path::new(repo), sha)
    }

    fn is_ancestor(&self, repo: &str, head: &str, main: &str) -> bool {
        GitCliLinea.is_ancestor(repo, head, main)
    }

    fn principal(&self, repo: &str) -> Option<String> {
        GitCliLinea.principal(repo)
    }
}

/// [`CliDiffs`] with the line git answered from one refs read per repo
/// ([`relay_request::lineas::GitRefsLinea`]); build one per reading.
/// [`CacheDiffs::persistente`] adds the on-disk git memo
/// (`relay_git::MemoGit`): SHAs already seen in `origin/main` answer
/// without git.
#[derive(Default)]
pub struct CacheDiffs(
    relay_request::lineas::GitRefsLinea,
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
            relay_request::lineas::GitRefsLinea::default(),
            std::cell::RefCell::new(std::collections::HashMap::new()),
            std::cell::RefCell::new(Some(relay_git::MemoGit::cargar(base))),
        )
    }
}

impl CacheDiffs {
    /// Every commit of `origin/main` in `repo`, read once (`rev-list`).
    fn main_de(&self, repo: &str) -> Option<std::collections::BTreeSet<String>> {
        if let Some(c) = self.1.borrow().get(repo) {
            return c.clone();
        }
        let leidos = relay_git::GitCli
            .correr(Path::new(repo), &["rev-list", "origin/main"])
            .ok()
            .map(|s| s.lines().map(|l| l.trim().to_ascii_lowercase()).collect());
        self.1.borrow_mut().insert(repo.to_string(), leidos.clone());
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
    fn revision(&self, repo: &str, rev: &str) -> Option<String> {
        self.0.revision(repo, rev)
    }
    fn is_on_main(&self, repo: &str, sha: &str) -> bool {
        // Con memo persistente el positivo sale del disco: `origin/main`
        // se lee una vez por instancia y lo comparten todos los lectores.
        if let Some(memo) = self.2.borrow_mut().as_mut() {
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
    fn is_ancestor(&self, repo: &str, head: &str, main: &str) -> bool {
        self.0.is_ancestor(repo, head, main)
    }
    fn principal(&self, repo: &str) -> Option<String> {
        self.0.principal(repo)
    }
}
