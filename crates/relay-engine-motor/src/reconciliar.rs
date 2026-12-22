//! RUST-65 B: the motor closes every open receipt that already reached main.
//!
//! Port of the deleted `worktree/engine_reconcile.py`. It is the only path
//! that closes a request merged outside `mergear` (a web `/merge`, an away
//! merge): `mergear` closes its own. Each tick reads the open receipts of a
//! gestion and decides, per receipt, one effect:
//!
//! - its PR was closed without merge: discard it, or repoint the receipt to
//!   an open PR with the same head (the relay);
//! - its PR head, line integration or delivered commit is an ancestor of
//!   `origin/main` and no merge of it is alive in the gate queue (that
//!   merge is `mergear`'s, which closes its own): close the request.
//!
//! A `mergeado` receipt is a close cut after the merge: it takes that same
//! close, is never discarded, and without its commit in main it stays open
//! with one notice.
//!
//! The decision is pure over a [`Vista`]; the effects run through an
//! [`Ejecutor`]. Production closes and discards with the same CLI a PO
//! would use (`relay dev_worktree cerrar|descartar`), so no close logic is
//! duplicated here, and the relay projection goes through `relay-log`.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet}; // R2+main: cache por pasada (BTreeMap, #1544) y origen unico (HashSet)
use std::path::{Path, PathBuf};

use relay_core::GitHub;
use relay_git::{Git, GitCli};
use serde_json::{json, Value};

use relay_core::json::texto_lleno;
use relay_engine_servicio::forja_memo::{ForjaMemo, ListadoForja};
use relay_engine_servicio::legacy_pass::{ChildOutcome, ChildRunner};

/// The only main ref that is read (the background fetch keeps it fresh).
pub const MAIN: &str = "refs/remotes/origin/main";

/// Receipt keys that may point at the integrated head, in order.
pub const CANDIDATOS: [&str; 2] = ["pr_head", "commit"];

/// [`CANDIDATOS`] plus the launch `base`: a `sin_diff` delivery
/// (CAUSAS-Y-DESCARTE) has no PR and its empty commit is on no branch of
/// main, but its base is in main, and that SHA is the `--integrado` its
/// close carries.
const CANDIDATOS_SIN_DIFF: [&str; 3] = ["pr_head", "commit", "base"];

/// Seconds a `relay dev_worktree` child may run.
pub const TOPE_HIJO_S: u64 = 300;

/// What the motor does with one receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Efecto {
    /// Close the request: its head is in main.
    Cerrar { id: String, sha: String },
    /// Its PR was closed without merge and nothing relays it.
    Descartar { id: String, pr: u64 },
    /// Its ticket is closed and the request carries no work (C5).
    Superseder { id: String, motivo: String },
    /// Its PR was closed without merge; an open PR carries the same head.
    Relevar { id: String, pr: u64, nuevo: u64 },
    /// A delivered rework retires its predecessor: the old request is
    /// discarded through the PMs' own path so the next `Registrar` pass
    /// registers the rework without waiting on a PM.
    Reemplazar {
        viejo: String,
        nuevo: String,
        /// The closed cause the rework was relaunched with (RELANZAR-MOTIVO):
        /// `descartar` takes no other.
        causa: String,
    },
}

/// Evidence the decision reads; the test double answers from tables.
pub trait Vista {
    /// Canonical SHA of `valor` when it is an ancestor of [`MAIN`].
    fn sha_on_main(&self, proyecto: &str, valor: &str) -> Option<String>;
    /// The receipt's PR when it was closed without merge: `(number, head)`.
    fn pr_cerrada(&self, datos: &Value) -> Option<(u64, String)>;
    /// Another open PR of the same repo with that head.
    fn relevo(&self, datos: &Value, pr: u64, head: &str) -> Option<u64>;
    /// The ticket is already terminal on the board (`dropped`/`closed`).
    /// Default: unknown, the request stays (fail closed).
    fn ticket_cerrado(&self, _datos: &Value, _gestion: &Path) -> bool {
        false
    }
    /// The request carries no work to rescue: no commit and no live
    /// worktree. Default: unknown, the request stays (fail closed).
    fn sin_trabajo(&self, _datos: &Value) -> bool {
        false
    }
    /// The merge commit in [`MAIN`] of the receipt's PR when the forge says
    /// it merged that exact head: a squash or rebase merge leaves the
    /// delivered commit out of main's ancestry, so [`Vista::sha_on_main`] misses it.
    /// A merged newer head than the receipt stores also counts (the merge is
    /// the ground truth); the production view requires that head in main too.
    fn pr_mergeada(&self, _datos: &Value) -> Option<String> {
        None
    }
    /// A green delivery-gate row over the receipt's commit. Default: none
    /// (fail closed, the rework waits).
    fn entrega_verde(&self, _datos: &Value) -> bool {
        false
    }
    /// A merge of the request's PR at its head alive in the gate queue:
    /// `mergear` owns that request's close. Default: assumed (fail closed,
    /// neither closed nor replaced).
    fn merge_en_cola(&self, _datos: &Value) -> bool {
        true
    }
    /// The request is a retry of its ticket (`--retry`). Default: the
    /// receipt itself says so; production also reads the launch log.
    fn es_rework(&self, datos: &Value) -> bool {
        relay_core::json::es_verdad(datos.get("retry"))
    }
}

/// The receipt's PR as the forge reports it, when it is the PR the receipt
/// registered: same number, base `main` of the same repo, same head branch.
pub fn pr_de_forja(gh: &dyn GitHub, datos: &Value) -> Option<Value> {
    let numero = datos.get("pr").and_then(Value::as_u64).filter(|n| *n > 0)?;
    let nombre = texto_lleno(datos, "pr_repo")?;
    let proyecto = texto_lleno(datos, "project")?;
    let rama = texto_lleno(datos, "pr_branch").or_else(|| texto_lleno(datos, "branch"))?;
    let crudo = gh
        .api(proyecto, &format!("repos/{nombre}/pulls/{numero}"))
        .ok()?;
    let pr: Value = serde_json::from_str(&crudo).ok()?;
    let valida = pr.get("number").and_then(Value::as_u64) == Some(numero)
        && pr.pointer("/base/ref").and_then(Value::as_str) == Some("main")
        && pr.pointer("/base/repo/full_name").and_then(Value::as_str) == Some(nombre)
        && pr.pointer("/head/ref").and_then(Value::as_str) == Some(rama);
    valida.then_some(pr)
}

