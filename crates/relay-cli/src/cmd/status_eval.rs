//! Native board evaluation: derivation facts and ticket derivation.
//!
//! Rust half of `_derivado_con_motivo` and `_carga_derivar`
//! (`scripts/board/status.py`). The Python side folds into one-line bridges;
//! every file, receipt and git read happens here.
#![forbid(unsafe_code)]

use relay_board::reunir;
use relay_board::status::{self, Entrega, Error as TableroError, Hechos, Lanzamiento};
use relay_config::registro::leer_registro;
use relay_core::entorno::{Entorno, Reloj};
use relay_git::Git;
use relay_rules::trailer;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// A business rejection with the ticket context.
fn reject(texto: impl Into<String>) -> TableroError {
    TableroError::Rechazo(texto.into())
}

/// Commit message kept byte-identical with the Python writers (log parity).
pub const MENSAJE_SINCRONIZAR: &str = "gestion: status.py sincronizar";

/// A row whose written state lags the derivation (`_diferencias`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diferencia {
    /// Board file holding the row.
    pub ruta: PathBuf,
    /// Ticket id.
    pub ticket: String,
    /// Live cells of the row.
    pub celdas: Vec<String>,
    /// Derived state.
    pub derivado: String,
    /// Reason template of the derived state.
    pub motivo: String,
}

/// Gestion dir from a CLI root: an inbox root yields its parent.
#[must_use]
pub fn gestion_de(raiz: &str) -> PathBuf {
    let base = PathBuf::from(raiz);
    if base.file_name().and_then(|n| n.to_str()) == Some("inbox") {
        base.parent().map_or(base.clone(), Path::to_path_buf)
    } else {
        base
    }
}

/// Inbox root of a gestion (`_root`).
#[must_use]
pub fn inbox_de(gestion: &Path) -> PathBuf {
    gestion.join("inbox")
}

/// Current time in the `store.now` shape (`%Y-%m-%d %H:%M %z`, UTC here).
#[must_use]
pub fn ahora_fmt(reloj: &dyn Reloj) -> String {
    let instante = reloj.ahora().as_str().to_string();
    let (fecha, hora) = instante.split_once('T').unwrap_or((&instante, ""));
    format!("{} {} +0000", fecha, hora.get(..5).unwrap_or(hora))
}

/// Date part (`hoy`) of an `ahora_fmt` timestamp.
#[must_use]
pub fn fecha_de(ahora: &str) -> String {
    ahora.get(..10).unwrap_or(ahora).to_string()
}

/// Ancestors of `origin/main` per repo, read once per evaluation
/// (`_Ascendientes`): `None` (no ref, fallen git) falls back to `merge-base`.
pub type Ascendientes = BTreeMap<String, Option<BTreeSet<String>>>;

/// One `rev-list` per repo (`_Ascendientes._leer`): full shas, lowercased.
fn cargar_conjunto(git: &impl Git, repo: &Path) -> Option<BTreeSet<String>> {
    let salida = git.correr(repo, &["rev-list", "origin/main"]).ok()?;
    let conjunto: BTreeSet<String> = salida
        .lines()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| l.len() == 40 && l.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();
    Some(conjunto)
}

