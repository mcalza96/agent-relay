#![forbid(unsafe_code)]
//! Merge row by anticipated fusion (R1-R3 of `merge_row.py`).
//!
//! Invariant: every commit of `origin/main` entered on a tree over which
//! the full suite passed before the commit landed. One lock per project,
//! one fusion point, pushes in order.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::arbol::{arbol_fusion, primera_linea, Git};
use crate::Error;
use relay_core::ids::{ArbolId, Sha};

/// Short spelling of the ref that is read.
pub const REMOTO: &str = "origin/main";
/// The only ref that is read.
pub const REF: &str = "refs/remotes/origin/main";
/// The only name that is written (row and sync).
pub const LOCAL: &str = "refs/heads/main";
/// Branch name (fetch, `--base`, keys).
pub const NOMBRE: &str = "main";

/// What the forge knows about a PR head (only what the message needs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VistaPr {
    /// `headRepositoryOwner.login`, if the forge said so.
    #[serde(default)]
    pub dueno: Option<String>,
    /// `headRefName`, if the forge said so.
    #[serde(default)]
    pub rama: Option<String>,
    /// PR title, if the forge said so.
    #[serde(default)]
    pub titulo: Option<String>,
}

/// Owner of the forge remote: second-to-last URL part, `origin` fallback.
pub fn dueno_de_origen(git: &impl Git, repo: &Path) -> String {
    let url = git
        .correr(repo, &["remote", "get-url", "origin"])
        .unwrap_or_default();
    let limpio = url
        .strip_suffix(".git")
        .unwrap_or(&url)
        .trim_end_matches('/');
    let normalizada = limpio.replace(':', "/");
    let partes: Vec<&str> = normalizada.split('/').collect();
    if partes.len() >= 2 && !partes[partes.len() - 2].is_empty() {
        partes[partes.len() - 2].to_string()
    } else {
        "origin".to_string()
    }
}

/// The GitHub-shaped message of a fusion: `Merge pull request #N …`.
#[must_use]
pub fn mensaje_fusion(dueno_alternativo: &str, number: u64, vista: &VistaPr) -> String {
    let dueno = vista.dueno.as_deref().unwrap_or(dueno_alternativo);
    let rama = vista.rama.as_deref().unwrap_or("");
    let rama = if rama.is_empty() {
        format!("pr-{number}")
    } else {
        rama.to_string()
    };
    let base = format!("Merge pull request #{number} from {dueno}/{rama}");
    match vista
        .titulo
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        Some(titulo) => format!("{base}\n\n{titulo}"),
        None => base,
    }
}

/// One approval over `a` covers `b` when their fusion with `main` yields
/// the same tree, or when `b` only brought `a` up to date with main
/// ([`solo_combina`]); on conflict or git failure, `false` (fail-closed).
pub fn misma_fusion(git: &dyn Git, repo: &Path, a: &str, b: &str, main: Option<&str>) -> bool {
    if a == b {
        return true;
    }
    let base = match main {
        Some(m) => m.to_string(),
        None => match git.correr(repo, &["rev-parse", REF]) {
            Ok(salida) => salida,
            Err(_) => return false,
        },
    };
    if base.is_empty() {
        return false;
    }
    let arbol_a = git.correr(
        repo,
        &["merge-tree", "--write-tree", "--no-messages", &base, a],
    );
    let arbol_b = git.correr(
        repo,
        &["merge-tree", "--write-tree", "--no-messages", &base, b],
    );
    match (arbol_a, arbol_b) {
        (Ok(ta), Ok(tb)) if primera_linea(&ta) == primera_linea(&tb) => true,
        _ => solo_combina(git, repo, a, b, &base),
    }
}

/// `b` is `a` brought up to date with main and nothing else: a merge
/// commit whose parents are `a` and a commit already in main, where every
/// file that differs from both parents is made only of lines one of them
/// already had. A conflict resolved by combining both sides keeps the
/// approval; any line written anew asks for it again. Language-agnostic:
/// it compares lines, never parses them. Any git failure: `false`.
pub fn solo_combina(git: &dyn Git, repo: &Path, a: &str, b: &str, main: &str) -> bool {
    let Ok(padres) = git.correr(repo, &["rev-list", "--parents", "-n", "1", b]) else {
        return false;
    };
    let ids: Vec<&str> = padres.split_whitespace().collect();
    let otro = match ids.as_slice() {
        [_, p1, p2] if *p1 == a => *p2,
        [_, p1, p2] if *p2 == a => *p1,
        _ => return false,
    };
    if !crate::ancestro::ancestro(git, repo, otro, main).unwrap_or(false) {
        return false;
    }
    let nombres = |x: &str| -> Option<std::collections::BTreeSet<String>> {
        git.correr(repo, &["diff", "--no-renames", "--name-only", x, b])
            .ok()
            .map(|s| s.lines().map(str::to_string).collect())
    };
    let (Some(desde_a), Some(desde_otro)) = (nombres(a), nombres(otro)) else {
        return false;
    };
    let lineas = |rev: &str, ruta: &str| -> Option<Vec<String>> {
        git.correr(repo, &["show", &format!("{rev}:{ruta}")])
            .ok()
            .map(|t| t.lines().map(str::to_string).collect())
    };
    desde_a.intersection(&desde_otro).all(|ruta| {
        let Some(nuevo) = lineas(b, ruta) else {
            // Deleted while both parents keep a version: a new decision.
            return false;
        };
        let previas: std::collections::BTreeSet<String> = lineas(a, ruta)
            .unwrap_or_default()
            .into_iter()
            .chain(lineas(otro, ruta).unwrap_or_default())
            .collect();
        nuevo.iter().all(|l| previas.contains(l))
    })
}

/// `F`: the fusion of `main` and `head` with the GitHub message.
///
/// `Conflicto` on text conflict: main and the branch are untouched.
pub fn fusion(
    git: &impl Git,
    repo: &Path,
    main: &str,
    head: &str,
    number: u64,
    vista: &VistaPr,
) -> Result<Sha, Error> {
    let dueno = vista
        .dueno
        .clone()
        .unwrap_or_else(|| dueno_de_origen(git, repo));
    let mensaje = mensaje_fusion(&dueno, number, vista);
    match fusion_temporal(git, repo, main, head, number, Some(&mensaje)) {
        Ok((_, f)) => Ok(f),
        Err(Error::Conflicto { .. }) => {
            let dueno = vista.dueno.as_deref().unwrap_or("");
            let rama = vista.rama.as_deref().unwrap_or("");
            Err(Error::Conflicto {
                main: format!(
                    "el PR #{number} atrasa origin/main con conflictos de texto: no se toco main ni la rama. \
                     Si el pedido no esta en linea, reubicalo con `dev_worktree.py reubicar`; si esta en \
                     linea, ponla al dia con `dev_worktree.py linea sincronizar`; despues vuelve a \
                     registrar el PR y repite; no se mergeo"
                ),
                head: format!("{dueno}/{rama}/{head}"),
            })
        }
        Err(e) => Err(e),
    }
}