/// The merge commit of `pr` when it merged with `tip` as its head.
#[must_use]
pub fn merge_de_forja(pr: &Value, tip: &str) -> Option<String> {
    let head = pr.pointer("/head/sha").and_then(Value::as_str)?;
    texto_lleno(pr, "merged_at")?;
    if head != tip {
        return None;
    }
    texto_lleno(pr, "merge_commit_sha").map(str::to_string)
}

/// Runs the effects; production uses [`EjecutorReal`].
pub trait Ejecutor {
    /// Applies one effect; the error is reported and the next pass retries.
    fn aplicar(&mut self, efecto: &Efecto, datos: &Value) -> Result<(), String>;
    /// Merges `campos` into the receipt through its single writer.
    fn proyectar(&mut self, id: &str, datos: &Value, campos: Value) -> Result<(), String>;
}

/// Rule name written in the receipt's `excepcion`.
pub const REGLA: &str = "reconciliar";

/// Stable fingerprint of a JSON value (FNV-1a over its canonical text).
/// `serde_json` maps sort their keys, so the same value hashes the same.
fn huella_valor(valor: &Value) -> String {
    let texto = serde_json::to_string(valor).unwrap_or_default();
    let mut estado: u64 = 0xcbf29ce484222325;
    for byte in texto.bytes() {
        estado ^= u64::from(byte);
        estado = estado.wrapping_mul(0x100000001b3);
    }
    format!("{estado:016x}")
}

/// Most failure keys [`MemoriaFallos`] keeps; the heap must not grow with the hours.
pub const MAX_FALLOS_RECORDADOS: usize = 256;

/// In-process memory of failed effects.
///
/// After an [`Ejecutor`] error the `(effect, receipt)` pair is recorded;
/// while the receipt does not change the effect is neither re-run nor
/// logged. The key drops the failure bookkeeping (`excepcion`,
/// `avisado_ts`) the motor itself writes, so that bookkeeping alone does
/// not re-arm the effect; any other receipt change does. Memory only: a
/// restart retries once, which is fine. Bounded by [`MAX_FALLOS_RECORDADOS`].
#[derive(Debug, Default)]
pub struct MemoriaFallos {
    fallos: HashSet<String>,
}

impl MemoriaFallos {
    /// Empty memory.
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Key of an effect over a receipt, without the failure bookkeeping.
    fn clave(efecto: &Efecto, datos: &Value) -> String {
        let mut neto = datos.clone();
        if let Some(mapa) = neto.as_object_mut() {
            mapa.remove("excepcion");
            mapa.remove("avisado_ts");
        }
        format!("{efecto:?}#{}", huella_valor(&neto))
    }

    /// Whether this effect already failed over these receipt contents.
    #[must_use]
    pub fn omitir(&self, efecto: &Efecto, datos: &Value) -> bool {
        self.fallos.contains(&Self::clave(efecto, datos))
    }

    /// Records the failure of this effect over these receipt contents.
    pub fn recordar(&mut self, efecto: &Efecto, datos: &Value) {
        // Every distinct receipt content is a new key and terminal receipts never
        // come back: past the cap, forget all (a failure is retried once, not leaked).
        if self.fallos.len() >= MAX_FALLOS_RECORDADOS {
            self.fallos.clear();
        }
        self.fallos.insert(Self::clave(efecto, datos));
    }

    /// Failures remembered right now.
    #[must_use]
    pub fn len(&self) -> usize {
        self.fallos.len()
    }

    /// Whether nothing is remembered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fallos.is_empty()
    }
}

/// What one pass over a gestion produced, with effect counters.
#[derive(Debug, Default)]
pub struct SalidaPaso {
    /// One line per applied effect, for the motor log.
    pub lineas: Vec<String>,
    /// Notices for failed effects.
    pub avisos: Vec<Aviso>,
    /// Effects applied without error.
    pub ok: u32,
    /// Effects that failed (each logged once, see [`MemoriaFallos`]).
    pub fallidos: u32,
    /// Effects skipped by [`MemoriaFallos`].
    pub omitidos: u32,
    /// Normal waits of the step (a rule waiting on a merge or a busy
    /// session): counted apart, never as failures (PASADA-CUENTA-REAL).
    pub esperas: u32,
    /// Tickets acted on (applied, failed or waiting), in pass order.
    pub objetos: Vec<String>,
    /// One line per failed effect, naming rule and receipt.
    pub fallos: Vec<String>,
    /// Wall time per rule name, milliseconds.
    pub ms_regla: BTreeMap<String, u64>,
    /// Time inside child processes (`relay` CLI runs), milliseconds.
    pub ms_hijo: u64,
    /// Launch-lock wait, milliseconds.
    pub ms_candado: u64,
}

/// A [`ChildRunner`] that times every child it runs (PASADA-CUENTA-REAL):
/// the pass line splits rule time into our own work and the time spent
/// inside spawned `relay` processes.
pub struct ChildTimer<'a> {
    /// The wrapped runner.
    pub inner: &'a mut dyn ChildRunner,
    /// Milliseconds inside `run_pass` so far.
    pub ms: u64,
}

impl ChildRunner for ChildTimer<'_> {
    fn run_pass(&mut self, argv: &[String], timeout_secs: u64) -> Result<ChildOutcome, String> {
        let marca = std::time::Instant::now();
        let salida = self.inner.run_pass(argv, timeout_secs);
        self.ms += marca.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        salida
    }
}

/// A notice for the request's PM: `(mailbox, ticket, fact, text)`.
/// The fact keys the mailbox idempotence: `None` falls back to the step event.
pub type Aviso = (String, String, Option<String>, String);

