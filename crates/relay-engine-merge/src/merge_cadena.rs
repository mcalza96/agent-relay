//! The merge chain of one PR (port of `worktree/cadena.py`): build F of the
//! head over the base, gate F, push F under the project's merge lock. A red F
//! is never pushed; a moved main or a red row ahead rebuilds F on the new base.
//! COLA-UNA-PUERTA: when only main moved (outside the queue) under an F that
//! passed the full suite, the rebuilt F runs the declared selection since that
//! green base instead of the whole suite again.
//! SUITE-UNA-VEZ: when the rebuilt F lands on the same tree that already
//! passed, its verdict is reused and no suite runs at all; a different tree
//! gates as before.
//! The gate, the forge head and the queue turn are injected (`Mundo`).

use relay_git::arbol::Git;
use relay_git::fusion::{empujar, fusion, traer_main, VistaPr};
use relay_git::Error;
use serde_json::Value;
use std::path::Path;

/// What one gate over F said.
#[derive(Debug, PartialEq, Eq)]
pub enum Puerta {
    Verde,
    /// Red, attributed to this PR: first line of the detail.
    Rojo(String),
    /// No verdict, by infrastructure (timeout, no results, git, the event
    /// store): F is not pushed and the PR is not returned.
    Tope(String),
}

/// How the chain ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Fin {
    Empujado(String),
    Rojo(String),
    /// The gate gave no verdict: infrastructure, the row is retried.
    Tope(String),
    /// Text conflict with main: back to the PM, no gate ran.
    Conflicto(String),
}

/// Why a chain stopped without pushing, typed for the caller: the queue
/// row translation matches on the variant, never on substrings of the
/// detail. The detail keeps the exact text the chain always produced.
#[derive(Debug, PartialEq, Eq)]
pub enum ChainError {
    /// The row was superseded during the gate (the forge head changed)
    /// or withdrawn before the push (the merge veto): the row is
    /// replaced, not judged.
    Replaced(String),
    /// Fetching main failed inside the chain: infrastructure, retried
    /// by the queue with backoff (credentials are named by
    /// `cola_puertas::fetch_outcome`).
    Fetch(String),
    /// Anything else that failed around the gate (git, the push, the merge
    /// lock): infrastructure, never this PR's red.
    Other(String),
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let detail = match self {
            ChainError::Replaced(d) | ChainError::Fetch(d) | ChainError::Other(d) => d,
        };
        write!(f, "{detail}")
    }
}

impl std::error::Error for ChainError {}

/// Classify a `relay-git` failure, which arrives stringified: a fetch
/// failure is recognized textually here -- the one place the chain
/// turns git errors into its own -- until `relay-git` types them.
fn chain_error(detail: String) -> ChainError {
    let fetch = (detail.contains("fetch") && relay_git::fusion::es_fallo_credenciales(&detail))
        || detail.contains("fetch origin");
    if fetch {
        ChainError::Fetch(detail)
    } else {
        ChainError::Other(detail)
    }
}

/// The world of a chain: gate, forge head, merge veto, queue turn
/// and F publication.
pub trait Mundo {
    /// Gate F over `base`; `desde` names a base whose F of this same head
    /// already passed the full suite and that `base` contains.
    fn puerta(&self, fusion: &str, base: &str, desde: Option<&str>) -> Puerta;
    fn head_actual(&self) -> Option<String>;
    /// The merge veto over the state of the row's orders
    /// (`merge_veto::veto_merge`): `Some` with the
    /// `fila <id> retirada: …` reason withdraws the row without merging.
    /// It is read before spending a gate and again just before the push,
    /// so a return recorded before the turn never runs the suite and one
    /// arriving during the gate still stops the push. A read failure must
    /// surface as `Some`: fail closed. `None` merges.
    fn veto(&self) -> Option<String>;
    /// The base to rebuild on when the row ahead went red; `None` to push.
    fn turno(&self, base: &str) -> Option<String>;
    /// Write these fields into the queue row of the chain, if any.
    fn publicar(&self, campos: Value);
}

/// One PR of the chain.
pub struct Paso<'a> {
    pub project: &'a Path,
    pub gestion: &'a Path,
    pub numero: u64,
    pub head: &'a str,
    pub vista: &'a VistaPr,
}