/// `(tree, commit)` of the `head` over `main` fusion, index-free.
///
/// A text conflict is first offered to [`fusion_mecanica`]: the tree it
/// decides is used and the commit message carries the rules that applied.
pub fn fusion_temporal<G: Git + ?Sized>(
    git: &G,
    repo: &Path,
    main: &str,
    head: &str,
    number: u64,
    mensaje: Option<&str>,
) -> Result<(relay_core::ids::ArbolId, Sha), Error> {
    let (arbol, reglas) = arbol_de_la_fusion(git, repo, main, head)?;
    let nombre = git
        .correr(repo, &["config", "user.name"])
        .unwrap_or_default();
    let nombre = if nombre.is_empty() {
        "agent-relay".to_string()
    } else {
        nombre
    };
    let correo = git
        .correr(repo, &["config", "user.email"])
        .unwrap_or_default();
    let correo = if correo.is_empty() {
        "agent-relay@local".to_string()
    } else {
        correo
    };
    let texto = mensaje
        .map(str::to_string)
        .unwrap_or_else(|| format!("fusion temporal: PR #{number}"));
    let texto = con_reglas(texto, &reglas);
    let mut todo: Vec<String> = Vec::new();
    if mensaje.is_some() {
        todo.extend(
            [
                "-c",
                &format!("user.name={nombre}"),
                "-c",
                &format!("user.email={correo}"),
            ]
            .iter()
            .map(ToString::to_string),
        );
    } else {
        todo.extend(
            ["-c", "user.name=gate", "-c", "user.email=gate@local"]
                .iter()
                .map(ToString::to_string),
        );
    }
    todo.extend(
        [
            "commit-tree",
            arbol.as_str(),
            "-p",
            main,
            "-p",
            head,
            "-m",
            &texto,
        ]
        .iter()
        .map(ToString::to_string),
    );
    let refs: Vec<&str> = todo.iter().map(String::as_str).collect();
    let salida = git.correr(repo, &refs)?;
    Sha::nuevo(primera_linea(&salida))
        .map_err(Error::Id)
        .map(|s| (arbol, s))
}

/// Fetch `origin/main` and return the commit read (the `M` of the row).
pub fn traer_main(git: &impl Git, repo: &Path) -> Result<Sha, Error> {
    git.correr(repo, &["fetch", "origin", NOMBRE])?;
    let sha = git.correr(repo, &["rev-parse", REF])?;
    Sha::nuevo(primera_linea(&sha)).map_err(Error::Id)
}

/// Motive of a fetch that failed for credentials, never retried
/// (GATE-FETCH-ESPERA): re-trying an authentication failure right away
/// never fixes it, it only burns queue turns and log noise.
pub const FETCH_SIN_CREDENCIALES: &str = "fetch-sin-credenciales";

/// Whether a fetch stderr means credentials/authentication (permanent)
/// rather than a transient network failure. Case-insensitive, over the
/// raw stderr: the single classification point, so no fetch caller
/// re-implements it (GATE-FETCH-ESPERA).
#[must_use]
pub fn es_fallo_credenciales(detalle: &str) -> bool {
    let minusculas = detalle.to_lowercase();
    [
        "could not read username",
        "could not read password",
        "permission denied",
        "authentication failed",
    ]
    .iter()
    .any(|marca| minusculas.contains(marca))
}

/// R1: push `F` to the local main branch, no hooks.
///
/// `MainAvanzo` when main moved underneath; anything else is `Git`.
pub fn empujar(git: &impl Git, repo: &Path, fusion_probada: &str, main: &str) -> Result<(), Error> {
    let destino = format!("{fusion_probada}:{LOCAL}");
    match git.correr(repo, &["push", "--no-verify", "origin", &destino]) {
        Ok(_) => Ok(()),
        Err(origen) => {
            let actual = traer_main(git, repo)
                .map(|s| s.as_str().to_string())
                .unwrap_or_default();
            if !actual.is_empty() && actual != main {
                return Err(Error::MainAvanzo {
                    fusion: fusion_probada.to_string(),
                });
            }
            Err(origen)
        }
    }
}

// ── Mechanical resolution of text conflicts (COLA-MERGE-MECANICA) ──────
//
// Only the patterns measured in #2093 are decided without judgment:
// additions at the same point, additions in lists, generated files,
// pinned/sequential numbers, and changes already in main. Every other
// block is left to the caller (the PM), exactly as before. The result is
// a tree; nothing here writes a ref, a worktree or the repository's index.

/// One mechanical rule that decided a conflict block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Regla {
    /// Both sides added lines at the same point.
    AltasEnElMismoPunto,
    /// Both sides added entries to a list (`mod`, `use`, deps).
    AltasEnListas,
    /// A generated file (`Cargo.lock`, `docs/MAQUINA.md`).
    ArchivoGenerado,
    /// The same line with a pinned or sequential number on both sides.
    NumeroFijadoOCorrelativo,
    /// The head's change already reached main.
    MismoCambioEnMain,
}

impl Regla {
    /// Stable name for logs and the fusion commit trailer.
    #[must_use]
    pub fn nombre(self) -> &'static str {
        match self {
            Regla::AltasEnElMismoPunto => "same-point-additions",
            Regla::AltasEnListas => "list-additions",
            Regla::ArchivoGenerado => "generated-file",
            Regla::NumeroFijadoOCorrelativo => "pinned-or-sequential-number",
            Regla::MismoCambioEnMain => "already-in-main",
        }
    }
}

/// A fusion whose every conflicting block was decided mechanically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mecanica {
    /// Tree of the fusion with the conflicts resolved.
    pub arbol: ArbolId,
    /// Rules that applied, deduplicated and in declaration order.
    pub reglas: Vec<Regla>,
}

/// `(A∩B) ∪ (A−base) ∪ (B−base)` in `ours` order, newcomers after their
/// surviving left neighbour of `theirs`: the element union of the registry
/// merge driver, shared with `relay fusionar-registro`.
#[must_use]
pub fn union_de_elementos(base: &[String], ours: &[String], theirs: &[String]) -> Vec<String> {
    fn conjunto(v: &[String]) -> HashSet<&str> {
        v.iter().map(String::as_str).collect()
    }
    let (set_b, set_a, set_c) = (conjunto(base), conjunto(ours), conjunto(theirs));
    let mut resultado: HashSet<&str> = set_a.intersection(&set_c).copied().collect();
    resultado.extend(set_a.difference(&set_b).copied());
    resultado.extend(set_c.difference(&set_b).copied());
    let mut salida: Vec<&str> = Vec::new();
    let mut vistos: HashSet<&str> = HashSet::new();
    for linea in ours {
        let l = linea.as_str();
        if resultado.contains(l) && vistos.insert(l) {
            salida.push(l);
        }
    }
    for (i, linea) in theirs.iter().enumerate() {
        let l = linea.as_str();
        if !resultado.contains(l) || vistos.contains(l) {
            continue;
        }
        let vecina = theirs[..i]
            .iter()
            .rev()
            .find(|otra| vistos.contains(otra.as_str()))
            .map(String::as_str);
        match vecina.and_then(|v| salida.iter().position(|s| *s == v)) {
            Some(pos) => salida.insert(pos + 1, l),
            None => salida.push(l),
        }
        vistos.insert(l);
    }
    salida.into_iter().map(str::to_string).collect()
}