/// Records a failed effect once per `(regla, commit)` (AVISO-MOTOR-UNA-VEZ):
/// rewriting the reason does not wake the PM again.
fn fallo(
    ejecutor: &mut dyn Ejecutor,
    id: &str,
    datos: &Value,
    motivo: &str,
    ahora: f64,
    inbox: &Path,
) -> Option<Aviso> {
    let nueva = json!({"regla": REGLA, "motivo": motivo, "commit": datos.get("commit")});
    let previa = datos.get("excepcion").cloned().unwrap_or(Value::Null);
    let avisado = datos.get("avisado_ts").is_some();
    if previa == nueva && avisado {
        return None;
    }
    let estrena = previa.get("regla") != nueva.get("regla")
        || previa.get("commit") != nueva.get("commit")
        || !avisado;
    let campos = if estrena {
        json!({"excepcion": nueva, "avisado_ts": ahora})
    } else {
        json!({"excepcion": nueva})
    };
    ejecutor.proyectar(id, datos, campos).ok()?;
    estrena.then(|| {
        let ticket = texto_lleno(datos, "ticket").unwrap_or(id).to_string();
        let pm = texto_lleno(datos, "pm")
            .map(str::to_string)
            .unwrap_or_else(|| relay_config::po_de_en(inbox));
        let texto_aviso = format!(
            "[encargo] {ticket}: el motor no pudo aplicar {REGLA} a {id}: {motivo}. \
             Resuélvelo y corre `relay dev_worktree cerrar {} --pedido {id} --integrado <sha>`",
            inbox.display()
        );
        (pm, ticket, Some(format!("motor:{REGLA}")), texto_aviso)
    })
}

/// The delivered state of a receipt (`delivered`/`verified`/`mergeado`): the
/// dev already delivered, even though the request is not final yet. One reader
/// for every caller that needs to tell it from a turn still in progress.
#[must_use]
pub fn abierto(datos: &Value) -> bool {
    matches!(texto_lleno(datos, "status"), Some("delivered" | "verified")) || mergeado(datos)
}

/// A receipt whose merge is recorded and whose close is still pending.
pub(crate) fn mergeado(datos: &Value) -> bool {
    texto_lleno(datos, "status") == Some("mergeado")
}

/// The SHA of main that holds the receipt's delivery, if any evidence proves
/// it. An empty SHA is no evidence: `cerrar --integrado ""` fails every pass.
fn sha_integrado(datos: &Value, vista: &dyn Vista) -> Option<String> {
    let proyecto = texto_lleno(datos, "project").unwrap_or("");
    let candidatos: &[&str] = if relay_core::json::es_verdad(datos.get("sin_diff"))
        && !relay_request::recibos::tiene_pr(datos)
    {
        &CANDIDATOS_SIN_DIFF
    } else {
        &CANDIDATOS
    };
    candidatos
        .iter()
        .filter_map(|clave| texto_lleno(datos, clave))
        .find_map(|valor| vista.sha_on_main(proyecto, valor))
        .or_else(|| vista.pr_mergeada(datos))
        .filter(|sha| !sha.is_empty())
}

/// Age order of a receipt: the `created` stamp when it parses, else 0, with
/// the id breaking ties (ids embed the launch timestamp, so the oldest
/// request of a ticket sorts first either way).
fn antiguedad<'a>(datos: &'a Value, id: &'a str) -> (f64, &'a str) {
    (
        relay_engine::reglas::epoch(datos.get("created")).unwrap_or(0.0),
        id,
    )
}

/// Effects for the receipts of one gestion, in receipt order.
pub fn decidir(recibos: &[(String, Value)], vista: &dyn Vista) -> Vec<Efecto> {
    let mut efectos = Vec::new();
    for (id, datos) in recibos {
        if !abierto(datos) {
            continue;
        }
        // A merged receipt is only ever closed: its PR reads closed without
        // merge when the content reached main under another commit.
        if relay_request::recibos::tiene_pr(datos) && !mergeado(datos) {
            if let Some((pr, head)) = vista.pr_cerrada(datos) {
                efectos.push(match vista.relevo(datos, pr, &head) {
                    Some(nuevo) => Efecto::Relevar {
                        id: id.clone(),
                        pr,
                        nuevo,
                    },
                    None => Efecto::Descartar { id: id.clone(), pr },
                });
                continue;
            }
        }
        let Some(sha) = sha_integrado(datos, vista) else {
            continue;
        };
        // A merge alive in the gate queue is `mergear`'s, and `mergear`
        // closes its own request: one closer per merge (CIERRE-UN-DUENO).
        if vista.merge_en_cola(datos) {
            continue;
        }
        efectos.push(Efecto::Cerrar {
            id: id.clone(),
            sha,
        });
    }
    let tocados: BTreeSet<String> = efectos
        .iter()
        .filter_map(|e| match e {
            Efecto::Cerrar { id, .. }
            | Efecto::Descartar { id, .. }
            | Efecto::Relevar { id, .. } => Some(id.clone()),
            Efecto::Superseder { .. } | Efecto::Reemplazar { .. } => None,
        })
        .collect();
    efectos.extend(decidir_reemplazos(recibos, vista, &tocados));
    efectos
}

/// A delivered rework (`--retry`) with a green delivery gate over its commit
/// retires its predecessor by itself: one [`Efecto::Reemplazar`] per rework,
/// naming the oldest delivered receipt of the same ticket that still holds a
/// registered PR and has no merge running or queued. Receipts that already carry another effect stay
/// out, so a request is never closed and replaced on the same pass.
fn decidir_reemplazos(
    recibos: &[(String, Value)],
    vista: &dyn Vista,
    tocados: &BTreeSet<String>,
) -> Vec<Efecto> {
    let mut por_ticket: BTreeMap<String, Vec<(&String, &Value)>> = BTreeMap::new();
    for (id, datos) in recibos {
        if tocados.contains(id) || texto_lleno(datos, "status") != Some("delivered") {
            continue;
        }
        let ticket = texto_lleno(datos, "ticket").unwrap_or(id);
        por_ticket
            .entry(ticket.to_string())
            .or_default()
            .push((id, datos));
    }
    let mut efectos = Vec::new();
    for grupo in por_ticket.values() {
        let mut ordenado = grupo.clone();
        ordenado.sort_by(|a, b| {
            antiguedad(a.1, a.0)
                .0
                .total_cmp(&antiguedad(b.1, b.0).0)
                .then_with(|| a.0.cmp(b.0))
        });
        for (nuevo_id, nuevo) in &ordenado {
            if tocados.contains(*nuevo_id) || !vista.es_rework(nuevo) {
                continue;
            }
            if !vista.entrega_verde(nuevo) {
                continue;
            }
            // The predecessor is discarded with the rework's own closed
            // cause (RETRY-CAUSA-REVISION: the review list, so a retry
            // `revision-*` is not dropped); a rework without one is left
            // to its PM (fail closed).
            let Some(causa) = texto_lleno(nuevo, "causa").and_then(relay_log::parse_revision_cause)
            else {
                continue;
            };
            let viejo = ordenado.iter().find(|(vid, v)| {
                *vid != *nuevo_id
                    && texto_lleno(v, "status") == Some("delivered")
                    && v.get("pr").and_then(Value::as_u64).is_some_and(|n| n > 0)
                    && anciano(v, vid, nuevo, nuevo_id)
                    && !vista.merge_en_cola(v)
            });
            if let Some((vid, _)) = viejo {
                efectos.push(Efecto::Reemplazar {
                    viejo: (*vid).clone(),
                    nuevo: (*nuevo_id).clone(),
                    causa: causa.to_string(),
                });
            }
        }
    }
    efectos
}

