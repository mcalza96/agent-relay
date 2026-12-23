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
///
/// Inside an open [`Pasada`] the instance of a gestion is shared by every
/// reader of the pass (MOTOR-PASADA-COMPARTIDA) and also remembers the
/// pass's gather and order map of that gestion, each valid while its input
/// fingerprint ([`relay_engine_base::proyeccion::huella`]) stays the same.
#[derive(Default, Clone)]
pub struct CacheDiffs(std::rc::Rc<Memo>);

/// Shared state of a [`CacheDiffs`].
#[derive(Default)]
struct Memo {
    main: std::cell::RefCell<
        std::collections::HashMap<String, Option<std::collections::BTreeSet<String>>>,
    >,
    git: std::cell::RefCell<Option<relay_git::MemoGit>>,
    reunion: Recuerdo<crate::proyeccion::armar::Reunion>,
    orden: Recuerdo<crate::launch_check::MapaOrden>,
}

/// One remembered value with the input fingerprint it was computed under.
type Recuerdo<T> = std::cell::RefCell<Option<(u64, std::rc::Rc<T>)>>;

/// The value of `celda` when `huella` still matches, else `calcular`'s,
/// remembered under `huella`. No borrow is held while computing.
fn recordar<T>(celda: &Recuerdo<T>, huella: u64, calcular: impl FnOnce() -> T) -> std::rc::Rc<T> {
    if let Some((h, v)) = celda.borrow().as_ref() {
        if *h == huella {
            return std::rc::Rc::clone(v);
        }
    }
    let v = std::rc::Rc::new(calcular());
    *celda.borrow_mut() = Some((huella, std::rc::Rc::clone(&v)));
    v
}

impl CacheDiffs {
    /// Memo-backed gather: positives persist under `<base>/.relay/`
    /// (`base` is the `inbox` or the gestion itself). Inside an open
    /// [`Pasada`] every caller over the same `base` gets the same instance.
    pub fn persistente(base: &Path) -> Self {
        Self::en_pasada(base).unwrap_or_else(|| Self::nueva(base))
    }

    fn nueva(base: &Path) -> Self {
        CacheDiffs(std::rc::Rc::new(Memo {
            git: std::cell::RefCell::new(Some(relay_git::MemoGit::cargar(base))),
            ..Memo::default()
        }))
    }

    /// The pass's shared instance over `base`, or `None` outside a pass.
    pub(crate) fn en_pasada(base: &Path) -> Option<Self> {
        PASADA.with(|p| {
            let mut p = p.borrow_mut();
            let mapa = p.as_mut()?;
            Some(
                mapa.entry(relay_engine_base::proyeccion::rutas::realpath(base))
                    .or_insert_with(|| Self::nueva(base))
                    .clone(),
            )
        })
    }

    /// The gather of the pass while `huella` holds (see [`recordar`]).
    pub(crate) fn reunion(
        &self,
        huella: u64,
        calcular: impl FnOnce() -> crate::proyeccion::armar::Reunion,
    ) -> std::rc::Rc<crate::proyeccion::armar::Reunion> {
        recordar(&self.0.reunion, huella, calcular)
    }

    /// Seeds the pass's gather with one already computed under `huella`
    /// (LANZAR-CPU-PERFIL): the caller that resolved liveness itself read
    /// every file the plain gather reads, and the gather keeps its own
    /// liveness-resolved candidates apart from the file-visible answers
    /// the pass's other readers see (`armar::Reunion`). An entry already
    /// remembered under the same `huella` stands (first writer wins); a
    /// stale entry under another fingerprint is replaced.
    pub(crate) fn sembrar_reunion(
        &self,
        huella: u64,
        reunion: &std::rc::Rc<crate::proyeccion::armar::Reunion>,
    ) {
        let mut celda = self.0.reunion.borrow_mut();
        if celda.as_ref().is_some_and(|(h, _)| *h == huella) {
            return;
        }
        *celda = Some((huella, std::rc::Rc::clone(reunion)));
    }

    /// The order map of the pass while `huella` holds (see [`recordar`]).
    pub(crate) fn orden(
        &self,
        huella: u64,
        calcular: impl FnOnce() -> crate::launch_check::MapaOrden,
    ) -> std::rc::Rc<crate::launch_check::MapaOrden> {
        recordar(&self.0.orden, huella, calcular)
    }

    /// Every commit of `origin/main` in `repo`, read once (`rev-list`).
    fn main_de(&self, repo: &str) -> Option<std::collections::BTreeSet<String>> {
        if let Some(c) = self.0.main.borrow().get(repo) {
            return c.clone();
        }
        let leidos = relay_git::GitCli
            .correr(Path::new(repo), &["rev-list", "origin/main"])
            .ok()
            .map(|s| s.lines().map(|l| l.trim().to_ascii_lowercase()).collect());
        self.0
            .main
            .borrow_mut()
            .insert(repo.to_string(), leidos.clone());
        leidos
    }
}

thread_local! {
    /// The open pass of this thread: one [`CacheDiffs`] per gestion path.
    static PASADA: std::cell::RefCell<Option<std::collections::BTreeMap<String, CacheDiffs>>> =
        const { std::cell::RefCell::new(None) };
}

/// One engine pass (MOTOR-PASADA-COMPARTIDA): while it lives, the gather of
/// each gestion and its order map are computed once and shared by every
/// consumer of the pass (drain board, stuck tickets, machine quota,
/// launcher), recomputed only when their inputs change. The pass also opens
/// the launches pass of `relay_log` (LANZAMIENTOS-UNA-LECTURA), so every
/// `launches_at` reader of the pass shares one reading per inbox, renewed
/// after a launch or any write that changes it. Dropping it forgets
/// everything; a nested `abrir` joins the open pass.
pub struct Pasada {
    propia: bool,
}

impl Pasada {
    /// Opens the pass of this thread, or joins the one already open.
    #[must_use]
    pub fn abrir() -> Self {
        PASADA.with(|p| {
            let mut p = p.borrow_mut();
            let propia = p.is_none();
            if propia {
                *p = Some(std::collections::BTreeMap::new());
                relay_log::begin_launches_pass();
            }
            Pasada { propia }
        })
    }
}

impl Drop for Pasada {
    fn drop(&mut self) {
        if self.propia {
            relay_log::end_launches_pass();
            PASADA.with(|p| *p.borrow_mut() = None);
        }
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
        if let Some(memo) = self.0.git.borrow_mut().as_mut() {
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