/// Short-lived scratch directory of one resolution (removed on drop).
struct Temporal(PathBuf);

impl Temporal {
    fn nuevo() -> Option<Self> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ruta = relay_core::fs::short_temp_dir()
            .join(format!("relay-fusion-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&ruta).ok()?;
        Some(Self(ruta))
    }

    fn ruta(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for Temporal {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Tree of the `main`+`head` fusion resolved only by mechanical rules:
/// `Ok(None)` when some conflicting block needs judgment (the caller keeps
/// today's path) and the tree otherwise. It writes only objects and a
/// scratch index: no ref, worktree or repository index is touched.
pub fn fusion_mecanica(
    git: &(impl Git + ?Sized),
    repo: &Path,
    main: &str,
    head: &str,
) -> Result<Option<Mecanica>, Error> {
    if ya_en_main(git, repo, main, head) {
        let Ok(arbol) = git.correr(repo, &["rev-parse", &format!("{main}^{{tree}}")]) else {
            return Ok(None);
        };
        let Ok(arbol) = ArbolId::nuevo(primera_linea(&arbol)) else {
            return Ok(None);
        };
        return Ok(Some(Mecanica {
            arbol,
            reglas: vec![Regla::MismoCambioEnMain],
        }));
    }
    let Some(temporal) = Temporal::nuevo() else {
        return Ok(None);
    };
    let Some(punto) = crate::ancestro::base_de_trabajo(git, repo, main, head) else {
        return Ok(None);
    };
    let indice = temporal.ruta("index");
    let indice_txt = indice.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", indice_txt.as_str())];
    if git
        .correr_con_env(repo, &["read-tree", "-m", punto.as_str(), main, head], &env)
        .is_err()
    {
        return Ok(None);
    }
    let Ok(salida) = git.correr_con_env(repo, &["ls-files", "-u"], &env) else {
        return Ok(None);
    };
    /// `(mode, blob)` of one index stage.
    type Etapa = Option<(String, String)>;
    let mut por_ruta: BTreeMap<String, [Etapa; 3]> = BTreeMap::new();
    for linea in salida.lines() {
        let Some((meta, ruta)) = linea.split_once('\t') else {
            return Ok(None);
        };
        let campos: Vec<&str> = meta.split_whitespace().collect();
        let [modo, oid, etapa] = campos.as_slice() else {
            return Ok(None);
        };
        let Ok(etapa) = etapa.parse::<usize>() else {
            return Ok(None);
        };
        if !(1..=3).contains(&etapa) {
            return Ok(None);
        }
        por_ruta
            .entry(ruta.to_string())
            .or_insert_with(|| [None, None, None])[etapa - 1] =
            Some(((*modo).to_string(), (*oid).to_string()));
    }
    if por_ruta.is_empty() {
        return Ok(None);
    }
    let mut reglas: BTreeSet<Regla> = BTreeSet::new();
    for (ruta, etapas) in &por_ruta {
        let [Some((m1, _)), Some((m2, _)), Some((m3, _))] = etapas else {
            return Ok(None);
        };
        if m1 != m2 || m2 != m3 || !(m1 == "100644" || m1 == "100755") {
            return Ok(None);
        }
        let leer = |etapa: usize| -> Option<String> {
            let (_, oid) = etapas[etapa - 1].as_ref()?;
            String::from_utf8(git.correr_bytes(repo, &["cat-file", "blob", oid]).ok()?).ok()
        };
        let (Some(base_txt), Some(ours_txt), Some(theirs_txt)) = (leer(1), leer(2), leer(3)) else {
            return Ok(None);
        };
        let Some((resuelto, reglas_archivo)) = resolver_en_disco(
            git,
            repo,
            &temporal,
            ruta,
            &base_txt,
            &ours_txt,
            &theirs_txt,
        ) else {
            return Ok(None);
        };
        reglas.extend(reglas_archivo);
        let escrito = temporal.ruta("resuelto");
        if std::fs::write(&escrito, &resuelto).is_err() {
            return Ok(None);
        }
        let Some(escrito_txt) = escrito.to_str() else {
            return Ok(None);
        };
        let Ok(oid) = git.correr(repo, &["hash-object", "-w", escrito_txt]) else {
            return Ok(None);
        };
        if git
            .correr_con_env(
                repo,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    m1,
                    primera_linea(&oid),
                    ruta,
                ],
                &env,
            )
            .is_err()
        {
            return Ok(None);
        }
    }
    let Ok(arbol) = git.correr_con_env(repo, &["write-tree"], &env) else {
        return Ok(None);
    };
    let Ok(arbol) = ArbolId::nuevo(primera_linea(&arbol)) else {
        return Ok(None);
    };
    Ok(Some(Mecanica {
        arbol,
        reglas: reglas.into_iter().collect(),
    }))
}

/// Whether every commit of `head` already reached `main` (`git cherry`).
fn ya_en_main(git: &(impl Git + ?Sized), repo: &Path, main: &str, head: &str) -> bool {
    let Ok(salida) = git.correr(repo, &["cherry", main, head]) else {
        return false;
    };
    let lineas: Vec<&str> = salida.lines().filter(|l| !l.trim().is_empty()).collect();
    !lineas.is_empty() && lineas.iter().all(|l| l.starts_with('-'))
}

/// `(tree, rules)` of the fusion: plain when git merges it, mechanically
/// resolved when every conflict block is one of the measured patterns.
fn arbol_de_la_fusion<G: Git + ?Sized>(
    git: &G,
    repo: &Path,
    main: &str,
    head: &str,
) -> Result<(ArbolId, Vec<Regla>), Error> {
    match arbol_fusion(git, repo, main, head) {
        Ok(arbol) => Ok((arbol, Vec::new())),
        Err(conflicto @ Error::Conflicto { .. }) => match fusion_mecanica(git, repo, main, head) {
            Ok(Some(m)) => Ok((m.arbol, m.reglas)),
            _ => Err(conflicto),
        },
        Err(e) => Err(e),
    }
}

/// Message plus the trailer naming the rules, when any applied.
fn con_reglas(texto: String, reglas: &[Regla]) -> String {
    if reglas.is_empty() {
        return texto;
    }
    let nombres: Vec<&str> = reglas.iter().map(|r| r.nombre()).collect();
    format!("{texto}\n\nMechanical: {}", nombres.join(", "))
}

const MARCA_OURS: &str = "<<<<<<< ours";
const MARCA_BASE: &str = "||||||| base";
const MARCA_MEDIO: &str = "=======";
const MARCA_THEIRS: &str = ">>>>>>> theirs";

/// One run of `git merge-file --diff3` output.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tramo {
    Comun(Vec<String>),
    Conflicto {
        base: Vec<String>,
        ours: Vec<String>,
        theirs: Vec<String>,
    },
}

/// Split a diff3-merged text into common runs and conflict blocks. `None`
/// on malformed markers (fail closed: the caller keeps today's path).
fn tramos(texto: &str) -> Option<Vec<Tramo>> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Estado {
        Comun,
        Ours,
        Base,
        Theirs,
    }
    let mut estado = Estado::Comun;
    let mut salida = Vec::new();
    let mut comun: Vec<String> = Vec::new();
    let (mut base, mut ours, mut theirs) = (Vec::new(), Vec::new(), Vec::new());
    for linea in texto.lines() {
        match estado {
            Estado::Comun => {
                if linea == MARCA_OURS {
                    if !comun.is_empty() {
                        salida.push(Tramo::Comun(std::mem::take(&mut comun)));
                    }
                    estado = Estado::Ours;
                } else if linea == MARCA_MEDIO
                    || linea.starts_with("<<<<<<<")
                    || linea.starts_with("|||||||")
                    || linea.starts_with(">>>>>>>")
                {
                    return None;
                } else {
                    comun.push(linea.to_string());
                }
            }
            Estado::Ours => {
                if linea == MARCA_BASE {
                    estado = Estado::Base;
                } else {
                    ours.push(linea.to_string());
                }
            }
            Estado::Base => {
                if linea == MARCA_MEDIO {
                    estado = Estado::Theirs;
                } else {
                    base.push(linea.to_string());
                }
            }
            Estado::Theirs => {
                if linea == MARCA_THEIRS {
                    salida.push(Tramo::Conflicto {
                        base: std::mem::take(&mut base),
                        ours: std::mem::take(&mut ours),
                        theirs: std::mem::take(&mut theirs),
                    });
                    estado = Estado::Comun;
                } else {
                    theirs.push(linea.to_string());
                }
            }
        }
    }
    if estado != Estado::Comun {
        return None;
    }
    if !comun.is_empty() {
        salida.push(Tramo::Comun(comun));
    }
    Some(salida)
}

/// Resolved text and rules of one file merged with diff3 markers: `None`
/// when one block needs judgment or a marker survived. A file that merges
/// cleanly comes back unchanged with no rule (the index can still hold its
/// three stages; `git merge-file` is the content authority).
fn resolver_archivo(texto: &str) -> Option<(String, Vec<Regla>)> {
    if texto.contains('\r') {
        return None;
    }
    let mut reglas = Vec::new();
    let mut lineas: Vec<String> = Vec::new();
    for tramo in tramos(texto)? {
        match tramo {
            Tramo::Comun(ls) => lineas.extend(ls),
            Tramo::Conflicto { base, ours, theirs } => {
                let (ls, regla) = resolver_bloque(&base, &ours, &theirs)?;
                reglas.push(regla);
                lineas.extend(ls);
            }
        }
    }
    let mut salida = lineas.join("\n");
    if texto.ends_with('\n') {
        salida.push('\n');
    }
    if marca_suelta(&salida) {
        return None;
    }
    Some((salida, reglas))
}

/// Resolved text of one conflicted file and the rules it took: a generated
/// file through its own union, the rest through `git merge-file --diff3`
/// blocks plus the no-lost-lines check.
fn resolver_en_disco(
    git: &(impl Git + ?Sized),
    repo: &Path,
    temporal: &Temporal,
    ruta: &str,
    base_txt: &str,
    ours_txt: &str,
    theirs_txt: &str,
) -> Option<(String, Vec<Regla>)> {
    if es_generado(ruta) {
        let (texto, regla) = resolver_generado(ruta, base_txt, ours_txt, theirs_txt)?;
        return Some((texto, vec![regla]));
    }
    let ours_ruta = temporal.ruta("ours");
    let base_ruta = temporal.ruta("base");
    let theirs_ruta = temporal.ruta("theirs");
    for (destino, texto) in [
        (&base_ruta, base_txt),
        (&ours_ruta, ours_txt),
        (&theirs_ruta, theirs_txt),
    ] {
        std::fs::write(destino, texto).ok()?;
    }
    let lados = [ours_ruta.clone(), base_ruta, theirs_ruta];
    let lados_txt = lados
        .iter()
        .map(|l| l.to_str())
        .collect::<Option<Vec<&str>>>()?;
    let mut args: Vec<&str> = vec![
        "merge-file",
        "--diff3",
        "-L",
        "ours",
        "-L",
        "base",
        "-L",
        "theirs",
    ];
    args.extend(lados_txt);
    // Conflicts make merge-file exit non-zero after writing the merged
    // text: the written file is the result, the status is expected.
    let _ = git.correr(repo, &args);
    let fusionado = std::fs::read_to_string(&ours_ruta).ok()?;
    let (resuelto, reglas) = resolver_archivo(&fusionado)?;
    let lineas = |t: &str| -> Vec<String> { t.lines().map(str::to_string).collect() };
    if !conserva(
        &lineas(base_txt),
        &lineas(ours_txt),
        &lineas(theirs_txt),
        &lineas(&resuelto),
    ) {
        return None;
    }
    Some((resuelto, reglas))
}

/// A conflict marker, or a lone `<`/`>`, survived into the text.
fn marca_suelta(texto: &str) -> bool {
    texto.lines().any(|l| {
        let t = l.trim_end();
        t.starts_with("<<<<<<<")
            || t.starts_with("|||||||")
            || t.starts_with(">>>>>>>")
            || t == MARCA_MEDIO
            || t.trim() == "<"
            || t.trim() == ">"
    })
}

/// Generated files whose content is owned by their generator.
fn es_generado(ruta: &str) -> bool {
    matches!(ruta, "Cargo.lock" | "docs/MAQUINA.md")
}

/// Resolution of a generated file: `Cargo.lock` unions its package blocks;
/// the machine doc takes the head's regeneration (or main's when the head did
/// not regenerate). The generator owns the final text either way.
fn resolver_generado(ruta: &str, base: &str, ours: &str, theirs: &str) -> Option<(String, Regla)> {
    let texto = if ruta == "Cargo.lock" {
        union_cargo_lock(base, ours, theirs)?
    } else if ours == theirs || theirs == base {
        ours.to_string()
    } else {
        theirs.to_string()
    };
    Some((texto, Regla::ArchivoGenerado))
}

/// `Cargo.lock` as its header and its `[[package]]` blocks.
fn bloques(lock: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut cabecera = Vec::new();
    let mut bloques: Vec<Vec<String>> = Vec::new();
    for linea in lock.lines() {
        if linea == "[[package]]" {
            bloques.push(vec![linea.to_string()]);
        } else if let Some(bloque) = bloques.last_mut() {
            bloque.push(linea.to_string());
        } else {
            cabecera.push(linea.to_string());
        }
    }
    (cabecera, bloques)
}

/// `name version` of a `[[package]]` block.
fn clave_bloque(bloque: &[String]) -> Option<String> {
    let campo = |clave: &str| {
        bloque.iter().find_map(|l| {
            l.strip_prefix(clave)
                .map(|resto| resto.trim().trim_matches('"').to_string())
        })
    };
    Some(format!(
        "{} {}",
        campo("name = ")?,
        campo("version = ").unwrap_or_default()
    ))
}

/// `(A∩B) ∪ (A−base) ∪ (B−base)` over `[[package]]` blocks keyed by
/// name+version: Cargo.lock's element union. `None` when a block has no key
/// or the headers disagree.
fn union_cargo_lock(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let (cab_b, bloques_b) = bloques(base);
    let (cab_a, bloques_a) = bloques(ours);
    let (cab_c, bloques_c) = bloques(theirs);
    let cabecera = if cab_a == cab_c || cab_c == cab_b {
        cab_a
    } else if cab_a == cab_b {
        cab_c
    } else if cab_b.len() == cab_a.len() && cab_a.len() == cab_c.len() {
        // A version bump in the header (`version = 3` / `version = 4`):
        // keep the greater number, like any pinned number.
        let mut out = Vec::new();
        for ((b, a), c) in cab_b.iter().zip(&cab_a).zip(&cab_c) {
            let (pb, nb) = piezas(b)?;
            let (pa, na) = piezas(a)?;
            let (pc, nc) = piezas(c)?;
            if pb != pa || pb != pc || !numerable(&pb, &nb) {
                return None;
            }
            out.push(if na >= nc { a.clone() } else { c.clone() });
        }
        out
    } else {
        return None;
    };
    let claves = |bs: &[Vec<String>]| -> Option<BTreeSet<String>> {
        bs.iter().map(|b| clave_bloque(b)).collect()
    };
    let (cl_b, cl_c) = (claves(&bloques_b)?, claves(&bloques_c)?);
    let mut puestos: BTreeSet<String> = BTreeSet::new();
    let mut salida: Vec<String> = cabecera;
    for bloque in &bloques_a {
        let k = clave_bloque(bloque)?;
        if cl_c.contains(&k) || !cl_b.contains(&k) {
            salida.extend(bloque.iter().cloned());
            puestos.insert(k);
        }
    }
    for bloque in &bloques_c {
        let k = clave_bloque(bloque)?;
        if !cl_b.contains(&k) && !puestos.contains(&k) {
            salida.extend(bloque.iter().cloned());
            puestos.insert(k);
        }
    }
    let mut texto = salida.join("\n");
    if ours.ends_with('\n') || theirs.ends_with('\n') {
        texto.push('\n');
    }
    Some(texto)
}

/// Resolve one conflict block: `(lines, rule)` or `None` (needs judgment).
fn resolver_bloque(
    base: &[String],
    ours: &[String],
    theirs: &[String],
) -> Option<(Vec<String>, Regla)> {
    if ours == theirs {
        return Some((ours.to_vec(), Regla::AltasEnElMismoPunto));
    }
    if theirs != base && contiene(ours, theirs) {
        return Some((ours.to_vec(), Regla::MismoCambioEnMain));
    }
    if let Some((lineas, _)) = listas(base, ours, theirs) {
        return Some((lineas, Regla::AltasEnListas));
    }
    unir_bloque(base, ours, theirs)
}

/// Whether `chico` appears contiguously inside `grande`.
fn contiene(grande: &[String], chico: &[String]) -> bool {
    !chico.is_empty() && grande.windows(chico.len()).any(|v| v == chico)
}

/// A line as its non-numeric parts and its numbers, in order.
fn piezas(linea: &str) -> Option<(Vec<&str>, Vec<u64>)> {
    let mut partes = Vec::new();
    let mut numeros = Vec::new();
    let mut inicio = 0;
    let mut i = 0;
    while i < linea.len() {
        if linea.as_bytes()[i].is_ascii_digit() {
            let mut fin = i;
            while fin < linea.len() && linea.as_bytes()[fin].is_ascii_digit() {
                fin += 1;
            }
            partes.push(&linea[inicio..i]);
            numeros.push(linea[i..fin].parse().ok()?);
            i = fin;
            inicio = fin;
        } else {
            i += 1;
        }
    }
    partes.push(&linea[inicio..]);
    Some((partes, numeros))
}

/// Whether a numbered line is the kind the number rule may decide: a
/// dotted/multi number (versions), or a reference with `#`, or a
/// `version`-ish key. A plain `let x = 1` is never decided by numbers.
fn numerable(partes: &[&str], numeros: &[u64]) -> bool {
    numeros.len() >= 2
        || partes
            .iter()
            .any(|p| p.contains('#') || p.contains("version"))
}

/// Every line of `chico` is in `grande` as many times as `chico` has it.
fn contiene_multiset(grande: &[String], chico: &[String]) -> bool {
    let mut cuenta: HashMap<&str, usize> = HashMap::new();
    for l in grande {
        *cuenta.entry(l.as_str()).or_default() += 1;
    }
    chico.iter().all(|l| {
        let c = cuenta.entry(l.as_str()).or_default();
        if *c == 0 {
            return false;
        }
        *c -= 1;
        true
    })
}

/// Multiset union of both sides' additions when `base` sits inside both:
/// every base line plus the larger count of each added line, in `ours`
/// order with `theirs`' extra occurrences after their surviving left
/// neighbour. Code blocks repeat lines (braces, blanks); the registry's
/// set union would lose those copies.
fn union_multiset(base: &[String], ours: &[String], theirs: &[String]) -> Vec<String> {
    let contar = |v: &[String]| -> HashMap<String, usize> {
        let mut m = HashMap::new();
        for l in v {
            *m.entry(l.clone()).or_default() += 1;
        }
        m
    };
    let (cb, cc) = (contar(base), contar(theirs));
    let mut salida: Vec<String> = ours.to_vec();
    let mut puestas = contar(ours);
    for (i, linea) in theirs.iter().enumerate() {
        let base_n = cb.get(linea).copied().unwrap_or(0);
        let tope = cc.get(linea).copied().unwrap_or(0).saturating_sub(base_n);
        let ya = puestas
            .get(linea)
            .copied()
            .unwrap_or(0)
            .saturating_sub(base_n);
        if ya >= tope {
            continue;
        }
        let vecina = theirs[..i]
            .iter()
            .rev()
            .find(|o| puestas.get(*o).copied().unwrap_or(0) > 0);
        match vecina.and_then(|v| salida.iter().position(|s| s == v)) {
            Some(pos) => salida.insert(pos + 1, linea.clone()),
            None => salida.push(linea.clone()),
        }
        *puestas.entry(linea.clone()).or_default() += 1;
    }
    salida
}

/// Union of one conflict block: a base line kept by both stays, a base line
/// both sides bumped to the same numeric template keeps the greater number,
/// and every line a side added is kept. `None` when a base line was deleted
/// or rewritten differently on one side (that needs judgment).
fn unir_bloque(
    base: &[String],
    ours: &[String],
    theirs: &[String],
) -> Option<(Vec<String>, Regla)> {
    let mut salida = ours.to_vec();
    let mut restos_o = ours.to_vec();
    let mut resto_c = theirs.to_vec();
    let mut numero = false;
    for b in base {
        let exacto = |v: &[String]| v.iter().position(|l| l == b);
        if let (Some(io), Some(ic)) = (exacto(&restos_o), exacto(&resto_c)) {
            restos_o.remove(io);
            resto_c.remove(ic);
            continue;
        }
        let (pb, nb) = piezas(b)?;
        if !numerable(&pb, &nb) {
            return None;
        }
        let buscar = |v: &[String]| -> Option<usize> {
            v.iter()
                .position(|l| piezas(l).is_some_and(|(p, n)| p == pb && n != nb))
        };
        let (io, ic) = (buscar(&restos_o)?, buscar(&resto_c)?);
        let (_, no) = piezas(&restos_o[io])?;
        let (_, nc) = piezas(&resto_c[ic])?;
        if nc > no {
            if let Some(pos) = salida.iter().position(|l| *l == restos_o[io]) {
                salida[pos] = resto_c[ic].clone();
            }
        }
        restos_o.remove(io);
        resto_c.remove(ic);
        numero = true;
    }
    let contar = |v: &[String]| -> HashMap<String, usize> {
        let mut m = HashMap::new();
        for l in v {
            *m.entry(l.clone()).or_default() += 1;
        }
        m
    };
    let (cb, cc) = (contar(base), contar(theirs));
    let mut puestas = contar(&salida);
    let mut extras: Vec<String> = Vec::new();
    for (i, l) in theirs.iter().enumerate() {
        let en_c = cc.get(l).copied().unwrap_or(0);
        let en_b = cb.get(l).copied().unwrap_or(0);
        let ya = puestas.get(l).copied().unwrap_or(0);
        if en_c.saturating_sub(en_b) == 0 || ya >= en_c {
            continue;
        }
        let vecina = theirs[..i]
            .iter()
            .rev()
            .find(|o| puestas.get(*o).copied().unwrap_or(0) > 0);
        match vecina.and_then(|v| salida.iter().position(|s| s == v)) {
            Some(pos) => salida.insert(pos + 1, l.clone()),
            None => salida.push(l.clone()),
        }
        *puestas.entry(l.clone()).or_default() += 1;
        extras.push(l.clone());
    }
    if !numero && extras.is_empty() {
        return None;
    }
    let regla = if numero {
        Regla::NumeroFijadoOCorrelativo
    } else if extras.iter().all(|l| es_entrada_de_lista(l)) {
        Regla::AltasEnListas
    } else {
        Regla::AltasEnElMismoPunto
    };
    Some((salida, regla))
}

/// One line as a flat bracketed list (`use x::{a, b};`, `features = [...]`):
/// `(prefix through the opener, elements, suffix from the closer)`.
fn lista_de(linea: &str) -> Option<(String, Vec<String>, String)> {
    let t = linea.trim();
    let admitida = t.starts_with("use ")
        || t.starts_with("pub use ")
        || t.starts_with("pub(crate) use ")
        || (t.contains(" = [") && !t.starts_with("let "));
    if !admitida {
        return None;
    }
    let abre = t.find(['{', '['])?;
    let cierra = if t.as_bytes()[abre] == b'{' { '}' } else { ']' };
    let fin = t.rfind(cierra)?;
    if fin <= abre {
        return None;
    }
    let dentro = &t[abre + 1..fin];
    if dentro.chars().any(|c| matches!(c, '{' | '}' | '[' | ']')) {
        return None;
    }
    let elems: Vec<String> = dentro
        .split(',')
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty())
        .collect();
    if elems.is_empty() {
        return None;
    }
    Some((t[..=abre].to_string(), elems, t[fin..].to_string()))
}