/// `candidato` is strictly older than `nuevo`: by `created` when both parse,
/// else by id (which embeds the launch timestamp).
fn anciano(candidato: &Value, candidato_id: &str, nuevo: &Value, nuevo_id: &str) -> bool {
    let (vc, vn) = (
        antiguedad(candidato, candidato_id),
        antiguedad(nuevo, nuevo_id),
    );
    vc.0.total_cmp(&vn.0).then_with(|| vc.1.cmp(vn.1)) == std::cmp::Ordering::Less
}

/// C5: receipts that will never deliver (no commit, no gate, no wait) whose
/// ticket is already terminal on the board and which carry no work: one
/// `Superseder` effect each. Delivered, verified and merged receipts
/// ([`abierto`]) belong to [`decidir`]; final ones to nobody.
pub fn decidir_huerfanos(
    recibos: &[(String, Value)],
    vista: &dyn Vista,
    gestion: &Path,
) -> Vec<Efecto> {
    recibos
        .iter()
        .filter(|(_, d)| {
            let estado = relay_log::consultas::normalizar(texto_lleno(d, "status").unwrap_or(""));
            !abierto(d) && !relay_log::consultas::es_final(estado) && estado != "en_gate"
        })
        .filter(|(_, d)| vista.ticket_cerrado(d, gestion) && vista.sin_trabajo(d))
        .map(|(id, _)| Efecto::Superseder {
            id: id.clone(),
            motivo: "ticket cerrado sin commits".to_string(),
        })
        .collect()
}

