#![forbid(unsafe_code)]
//! Merge row by anticipated fusion (R1-R3 of `merge_row.py`).
//!
//! Invariant: every commit of `origin/main` entered on a tree over which
//! the full suite passed before the commit landed. One lock per project,
//! one fusion point, pushes in order.

use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::arbol::{arbol_fusion, primera_linea, Git};
use crate::Error;
use relay_core::ids::Sha;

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
    // The only call point of `_fusion_temporal` runs `merge-tree` first:
    // cheap pre-read before any commit object exists.
    match arbol_fusion(git, repo, main, head) {
        Err(Error::Conflicto { .. }) => {
            let dueno = vista.dueno.as_deref().unwrap_or("");
            let rama = vista.rama.as_deref().unwrap_or("");
            return Err(Error::Conflicto {
                main: format!(
                    "el PR #{number} atrasa origin/main con conflictos de texto: no se toco main ni la rama. \
                     Si el pedido no esta en linea, reubicalo con `dev_worktree.py reubicar`; si esta en \
                     linea, ponla al dia con `dev_worktree.py linea sincronizar`; despues vuelve a \
                     registrar el PR y repite; no se mergeo"
                ),
                head: format!("{dueno}/{rama}/{head}"),
            });
        }
        Err(e) => return Err(e),
        Ok(_) => {}
    }
    let dueno = vista
        .dueno
        .clone()
        .unwrap_or_else(|| dueno_de_origen(git, repo));
    let mensaje = mensaje_fusion(&dueno, number, vista);
    fusion_temporal(git, repo, main, head, number, Some(&mensaje)).map(|(_, f)| f)
}

/// `(tree, commit)` of the `head` over `main` fusion, index-free.
pub fn fusion_temporal<G: Git + ?Sized>(
    git: &G,
    repo: &Path,
    main: &str,
    head: &str,
    number: u64,
    mensaje: Option<&str>,
) -> Result<(relay_core::ids::ArbolId, Sha), Error> {
    let arbol = arbol_fusion(git, repo, main, head)?;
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

/// Poll reading of a PR state: `MERGED` closes the row, anything else waits.
///
/// Pure over the states the forge already returned (the sleep stays out).
#[must_use]
pub fn confirmar_estado(estados: &[Option<&str>]) -> bool {
    estados.contains(&Some("MERGED"))
}

/// Forge reads before a pushed merge counts: like `merge_row.CONFIRMACIONES`.
pub const CONFIRM_READS: u32 = 6;
/// Wait between confirmation reads: like `merge_row.ESPERA_CONFIRMACION_S`.
pub const CONFIRM_WAIT_SECS: f64 = 2.0;

/// The wait between confirmation reads: [`CONFIRM_WAIT_SECS`], except under
/// the test suite, where the forge is a local fake that never lags, so the
/// reads still all happen but 10 s of sleeping per refused confirmation do
/// not (TESTS-LENTOS).
fn confirm_wait() -> std::time::Duration {
    if relay_core::entorno::en_suite() {
        std::time::Duration::from_millis(20)
    } else {
        std::time::Duration::from_secs_f64(CONFIRM_WAIT_SECS)
    }
}

/// `(state, merge_commit)` of one `gh pr view --json state,mergeCommit`
/// body: `mergeCommit` is null or carries the merge `oid`. `None` when the
/// body does not parse.
fn pr_state(body: &str) -> Option<(String, Option<String>)> {
    let view: serde_json::Value = serde_json::from_str(body).ok()?;
    let state = view.get("state")?.as_str()?.to_string();
    let merge = match view.get("mergeCommit") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(oid)) => Some(oid.clone()),
        Some(obj) => obj.get("oid")?.as_str().map(str::to_string),
    };
    Some((state, merge))
}

/// One view in Python `json.dumps` shape (`{"state": ..., "mergeCommit": ...}`),
/// so the failure text matches `merge_row.confirmar` byte for byte.
fn view_text(state: &str, merge: &Option<String>) -> String {
    let quote = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"?\"".to_string());
    let merge = merge.as_deref().map_or("null".to_string(), quote);
    format!("{{\"state\": {}, \"mergeCommit\": {merge}}}", quote(state))
}

/// GitHub-side proof the push landed: poll `pr view` until the PR reads
/// `MERGED`, like `merge_row.confirmar`. Anything else after every read —
/// including an unreadable forge — fails with its exact text (exit 2 in the
/// caller); the last view seen rides along, starting from `{}`.
pub fn confirm_merged(
    gh: &impl relay_core::GitHub,
    repo: &Path,
    number: u64,
) -> Result<(), String> {
    let repo = repo.to_str().unwrap_or_default();
    let mut seen = "{}".to_string();
    for i in 0..CONFIRM_READS {
        if let Some((state, merge)) = gh.pr_view(repo, number).ok().and_then(|b| pr_state(&b)) {
            seen = view_text(&state, &merge);
            if state == "MERGED" {
                return Ok(());
            }
        }
        if i + 1 < CONFIRM_READS {
            std::thread::sleep(confirm_wait());
        }
    }
    Err(format!(
        "main avanzó con la fusión de la PR #{number} pero GitHub no la marcó mergeada: {seen}; cuando GitHub la marque, `mergear` retoma el cierre"
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::arbol::FalsoGit;
    use relay_core::testkit::github::FalsoGitHub;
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
    fn confirmar_solo_merged_cierra() {
        assert!(confirmar_estado(&[Some("OPEN"), Some("MERGED")]));
        assert!(!confirmar_estado(&[Some("OPEN"), None]));
        assert!(!confirmar_estado(&[]));
    }

    #[test]
    fn confirm_merged_passes_on_a_merged_view() {
        let gh = FalsoGitHub::default().con(
            "pr view 7",
            Ok(r#"{"state":"MERGED","mergeCommit":{"oid":"f00f00"}}"#),
        );
        assert!(confirm_merged(&gh, &repo(), 7).is_ok());
    }

    #[test]
    fn confirm_view_parses_null_and_string_merges() {
        assert_eq!(
            pr_state(r#"{"state":"OPEN","mergeCommit":null}"#),
            Some(("OPEN".to_string(), None))
        );
        assert_eq!(
            pr_state(r#"{"state":"MERGED","mergeCommit":{"oid":"ab"}}"#),
            Some(("MERGED".to_string(), Some("ab".to_string())))
        );
        assert!(pr_state("no json").is_none());
    }

    #[test]
    fn confirm_view_matches_the_python_shape() {
        assert_eq!(
            view_text("OPEN", &None),
            "{\"state\": \"OPEN\", \"mergeCommit\": null}"
        );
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
}