/// `<gestion>/.sesiones/merge.lock`: one push at a time per project.
pub fn candado(gestion: &Path) -> Result<std::fs::File, String> {
    let dir = gestion.join(".sesiones");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    relay_core::fs::lock_path(&dir.join("merge.lock")).map_err(|e| e.to_string())
}

/// Run the chain from `base` until F is pushed or attributed red.
pub fn fusionar(
    git: &impl Git,
    p: &Paso,
    mut base: String,
    m: &dyn Mundo,
) -> Result<Fin, ChainError> {
    let n = p.numero;
    // The first base whose F passed the full suite, while main only moved on.
    let mut verde: Option<String> = None;
    // SUITE-UNA-VEZ: the tree of the F that already passed in this chain. A
    // rebuilt F on the same tree reuses its verdict: the suite does not run
    // again. A different tree gates as before.
    let mut arbol_verde: Option<String> = None;
    loop {
        // The same veto as before the push, asked before any work: a row
        // whose order was returned while queued withdraws here, without
        // building F or spending a gate on it.
        if let Some(detalle) = m.veto() {
            return Err(ChainError::Replaced(detalle));
        }
        let f = match fusion(git, p.project, &base, p.head, n, p.vista) {
            // COLA-SIN-RECHAZO-POR-SOLAPE: a clash with the F ahead retries on main.
            Err(conflicto @ Error::Conflicto { .. }) => {
                let main =
                    traer_main(git, p.project).map_err(|_| chain_error(conflicto.to_string()))?;
                if main.as_str() == base {
                    return Ok(Fin::Conflicto(conflicto.to_string()));
                }
                base = main.as_str().to_string();
                fusion(git, p.project, &base, p.head, n, p.vista)
            }
            otro => otro,
        };
        let f = match f {
            Err(c @ Error::Conflicto { .. }) => return Ok(Fin::Conflicto(c.to_string())),
            f => f
                .map_err(|e| chain_error(e.to_string()))?
                .as_str()
                .to_string(),
        };
        m.publicar(serde_json::json!({"fusion": f}));
        let desde = verde
            .as_deref()
            .filter(|v| contiene(git, p.project, &base, v));
        // One suite per tree: the rebuilt F proves nothing new when its tree
        // is the one that already passed. The freshness checks below (head,
        // veto, turn) still run; only the gate is reused.
        let mismo_arbol = arbol_verde
            .as_deref()
            .is_some_and(|t| arbol_de(git, p.project, &f).as_deref() == Some(t));
        // A head already replaced on the forge never gets a gate: it could
        // only end refused below, after a whole suite.
        if !mismo_arbol {
            if let Some(e) = head_cambiado(m, p.head, n) {
                return Err(e);
            }
            match m.puerta(&f, &base, desde) {
                Puerta::Verde => {
                    verde.get_or_insert_with(|| base.clone());
                    arbol_verde = arbol_de(git, p.project, &f);
                }
                Puerta::Rojo(detalle) => return Ok(Fin::Rojo(detalle)),
                Puerta::Tope(detalle) => return Ok(Fin::Tope(detalle)),
            }
        }
        if let Some(e) = head_cambiado(m, p.head, n) {
            return Err(e);
        }
        if let Some(detalle) = m.veto() {
            // The veto message (`fila <id> retirada: ...`) is produced by
            // `merge_veto` inside the engine: typed here at its source.
            return Err(ChainError::Replaced(detalle));
        }
        if let Some(nueva) = m.turno(&base).filter(|b| *b != base) {
            base = nueva;
            continue;
        }
        let _candado = candado(p.gestion).map_err(ChainError::Other)?;
        match empujar(git, p.project, &f, &base) {
            Ok(()) => {
                m.publicar(serde_json::json!({"fusion": f, "empujado": f}));
                return Ok(Fin::Empujado(f));
            }
            Err(Error::MainAvanzo { .. }) => {
                let nuevo = traer_main(git, p.project).map_err(|e| chain_error(e.to_string()))?;
                if nuevo.as_str() == base {
                    return Err(ChainError::Other(
                        "main no avanzó tras el rechazo del push; no se mergeó".into(),
                    ));
                }
                base = nuevo.as_str().to_string();
            }
            Err(e) => return Err(chain_error(e.to_string())),
        }
    }
}