/// Owner PM per request id from the launch log (receipts carry no `pm`).
fn duenos_del_registro(inbox: &Path) -> BTreeMap<String, String> {
    relay_log::launches_at(inbox)
        .into_iter()
        .filter_map(|e| {
            Some((
                e.get("id")?.as_str()?.to_string(),
                e.get("pm")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

/// One pass over a gestion's mailbox: reads, decides, applies. Returns one
/// line per effect for the motor log, and the notices for failed effects.
/// its own thread-local [`MemoriaFallos`]: within this motor process an
/// effect that already failed over the current receipt contents is skipped
/// silently instead of retried every pass.
pub fn pasar(
    inbox: &Path,
    vista: &dyn Vista,
    ejecutor: &mut dyn Ejecutor,
    ahora: f64,
) -> (Vec<String>, Vec<Aviso>) {
    thread_local! {
        static MEMORIA: RefCell<MemoriaFallos> = RefCell::new(MemoriaFallos::nuevo());
    }
    MEMORIA.with(|memoria| {
        let mut memoria = memoria.borrow_mut();
        let salida = pasar_con_memoria(inbox, vista, ejecutor, ahora, &mut memoria);
        (salida.lineas, salida.avisos)
    })
}

/// [`pasar`] over an explicit [`MemoriaFallos`]: skipped failures count as
/// `omitidos` instead of running again.
pub fn pasar_con_memoria(
    inbox: &Path,
    vista: &dyn Vista,
    ejecutor: &mut dyn Ejecutor,
    ahora: f64,
    memoria: &mut MemoriaFallos,
) -> SalidaPaso {
    pasar_en(inbox, vista, ejecutor, ahora, memoria, None)
}

/// [`pasar_con_memoria`] over the receipts of `alcance` only, or every
/// receipt with `None`. A scoped pass skips the orphan sweep: orphans have
/// no new event by definition, the periodic pass finds them.
pub fn pasar_en(
    inbox: &Path,
    vista: &dyn Vista,
    ejecutor: &mut dyn Ejecutor,
    ahora: f64,
    memoria: &mut MemoriaFallos,
    alcance: Option<&relay_engine_servicio::novedades::Alcance>,
) -> SalidaPaso {
    let base = relay_engine_base::receipt_base::base(inbox);
    let recibos: Vec<(String, Value)> = relay_log::recibos_vivos_con_ruta(base.as_ref(), inbox)
        .unwrap_or_default()
        .into_iter()
        .filter(|(id, _, datos)| alcance.is_none_or(|a| a.incluye(id, datos)))
        .map(|(id, ruta, mut datos)| {
            if let Some(mapa) = datos.as_object_mut() {
                mapa.insert("_ruta".into(), json!(ruta.display().to_string()));
            }
            (id, datos)
        })
        .collect();
    let mut salida = SalidaPaso::default();
    let pms = duenos_del_registro(inbox);
    let huerfanos = if alcance.is_some() {
        Vec::new()
    } else {
        decidir_huerfanos(&recibos, vista, inbox.parent().unwrap_or(inbox))
    };
    for efecto in decidir(&recibos, vista).into_iter().chain(huerfanos) {
        let id = match &efecto {
            Efecto::Cerrar { id, .. }
            | Efecto::Descartar { id, .. }
            | Efecto::Superseder { id, .. }
            | Efecto::Relevar { id, .. }
            | Efecto::Reemplazar { viejo: id, .. } => id.as_str(),
        };
        let datos = recibos
            .iter()
            .find(|(otro, _)| otro == id)
            .map_or(Value::Null, |(_, d)| d.clone());
        if memoria.omitir(&efecto, &datos) {
            salida.omitidos += 1;
            continue;
        }
        match ejecutor.aplicar(&efecto, &datos) {
            Ok(()) => {
                salida.lineas.push(format!("reconciliar: {efecto:?}"));
                salida.ok += 1;
                salida
                    .objetos
                    .push(relay_engine_servicio::novedades::ticket_de(id, &datos).to_string());
                if let Efecto::Reemplazar { viejo, nuevo, .. } = &efecto {
                    let pr = datos.get("pr").and_then(Value::as_u64).unwrap_or(0);
                    let ticket = texto_lleno(&datos, "ticket").unwrap_or(viejo).to_string();
                    let pm = pms
                        .get(viejo)
                        .cloned()
                        .or_else(|| texto_lleno(&datos, "pm").map(str::to_string))
                        .unwrap_or_else(|| relay_config::po_de_en(inbox));
                    salida.avisos.push((
                        pm,
                        ticket,
                        Some(format!("motor:reemplazar:{nuevo}")),
                        format!(
                            "{viejo} reemplazado por {nuevo}; #{pr} cerrada; registro en curso"
                        ),
                    ));
                }
            }
            Err(e) => {
                memoria.recordar(&efecto, &datos);
                salida.fallidos += 1;
                salida
                    .objetos
                    .push(relay_engine_servicio::novedades::ticket_de(id, &datos).to_string());
                salida.fallos.push(format!("reconciliar {id}: {e}"));
                salida
                    .lineas
                    .push(format!("reconciliar: {efecto:?} falló ({e})"));
                if !id.is_empty() {
                    salida
                        .avisos
                        .extend(fallo(ejecutor, id, &datos, &e, ahora, inbox));
                }
            }
        }
    }
    for (id, datos) in recibos.iter().filter(|(_, d)| mergeado(d)) {
        if sha_integrado(datos, vista).is_none() && !vista.merge_en_cola(datos) {
            let motivo = "the receipt says merged, but its commit is not in origin/main";
            salida
                .avisos
                .extend(fallo(ejecutor, id, datos, motivo, ahora, inbox));
        }
    }
    salida
}

/// `descartar` retires the branch and worktree but leaves the PR open: close
/// it here with a comment naming the rework, so the next `Registrar` pass
/// registers the rework instead of hitting the foreign-registration reject.
/// Already closed, unregistered or unreadable PRs need nothing.
pub fn cerrar_pr_del_viejo(gh: &mut dyn GitHub, datos: &Value, nuevo: &str) -> Result<(), String> {
    let pr = datos.get("pr").and_then(Value::as_u64).filter(|n| *n > 0);
    let Some(pr) = pr else { return Ok(()) };
    let Some(abierta) = pr_de_forja(gh, datos) else {
        return Ok(());
    };
    if abierta.get("state").and_then(Value::as_str) != Some("open") {
        return Ok(());
    }
    let proyecto = texto_lleno(datos, "project").unwrap_or("");
    // The close runs in the project checkout (the forge is inferred by `gh`
    // there); `pr_repo` is only the API route of `pr_de_forja` above.
    relay_git::retirar_pr(
        gh,
        proyecto,
        pr,
        &format!("Replaced by its rework {nuevo}; closing so the rework registers."),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Real evidence: `git` over the project and the forge through `gh`.
/// One pass asks the forge once per PR: `pr_cerrada` and `pr_mergeada`
/// share the answer.
pub struct VistaReal<'a, G: GitHub> {
    /// Forge client.
    pub gh: &'a G,
    prs: RefCell<BTreeMap<(String, u64), Option<Value>>>,
    /// The gate book of the pass (summary rows), read once.
    gates: RefCell<Option<std::rc::Rc<Vec<Value>>>>,
    /// Gestion dir: the rework checks read its launch log, gate book and
    /// gate queue. Empty in tests (fail closed); production sets it.
    gestion: Option<PathBuf>,
    /// Disk memo of closed/merged PRs of the gestion of this pass.
    forja: RefCell<ForjaMemo>,
    /// Open-PR listing of the pass, shared with the motor-rules step: one
    /// listing per project per pass, never a second one per step.
    listadas: std::rc::Rc<ListadoForja>,
    /// `MAIN`'s sha per project, read once per pass.
    mains: RefCell<BTreeMap<String, Option<String>>>,
}

/// Answers of [`Vista::sha_on_main`] per project, valid while `MAIN` stays
/// on the sha they were computed against: whether a commit is on main only
/// changes when main moves. Spared two `git` per candidate per open
/// receipt per pass (a fifth of the motor's CPU, 2026-12-17). Dropped for a
/// project as soon as its main moves, so it never outgrows one main.
static EN_MAIN: std::sync::Mutex<BTreeMap<String, RespuestasMain>> =
    std::sync::Mutex::new(BTreeMap::new());

/// The main sha one project's answers hold for, and the answer per value.
type RespuestasMain = (String, BTreeMap<String, Option<String>>);

impl<'a, G: GitHub> VistaReal<'a, G> {
    /// A view with an empty per-pass PR cache.
    pub fn new(gh: &'a G) -> Self {
        Self {
            gh,
            prs: RefCell::new(BTreeMap::new()),
            gates: RefCell::new(None),
            gestion: None,
            forja: RefCell::new(ForjaMemo::vacio()),
            listadas: ListadoForja::compartido(),
            mains: RefCell::new(BTreeMap::new()),
        }
    }

    /// `MAIN`'s sha in `proyecto`, read once per pass.
    fn main_de(&self, proyecto: &str) -> Option<String> {
        if let Some(main) = self.mains.borrow().get(proyecto) {
            return main.clone();
        }
        let main = GitCli
            .correr(Path::new(proyecto), &["rev-parse", MAIN])
            .ok()
            .map(|s| s.trim().to_string());
        self.mains
            .borrow_mut()
            .insert(proyecto.to_string(), main.clone());
        main
    }

    /// Point the rework checks at the gestion of this pass.
    pub fn con_gestion(mut self, gestion: &Path) -> Self {
        self.gestion = Some(gestion.to_path_buf());
        *self.forja.borrow_mut() = ForjaMemo::cargar(gestion);
        self
    }

    /// Share the pass's open-PR listing (set by the daemon tick so both
    /// steps list once per project per pass).
    pub fn con_listadas(mut self, listadas: std::rc::Rc<ListadoForja>) -> Self {
        self.listadas = listadas;
        self
    }

    /// Open-PR listing of the project, read once per pass and shared with
    /// the motor-rules step instead of a second listing per step.
    fn abiertas_de(&self, proyecto: &str) -> Option<Vec<relay_git::PullResumida>> {
        self.listadas.de(proyecto, || {
            relay_git::abiertas(self.gh, proyecto)
                .ok()
                .map(|(_, pulls)| pulls)
        })
    }

    /// The gate book of the pass, without the bulky keys (the verdict
    /// reads none of them), read once per pass instead of once per receipt.
    fn libro_gate(&self, gestion: &Path) -> std::rc::Rc<Vec<Value>> {
        if let Some(libro) = self.gates.borrow().as_ref() {
            return std::rc::Rc::clone(libro);
        }
        let libro = std::rc::Rc::new(relay_log::gate::rows_resumen_for(gestion));
        *self.gates.borrow_mut() = Some(std::rc::Rc::clone(&libro));
        libro
    }

    /// The receipt's PR from the pass's open listing, when it is open
    /// there on the registered branch: neither closed nor merged, which is
    /// all `pr_cerrada` and `pr_mergeada` ask. Saves one `gh api` call per
    /// open PR per pass (MOTOR-MENOS-FORJA).
    fn abierta_listada(&self, datos: &Value, numero: u64) -> Option<Value> {
        let proyecto = texto_lleno(datos, "project")?;
        let rama = texto_lleno(datos, "pr_branch").or_else(|| texto_lleno(datos, "branch"))?;
        let pull = self
            .abiertas_de(proyecto)?
            .into_iter()
            .find(|p| p.numero == numero && p.rama == rama)?;
        Some(serde_json::json!({
            "number": numero,
            "state": "open",
            "merged_at": null,
            "head": {"ref": rama, "sha": pull.head.to_string()},
        }))
    }

    fn pr(&self, datos: &Value) -> Option<Value> {
        let numero = datos.get("pr").and_then(Value::as_u64)?;
        let clave = (texto_lleno(datos, "pr_repo")?.to_string(), numero);
        if let Some(pr) = self.prs.borrow().get(&clave) {
            return pr.clone();
        }
        if let Some(abierta) = self.abierta_listada(datos, numero) {
            self.prs.borrow_mut().insert(clave, Some(abierta.clone()));
            return Some(abierta);
        }
        // Una PR que ya no está abierta se consultó una sola vez: su
        // estado final sale del memo sin tocar la forja.
        if let Some(recordada) = self.forja.borrow().final_pr(&clave.0, numero) {
            self.prs.borrow_mut().insert(clave, Some(recordada.clone()));
            return Some(recordada);
        }
        let pr = pr_de_forja(self.gh, datos);
        if let Some(cuerpo) = pr.as_ref().filter(|c| ForjaMemo::es_final(c)) {
            self.forja
                .borrow_mut()
                .record_final(&clave.0, numero, cuerpo.clone());
        }
        self.prs.borrow_mut().insert(clave, pr.clone());
        pr
    }
}

impl<G: GitHub> Vista for VistaReal<'_, G> {
    fn sha_on_main(&self, proyecto: &str, valor: &str) -> Option<String> {
        if proyecto.is_empty()
            || valor.len() < 7
            || valor.len() > 40
            || !valor.chars().all(|c| c.is_ascii_hexdigit())
        {
            return None;
        }
        let main = self.main_de(proyecto)?;
        if let Ok(memo) = EN_MAIN.lock() {
            if let Some((_, respuestas)) = memo.get(proyecto).filter(|(m, _)| *m == main) {
                if let Some(respuesta) = respuestas.get(valor) {
                    return respuesta.clone();
                }
            }
        }
        let repo = Path::new(proyecto);
        let respuesta = GitCli
            .correr(repo, &["rev-parse", &format!("{valor}^{{commit}}")])
            .ok()
            .and_then(|sha| {
                relay_git::ancestro(&GitCli, repo, &sha, &main)
                    .ok()
                    .filter(|es| *es)
                    .map(|_| sha.trim().to_string())
            });
        if let Ok(mut memo) = EN_MAIN.lock() {
            let entrada = memo
                .entry(proyecto.to_string())
                .or_insert_with(|| (main.clone(), BTreeMap::new()));
            if entrada.0 != main {
                *entrada = (main, BTreeMap::new());
            }
            entrada.1.insert(valor.to_string(), respuesta.clone());
        }
        respuesta
    }

    fn pr_cerrada(&self, datos: &Value) -> Option<(u64, String)> {
        let pr = self.pr(datos)?;
        let numero = pr.get("number").and_then(Value::as_u64)?;
        let cerrada =
            texto_lleno(&pr, "state") == Some("closed") && texto_lleno(&pr, "merged_at").is_none();
        let head = pr.pointer("/head/sha").and_then(Value::as_str)?;
        cerrada.then(|| (numero, head.to_string()))
    }

    fn pr_mergeada(&self, datos: &Value) -> Option<String> {
        // El head se movió tras entregar y la forja mergeó el commit
        // entregado: se prueba el `pr_head` y luego el `commit`.
        let pr = self.pr(datos)?;
        let proyecto = texto_lleno(datos, "project")?;
        if let Some(merge) = ["pr_head", "commit"]
            .into_iter()
            .filter_map(|k| texto_lleno(datos, k))
            .find_map(|tip| {
                let merge = merge_de_forja(&pr, tip)?;
                self.sha_on_main(proyecto, &merge)
            })
        {
            return Some(merge);
        }
        // CIERRE-PR-MERGEADA: a rework pushed a new head to the PR without
        // updating the receipt, and the forge merged that head. The receipt
        // still stores the stale head outside main; the merge is the ground
        // truth, so the stale receipt must not veto the close. Both the
        // merge commit and the merged head must be in main, otherwise this
        // stays fail-closed like before.
        let head = pr.pointer("/head/sha").and_then(Value::as_str)?;
        texto_lleno(&pr, "merged_at")?;
        let merge = pr.get("merge_commit_sha").and_then(Value::as_str)?;
        self.sha_on_main(proyecto, merge)?;
        self.sha_on_main(proyecto, head)?;
        Some(merge.to_string())
    }

    fn relevo(&self, datos: &Value, pr: u64, head: &str) -> Option<u64> {
        let proyecto = texto_lleno(datos, "project")?;
        self.abiertas_de(proyecto)
            .into_iter()
            .flatten()
            .find(|p| p.numero != pr && p.head.as_str() == head)
            .map(|p| p.numero)
    }

    fn ticket_cerrado(&self, datos: &Value, gestion: &Path) -> bool {
        // Terminal only when the ticket has exactly one board row.
        let ticket = texto_lleno(datos, "ticket").unwrap_or("");
        let filas: Vec<_> = relay_core::status_table::board_rows(gestion)
            .into_iter()
            .filter(|(_, id, _)| id == ticket)
            .collect();
        let [(_, _, celdas)] = filas.as_slice() else {
            return false;
        };
        let celda = celdas
            .get(relay_core::status_table::STATE_CELL)
            .map_or("", String::as_str);
        matches!(
            relay_engine_base::proyeccion::status::estado_escrito(celda).as_deref(),
            Some("closed" | "dropped")
        )
    }

    fn sin_trabajo(&self, datos: &Value) -> bool {
        let con_commit = ["commit", "pr_head"]
            .iter()
            .any(|k| texto_lleno(datos, k).is_some_and(|v| !v.is_empty()))
            || datos
                .get("pr")
                .and_then(Value::as_u64)
                .is_some_and(|n| n > 0)
            || datos.get("verified").is_some_and(|v| match v {
                Value::Bool(b) => *b,
                Value::String(t) => !t.is_empty(),
                Value::Number(_) => true,
                _ => false,
            });
        if con_commit {
            return false;
        }
        match texto_lleno(datos, "directory") {
            Some(dir) if !dir.is_empty() => !Path::new(dir).exists(),
            _ => true,
        }
    }

    fn es_rework(&self, datos: &Value) -> bool {
        if relay_core::json::es_verdad(datos.get("retry")) {
            return true;
        }
        let id = texto_lleno(datos, "id").unwrap_or("");
        if id.is_empty() {
            return false;
        }
        let Some(gestion) = self.gestion.as_deref() else {
            return false;
        };
        relay_log::launches_at(&gestion.join("inbox"))
            .into_iter()
            .any(|e| {
                e.get("id").and_then(Value::as_str) == Some(id)
                    && relay_core::json::es_verdad(e.get("retry"))
            })
    }

    fn entrega_verde(&self, datos: &Value) -> bool {
        let (Some(commit), Some(proyecto)) =
            (texto_lleno(datos, "commit"), texto_lleno(datos, "project"))
        else {
            return false;
        };
        if commit.is_empty() || proyecto.is_empty() {
            return false;
        }
        let base = Path::new(proyecto)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(gestion) = self.gestion.as_deref() else {
            return false;
        };
        self.libro_gate(gestion)
            .iter()
            .filter(|fila| fila.get("etapa").and_then(Value::as_str) == Some("entrega"))
            .filter(|fila| fila.get("sha").and_then(Value::as_str) == Some(commit))
            .filter(|fila| fila.get("proyecto").and_then(Value::as_str) == Some(base.as_str()))
            .filter_map(|fila| fila.as_object().cloned())
            .any(|fila| relay_gate::delivery::green(&fila))
    }

    fn merge_en_cola(&self, datos: &Value) -> bool {
        let Some(gestion) = self.gestion.as_deref() else {
            return true;
        };
        let Ok(cola) = relay_gate::cola_io::leer(gestion) else {
            return true;
        };
        let pr = datos.get("pr").and_then(Value::as_u64).unwrap_or(0);
        let head = texto_lleno(datos, "pr_head")
            .or_else(|| texto_lleno(datos, "commit"))
            .unwrap_or("");
        relay_engine_entrega::merge_auto::merge_vivo(&cola, pr, head)
    }
}

/// Real effects: the PO's own CLI for close and discard; the relay is a
/// receipt projection through `relay-log`.
pub struct EjecutorReal<'a> {
    /// Child runner (the motor's, bounded by [`TOPE_HIJO_S`]).
    pub runner: &'a mut dyn ChildRunner,
    /// The `relay` executable.
    pub relay: PathBuf,
    /// Mailbox root of the gestion.
    pub inbox: PathBuf,
    /// Event timestamp for the projection.
    pub cuando: String,
    /// Launch-lock wait accumulated by [`EjecutorReal::proyectar`],
    /// milliseconds (PASADA-CUENTA-REAL).
    pub candado_ms: u64,
}

impl EjecutorReal<'_> {
    fn correr(&mut self, resto: &[&str]) -> Result<(), String> {
        let mut argv = vec![self.relay.display().to_string(), "dev_worktree".to_string()];
        argv.push(resto[0].to_string());
        argv.push(self.inbox.display().to_string());
        argv.extend(resto[1..].iter().map(|s| (*s).to_string()));
        let salida = self.runner.run_pass(&argv, TOPE_HIJO_S)?;
        if salida.code == 0 {
            Ok(())
        } else {
            Err(format!("rc {}: {}", salida.code, salida.output.trim()))
        }
    }
}

impl Ejecutor for EjecutorReal<'_> {
    fn aplicar(&mut self, efecto: &Efecto, datos: &Value) -> Result<(), String> {
        match efecto {
            Efecto::Cerrar { id, sha } => {
                self.correr(&["cerrar", "--pedido", id, "--integrado", sha])
            }
            Efecto::Descartar { id, .. } => {
                // A PR closed without merge is a flow collision, not a dev
                // failure: the single closed cause the sweeps use too
                // (RELANZAR-MOTIVO).
                self.correr(&["descartar", "--pedido", id, "--causa", "choque-pr"])
            }
            Efecto::Superseder { id, motivo } => {
                // An orphan never delivered (C5: launched, queued, fallen or
                // stopped): the state machine retires it with `Descartado`.
                // `superseded` projects `Devuelto`, valid only after a
                // delivery, so it failed on every orphan, every pass.
                self.proyectar(id, datos, json!({"status": "descartado", "motivo": motivo}))
            }
            Efecto::Relevar { id, pr, nuevo } => {
                self.proyectar(id, datos, json!({"pr": nuevo, "pr_reemplazado": pr}))
            }
            Efecto::Reemplazar {
                viejo,
                nuevo,
                causa,
            } => {
                self.correr(&["descartar", "--pedido", viejo, "--causa", causa])?;
                let mut gh = relay_git::GhCli;
                cerrar_pr_del_viejo(&mut gh, datos, nuevo)
            }
        }
    }

    fn proyectar(&mut self, id: &str, datos: &Value, campos: Value) -> Result<(), String> {
        // `datos` is the photo the pass read. Under the launch lock the live
        // receipt must still be that photo: a writer that moved it meanwhile
        // (a concurrent close) would be undone by this stale write, so
        // nothing is written and the next pass decides over the new receipt.
        let marca_candado = std::time::Instant::now();
        let candado = relay_request::candado::candado_lanzar(&self.inbox);
        self.candado_ms += marca_candado
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let _candado = candado?;
        if !misma_foto(&self.inbox, id, datos) {
            return Err(relay_log::Error::ReciboCambiado.to_string());
        }
        let mut nuevos = datos.clone();
        let mapa = nuevos.as_object_mut().ok_or("recibo sin objeto")?;
        for (clave, valor) in campos.as_object().into_iter().flatten() {
            mapa.insert(clave.clone(), valor.clone());
        }
        let pid = relay_core::ids::PedidoId::nuevo(id).map_err(|e| e.to_string())?;
        let mut base =
            relay_log::conectar(&relay_log::ruta_db(&self.inbox)).map_err(|e| e.to_string())?;
        // CONS-MAQUINA R2: seed a legacy receipt's history first (importer
        // only); the projection below lands at most one typed transition.
        relay_engine_base::receipt_base::sembrar_si_sin_proyeccion(
            &mut base,
            &self.inbox,
            &pid,
            &nuevos,
            &self.cuando,
            "motor",
            relay_log::Origen::numerado(format!("motor-reconciliar-semilla/{id}")),
        )?;
        // `origen` is UNIQUE in `eventos`: one deterministic origin per
        // transition, so re-applying the same transition collides on this
        // origin instead of piling rows or failing forever.
        let origen = format!("motor-reconciliar/{id}#{}", huella_valor(&campos));
        match relay_log::registrar_recibo(
            &mut base,
            &self.inbox,
            &pid,
            &nuevos,
            &self.cuando,
            "motor",
            &origen,
        ) {
            Ok(_) => Ok(()),
            Err(e) => {
                let texto = e.to_string();
                if texto.contains("UNIQUE constraint failed") && origen_aplicado(&base, &origen) {
                    Ok(())
                } else {
                    Err(texto)
                }
            }
        }
    }
}

/// The live receipt of `id` is still `foto`, both read as the pass reads
/// a receipt (ticket grafted, the pass's own `_` keys aside).
fn misma_foto(inbox: &Path, id: &str, foto: &Value) -> bool {
    let como_pasada = |datos: &Value| {
        let mut neto = datos.clone();
        relay_log::proyectar_recibo::graft_ticket(id, &mut neto);
        if let Some(mapa) = neto.as_object_mut() {
            mapa.retain(|clave, _| !clave.starts_with('_'));
        }
        neto
    };
    relay_log::receipt_at(inbox, id)
        .is_some_and(|vigente| como_pasada(&vigente) == como_pasada(foto))
}

/// Whether `origen` already owns its event row: the same transition
/// applied twice is already applied, not an error.
fn origen_aplicado(base: &rusqlite::Connection, origen: &str) -> bool {
    base.query_row(
        "SELECT COUNT(*) FROM eventos WHERE origen = ?1",
        [origen],
        |fila| fila.get::<_, i64>(0),
    )
    .is_ok_and(|n| n > 0)
}

/// The step as the motor tick sees it, injected so the tick test fakes it.
pub trait Paso {
    /// Event key of the step's notices.
    fn evento(&self) -> &'static str {
        "motor-reconciliar"
    }
    /// Share the pass's open-PR listing so both steps list once per
    /// project per pass (the daemon tick calls it before `pasar`; a step
    /// used alone lists on its own).
    fn forja_compartida(&mut self, _lista: std::rc::Rc<ListadoForja>) {}
    /// One pass over `inbox` (gestion of `repo`), with effect counters.
    fn pasar(&mut self, inbox: &Path, repo: &str, ahora: f64, cuando: &str) -> SalidaPaso;
    /// Event-scoped pass (MOTOR-SIN-PASADA T1): only the receipts of the
    /// tickets in `alcance`, without the time-driven sweeps. A step with
    /// no scoped form runs nothing here: the periodic pass covers it.
    fn pasar_acotado(
        &mut self,
        _inbox: &Path,
        _repo: &str,
        _ahora: f64,
        _cuando: &str,
        _alcance: &relay_engine_servicio::novedades::Alcance,
    ) -> SalidaPaso {
        SalidaPaso::default()
    }
}

/// Production step: `git` and `gh` evidence, the `relay` CLI for effects.
pub struct PasoReal<'a> {
    /// Child runner shared with the legacy pass.
    pub runner: &'a mut dyn ChildRunner,
    /// The `relay` executable.
    pub relay: PathBuf,
    /// Failure memory across the passes of this motor process.
    pub memoria: &'a mut MemoriaFallos,
    /// Effects skipped by [`MemoriaFallos`] on the last pass.
    pub omitidos: u32,
    /// Open-PR listing shared with the motor-rules step of the same pass
    /// (set by the daemon tick; a step used alone lists on its own).
    pub listadas: Option<std::rc::Rc<ListadoForja>>,
}