/// Membership in a loaded set, resolving abbreviated shas by unique prefix
/// (`_en_main_conjunto`).
fn sha_en_conjunto(sha: &str, conjunto: &BTreeSet<String>) -> bool {
    if !(7..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let sha = sha.to_lowercase();
    if sha.len() < 40 {
        return conjunto.iter().filter(|c| c.starts_with(&sha)).count() == 1;
    }
    conjunto.contains(&sha)
}

/// Whether a sha is an ancestor of `origin/main` (`_sha_en_main`): the loaded
/// set wins, `merge-base` decides alone and covers for a fallen read.
fn sha_en_main(git: &impl Git, repo: &Path, sha: &str, ascendientes: &mut Ascendientes) -> bool {
    if !(7..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let clave = repo.display().to_string();
    if !ascendientes.contains_key(&clave) {
        ascendientes.insert(clave.clone(), cargar_conjunto(git, repo));
    }
    if let Some(Some(conjunto)) = ascendientes.get(&clave) {
        return sha_en_conjunto(sha, conjunto);
    }
    git.correr(repo, &["merge-base", "--is-ancestor", sha, "origin/main"])
        .is_ok()
}

/// Whether the merge already yields the main tree (`_fusion_sin_aporte`).
fn fusion_sin_aporte(git: &impl Git, repo: &Path, sha: &str) -> bool {
    if !(7..=40).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let fusion = match git.correr(repo, &["merge-tree", "--write-tree", "origin/main", sha]) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let arbol = fusion.lines().next().unwrap_or("").trim();
    if arbol.is_empty() {
        return false;
    }
    match git.correr(repo, &["rev-parse", "origin/main^{tree}"]) {
        Ok(main) => main.trim() == arbol,
        Err(_) => false,
    }
}

/// Receipt delivery verdict for `origin/main` (`en_main`, no forge).
pub fn en_main(git: &impl Git, datos: &serde_json::Value, ascendientes: &mut Ascendientes) -> bool {
    if datos.get("status").and_then(|v| v.as_str()) == Some("closed") {
        return true;
    }
    let proyecto = match datos.get("project").and_then(|v| v.as_str()) {
        Some(p) => p,
        None => return false,
    };
    if !Path::new(proyecto).join(".git").exists() {
        return false;
    }
    let repo = Path::new(proyecto);
    let commit = datos.get("commit").and_then(|v| v.as_str()).unwrap_or("");
    let integrado = datos
        .get("integrado")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    sha_en_main(git, repo, commit, ascendientes)
        || sha_en_main(git, repo, integrado, ascendientes)
        || fusion_sin_aporte(git, repo, commit)
}

/// Project repo of a gestion through the registry (`repo_de`).
pub fn repo_de(gestion: &Path, entorno: &dyn Entorno) -> Option<PathBuf> {
    let casa = if let Some(dir) = entorno.var("AGENT_RELAY_DIR") {
        PathBuf::from(dir)
    } else {
        let home = entorno.var("HOME").unwrap_or_default();
        Path::new(&home).join(".agent-relay")
    };
    let registro = leer_registro(&casa.join("proyectos.toml")).ok()?;
    let real = std::fs::canonicalize(gestion).unwrap_or_else(|_| gestion.to_path_buf());
    registro.lista().into_iter().find_map(|e| {
        let gest = std::fs::canonicalize(&e.gestion).unwrap_or_else(|_| PathBuf::from(&e.gestion));
        (gest == real).then(|| PathBuf::from(&e.repo))
    })
}

/// Tickets with a `Cierra:` trailer on `origin/main` (`cierra_trailer`).
pub fn cierres_trailer(git: &impl Git, repo: &Path) -> BTreeSet<String> {
    let log = git
        .correr(
            repo,
            &[
                "log",
                "origin/main",
                "--format=%(trailers:key=Cierra,valueonly)",
            ],
        )
        .unwrap_or_default();
    trailer::tickets_con_cierra(&log)
}

/// Launch entries with a live order for `ticket` (the `vivos` loop, file
/// side): the ticket matches, no delivery exists, the visible state is open.
#[must_use]
pub fn vivos_para(
    lanzamientos: &[serde_json::Value],
    ids_entregas: &BTreeSet<String>,
    recibos: &BTreeMap<String, reunir::Recibo>,
    ticket: &str,
    root: &Path,
) -> bool {
    let procesados = reunir::procesados(root);
    lanzamientos.iter().any(|e| {
        if e.get("ticket").and_then(|v| v.as_str()) != Some(ticket) {
            return false;
        }
        let pid = e.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if ids_entregas.contains(pid) {
            return false;
        }
        let recibo = recibos.get(pid).map(|r| &r.datos);
        let sufijo = reunir::sufijo_cola(root, pid);
        let en_log = true;
        let sid = e.get("session").and_then(|v| v.as_str());
        let estado = reunir::estado_visible(recibo, sufijo.as_deref(), en_log, sid, &procesados);
        if let Some(sit) = e.get("status").and_then(|v| v.as_str()) {
            if reunir::TERMINALES.contains(&sit) {
                return false;
            }
        }
        reunir::abierto(estado)
    })
}

/// Delivery facts of a ticket for the derivator (`_carga_derivar`).
pub fn hechos_para(
    git: &impl Git,
    gestion: &Path,
    root: &Path,
    ticket: &str,
    celda: &str,
    ascendientes: &mut Ascendientes,
) -> Result<Hechos, TableroError> {
    let recibos = reunir::recibos(root);
    let entregas_idx = reunir::entregas_de(&recibos, ticket);
    let ids: BTreeSet<String> = entregas_idx.iter().map(|r| r.id.clone()).collect();
    let lanzamientos = reunir::lanzamientos(root);
    let hay_vivos = vivos_para(&lanzamientos, &ids, &recibos, ticket, root);
    let lanz: Vec<Lanzamiento> = lanzamientos
        .iter()
        .filter_map(|e| {
            let t = e.get("ticket")?.as_str()?.to_string();
            let ts = e
                .get("ts")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            Some(Lanzamiento { ticket: t, ts })
        })
        .collect();
    let entregas: Vec<Entrega> = entregas_idx
        .iter()
        .map(|r| {
            let revision = r.datos.get("revision");
            let (veredicto, rev_commit) = match revision {
                Some(datos) if datos.is_object() => (
                    datos
                        .get("veredicto")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    datos
                        .get("commit")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                ),
                _ => (None, None),
            };
            Entrega {
                en_main: en_main(git, &r.datos, ascendientes),
                tiene_pr: r.datos.get("pr").is_some(),
                revision_veredicto: veredicto,
                revision_commit: rev_commit,
                commit: r
                    .datos
                    .get("commit")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
            }
        })
        .collect();
    let n_declaradas = reunir::partes(gestion, ticket).len();
    Ok(Hechos {
        celda: celda.to_string(),
        entregas,
        hay_vivos,
        lanzamientos: lanz,
        n_declaradas,
        trailer_cerrado: None,
        pr_cerrado: None,
        pr_motivo: None,
    })
}

/// Full ticket derivation, closing `falta_cierre` with the trailer log.
///
/// `forja` is the caller-gathered merged-PR reason (`cierre_pr.razon`, e.g.
/// `PR mergeada #42`); `None` means the forge was not consulted, so
/// `pr_cerrado` stays false exactly like the forge-less batch path. The
/// Python sweep bridge gathers it (test double or installed port) and the
/// row decision stays in `status::derivar`.
#[allow(clippy::too_many_arguments)]
pub fn derivar_ticket(
    git: &impl Git,
    gestion: &Path,
    root: &Path,
    ticket: &str,
    celda: &str,
    entorno: &dyn Entorno,
    ascendientes: &mut Ascendientes,
    forja: Option<&str>,
) -> Result<(String, String), TableroError> {
    let mut hechos = hechos_para(git, gestion, root, ticket, celda, ascendientes)?;
    if let Some(motivo) = forja {
        hechos.pr_cerrado = Some(true);
        hechos.pr_motivo = Some(motivo.to_string());
    }
    let mut derivado = status::derivar(ticket, &hechos);
    if derivado.falta_cierre {
        let trailer_cerrado = repo_de(gestion, entorno)
            .is_some_and(|repo| cierres_trailer(git, &repo).contains(ticket));
        hechos.trailer_cerrado = Some(trailer_cerrado);
        if forja.is_none() {
            hechos.pr_cerrado = Some(false);
        }
        derivado = status::derivar(ticket, &hechos);
    }
    match (derivado.derivado, derivado.motivo) {
        (Some(d), Some(m)) => Ok((d, m)),
        _ => Err(reject(format!(
            "{ticket}: sin derivación para la celda «{celda}»"
        ))),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::cell::Cell;

    /// Counting double: one scripted `rev-list` answer; all else fails
    /// closed, like a fallen repo (`_leer` → `None` → `merge-base` fails).
    struct Cuenta {
        llamadas: Cell<usize>,
        conjunto: String,
    }

    impl Git for Cuenta {
        fn correr(&self, _repo: &Path, args: &[&str]) -> Result<String, relay_git::Error> {
            if args == ["rev-list", "origin/main"] {
                self.llamadas.set(self.llamadas.get() + 1);
                return Ok(self.conjunto.clone());
            }
            Err(relay_git::Error::Git {
                args: args.join(" "),
                detalle: "sin respuesta del doble".to_string(),
            })
        }
    }

    #[test]
    fn una_lectura_por_repo_y_por_evaluacion() {
        // Replacement: test_en_main_una_lectura.py (las 4: 20 filas un
        // proceso, migrar una lectura, mismo veredicto que merge-base,
        // una lectura por repo y por evaluación).
        let shas: Vec<String> = (1..=20u32)
            .map(|i| format!("{:08x}{}", i, "d".repeat(32)))
            .collect();
        let git = Cuenta {
            llamadas: Cell::new(0),
            conjunto: shas.join("\n") + "\n",
        };
        let repo = Path::new("/tmp/repo-falso");
        let mut asc = Ascendientes::new();
        for sha in &shas {
            assert!(sha_en_main(&git, repo, sha, &mut asc), "{sha}");
        }
        assert_eq!(
            git.llamadas.get(),
            1,
            "20 filas del mismo repo: un rev-list"
        );
        // Abreviado único resuelve igual; fuera de main no.
        assert!(sha_en_main(&git, repo, &shas[0][..12], &mut asc));
        assert!(!sha_en_main(&git, repo, &"f".repeat(40), &mut asc));
        assert_eq!(
            git.llamadas.get(),
            1,
            "sin relectura dentro de la evaluación"
        );
        // Otro repo: otra lectura; otra evaluación: otra lectura.
        let otro = Path::new("/tmp/otro-falso");
        assert!(sha_en_main(&git, repo, &shas[1], &mut asc));
        assert!(sha_en_main(&git, otro, &shas[1], &mut asc));
        assert_eq!(git.llamadas.get(), 2, "una lectura por repo");
        let mut asc2 = Ascendientes::new();
        assert!(sha_en_main(&git, repo, &shas[2], &mut asc2));
        assert_eq!(git.llamadas.get(), 3, "una lectura por evaluación");
    }
}