/// Union of the entries inside flat bracketed lists (`use {…}`, inline TOML
/// arrays) plus the plain additions around them. `None` when a base entry or
/// base line was deleted (that needs judgment).
fn listas(base: &[String], ours: &[String], theirs: &[String]) -> Option<(Vec<String>, bool)> {
    // prefix, suffix, elements of one list line
    type Lista = (String, String, Vec<String>);
    let mapa = |v: &[String]| -> (BTreeMap<String, Lista>, Vec<String>) {
        let mut m: BTreeMap<String, Lista> = BTreeMap::new();
        let mut resto = Vec::new();
        for l in v {
            match lista_de(l) {
                Some((p, e, s)) => {
                    let clave = format!("{p}\u{0}{s}");
                    m.entry(clave)
                        .or_insert_with(|| (p, s, Vec::new()))
                        .2
                        .extend(e);
                }
                None => resto.push(l.clone()),
            }
        }
        (m, resto)
    };
    let (mb, rb) = mapa(base);
    let (ma, ra) = mapa(ours);
    let (mc, rc) = mapa(theirs);
    if ma.is_empty() && mc.is_empty() {
        return None;
    }
    if !contiene_multiset(&ra, &rb) || !contiene_multiset(&rc, &rb) {
        return None;
    }
    let elems = |m: &BTreeMap<String, Lista>, clave: &str| -> Vec<String> {
        m.get(clave).map(|x| x.2.clone()).unwrap_or_default()
    };
    for clave in mb.keys() {
        let b = elems(&mb, clave);
        if !contiene_multiset(&elems(&ma, clave), &b) || !contiene_multiset(&elems(&mc, clave), &b)
        {
            return None;
        }
    }
    let unida = |clave: &str| -> Option<String> {
        let (p, s, _) = mb
            .get(clave)
            .or_else(|| ma.get(clave))
            .or_else(|| mc.get(clave))?;
        let unidos = union_multiset(&elems(&mb, clave), &elems(&ma, clave), &elems(&mc, clave));
        Some(format!("{p}{}{s}", unidos.join(", ")))
    };
    let mut salida: Vec<String> = Vec::new();
    let mut emitidas: BTreeSet<String> = BTreeSet::new();
    for lado in [ours, theirs] {
        for l in lado.iter() {
            match lista_de(l) {
                Some((p, _, s)) => {
                    let clave = format!("{p}\u{0}{s}");
                    if emitidas.insert(clave.clone()) {
                        salida.push(unida(&clave)?);
                    }
                }
                None => {
                    let ya = salida.iter().filter(|x| *x == l).count();
                    let total = lado.iter().filter(|x| *x == l).count();
                    if ya < total {
                        salida.push(l.clone());
                    }
                }
            }
        }
    }
    if salida == ours {
        return None;
    }
    Some((salida, true))
}