/// The refusal when the forge head is no longer the row's head.
fn head_cambiado(m: &dyn Mundo, head: &str, n: u64) -> Option<ChainError> {
    m.head_actual().filter(|h| h != head).map(|_| {
        ChainError::Replaced(format!(
            "el head del PR #{n} cambió durante el gate; repite registrar-pr; no se mergeó"
        ))
    })
}

/// Whether `base` contains `verde` (main moved forward, never rewritten).
fn contiene(git: &dyn Git, project: &Path, base: &str, verde: &str) -> bool {
    relay_git::ancestro(git, project, verde, base).unwrap_or(false)
}

/// Tree of `rev`, or `None` when git cannot tell (fail-closed: the gate runs).
fn arbol_de(git: &dyn Git, project: &Path, rev: &str) -> Option<String> {
    git.correr(project, &["rev-parse", &format!("{rev}^{{tree}}")])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The gate of a merge F, shared by the queue and `dev_worktree mergear`:
/// the selection since `desde`, else the selection over F, else the full
/// suite, where a red the base already has is inherited and lets F pass.
/// What the result means is [`relay_gate::delivery::Verdict`]'s, the same
/// reading the delivery lane uses.
pub fn puerta_completa(g: &PuertaMerge, fusion: &str, base: &str, desde: Option<&str>) -> Puerta {
    use relay_gate::delivery::{full, FullRequest, Verdict};
    let req = FullRequest {
        project: g.project.to_path_buf(),
        gestion: g.gestion.to_path_buf(),
        head: fusion.to_string(),
        ticket: g.ticket.clone(),
        pr: Some(g.numero),
        gate_base: Some(base.to_string()),
        class: "mejora".to_string(),
        wait_s: g.espera_s,
        stage: Some("mergear".to_string()),
        seleccion_desde: desde.map(str::to_string),
        candados_ok: g.candados_ok.clone(),
        lote: g.lote.clone(),
        ..FullRequest::default()
    };
    let primera = |d: &str| relay_core::texto::primera_linea(d, "rojo");
    let cli = relay_git::arbol::GitCli;
    let (outcome, row) = match full(&req, &cli, g.tool) {
        Ok(report) => (Ok(report.outcome), report.row),
        Err(e) => (Err(e), serde_json::Map::new()),
    };
    match Verdict::of(outcome) {
        Verdict::Green => {
            // A green F ends an inherited-red commitment only with this
            // run's own JUnit proof (the test run and passed, or gone from
            // a complete suite): a green selection that never ran the
            // test proves nothing about it.
            let detalle = detalle_junit(&row);
            let completa = suite_completa(&row, &detalle);
            sync_inherited_reds(g, base, &[], &[], &detalle, completa, true);
            Puerta::Verde
        }
        Verdict::Red { failures, detail } => {
            let detalle = detalle_junit(&row);
            let completa = suite_completa(&row, &detalle);
            // A red is inherited only from a base main already holds. A
            // base that is the fusion of a row ahead (anticipated queue)
            // has no verdict yet: its red is not main's, and pushing this F
            // would carry that unverified fusion into main (12-16: #1886
            // entered red as the base of #1887; main stayed red 6.5 h).
            // The row waits for the one ahead instead of being judged red.
            if !base_en_main(&cli, g.project, base) {
                return Puerta::Tope(format!(
                    "rojo sobre la fusión de adelante {base:.12} aún sin veredicto: \
                     se reintenta tras ella ({})",
                    primera(&detail)
                ));
            }
            // GATE-DISCO-AISLADO: this chain runs from both the queue and
            // `dev_worktree mergear` (shared with tests), so the disk guard
            // is the entry's (launcher/queue admission and the gate CLI);
            // the inner base run takes the injectable default.
            let pedido = relay_gate::heredado::pedido(
                g.project,
                g.gestion,
                g.tool,
                base,
                &failures,
                relay_gate::tree::Disco::default(),
            );
            let en_base = pedido
                .ok()
                .and_then(|p| relay_gate::heredado::fallan_en_base(&p, &cli));
            match relay_gate::heredado::heredados(&failures, en_base.as_ref()) {
                Some(t) => {
                    eprintln!(
                        "aviso: rojo heredado de la base {base:.12}, la F pasa: {}",
                        t.join(", ")
                    );
                    // The F passes either way; only the inherited reds
                    // outside `fallos_conocidos` owe a commitment, and the
                    // ones still red keep theirs open.
                    let conocidos = crate::rojo_heredado::known_failures(g.project);
                    let (_en_lista, fuera) = crate::rojo_heredado::split_inherited(&t, &conocidos);
                    // This F passes, so its JUnit is proof for the tests it
                    // ran (passed there, or gone from a complete suite);
                    // the still-red inherited tests stay open by not
                    // meeting either proof.
                    sync_inherited_reds(g, base, &fuera, &failures, &detalle, completa, true);
                    Puerta::Verde
                }
                None => {
                    // A rejected F never reaches main: sync with
                    // puerta_verde=false so nothing closes here (a red
                    // phase that ran no test leaves no JUnit proof either).
                    sync_inherited_reds(g, base, &[], &failures, &detalle, completa, false);
                    Puerta::Rojo(primera(&detail))
                }
            }
        }
        Verdict::Refused(detail) => Puerta::Rojo(primera(&detail)),
        Verdict::Interrupted(detail) | Verdict::Error(detail) => Puerta::Tope(primera(&detail)),
    }
}

/// Per-test detail of this run's JUnit, as the gate recorded it on the
/// book row (`pruebas`, built by `relay_gate::junit::read_details` over
/// the run's own worktree): reused as-is, never re-read here. A run
/// without per-test data (a cache verdict, a phase that ran no test)
/// yields no detail, and with it no proof to close anything.
fn detalle_junit(row: &serde_json::Map<String, Value>) -> Vec<relay_gate::junit::TestDetail> {
    row.get("pruebas")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// Whether this run was the complete suite with JUnit detail to show for
/// it (the row's `modo`): only then does a test missing from the detail
/// prove it no longer exists.
fn suite_completa(
    row: &serde_json::Map<String, Value>,
    detalle: &[relay_gate::junit::TestDetail],
) -> bool {
    row.get("modo").and_then(Value::as_str) == Some("completa") && !detalle.is_empty()
}

/// Reconcile the project's inherited-red commitments with this verdict, in
/// the store of `gestion`. Best-effort by design: it never changes the
/// door's verdict, so a store failure only leaves a log notice.
fn sync_inherited_reds(
    g: &PuertaMerge,
    base: &str,
    fuera: &[String],
    rojos: &[String],
    detalle: &[relay_gate::junit::TestDetail],
    completa: bool,
    verde: bool,
) {
    let proyecto = g.project.file_name().map_or_else(
        || g.project.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    let cfg = relay_config::proyecto::leer(g.project)
        .unwrap_or_else(|_| relay_config::ProyectoConfig::vacia());
    let holder = relay_config::po_de(&cfg);
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let cuando = relay_core::fmt_cuando(epoch);
    match relay_log::conectar(&relay_log::ruta_db(&g.gestion.join("inbox"))) {
        Ok(db) => {
            if let Err(e) = crate::rojo_heredado::sync(
                &db,
                &crate::rojo_heredado::SyncRequest {
                    project: &proyecto,
                    holder: &holder,
                    base,
                    pr: g.numero,
                    inherited_outside: fuera,
                    reds_now: rojos,
                    detalle,
                    suite_completa: completa,
                    puerta_verde: verde,
                    when: &cuando,
                },
            ) {
                eprintln!("aviso: compromiso de rojo heredado no actualizado: {e}");
            }
        }
        Err(e) => eprintln!("aviso: compromiso de rojo heredado no actualizado: {e}"),
    }
}

/// Whether `base` is already in main: only such a base can lend its reds to
/// a fusion. The main already fetched answers first (main is never
/// rewritten), so a network failure does not leave a real red without a
/// verdict; otherwise main is fetched now. A git failure answers `false`
/// (fail closed: no red passes as inherited).
fn base_en_main(git: &impl Git, project: &Path, base: &str) -> bool {
    if relay_git::ancestro(git, project, base, relay_git::fusion::REF).unwrap_or(false) {
        return true;
    }
    traer_main(git, project)
        .ok()
        .and_then(|main| relay_git::ancestro(git, project, base, main.as_str()).ok())
        .unwrap_or(false)
}

/// Who a merge gate runs for.
pub struct PuertaMerge<'a> {
    pub project: &'a Path,
    pub gestion: &'a Path,
    pub tool: &'a Path,
    pub numero: u64,
    pub ticket: Option<String>,
    /// The `candados-ok` seal over this head, when enqueued/authorized
    /// with one: a merge changing gate keys against main needs it.
    pub candados_ok: Option<String>,
    /// The batch F belongs to; `None` for a single merge.
    pub lote: Option<relay_gate::delivery::Lote>,
    /// Queue wait in seconds the book row carries (0.0 outside the queue).
    pub espera_s: f64,
}

/// What the row ahead says to a chain built on `base` (`turno_fila`).
#[derive(Debug, PartialEq, Eq)]
pub enum Turno {
    Empujar,
    /// Rebuild on this base; `None` is main.
    Rearmar(Option<String>),
    /// The row ahead still runs.
    Esperar,
}

/// The decision from the merge rows of the queue, in order.
#[must_use]
pub fn turno(filas: &[Value], id: &str, base: &str) -> Turno {
    let idx = filas.iter().position(|f| f["id"] == id).unwrap_or(0);
    let Some(anterior) = idx.checked_sub(1).map(|i| &filas[i]) else {
        return Turno::Empujar;
    };
    let texto = |k: &str| anterior[k].as_str().map(str::to_string);
    if texto("empujado").as_deref() == Some(base) {
        Turno::Empujar
    } else if anterior["estado"] != "corriendo" {
        // TURNO-FILA-TERMINADA: rebuild only when our chain sits on its F.
        if texto("fusion").as_deref() == Some(base) {
            Turno::Rearmar(texto("base"))
        } else {
            Turno::Empujar
        }
    } else {
        Turno::Esperar
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn the_row_ahead_decides_push_rebuild_or_wait() {
        let mia = json!({"id": "G-2"});
        let fila = |v: Value| vec![v, mia.clone()];
        assert_eq!(
            turno(std::slice::from_ref(&mia), "G-2", "F1"),
            Turno::Empujar
        );
        let empujada = json!({"id": "G-1", "estado": "corriendo", "empujado": "F1"});
        assert_eq!(turno(&fila(empujada), "G-2", "F1"), Turno::Empujar);
        let corre = json!({"id": "G-1", "estado": "corriendo", "fusion": "F1"});
        assert_eq!(turno(&fila(corre), "G-2", "F1"), Turno::Esperar);
        let roja = json!({"id": "G-1", "estado": "rojo", "fusion": "F1", "base": "M0"});
        assert_eq!(
            turno(&fila(roja.clone()), "G-2", "F1"),
            Turno::Rearmar(Some("M0".into()))
        );
        assert_eq!(turno(&fila(roja.clone()), "G-2", "M5"), Turno::Empujar);
    }

    #[test]
    fn sync_inherited_reds_writes_the_commitment_to_the_inbox_store() {
        const BASE: &str = "0123456789abcdef0123456789abcdef01234567";
        const TEST: &str = "scripts.tests.test_x.TestC > test_m";
        let tmp = tempfile::tempdir().unwrap();
        let gestion = tmp.path().join("gestion");
        let project = tmp.path().join("costos");
        std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
        std::fs::write(
            project.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"claude\"\n",
        )
        .unwrap();
        let g = PuertaMerge {
            project: &project,
            gestion: &gestion,
            tool: Path::new("relay"),
            numero: 538,
            ticket: None,
            candados_ok: None,
            lote: None,
            espera_s: 0.0,
        };
        sync_inherited_reds(&g, BASE, &[TEST.into()], &[TEST.into()], &[], false, true);
        // `ruta_db` takes the inbox root: the commitment must land in
        // <gestion>/inbox/.relay/eventos.db, the store the rest of the
        // motor reads, never in <gestion>/.relay/eventos.db.
        let inbox_db = relay_log::ruta_db(&gestion.join("inbox"));
        assert!(
            inbox_db.is_file(),
            "commitment store under the inbox: {}",
            inbox_db.display()
        );
        assert!(
            !relay_log::ruta_db(&gestion).exists(),
            "no commitment store at the gestion root"
        );
        let db = relay_log::conectar(&inbox_db).unwrap();
        let objeto = crate::rojo_heredado::red_object("costos", TEST);
        let filas = relay_log::compromiso::abiertas_objeto(&db, &objeto).unwrap();
        assert_eq!(filas.len(), 1, "one commitment for the inherited red");
        assert_eq!(filas[0].para, "claude", "owed by the PO mailbox");
    }
}