impl Paso for PasoReal<'_> {
    fn forja_compartida(&mut self, lista: std::rc::Rc<ListadoForja>) {
        self.listadas = Some(lista);
    }

    fn pasar(&mut self, inbox: &Path, _repo: &str, ahora: f64, cuando: &str) -> SalidaPaso {
        self.pasar_real(inbox, ahora, cuando, None)
    }

    fn pasar_acotado(
        &mut self,
        inbox: &Path,
        _repo: &str,
        ahora: f64,
        cuando: &str,
        alcance: &relay_engine_servicio::novedades::Alcance,
    ) -> SalidaPaso {
        self.pasar_real(inbox, ahora, cuando, Some(alcance))
    }
}

impl PasoReal<'_> {
    fn pasar_real(
        &mut self,
        inbox: &Path,
        ahora: f64,
        cuando: &str,
        alcance: Option<&relay_engine_servicio::novedades::Alcance>,
    ) -> SalidaPaso {
        let gh = relay_git::GhCli;
        let vista = VistaReal::new(&gh)
            .con_gestion(inbox.parent().unwrap_or(inbox))
            .con_listadas(
                self.listadas
                    .clone()
                    .unwrap_or_else(ListadoForja::compartido),
            );
        let mut hijo = ChildTimer {
            inner: &mut *self.runner,
            ms: 0,
        };
        let marca = std::time::Instant::now();
        let (mut salida, ms_candado) = {
            let mut ejecutor = EjecutorReal {
                runner: &mut hijo,
                relay: self.relay.clone(),
                inbox: inbox.to_path_buf(),
                cuando: cuando.to_string(),
                candado_ms: 0,
            };
            let salida = pasar_en(
                inbox,
                &vista,
                &mut ejecutor,
                ahora,
                &mut *self.memoria,
                alcance,
            );
            (salida, ejecutor.candado_ms)
        };
        salida.ms_hijo = hijo.ms;
        salida.ms_candado = ms_candado;
        salida.ms_regla.insert(
            "reconciliar".to_string(),
            marca.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        );
        self.omitidos = salida.omitidos;
        salida
    }
}