/// Whether a line is shaped like an entry of a list (`mod`/`use`, a TOML
/// key, a section header), so a union of entries is a list union.
fn es_entrada_de_lista(linea: &str) -> bool {
    let t = linea.trim();
    if t.is_empty() {
        return true;
    }
    const PREFIJOS: &[&str] = &[
        "mod ",
        "pub mod ",
        "pub(crate) mod ",
        "use ",
        "pub use ",
        "pub(crate) use ",
        "extern crate ",
        "pub extern crate ",
    ];
    if PREFIJOS.iter().any(|p| t.starts_with(p)) {
        return true;
    }
    if t.starts_with('[') && t.ends_with(']') {
        return true;
    }
    if let Some((izq, der)) = t.split_once('=') {
        let clave = izq.trim();
        let valor = der.trim();
        let clave_ok = !clave.is_empty()
            && clave
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
        let valor_ok = valor.starts_with('"')
            || valor.starts_with('{')
            || valor.starts_with('[')
            || valor.starts_with("true")
            || valor.starts_with("false")
            || valor.chars().next().is_some_and(|c| c.is_ascii_digit());
        if clave_ok && valor_ok {
            return true;
        }
    }
    false
}

/// No added line of either side was lost: every line one side added is in
/// the result, or superseded by a line with the same template and a greater
/// number (the number rule).
fn conserva(base: &[String], ours: &[String], theirs: &[String], resuelto: &[String]) -> bool {
    let agregadas = |lado: &[String]| -> Vec<String> {
        let mut resto: HashMap<&str, usize> = HashMap::new();
        for l in base {
            *resto.entry(l.as_str()).or_default() += 1;
        }
        let mut salida = Vec::new();
        for l in lado {
            match resto.get_mut(l.as_str()) {
                Some(n) if *n > 0 => *n -= 1,
                _ => salida.push(l.clone()),
            }
        }
        salida
    };
    let disponible = |l: &str| -> bool {
        if resuelto.iter().any(|r| r == l) {
            return true;
        }
        let Some((partes, numeros)) = piezas(l) else {
            return false;
        };
        resuelto
            .iter()
            .any(|r| piezas(r).is_some_and(|(p, n)| p == partes && n >= numeros))
    };
    agregadas(ours).iter().all(|l| disponible(l)) && agregadas(theirs).iter().all(|l| disponible(l))
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::arbol::FalsoGit;
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        PathBuf::from("/tmp/no-existe-rust-42")
    }

    fn vista() -> VistaPr {
        VistaPr {
            dueno: Some("due".to_string()),
            rama: Some("rama-x".to_string()),
            titulo: Some("Haz esto".to_string()),
        }
    }

    #[test]
    fn mensaje_conserva_la_forma_de_github() {
        assert_eq!(
            mensaje_fusion("otro", 7, &vista()),
            "Merge pull request #7 from due/rama-x\n\nHaz esto"
        );
    }

    #[test]
    fn mensaje_sin_dueno_usa_el_alternativo_y_sin_rama_el_numero() {
        assert_eq!(
            mensaje_fusion("alt", 8, &VistaPr::default()),
            "Merge pull request #8 from alt/pr-8"
        );
    }

    #[test]
    fn misma_fusion_corta_con_iguales() {
        let git = FalsoGit::default();
        assert!(misma_fusion(&git, &repo(), "a", "a", None));
    }

    #[test]
    fn misma_fusion_compara_arboles() {
        let git = FalsoGit::default()
            .con("rev-parse refs/remotes/origin/main", Ok("mabcd12"))
            .con(
                "merge-tree --write-tree --no-messages mabcd12 a1",
                Ok("t1111111"),
            )
            .con(
                "merge-tree --write-tree --no-messages mabcd12 b2",
                Ok("t1111111"),
            );
        assert!(misma_fusion(&git, &repo(), "a1", "b2", None));
    }

    #[test]
    fn misma_fusion_distinta_no_hereda() {
        let git = FalsoGit::default()
            .con("rev-parse refs/remotes/origin/main", Ok("mabcd12"))
            .con(
                "merge-tree --write-tree --no-messages mabcd12 a1",
                Ok("t1111111"),
            )
            .con(
                "merge-tree --write-tree --no-messages mabcd12 b2",
                Ok("t2222222"),
            );
        assert!(!misma_fusion(&git, &repo(), "a1", "b2", None));
    }

    #[test]
    fn misma_fusion_sin_main_falla_cerrado() {
        let git = FalsoGit::default().con("rev-parse refs/remotes/origin/main", Err("sin repo"));
        assert!(!misma_fusion(&git, &repo(), "a1", "b2", None));
    }

    #[test]
    fn fusion_sin_conflicto_devuelve_commit() {
        let git = FalsoGit::default()
            .con(
                "merge-tree --write-tree --no-messages m h",
                Ok("c3333333"),
            )
            .con("config user.name", Ok("bot"))
            .con("config user.email", Ok("bot@x"))
            .con(
                "-c user.name=bot -c user.email=bot@x commit-tree c3333333 -p m -p h -m Merge pull request #1 from origin/pr-1",
                Ok("abcd1234567"),
            );
        let sha = fusion(&git, &repo(), "m", "h", 1, &VistaPr::default());
        assert!(matches!(&sha, Ok(s) if s.as_str() == "abcd1234567"));
    }

    #[test]
    fn credenciales_son_las_cuatro_marcas_sin_mayusculas() {
        assert!(es_fallo_credenciales(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
        ));
        assert!(es_fallo_credenciales(
            "fatal: could not read Password for 'https://x': terminal prompts disabled"
        ));
        assert!(es_fallo_credenciales(
            "git@github.com: Permission denied (publickey)."
        ));
        assert!(es_fallo_credenciales(
            "fatal: Authentication failed for 'https://github.com/o/r.git'"
        ));
    }

    #[test]
    fn transitorio_y_vacio_no_son_credenciales() {
        assert!(!es_fallo_credenciales(""));
        assert!(!es_fallo_credenciales(
            "fatal: unable to connect to github.com: Connection reset by peer"
        ));
        assert!(!es_fallo_credenciales("error: 502 Bad Gateway"));
    }

    #[test]
    fn fetch_verde_sigue_verde() {
        let git = FalsoGit::default().con("fetch origin main", Ok("")).con(
            "rev-parse refs/remotes/origin/main",
            Ok("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        );
        let sha = traer_main(&git, &repo());
        assert!(matches!(&sha, Ok(s) if s.as_str() == "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    }

    // ── mechanical resolution ──

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    fn fusionado(base: &[&str], ours: &[&str], theirs: &[&str]) -> String {
        let mut s = String::from("<<<<<<< ours\n");
        for x in ours {
            s.push_str(x);
            s.push('\n');
        }
        s.push_str("||||||| base\n");
        for x in base {
            s.push_str(x);
            s.push('\n');
        }
        s.push_str("=======\n");
        for x in theirs {
            s.push_str(x);
            s.push('\n');
        }
        s.push_str(">>>>>>> theirs\n");
        s
    }

    #[test]
    fn tramos_lee_un_conflicto_y_su_comun() {
        let texto = "a\n<<<<<<< ours\nuno\n||||||| base\ncero\n=======\ndos\n>>>>>>> theirs\nz\n";
        let t = tramos(texto).unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!(
            t[1],
            Tramo::Conflicto {
                base: v(&["cero"]),
                ours: v(&["uno"]),
                theirs: v(&["dos"]),
            }
        );
    }

    #[test]
    fn tramos_incompletos_no_deciden() {
        assert_eq!(tramos("<<<<<<< ours\na\n"), None);
        assert_eq!(tramos("a\n=======\nb\n"), None);
    }

    #[test]
    fn altas_en_el_mismo_punto_unen_las_dos() {
        let (texto, reglas) = resolver_archivo(&fusionado(
            &["pub mod a;"],
            &["pub mod a;", "pub mod b;"],
            &["pub mod a;", "pub mod c;"],
        ))
        .unwrap();
        assert!(texto.contains("pub mod b;"));
        assert!(texto.contains("pub mod c;"));
        assert_eq!(reglas, vec![Regla::AltasEnListas]);
    }

    #[test]
    fn altas_dentro_de_una_lista_use_se_unen() {
        let (texto, reglas) = resolver_archivo(&fusionado(
            &["use x::{a, b};"],
            &["use y::z;", "use x::{a, b};"],
            &["use x::{a, b, c};"],
        ))
        .unwrap();
        assert!(texto.contains("use y::z;"), "{texto}");
        assert!(texto.contains("use x::{a, b, c};"), "{texto}");
        assert_eq!(reglas, vec![Regla::AltasEnListas]);
    }

    #[test]
    fn una_entrada_borrada_de_la_lista_no_se_resuelve() {
        assert_eq!(
            resolver_archivo(&fusionado(
                &["use x::{a, b};"],
                &["use x::{a};"],
                &["use x::{a, b, c};"],
            )),
            None
        );
    }

    #[test]
    fn dos_tests_al_final_del_mismo_archivo_quedan_los_dos() {
        let (texto, reglas) = resolver_archivo(&fusionado(
            &["fn base() {}"],
            &["fn base() {}", "#[test]", "fn uno() {}"],
            &["fn base() {}", "#[test]", "fn dos() {}"],
        ))
        .unwrap();
        assert!(texto.contains("fn uno() {}"));
        assert!(texto.contains("fn dos() {}"));
        assert_eq!(reglas, vec![Regla::AltasEnElMismoPunto]);
    }

    #[test]
    fn logica_editada_distinto_no_se_resuelve() {
        assert_eq!(
            resolver_archivo(&fusionado(
                &["let x = 1;"],
                &["let x = 2;"],
                &["let x = 3;"]
            )),
            None
        );
    }

    #[test]
    fn borrado_contra_edicion_no_se_resuelve() {
        assert_eq!(
            resolver_archivo(&fusionado(&["a", "b"], &["a"], &["a", "B"])),
            None
        );
    }

    #[test]
    fn numero_fijado_toma_el_mayor() {
        let (texto, reglas) = resolver_archivo(&fusionado(
            &["version = \"1.2.3\""],
            &["version = \"1.2.4\""],
            &["version = \"1.2.10\""],
        ))
        .unwrap();
        assert_eq!(texto.trim_end(), "version = \"1.2.10\"");
        assert_eq!(reglas, vec![Regla::NumeroFijadoOCorrelativo]);
    }

    #[test]
    fn mismo_cambio_ya_en_main_toma_main() {
        let (texto, reglas) =
            resolver_archivo(&fusionado(&["a"], &["a", "ya"], &["a", "ya"])).unwrap();
        // identical sides are the same change; main already has it
        assert_eq!(texto.trim_end(), "a\nya");
        assert_eq!(reglas, vec![Regla::AltasEnElMismoPunto]);
        let (texto, reglas) =
            resolver_archivo(&fusionado(&["a"], &["a", "ya", "otra"], &["a", "ya"])).unwrap();
        assert_eq!(texto.trim_end(), "a\nya\notra");
        assert_eq!(reglas, vec![Regla::MismoCambioEnMain]);
    }

    #[test]
    fn cargo_lock_une_los_bloques() {
        let base = "version = 3\n\n[[package]]\nname = \"a\"\nversion = \"1\"\n";
        let ours = "version = 3\n\n[[package]]\nname = \"a\"\nversion = \"1\"\n\n[[package]]\nname = \"b\"\nversion = \"1\"\n";
        let theirs = "version = 3\n\n[[package]]\nname = \"a\"\nversion = \"1\"\n\n[[package]]\nname = \"c\"\nversion = \"1\"\n";
        let (texto, regla) = resolver_generado("Cargo.lock", base, ours, theirs).unwrap();
        assert_eq!(regla, Regla::ArchivoGenerado);
        assert!(texto.contains("name = \"b\""), "{texto}");
        assert!(texto.contains("name = \"c\""), "{texto}");
        assert_eq!(texto.matches("name = \"a\"").count(), 1);
    }

    #[test]
    fn un_menor_suelto_no_pasa() {
        assert!(marca_suelta("a\n<\nb\n"));
        assert!(marca_suelta("<<<<<<< ours\n"));
        assert!(!marca_suelta("let x = a < b;\n"));
    }

    #[test]
    fn conserva_acepta_el_numero_superado_y_rechaza_lo_perdido() {
        let (b, o, t) = (v(&["n = 1"]), v(&["n = 2"]), v(&["n = 3"]));
        assert!(conserva(&b, &o, &t, &v(&["n = 3"])));
        assert!(!conserva(&b, &o, &t, &v(&["n = 2"])));
        assert!(!conserva(
            &v(&["a"]),
            &v(&["a", "x"]),
            &v(&["a"]),
            &v(&["a"])
        ));
    }

    #[test]
    fn union_compartida_con_el_registro() {
        let (b, a, c) = (v(&["a # x"]), v(&["a # x", "b"]), v(&["a # x", "c"]));
        assert_eq!(union_de_elementos(&b, &a, &c), v(&["a # x", "c", "b"]));
    }

    #[test]
    fn fusion_mecanica_resuelve_dos_altas_en_un_repo_real() {
        let (_dir, repo, main, head) = repo_con_dos_altas();
        let m = fusion_mecanica(&crate::arbol::GitCli, &repo, &main, &head)
            .unwrap()
            .unwrap();
        assert_eq!(m.reglas, vec![Regla::AltasEnListas]);
        let texto = relay_core::testkit::git::run(
            &repo,
            &["show", &format!("{}:lib.rs", m.arbol.as_str())],
        );
        assert!(texto.contains("pub mod m;"), "{texto}");
        assert!(texto.contains("pub mod h;"), "{texto}");
    }

    #[test]
    fn la_fusion_mecanica_deja_el_trailer_de_reglas() {
        let (_dir, repo, main, head) = repo_con_dos_altas();
        let (_, commit) = fusion_temporal(
            &crate::arbol::GitCli,
            &repo,
            &main,
            &head,
            7,
            Some("Merge pull request #7 from due/rama"),
        )
        .unwrap();
        let mensaje =
            relay_core::testkit::git::run(&repo, &["log", "-1", "--format=%B", commit.as_str()]);
        assert!(mensaje.contains("Mechanical: list-additions"), "{mensaje}");
    }

    /// A repo whose main and head both add a different `pub mod` after the
    /// same line: `(tempdir, repo, main, head)`.
    fn repo_con_dos_altas() -> (tempfile::TempDir, PathBuf, String, String) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("r");
        let base = relay_core::testkit::git::init(&repo, "lib.rs", "pub mod a;\n").unwrap();
        let main = relay_core::testkit::git::commit_file(
            &repo,
            "lib.rs",
            "pub mod a;\npub mod m;\n",
            "main",
        )
        .unwrap();
        relay_core::testkit::git::run(&repo, &["checkout", "-q", "--detach", &base]);
        let head = relay_core::testkit::git::commit_file(
            &repo,
            "lib.rs",
            "pub mod a;\npub mod h;\n",
            "head",
        )
        .unwrap();
        (dir, repo, main, head)
    }

    #[test]
    fn fusion_mecanica_no_decide_logica_editada_en_un_repo_real() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("r");
        let base = relay_core::testkit::git::init(&repo, "x.rs", "let x = 1;\n").unwrap();
        let main =
            relay_core::testkit::git::commit_file(&repo, "x.rs", "let x = 2;\n", "main").unwrap();
        relay_core::testkit::git::run(&repo, &["checkout", "-q", "--detach", &base]);
        let head =
            relay_core::testkit::git::commit_file(&repo, "x.rs", "let x = 3;\n", "head").unwrap();
        assert_eq!(
            fusion_mecanica(&crate::arbol::GitCli, &repo, &main, &head).unwrap(),
            None
        );
    }
}
