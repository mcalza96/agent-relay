#![forbid(unsafe_code)]
//! RUST-65 C: production world of the motor rules and its tick step.
//!
//! Reads come from the files of the gestion, `git` and the forge API; the
//! effects that already have an owner run through the same CLI a PM would
//! use (`relay dev_worktree registrar-pr|mergear|cerrar`), so no
//! integration, register or merge logic is duplicated here.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use relay_core::GitHub;
use relay_git::{Git, GitCli};
// COMPROMISO C3: no direct harness resume here any more (the dev rung of
// the commitments ladder pushes the dev mailbox instead).
use serde_json::{json, Map, Value};

use crate::lanzador::tick_real::TickReal;
use crate::reconciliar::{Aviso, Paso, SalidaPaso, TOPE_HIJO_S};
use relay_core::json::texto_lleno;
use relay_engine::avanzar::{self, Contexto, Efectos, Falla, Proyecto};
use relay_engine::reglas::{CierreEntrega, Mundo, PrQuieta, Reanudar, Registrar, Stuck};
use relay_engine_servicio::child_runner::ChildRunner;

/// The only main ref that is read (the background fetch keeps it fresh).
const MAIN: &str = "origin/main";

fn transitorio(detalle: &str) -> bool {
    let d = detalle.to_lowercase();
    d.contains("rate limit") || d.contains("secondary rate")
}

/// A forge failure: a rate limit is a transient wait, anything else an error.
pub fn falla_forja(detalle: String) -> Falla {
    if transitorio(&detalle) {
        Falla::Espera {
            tipo: "transitorio".into(),
            de: Value::Null,
            motivo: detalle,
        }
    } else {
        Falla::Error(detalle)
    }
}

/// Whether two spellings name the same project: resolved, never as text. The
/// registry may hold a link while the receipts carry the real directory.
fn mismo_repo(a: &str, b: &str) -> bool {
    relay_core::fs::misma_ruta(Path::new(a), Path::new(b))
}

/// Receipts the engine pass reasons over: the live ones of `inbox` for
/// `repo`, scoped to `alcance` when given, plus the superseded ones that
/// still carry their pointer so `Registrar` can close the old PR.
fn recibos_de_pasada(
    base: Option<&rusqlite::Connection>,
    inbox: &Path,
    repo: &str,
    alcance: Option<&relay_engine_servicio::novedades::Alcance>,
) -> Vec<(String, Value)> {
    relay_log::recibos_de_pasada_con_ruta(base, inbox)
        .unwrap_or_default()
        .into_iter()
        // RECIBO-STUB-GATE: a delivered receipt without `project` belongs
        // to no repo, so filtering it out here skipped it mute in every
        // tick. Keep it: `avanzar::pasar` opens the PO commitment once.
        .filter(|(_, _, d)| match texto_lleno(d, "project") {
            Some(p) => mismo_repo(p, repo),
            None => texto_lleno(d, "status") == Some("delivered"),
        })
        .filter(|(id, _, d)| alcance.is_none_or(|a| a.incluye(id, d)))
        .map(|(id, _, d)| (id, d))
        .collect()
}

/// Receipts the PR sweep reads: the closed ones, which the pass leaves out.
fn recibos_del_barrido(
    base: Option<&rusqlite::Connection>,
    inbox: &Path,
    repo: &str,
) -> Vec<(String, Value)> {
    relay_log::recibos_cerrados_con_ruta(base, inbox)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, _, d)| texto_lleno(d, "project").is_some_and(|p| mismo_repo(p, repo)))
        .map(|(id, _, d)| (id, d))
        .collect()
}

/// Production [`Mundo`].
pub struct MundoReal<'a> {
    pub runner: &'a mut dyn ChildRunner,
    pub relay: PathBuf,
    pub inbox: PathBuf,
    pub entradas: &'a BTreeMap<String, Value>,
    /// Event timestamp for the projection.
    pub cuando: String,
    /// Open-PR listing of the pass, shared with the reconciliar step:
    /// every `pr_abierta` answer and every `conversacion` re-read check
    /// comes from this one listing per project per pass, never from a GET
    /// per PR. The full listing (with `updated_at`) stays so
    /// `conversacion` only re-reads a PR whose `updated_at` advanced.
    listadas: std::rc::Rc<relay_engine_servicio::forja_memo::ListadoForja>,
    /// `(comments, commits)` read this tick, per `(project, pr)`.
    conversaciones: RefCell<BTreeMap<(String, u64), (Value, Value)>>,
    /// Disk memo of forge reads (`<gestion>/.relay/forja-memo.json`).
    forja: RefCell<relay_engine_servicio::forja_memo::ForjaMemo>,
    /// Gate event rows per project, read once per tick.
    gates: RefCell<BTreeMap<String, Option<Vec<Value>>>>,
    /// Signature rows: the signature `Approved` events first
    /// (FUENTE-UNICA-S6; backfilled from the file on import), the legacy
    /// file rows as fallback. Read once per tick.
    firmas_cache: RefCell<Option<Vec<Value>>>,
    /// Quiet-PR tope per project, in seconds.
    tope_quieta: RefCell<BTreeMap<String, f64>>,
}

impl MundoReal<'_> {
    fn gestion(&self) -> PathBuf {
        self.inbox
            .parent()
            .map_or_else(|| self.inbox.clone(), Path::to_path_buf)
    }

    fn topes(proyecto: &str) -> relay_config::Topes {
        relay_config::leer(Path::new(proyecto))
            .map(|c| c.topes)
            .unwrap_or_default()
    }

    /// A gate event row judges `head` with `resultado`.
    fn gate_resultado(filas: &Option<Vec<Value>>, head: &str, resultado: &str) -> bool {
        filas.as_ref().is_some_and(|f| {
            f.iter().any(|fila| {
                let sha = fila
                    .get("sha")
                    .or_else(|| fila.get("head"))
                    .and_then(Value::as_str);
                sha == Some(head)
                    && fila.get("resultado").and_then(Value::as_str) == Some(resultado)
            })
        })
    }

    fn git(repo: &str, args: &[&str]) -> Result<String, Falla> {
        GitCli
            .correr(Path::new(repo), args)
            .map(|s| s.trim().to_string())
            .map_err(|e| Falla::Error(e.to_string()))
    }

    fn forja(proyecto: &str) -> Result<String, Falla> {
        relay_git::GhCli.nombre_forja(proyecto).map_err(falla_forja)
    }

    /// Open PR numbers of the project, listed once per tick.
    fn abiertas_de(&self, proyecto: &str) -> Option<BTreeSet<u64>> {
        self.listadas_de(proyecto)
            .map(|v| v.into_iter().map(|p| p.numero).collect())
    }

    /// Full open-PR listing of the project, read once per pass and
    /// shared with the reconciliar step through [`ListadoForja`].
    fn listadas_de(&self, proyecto: &str) -> Option<Vec<relay_git::PullResumida>> {
        self.listadas.de(proyecto, || {
            relay_git::abiertas(&relay_git::GhCli, proyecto)
                .ok()
                .map(|(_, pulls)| pulls)
        })
    }

    /// `updated_at` of an open PR, from the listing of this tick.
    fn actualizada_de(&self, proyecto: &str, pr: u64) -> Option<String> {
        self.listadas_de(proyecto).and_then(|v| {
            v.into_iter()
                .find(|p| p.numero == pr)
                .map(|p| p.actualizada)
        })
    }

    /// Gate event rows of the project, read once per tick.
    fn filas_gate_lectura(&self, proyecto: &str) -> Option<Vec<Value>> {
        let nombre = Path::new(proyecto)
            .file_name()?
            .to_string_lossy()
            .into_owned();
        Some(
            relay_log::gate::rows_resumen_for(&self.gestion())
                .into_iter()
                .filter(|f| texto_lleno(f, "proyecto") == Some(nombre.as_str()))
                .collect(),
        )
    }

    /// `(project, branch, directory, pedidos)` of a request.
    fn objetivo(&self, nombre: &str, recibos: &[(String, Value)]) -> Result<Destino, Falla> {
        let entry = self
            .entradas
            .get(nombre)
            .ok_or_else(|| Falla::Error("pedido sin lanzamiento único registrado".into()))?;
        let mut rama = texto_lleno(entry, "branch").unwrap_or("").to_string();
        if entry
            .get("retry")
            .is_some_and(|r| r.as_bool().unwrap_or(!r.is_null()))
        {
            let mut lite: Vec<relay_request::register_pr::Recibo> =
                recibos.iter().map(|(pid, d)| recibo_lite(pid, d)).collect();
            let ticket = texto_lleno(entry, "ticket").unwrap_or(nombre);
            relay_request::recibos::fill_pr_from_projection(&self.inbox, ticket, &mut lite);
            if let Some((r, _)) = relay_request::register_pr::rama_de_recibos(
                &lite,
                &tickets_por_id(self.entradas),
                ticket,
            ) {
                rama = r;
            }
        }
        let ticket = texto_lleno(entry, "ticket").unwrap_or(nombre).to_string();
        Ok((
            texto_lleno(entry, "project").unwrap_or("").to_string(),
            rama,
            texto_lleno(entry, "directory").unwrap_or("").to_string(),
            vec![(nombre.to_string(), ticket, String::new())],
        ))
    }
}

/// The receipt fields `register_pr` reads (`_recibo_lite`).
/// `(project, branch, directory, pedidos)`: where `asegurar` pushes.
type Destino = (String, String, String, Vec<(String, String, String)>);

/// What `asegurar` opens a PR for, once the branch is pushed.
pub struct Objetivo<'a> {
    pub proyecto: &'a str,
    pub rama: &'a str,
    /// The request id.
    pub nombre: &'a str,
    /// The pushed head.
    pub sha: &'a str,
    /// `(request, ticket, commit)` the PR carries.
    pub pedidos: &'a [(String, String, String)],
}

/// The forge half of `asegurar` (port of `open_pr.asegurar` after the push): reuse the
/// registered or same-branch PR, apply PR-UNICA-POR-CABEZA (close the replaced ones;
/// a failed close opens nothing), else create the PR. One pull listing at most.
pub fn abrir_o_reusar(
    gh: &mut impl GitHub,
    inbox: &Path,
    o: &Objetivo,
    recibos: &[(String, Value)],
    entradas: &BTreeMap<String, Value>,
) -> Result<(u64, String), Falla> {
    let (_, abiertas) =
        relay_git::abiertas(gh, o.proyecto).map_err(|e| falla_forja(e.to_string()))?;
    // The listing is read before the forge refreshes it: right after our
    // push it can still serve the head from before it. Only the number is
    // reused; the sha is always the pushed one (`o.sha`).
    let existente = abiertas.iter().find(|p| p.rama == o.rama).map(|p| p.numero);
    crate::pr_unica::exigir_unica_cabeza(inbox, o, &abiertas, recibos, entradas, existente)?;
    let pr = match existente {
        Some(pr) => pr,
        None => {
            let mut titulos: Vec<&str> = Vec::new();
            for (_, t, _) in o.pedidos {
                if !titulos.contains(&t.as_str()) {
                    titulos.push(t);
                }
            }
            let cuerpo: Vec<String> = o
                .pedidos
                .iter()
                .map(|(pid, t, c)| {
                    format!("- {t} ({pid}) {}", if c.is_empty() { o.sha } else { c })
                })
                .collect();
            gh.crear_pr(
                o.proyecto,
                "main",
                o.rama,
                &titulos.join(", "),
                &cuerpo.join("\n"),
            )
            .map_err(falla_forja)?
        }
    };
    Ok((pr, o.sha.to_string()))
}

/// The branch receipt `d` ties to its PR, if it names one.
fn rama_del_recibo(d: &Value) -> Option<&str> {
    texto_lleno(d, "pr_branch")
        .or_else(|| texto_lleno(d, "pr_abierta_rama"))
        .or_else(|| texto_lleno(d, "branch"))
}

/// Registered head of the PR `rama` named by receipt `d`, if any: only the
/// PR's own branch can be leased, so a receipt registering another branch
/// answers nothing.
fn cabeza_registrada(inbox: &Path, d: &Value, rama: &str) -> Option<String> {
    let pr = d.get("pr").and_then(Value::as_u64)?;
    let cabeza = texto_lleno(d, "pr_head").map(str::to_string)?;
    if rama_del_recibo(d) != Some(rama) {
        return None;
    }
    Some(
        relay_request::recibos::head_registrado(inbox, pr)
            .ok()
            .flatten()
            .unwrap_or(cabeza),
    )
}

/// Head of the order's last `PrAbierta` event, when the order's own receipt
/// ties its PR to `rama`. A relaunched order gets a rebuilt receipt without
/// `pr`/`pr_head`, but the event survives in the log, so the lease can still
/// name the exact head the PR has. The branch check is the same one
/// [`cabeza_registrada`] applies to a receipt: only the PR's own branch is
/// leased.
fn cabeza_desde_eventos(
    inbox: &Path,
    nombre: &str,
    recibos: &[(String, Value)],
    rama: &str,
) -> Option<String> {
    let (_, d) = recibos
        .iter()
        .find(|(pid, d)| pid == nombre || texto_lleno(d, "id") == Some(nombre))?;
    if rama_del_recibo(d) != Some(rama) {
        return None;
    }
    relay_log::head_vigente_at(inbox, nombre)
}

/// REWORK-HEREDA-PR (point 3) and HEAD-UN-DUENO (D4): the one push of a PR
/// branch, `sha` to `rama` on origin from `proyecto`. The exact delivered
/// commit travels as the source, never the branch tip, so the pushed head is
/// the one the caller judged. When the pedido (or a predecessor it
/// relaunched) already registers a PR on `rama` and that registered head is
/// not an ancestor of `sha` (a rebased rework, as #1699), the push leases
/// exactly that head — never a bare `--force` — so a remote moved since then
/// rejects it. Without a registered head the push is plain: a fresh branch
/// never held one. The order's own head comes first from its last
/// `PrAbierta` event ([`cabeza_desde_eventos`]): a relaunched order's rebuilt
/// receipt may carry neither `pr` nor `pr_head`, and the receipt stays only
/// as the fallback for orders without events.
///
/// A push whose registration was then refused leaves no PR head anywhere,
/// yet origin holds it: the last head seen on the branch is leased before
/// the registered one when this order (or a predecessor) delivered it.
pub fn empujar_rama(
    proyecto: &str,
    rama: &str,
    sha: &str,
    inbox: &Path,
    nombre: &str,
    recibos: &[(String, Value)],
) -> Result<String, Falla> {
    let heredado = {
        // The pedido's own last `PrAbierta` first: a re-delivery or a rework
        // on the same pedido leases the head its PR has today even when the
        // rebuilt receipt lost `pr`/`pr_head`. The own receipt is the
        // fallback for orders without events, then the relaunched
        // predecessors, newest first.
        let propio = cabeza_desde_eventos(inbox, nombre, recibos, rama).or_else(|| {
            recibos
                .iter()
                .find(|(pid, d)| pid == nombre || texto_lleno(d, "id") == Some(nombre))
                .and_then(|(_, d)| cabeza_registrada(inbox, d, rama))
        });
        let antecesores = crate::registro_completar::antecesores(inbox, nombre);
        let rastro = GitCli
            .correr(
                Path::new(proyecto),
                &[
                    "rev-parse",
                    "--verify",
                    &format!("refs/remotes/origin/{rama}"),
                ],
            )
            .map(|s| s.trim().to_string())
            .ok()
            .filter(|head| {
                std::iter::once(nombre)
                    .chain(antecesores.iter().map(String::as_str))
                    .any(|pedido| relay_log::delivered_at(inbox, pedido, head))
            });
        rastro.or(propio).or_else(|| {
            antecesores.iter().find_map(|a| {
                let (_, d) = recibos
                    .iter()
                    .find(|(pid, d)| pid == a || texto_lleno(d, "id") == Some(a.as_str()))?;
                cabeza_registrada(inbox, d, rama)
            })
        })
    };
    let correr = |args: &[&str]| -> Result<String, Falla> {
        GitCli
            .correr(Path::new(proyecto), args)
            .map(|s| s.trim().to_string())
            .map_err(|e| Falla::Error(e.to_string()))
    };
    let refspec = format!("{sha}:refs/heads/{rama}");
    let salida = match heredado {
        Some(head)
            if !relay_git::ancestro(&GitCli, Path::new(proyecto), &head, sha).unwrap_or(false) =>
        {
            let lease = format!("--force-with-lease={rama}:{head}");
            correr(&["push", "origin", &lease, &refspec])
        }
        _ => correr(&["push", "origin", &refspec]),
    }?;
    seguir_cabeza_empujada(inbox, nombre, rama, sha)?;
    Ok(salida)
}

/// CIERRE-PR-MERGEADA: a push that moves the registered PR branch refreshes
/// the receipt's `pr_head` to the pushed sha. A rework pushed straight to
/// the PR (no new registration yet) would otherwise leave the receipt
/// pointing at a head outside main, and the later merge could never close
/// it. Only a delivered receipt that already registers a PR on `rama`
/// moves; the delivery `commit` stays as delivered.
fn seguir_cabeza_empujada(inbox: &Path, nombre: &str, rama: &str, sha: &str) -> Result<(), Falla> {
    let Some(datos) = relay_engine_base::receipt_base::show(inbox, nombre) else {
        return Ok(());
    };
    if texto_lleno(&datos, "status") != Some("delivered") {
        return Ok(());
    }
    if datos
        .get("pr")
        .and_then(Value::as_u64)
        .is_none_or(|n| n == 0)
    {
        return Ok(());
    }
    let rama_registrada =
        texto_lleno(&datos, "pr_branch").or_else(|| texto_lleno(&datos, "branch"));
    if rama_registrada != Some(rama) {
        return Ok(());
    }
    if texto_lleno(&datos, "pr_head") == Some(sha) {
        return Ok(());
    }
    let mut campos = Map::new();
    campos.insert("pr_head".to_string(), json!(sha));
    let cambio = relay_request::recibo_escritor::Cambio {
        datos: campos,
        ..Default::default()
    };
    relay_request::recibo_escritor::actualizar(inbox, nombre, &cambio, "empujar")
        .map(|_| ())
        .map_err(Falla::Error)
}

pub fn recibo_lite(pid: &str, d: &Value) -> relay_request::register_pr::Recibo {
    let s = |k: &str| texto_lleno(d, k).map(str::to_string);
    relay_request::register_pr::Recibo {
        id: texto_lleno(d, "id").unwrap_or(pid).to_string(),
        ticket: s("ticket"),
        rama: s("branch").unwrap_or_default(),
        estado: s("status"),
        sha: s("commit").or_else(|| s("sha")),
        pr: d.get("pr").and_then(Value::as_u64),
        pr_rama: s("pr_branch").or_else(|| s("pr_abierta_rama")),
        pr_abierta: d.get("pr_abierta").and_then(Value::as_u64),
        pr_abierta_rama: s("pr_abierta_rama"),
    }
}

/// id → ticket of the launch log.
pub fn tickets_por_id(entradas: &BTreeMap<String, Value>) -> BTreeMap<String, String> {
    entradas
        .iter()
        .filter_map(|(id, e)| texto_lleno(e, "ticket").map(|t| (id.clone(), t.to_string())))
        .collect()
}

/// `lanzables` rows for the `lanzar` rule: the native gather over the
/// gestion files with the caller's clock and no machine registry (one
/// gestion quota). Same [`relay_engine::proyeccion::armar::Entrada`] shape the panel and
/// the CLI use; reads files only, never env nor the real clock.
fn filas_lanzables(inbox: &Path, cuando: &str) -> Vec<relay_engine::lanzables::evaluar::Fila> {
    let gestion = inbox
        .parent()
        .map_or_else(|| inbox.to_path_buf(), Path::to_path_buf);
    let entrada = relay_engine::proyeccion::armar::Entrada {
        gestion: &gestion,
        casa: None,
        ahora_min: relay_engine_base::lanzables::espera::minutos_de_instante(cuando),
        estados: None,
    };
    let diffs = relay_engine::proyeccion::diffs::CacheDiffs::persistente(&gestion);
    relay_engine::lanzables::evaluar(&relay_engine::proyeccion::armar::leer(&entrada, &diffs))
}

impl Mundo for MundoReal<'_> {
    fn relay(&mut self, args: &[&str]) -> Result<String, Falla> {
        let mut argv = vec![self.relay.display().to_string()];
        argv.extend(args.iter().map(|a| (*a).to_string()));
        match self.runner.run_pass(&argv, TOPE_HIJO_S) {
            Ok(s) if s.code == 0 => Ok(s.output),
            Ok(s) => Err(Falla::Error(s.output.trim().to_string())),
            Err(e) => Err(Falla::Espera {
                tipo: "transitorio".into(),
                de: Value::Null,
                motivo: e,
            }),
        }
    }

    fn sesion_viva(&self, datos: &Value) -> bool {
        // The one liveness question, shared with `recursos` and the
        // commitments ladder (COMPROMISO-DEV-VIVO): see
        // `efectos_motor::sesion_viva`.
        relay_engine::efectos_motor::sesion_viva(&self.inbox, datos)
    }

    fn trabajo_en_disco(&self, entry: &Value, datos: &Value) -> bool {
        // DEV-MUERTO-PRONTO: the same evidence `recursos` uses on terminal
        // transitions, no second check — commits past base neither pushed
        // nor integrated (`unpushed_unintegrated`), or a dirty worktree
        // (uncommitted changes; fail closed only inside a real directory,
        // like `on_terminal`). Fields come from the launch entry, with
        // the receipt as fallback.
        let campo = |clave: &str| {
            texto_lleno(entry, clave)
                .or_else(|| texto_lleno(datos, clave))
                .unwrap_or("")
        };
        let (project, branch, dir) = (campo("project"), campo("branch"), campo("directory"));
        let base = texto_lleno(datos, "base")
            .or_else(|| texto_lleno(entry, "base"))
            .unwrap_or("");
        let commits = !project.is_empty()
            && !branch.is_empty()
            && !base.is_empty()
            && relay_engine::recursos::unpushed_unintegrated(
                &GitCli,
                Path::new(project),
                branch,
                base,
            );
        let dirty = !dir.is_empty()
            && Path::new(dir).is_dir()
            && relay_engine::delivery::dirty(&GitCli, Path::new(dir)).is_err();
        commits || dirty
    }

    fn reintentos_auto(&self, ticket: &str, causa: &str) -> u32 {
        // The counter lives in the event store, never in a parallel file:
        // the receipts it projects carry every prior death of the ticket,
        // and the pure count ([`relay_engine::stuck::muertes_previas`]) decides.
        let recibos = relay_log::receipts_at(&self.inbox);
        relay_engine::stuck::muertes_previas(recibos.values(), ticket, causa, "")
    }

    fn recent_activity(&self, entry: &Value, datos: &Value) -> bool {
        // VIGIA-SIN-FALSO-CAIDO: the harness session may read dead while
        // the dev is alive (the watcher cuts without warning): a fresh
        // commit on its branch, a live `entregar` process for the pedido,
        // or recent worktree writes keep the receipt. Every probe fails
        // open (a broken probe never buries a live dev), like
        // `unpushed_unintegrated` and the unanswerable harness.
        let campo = |clave: &str| {
            texto_lleno(entry, clave)
                .or_else(|| texto_lleno(datos, clave))
                .unwrap_or("")
        };
        let id = campo("id");
        let dev_pid = relay_engine::reacciones::proceso_dev(datos).map_or(0, |(pid, _)| pid);
        if !id.is_empty() && relay_engine::recursos::delivery_in_flight(id, dev_pid) {
            return true;
        }
        let (project, branch, dir) = (campo("project"), campo("branch"), campo("directory"));
        let ahora = relay_core::entorno::epoch_now();
        if relay_engine::recursos::recent_commit(
            &GitCli,
            Path::new(project),
            branch,
            Path::new(dir),
            relay_engine::stuck::RECENT_ACTIVITY_S,
            ahora,
        ) {
            return true;
        }
        !dir.is_empty()
            && relay_engine::recursos::recently_modified(
                Path::new(dir),
                relay_engine::stuck::RECENT_ACTIVITY_S,
                ahora,
            )
    }

    fn trabajo_vivo(&self, entry: &Value, datos: &Value) -> bool {
        // DEV-CAIDO-SE-REANUDA review: a resumed dev runs in the shared
        // service with no process of its own, so `viveza_de` reads it
        // dead while it delivers or works. A real `entregar` of the
        // pedido in flight, or live work of its own turn under its
        // worktree born after the attempt started, keeps the receipt
        // even with the cut resume spent. Best effort like
        // `recent_activity`: a missed process only fails to add this
        // protection.
        let campo = |clave: &str| {
            texto_lleno(entry, clave)
                .or_else(|| texto_lleno(datos, clave))
                .unwrap_or("")
        };
        let id = campo("id");
        let dev_pid = relay_engine::reacciones::proceso_dev(datos).map_or(0, |(pid, _)| pid);
        if !id.is_empty() && relay_engine::recursos::delivery_in_flight(id, dev_pid) {
            return true;
        }
        let dir = campo("directory");
        let desde = relay_engine::stuck::started_of(entry, datos).unwrap_or(0.0) as u64;
        !dir.is_empty()
            && !relay_engine::recursos::trabajo_suelto_con(
                Path::new(dir),
                desde,
                &relay_harness::auxiliares::es_auxiliar,
            )
            .is_empty()
    }

    fn tope_detenido_s(&self, proyecto: &str) -> f64 {
        Self::topes(proyecto).detenido_min * 60.0
    }

    fn tope_gate_s(&self, proyecto: &str) -> f64 {
        Self::topes(proyecto).gate_tope_s
    }

    fn tope_intento_s(&self, proyecto: &str) -> f64 {
        Self::topes(proyecto).intento_tope_s
    }

    fn tope_cierre_s(&self, proyecto: &str) -> f64 {
        Self::topes(proyecto).cierre_entrega_s
    }

    fn dev_ocioso(&self, datos: &Value) -> Option<bool> {
        let puerto = relay_engine::recursos::puerto_real(&self.inbox);
        let viveza = relay_engine::reacciones::viveza_de(
            datos,
            Some(&puerto),
            relay_core::proceso::viva,
            relay_core::proceso::sigue,
        );
        (viveza == relay_engine::reacciones::Viveza::Viva)
            .then(|| relay_engine::reacciones::ociosa(datos, Some(&puerto)))
    }

    fn detener_dev(&self, id: &str, datos: &Value) -> Result<(), String> {
        let harness = texto_lleno(datos, "harness").unwrap_or("");
        let sesion = texto_lleno(datos, "session").unwrap_or("");
        match relay_engine::detencion::detener(&self.inbox, id, harness, sesion, datos) {
            relay_core::proceso::Detencion::Probada(_) => Ok(()),
            relay_core::proceso::Detencion::SinPrueba(razon) => Err(razon),
        }
    }

    fn existe(&self, directorio: &str) -> bool {
        Path::new(directorio).is_dir()
    }

    fn estado_fila(&self, entry: &Value) -> Option<String> {
        let ticket = texto_lleno(entry, "ticket")?;
        let gestion = texto_lleno(entry, "gestion").map_or_else(|| self.gestion(), PathBuf::from);
        let filas: Vec<_> = relay_core::status_table::board_rows(&gestion)
            .into_iter()
            .filter(|(_, id, _)| id == ticket)
            .collect();
        let [(_, _, celdas)] = filas.as_slice() else {
            return None;
        };
        let celda = celdas.get(3).map_or("", String::as_str).trim();
        relay_engine_base::proyeccion::status::estado_escrito(celda).or_else(|| {
            celda
                .split_whitespace()
                .next()
                .filter(|w| relay_log::consultas::es_sin_entrega(w))
                .map(str::to_string)
        })
    }

    fn conversacion(&self, proyecto: &str, nombre: &str, pr: u64) -> Result<(Value, Value), Falla> {
        let clave = (proyecto.to_string(), pr);
        if let Some(par) = self.conversaciones.borrow().get(&clave) {
            return Ok(par.clone());
        }
        // GitHub por cambios: solo relee cuando su `updated_at` avanzó
        // desde lo guardado; sin `updated_at` relee siempre.
        let actualizada = self.actualizada_de(proyecto, pr).unwrap_or_default();
        if !actualizada.is_empty() {
            if let Some(par) = self.forja.borrow().conversacion(proyecto, pr, &actualizada) {
                self.conversaciones.borrow_mut().insert(clave, par.clone());
                return Ok(par);
            }
        }
        let leer = |ruta: String| -> Result<Value, Falla> {
            let crudo = relay_git::GhCli.api(proyecto, &ruta).map_err(falla_forja)?;
            serde_json::from_str(&crudo).map_err(|e| Falla::Error(e.to_string()))
        };
        let par = (
            leer(format!("repos/{nombre}/issues/{pr}/comments?per_page=100"))?,
            leer(format!("repos/{nombre}/pulls/{pr}/commits?per_page=100"))?,
        );
        if !actualizada.is_empty() {
            self.forja.borrow_mut().record_conversacion(
                proyecto,
                pr,
                &actualizada,
                par.0.clone(),
                par.1.clone(),
            );
        }
        self.conversaciones.borrow_mut().insert(clave, par.clone());
        Ok(par)
    }

    fn pr_abierta(&self, proyecto: &str, pr: u64) -> Option<bool> {
        self.abiertas_de(proyecto)
            .map(|abiertas| abiertas.contains(&pr))
    }

    fn prs_abiertas(&self, proyecto: &str) -> Option<BTreeSet<u64>> {
        self.abiertas_de(proyecto)
    }

    fn head_real(&self, proyecto: &str, pr: u64) -> Result<String, Falla> {
        let gh = relay_git::GhCli;
        let origen = gh.repo_visto(proyecto).map_err(Falla::Error)?;
        let forja = Self::forja(proyecto)?;
        let crudo = gh
            .api(proyecto, &format!("repos/{forja}/pulls/{pr}"))
            .map_err(falla_forja)?;
        relay_git::github::pulls::validar_identidad(pr, &origen, &forja, &crudo, true)
            .map(|i| i.head.to_string())
            .map_err(|e| Falla::Error(e.to_string()))
    }

    fn firmas(&self) -> Vec<Value> {
        if let Some(filas) = self.firmas_cache.borrow().clone() {
            return filas;
        }
        // FUENTE-UNICA-S6: the signature `Approved` events (and legacy `Firmada`) plus the frozen file rows,
        // deduped ([`relay_log::firmas_todas`]).
        let gestion = self.gestion();
        let filas = relay_log::firmas_todas(
            relay_log::connect_if_present(&relay_log::ruta_db(&gestion.join("inbox"))).as_ref(),
            &gestion,
        );
        *self.firmas_cache.borrow_mut() = Some(filas.clone());
        filas
    }

    fn filas_gate(&self, proyecto: &str) -> Option<Vec<Value>> {
        if let Some(filas) = self.gates.borrow().get(proyecto) {
            return filas.clone();
        }
        let filas = self.filas_gate_lectura(proyecto);
        self.gates
            .borrow_mut()
            .insert(proyecto.to_string(), filas.clone());
        filas
    }

    fn arbol_de_main(&self, proyecto: &str, head: &str) -> Option<String> {
        let main = Self::git(proyecto, &["rev-parse", MAIN]).ok()?;
        let al_dia =
            relay_git::ancestro(&GitCli, Path::new(proyecto), &main, head).unwrap_or(false);
        if al_dia {
            return Self::git(proyecto, &["rev-parse", &format!("{head}^{{tree}}")]).ok();
        }
        relay_git::arbol::arbol_fusion(&GitCli, Path::new(proyecto), &main, head)
            .ok()
            .map(|a| a.to_string())
    }

    fn commit_contained_in(&self, proyecto: &str, commit: &str, head: &str) -> Result<bool, Falla> {
        relay_git::ancestro_verified(&GitCli, Path::new(proyecto), commit, head).map_err(|e| {
            Falla::Error(format!(
                "{proyecto}: no se pudo comprobar la ascendencia: {e}"
            ))
        })
    }
    fn asegurar(
        &mut self,
        nombre: &str,
        recibos: &[(String, Value)],
    ) -> Result<(u64, String), Falla> {
        let (proyecto, rama, directorio, pedidos) = self.objetivo(nombre, recibos)?;
        if proyecto.is_empty() || rama.is_empty() || directorio.is_empty() {
            return Err(Falla::Error(format!(
                "{nombre}: sin proyecto, rama o directorio registrados"
            )));
        }
        let sha = Self::git(&directorio, &["rev-parse", "HEAD"])?;
        empujar_rama(&proyecto, &rama, &sha, &self.inbox, nombre, recibos)?;
        let objetivo = Objetivo {
            proyecto: &proyecto,
            rama: &rama,
            nombre,
            sha: &sha,
            pedidos: &pedidos,
        };
        let (pr, sha) = abrir_o_reusar(
            &mut relay_git::GhCli,
            &self.inbox,
            &objetivo,
            recibos,
            self.entradas,
        )?;
        // RETRY-PR-UNICA: noted as soon as it is known, never as `pr`.
        proyectar(
            &self.inbox,
            nombre,
            json!({"pr_abierta": pr, "pr_abierta_rama": rama}),
            &[],
            &self.cuando,
        )
        .map_err(Falla::Error)?;
        Ok((pr, sha))
    }

    fn comentar(&mut self, proyecto: &str, pr: u64, texto: &str) -> Result<(), Falla> {
        relay_git::GhCli
            .comentar(proyecto, pr, texto)
            .map_err(falla_forja)
    }

    fn cerrar_pr(&mut self, proyecto: &str, pr: u64, comentario: &str) -> Result<(), String> {
        relay_git::GhCli.cerrar_pr(proyecto, pr, comentario)
    }

    fn retirar_pr(&mut self, proyecto: &str, pr: u64, comentario: &str) -> Result<bool, String> {
        relay_git::retirar_pr(&mut relay_git::GhCli, proyecto, pr, comentario)
    }

    fn tope_quieta_s(&self, proyecto: &str) -> f64 {
        if let Some(tope) = self.tope_quieta.borrow().get(proyecto) {
            return *tope;
        }
        let tope = relay_engine_base::pr_quieta::tope_s(Self::topes(proyecto).pr_quieta_min);
        self.tope_quieta
            .borrow_mut()
            .insert(proyecto.to_string(), tope);
        tope
    }

    fn espera_firma(
        &self,
        proyecto: &str,
        pr: u64,
        head: &str,
        ahora: f64,
    ) -> Option<relay_engine::revisores::EsperaPr> {
        // The same reader `aprobar` and the signature request use: the
        // round's own clock, lens selection and the PR's orders.
        let project = Path::new(proyecto);
        let cfg = relay_config::proyecto::leer(project).ok()?;
        let revisores = cfg.revisores.as_ref()?;
        let zonas = cfg
            .firma
            .as_ref()
            .map(|f| f.zonas.as_slice())
            .unwrap_or(&[]);
        Some(relay_engine::revisores::espera_de_pr(
            &relay_engine::revisores::EsperaPrHead {
                root: &self.inbox,
                project,
                pr,
                head,
                cfg: revisores,
                zonas,
                git: &relay_git::arbol::GitCli,
            },
            ahora,
        ))
    }

    fn gate_rojo(&self, proyecto: &str, _pr: u64, head: &str) -> bool {
        let filas = self.filas_gate(proyecto);
        Self::gate_resultado(&filas, head, "rojo")
    }

    fn merge_en_cola(&self, proyecto: &str, pr: u64, head: &str) -> bool {
        let nombre = Path::new(proyecto)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let cola: Vec<_> = relay_gate::cola_io::leer(&self.gestion())
            .unwrap_or_default()
            .into_iter()
            .filter(|f| nombre.as_deref() == Some(f.proyecto.as_str()))
            .collect();
        relay_engine_entrega::merge_auto::merge_vivo(&cola, pr, head)
    }

    fn gate_verde(&self, proyecto: &str, _pr: u64, head: &str) -> bool {
        let filas = self.filas_gate(proyecto);
        Self::gate_resultado(&filas, head, "ok")
            || Self::gate_resultado(&filas, head, "ok-incremental")
    }

    fn firmado_pr(&self, pr: u64, head: &str) -> bool {
        self.firmas().iter().any(|f| {
            f.get("pr").and_then(Value::as_u64) == Some(pr)
                && f.get("sha").and_then(Value::as_str) == Some(head)
                && matches!(f.get("por").and_then(Value::as_str), Some("po" | "tecnica"))
        })
    }

    fn diff_vacio(&self, proyecto: &str, head: &str) -> Option<bool> {
        if head.is_empty() {
            return None;
        }
        Some(relay_engine_base::cierre_main::fusion_vacia(
            &GitCli,
            Path::new(proyecto),
            head,
        ))
    }
}

/// Writes `campos` over the current receipt, drops `quitar`, returns it as stored.
fn proyectar(
    inbox: &Path,
    id: &str,
    campos: Value,
    quitar: &[&str],
    cuando: &str,
) -> Result<Value, String> {
    let pid = relay_core::ids::PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    // FUENTE-UNICA-R4: read through the shared reader before opening the
    // base (which would create it): row first, legacy file gaps inside
    // relay-log answer for never-projected receipts.
    let mut actual = relay_engine_base::receipt_base::show(inbox, id)
        .ok_or_else(|| format!("{id}: sin recibo"))?;
    let mut base = relay_log::conectar(&relay_log::ruta_db(inbox)).map_err(|e| e.to_string())?;
    let mapa = actual.as_object_mut().ok_or("recibo sin objeto")?;
    for clave in quitar {
        mapa.remove(*clave);
    }
    for (clave, valor) in campos.as_object().into_iter().flatten() {
        mapa.insert(clave.clone(), valor.clone());
    }
    // The reader prefers the live `.delivery`: write back where it reads, not
    // to the state's suffix. A `lanzado` receipt in `.delivery` got its
    // resume count in `.json.claim`, read 1 every tick, and resumed one
    // delivered dev 18 times in 30 minutes (MEC_OP, 12-11). The `_ruta`
    // only carries that suffix now; the removed keys travel explicitly
    // below, so they stay removed even with no `.delivery` file.
    let viva = inbox.join(".lanzar").join(format!("{id}.delivery"));
    if viva.is_file() && !mapa.contains_key("_ruta") {
        mapa.insert("_ruta".to_string(), Value::from(viva.display().to_string()));
    }
    // CONS-MAQUINA R2: a legacy receipt with no stored projection is
    // seeded as history first (importer only); the projection below then
    // lands at most one typed transition.
    relay_engine_base::receipt_base::sembrar_si_sin_proyeccion(
        &mut base,
        inbox,
        &pid,
        &actual,
        cuando,
        "motor",
        relay_log::Origen::numerado(format!("motor-semilla/{id}")),
    )?;
    // `origen` is UNIQUE in `eventos`: el escritor lo numera dentro de
    // su transacción; un prefijo fijo hacía fallar toda proyección
    // posterior a la primera.
    relay_log::registrar_recibo_con_quitar(
        &mut base,
        inbox,
        &pid,
        &actual,
        quitar,
        cuando,
        "motor",
        relay_log::Origen::numerado(format!("motor-avanzar/{id}")),
    )
    .map_err(|e| e.to_string())
}

/// Production [`Efectos`]: receipts through `relay-log`, notices collected for the tick.
pub struct EfectosReal {
    pub inbox: PathBuf,
    pub cuando: String,
    pub avisos: Vec<Aviso>,
}

impl Efectos for EfectosReal {
    fn proyectar(
        &mut self,
        datos: &Value,
        campos: Value,
        quitar: &[&str],
    ) -> Result<Value, String> {
        let id = texto_lleno(datos, "id").ok_or("recibo sin id")?;
        proyectar(&self.inbox, id, campos, quitar, &self.cuando)
    }

    fn avisar(&mut self, buzon: &str, ticket: &str, hecho: Option<&str>, texto: &str) {
        self.avisos.push((
            buzon.to_string(),
            ticket.to_string(),
            hecho.map(str::to_string),
            texto.to_string(),
        ));
    }

    fn estado(&mut self, ticket: &str, texto: &str) {
        // FUENTE-UNICA-S7: the consultable constancy lives in the
        // `estado_avisos` table keyed by (clase, objeto, head), never in
        // the retired `.sesiones/estado-avisos.jsonl`.
        if let Ok(base) = relay_log::conectar(&relay_log::ruta_db(&self.inbox)) {
            let _ = relay_log::notice::import_state_notices(&base, &self.inbox);
            let _ = relay_log::notice::record_state(
                &base,
                &relay_log::notice::StateNotice {
                    clase: "estado",
                    objeto: ticket,
                    head: "",
                    texto,
                    ticket: Some(ticket).filter(|t| !t.is_empty()),
                    pr: None,
                    ts: &self.cuando,
                },
            );
        }
    }
}

/// Launch records usable by the motor: exactly one per id, with base and its branch.
pub fn entradas_unicas(registro: &[Value]) -> BTreeMap<String, Value> {
    let mut cuenta: BTreeMap<String, (usize, Value)> = BTreeMap::new();
    for e in registro {
        if let Some(id) = texto_lleno(e, "id") {
            let par = cuenta.entry(id.to_string()).or_insert((0, Value::Null));
            par.0 += 1;
            par.1 = e.clone();
        }
    }
    cuenta
        .into_iter()
        .filter(|(id, (n, e))| {
            let rama = texto_lleno(e, "branch").unwrap_or("");
            *n == 1
                && texto_lleno(e, "base").is_some()
                && (rama == format!("dev/{id}") || Some(rama) == texto_lleno(e, "rama_pr"))
        })
        .map(|(id, (_, e))| (id, e))
        .collect()
}

/// The motor rules as one tick step (`relay motor` daemon).
pub struct PasoMotor<'a> {
    pub runner: &'a mut dyn ChildRunner,
    pub relay: PathBuf,
    /// Open-PR listing shared with the reconciliar step of the same pass
    /// (set by the daemon tick; a step used alone lists on its own).
    pub listadas: Option<std::rc::Rc<relay_engine_servicio::forja_memo::ListadoForja>>,
}

impl Paso for PasoMotor<'_> {
    fn evento(&self) -> &'static str {
        "motor-avanzar"
    }

    fn forja_compartida(
        &mut self,
        lista: std::rc::Rc<relay_engine_servicio::forja_memo::ListadoForja>,
    ) {
        self.listadas = Some(lista);
    }

    fn pasar(&mut self, inbox: &Path, repo: &str, ahora: f64, cuando: &str) -> SalidaPaso {
        self.pasar_en(inbox, repo, ahora, cuando, None)
    }

    fn pasar_acotado(
        &mut self,
        inbox: &Path,
        repo: &str,
        ahora: f64,
        cuando: &str,
        alcance: &relay_engine_servicio::novedades::Alcance,
    ) -> SalidaPaso {
        self.pasar_en(inbox, repo, ahora, cuando, Some(alcance))
    }
}

impl PasoMotor<'_> {
    /// The motor rules over every receipt (`alcance` `None`), or only the
    /// receipts of the tickets in `alcance` (MOTOR-SIN-PASADA T1): a
    /// scoped pass runs the per-receipt rules and the launcher (a closed
    /// request frees a slot or a dependency) but not the time-driven
    /// sweeps — quiet PRs and idle PMs stay with the periodic pass.
    fn pasar_en(
        &mut self,
        inbox: &Path,
        repo: &str,
        ahora: f64,
        cuando: &str,
        alcance: Option<&relay_engine_servicio::novedades::Alcance>,
    ) -> SalidaPaso {
        let gestion = inbox
            .parent()
            .map_or_else(|| inbox.to_path_buf(), Path::to_path_buf);
        // GATE-PASO backstop: a lost wakeup (dead, hung or slow child)
        // stalls the queue with no bound, so every pass re-wakes the
        // drainer of each gestion with queued rows. Detached, never blocks
        // the tick; an empty queue spawns nothing.
        let marca_gate = Instant::now();
        relay_engine_entrega::gate_respaldo::pasar(&gestion, &self.relay);
        let ms_gate = marca_gate.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        if !relay_config::motor_encendido(Path::new(repo)) {
            // With requests queued the motivo lands in tick.log once per
            // episode (the cola_quieta signature dedups it); an empty
            // queue writes nothing.
            use relay_engine_base::lanzador::tick::Omitido;
            let motivo = relay_config::motivo_motor_apagado(Path::new(repo));
            let omitidos: Vec<Omitido> = relay_engine::lanzador::elegir::cola_pendiente(inbox)
                .iter()
                .map(|c| {
                    Omitido::new(
                        c.campo("id").or_else(|| c.campo("ticket")).unwrap_or(""),
                        motivo.clone(),
                    )
                })
                .collect();
            if !omitidos.is_empty() {
                let _ = relay_engine_base::lanzador::tick::cola_quieta(inbox, &omitidos);
            }
            return SalidaPaso::default();
        }
        let cfg = relay_config::leer(Path::new(repo)).ok();
        let po = relay_config::po_que_mergea(repo);
        let base = relay_engine_base::receipt_base::base(inbox);
        let recibos = recibos_de_pasada(base.as_ref(), inbox, repo, alcance);
        let mut entradas = entradas_unicas(&relay_log::launches_at(inbox));
        // One read of the boards per pass, only when an attempt asks.
        let mut deps: Option<relay_engine::proyeccion::armar::Dependencias> = None;
        for (id, d) in &recibos {
            let espera_resume = d.pointer("/espera/regla").and_then(Value::as_str)
                == Some(relay_engine::reacciones::RESUME);
            if texto_lleno(d, "status") != Some("lanzado") && !espera_resume {
                continue;
            }
            if let Some(e) = entradas.get_mut(id) {
                let ticket = avanzar::ticket_de(e, d, id).to_string();
                let deps = deps.get_or_insert_with(|| {
                    relay_engine::proyeccion::armar::Dependencias::leer(&gestion)
                });
                let de = json!(deps.abiertas(&ticket));
                if let Some(m) = e.as_object_mut() {
                    m.insert("de".into(), de);
                }
            }
        }
        let tickets = tickets_por_id(&entradas);
        let tope_s = cfg.as_ref().map_or(900.0, |c| c.topes.gate_tope_s);
        let mut efectos = EfectosReal {
            inbox: inbox.to_path_buf(),
            cuando: cuando.to_string(),
            avisos: Vec::new(),
        };
        let mut ctx = Contexto {
            inbox,
            ahora,
            po: &po,
            efectos: &mut efectos,
        };
        let mut hijo = crate::reconciliar::ChildTimer {
            inner: &mut *self.runner,
            ms: 0,
        };
        // The world and its rules live in this block so the child timer
        // can be read once every rule has run through it.
        let (cuenta, salidas_quieta, barrer_objetos, barrer_fallos, ms_quieta) = {
            let mundo = std::cell::RefCell::new(MundoReal {
                runner: &mut hijo,
                relay: self.relay.clone(),
                inbox: inbox.to_path_buf(),
                entradas: &entradas,
                cuando: cuando.to_string(),
                listadas: self
                    .listadas
                    .clone()
                    .unwrap_or_else(relay_engine_servicio::forja_memo::ListadoForja::compartido),
                conversaciones: RefCell::new(BTreeMap::new()),
                forja: RefCell::new(relay_engine_servicio::forja_memo::ForjaMemo::cargar(
                    &gestion,
                )),
                gates: RefCell::new(BTreeMap::new()),
                firmas_cache: RefCell::new(None),
                tope_quieta: RefCell::new(BTreeMap::new()),
            });
            let mut registrar = Registrar::new(&mundo, &recibos, &tickets);
            let mut reanudar = Reanudar::new(&mundo);
            let mut atascado = Stuck {
                mundo: &mundo,
                inbox: inbox.to_path_buf(),
            };
            let mut quieta = PrQuieta::new(&mundo);
            let mut cierre = CierreEntrega { mundo: &mundo };
            let cuenta = avanzar::pasar(
                &mut ctx,
                &recibos,
                &entradas,
                &|_| Proyecto {
                    encendido: true,
                    tope_s,
                },
                &mut [
                    &mut atascado,
                    &mut registrar,
                    &mut quieta,
                    &mut reanudar,
                    &mut cierre,
                ],
            );
            // PR-QUIETA: a `closed` receipt with a still-open, empty-diff PR
            // retires the PR on the forge (2026-12-10: 7 h open with an empty
            // diff and a `closed` receipt). The rule above never sees final
            // receipts, so this sweep reads them directly, fail closed.
            let antes_avisos = efectos.avisos.len();
            let marca_quieta = Instant::now();
            let salidas_quieta = if alcance.is_some() {
                Vec::new()
            } else {
                let cerrados = recibos_del_barrido(base.as_ref(), inbox, repo);
                PrQuieta::barrer(&cerrados, &mundo, &po, &mut efectos.avisos)
            };
            let ms_quieta = marca_quieta.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
            // The sweep reports through notices: a closed PR names its
            // ticket, a failed close names it too. Both are objects this
            // full-only sweep acted on.
            let barrer_objetos: Vec<String> = efectos.avisos[antes_avisos..]
                .iter()
                .map(|aviso| aviso.1.clone())
                .collect();
            let barrer_fallos: Vec<String> = efectos.avisos[antes_avisos..]
                .iter()
                .filter(|aviso| {
                    aviso
                        .2
                        .as_deref()
                        .is_some_and(|h| h.starts_with("pr-quieta:error"))
                })
                .map(|aviso| format!("pr_quieta {}: {}", aviso.1, aviso.3))
                .collect();
            (
                cuenta,
                salidas_quieta,
                barrer_objetos,
                barrer_fallos,
                ms_quieta,
            )
        };
        let ms_hijo = hijo.ms;
        // LANZAR (corte A): one native launch tick when the `lanzables`
        // projection leaves a row unblocked. Same tick `relay lanzar` runs,
        // once per motor tick: single launcher under the queue lock, quota,
        // `Harness::lanzar`, receipt. A blocked board or a full quota
        // launches nothing.
        let filas = filas_lanzables(inbox, cuando);
        let mut vista = BTreeSet::new();
        let git = GitCli;
        let mut lanzamiento = TickReal {
            root: inbox,
            gestion,
            project: Some(PathBuf::from(repo)),
            relay: Some(&self.relay),
            git: &git,
            tienda: relay_harness::fabrica::tienda(),
            candado: None,
            candado_maquina: None,
            candado_ms: 0,
        };
        // LANZAR-AUTO in the motor: a launchable row nobody enqueued is
        // enqueued here, the same `lanzar_auto` `relay lanzar` runs. Only
        // that CLI called it, and only the PMs' plugin ran the CLI: with
        // the PMs gone a ready ticket waited for the supervisor
        // (2026-12-21: CAUSAS-Y-DESCARTE and RETIRO-PMS-CODIGO idle over
        // ten minutes with the dev quota at 0/6).
        if relay_engine::reglas::lanzar_first(&filas).is_some() {
            let puerto = relay_engine::lanzador::encolar::PuertoHarness::new(
                inbox,
                lanzamiento.tienda.clone(),
            );
            relay_engine_entrega::lanzador::auto::lanzar_auto(
                inbox,
                Some(Path::new(repo)),
                Some(&self.relay),
                &puerto,
            );
        }
        let pendiente = !relay_engine::lanzador::elegir::cola_pendiente(inbox).is_empty();
        let marca_lanzar = Instant::now();
        let lanzo = matches!(
            relay_engine::reglas::lanzar_tick(&mut lanzamiento, &filas, &mut vista, pendiente),
            relay_engine::lanzador::uno::Resultado::Lanzado(_)
        );
        let ms_lanzar = marca_lanzar.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
        let ms_candado_lanzar = lanzamiento.candado_ms;
        let mut salidas = if lanzo {
            vec![format!("motor: lanzó un pedido en {}", inbox.display())]
        } else if cuenta.avance {
            vec![format!("motor: pasada con cambios en {}", inbox.display())]
        } else {
            Vec::new()
        };
        // Failures are counted from the rules themselves, never from the
        // lines written: a pass with no effects counts zero correct.
        let ok_quieta = salidas_quieta.len() as u32;
        salidas.extend(salidas_quieta);
        salidas.extend(cuenta.fallos.iter().cloned());
        let fallidos = cuenta.fallidas + barrer_fallos.len() as u32;
        let mut fallos = cuenta.fallos.clone();
        fallos.extend(barrer_fallos);
        let mut objetos = cuenta.objetos;
        objetos.extend(barrer_objetos);
        let mut ms_regla = cuenta.ms_regla;
        *ms_regla.entry("gate_respaldo".to_string()).or_default() += ms_gate;
        if alcance.is_none() {
            *ms_regla.entry("pr_quieta".to_string()).or_default() += ms_quieta;
        }
        *ms_regla.entry("lanzar".to_string()).or_default() += ms_lanzar;
        SalidaPaso {
            lineas: salidas,
            avisos: efectos.avisos,
            ok: cuenta.aplicadas + ok_quieta + u32::from(lanzo),
            fallidos,
            omitidos: 0,
            esperas: cuenta.esperas,
            objetos,
            fallos,
            ms_regla,
            ms_hijo,
            ms_candado: cuenta.ms_candado + ms_candado_lanzar,
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use relay_engine::avanzar::Regla;
    use relay_engine_entrega::testkit::FakeWorld;

    fn inbox_con(filas: &[(&str, Value)]) -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let inbox = tmp.path().join("gestion").join("inbox");
        std::fs::create_dir_all(&inbox).expect("inbox");
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
        for (id, datos) in filas {
            base.execute(
                "INSERT INTO recibos(id, datos, huella, sufijo, ts) \
                 VALUES(?1, ?2, 'h', '.delivery', '2026-12-18T00:00:00Z')",
                rusqlite::params![id, datos.to_string()],
            )
            .expect("fila");
        }
        (tmp, inbox)
    }

    fn ids(recibos: &[(String, Value)]) -> Vec<&str> {
        recibos.iter().map(|(id, _)| id.as_str()).collect()
    }

    #[derive(Default)]
    struct EfectosNulos;

    impl Efectos for EfectosNulos {
        fn proyectar(
            &mut self,
            datos: &Value,
            campos: Value,
            quitar: &[&str],
        ) -> Result<Value, String> {
            let mut actual = datos.clone();
            let mapa = actual.as_object_mut().ok_or("no es objeto")?;
            for clave in quitar {
                mapa.remove(*clave);
            }
            if let Some(nuevos) = campos.as_object() {
                for (clave, valor) in nuevos {
                    mapa.insert(clave.clone(), valor.clone());
                }
            }
            Ok(actual)
        }
        fn avisar(&mut self, _buzon: &str, _ticket: &str, _hecho: Option<&str>, _texto: &str) {}
        fn estado(&mut self, _ticket: &str, _texto: &str) {}
    }

    /// The registry names the project through a symbolic link and the
    /// receipts carry its real directory: both reads still find them, and
    /// a receipt of another project stays out.
    #[test]
    fn a_project_registered_through_a_link_keeps_its_receipts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real = tmp.path().join("real");
        let other = tmp.path().join("other");
        let link = tmp.path().join("link");
        std::fs::create_dir(&real).expect("real");
        std::fs::create_dir(&other).expect("other");
        relay_core::fs::enlazar_dir(&real, &link).expect("link");
        let (_tmp, inbox) = inbox_con(&[
            (
                "T-UNO--PM-z--1",
                json!({"status": "delivered", "project": real.to_string_lossy()}),
            ),
            (
                "T-DOS--PM-z--2",
                json!({"status": "closed", "pr": 7, "project": real.to_string_lossy()}),
            ),
            (
                "T-TRES--PM-z--3",
                json!({"status": "delivered", "project": other.to_string_lossy()}),
            ),
        ]);
        let base = relay_engine_base::receipt_base::base(&inbox);
        let repo = link.to_string_lossy();
        let pass = recibos_de_pasada(base.as_ref(), &inbox, &repo, None);
        assert_eq!(ids(&pass), vec!["T-UNO--PM-z--1"]);
        let sweep = recibos_del_barrido(base.as_ref(), &inbox, &repo);
        assert_eq!(ids(&sweep), vec!["T-DOS--PM-z--2"]);
    }

    /// The pass only sees live receipts; the PR sweep gets the closed ones
    /// from the same base, with the ticket grafted, so a closed receipt
    /// still reaches `PrQuieta::barrer` and its empty PR is closed.
    #[test]
    fn the_sweep_gets_the_closed_receipts_the_pass_leaves_out() {
        let (_tmp, inbox) = inbox_con(&[
            (
                "T-UNO--PM-z--1",
                json!({"status": "closed", "pr": 7, "pr_head": "h7", "project": "/repo"}),
            ),
            (
                "T-DOS--PM-z--2",
                json!({"status": "delivered", "pr": 8, "pr_head": "h8", "project": "/repo"}),
            ),
        ]);
        let base = relay_engine_base::receipt_base::base(&inbox);
        let pasada = recibos_de_pasada(base.as_ref(), &inbox, "/repo", None);
        assert_eq!(ids(&pasada), vec!["T-DOS--PM-z--2"]);
        assert_eq!(
            pasada[0].1["ticket"], "T-DOS",
            "the pass gets the grafted ticket"
        );
        let cerrados = recibos_del_barrido(base.as_ref(), &inbox, "/repo");
        assert_eq!(ids(&cerrados), vec!["T-UNO--PM-z--1"]);
        assert_eq!(
            cerrados[0].1["ticket"], "T-UNO",
            "graft like root-based readers"
        );
        let mundo = RefCell::new(FakeWorld {
            open_prs: Some(BTreeSet::from([7])),
            empty_diff: Some(BTreeSet::from(["h7".to_string()])),
            ..FakeWorld::default()
        });
        let mut avisos = Vec::new();
        let lineas = PrQuieta::barrer(&cerrados, &mundo, "PM-z", &mut avisos);
        assert_eq!(
            mundo.borrow().closed,
            vec![7],
            "the closed receipt's empty PR is closed"
        );
        assert_eq!(lineas.len(), 1);
        assert_eq!(avisos.len(), 1);
        assert_eq!(avisos[0].1, "T-UNO");
    }

    /// Return: `exigir_unica_cabeza` marks the superseded attempt before the
    /// new PR is registered, so a failed registration leaves the pointer on a
    /// receipt the next pass must still see. The pass hands it to `Registrar`,
    /// the single closer, and the old open PR closes.
    #[test]
    fn the_pass_hands_registrar_the_superseded_receipt_and_its_pr_closes() {
        let (_tmp, inbox) = inbox_con(&[
            (
                "T-UNO--PM-z--1",
                json!({"id": "T-UNO--PM-z--1", "status": "superseded",
                       "superseded_by": "T-UNO--PM-z--2", "pr": 40, "project": "/repo"}),
            ),
            (
                "T-UNO--PM-z--2",
                json!({"id": "T-UNO--PM-z--2", "status": "delivered",
                       "commit": "c1", "project": "/repo"}),
            ),
        ]);
        let base = relay_engine_base::receipt_base::base(&inbox);
        let pasada = recibos_de_pasada(base.as_ref(), &inbox, "/repo", None);
        assert!(
            ids(&pasada).contains(&"T-UNO--PM-z--1"),
            "the pass keeps the superseded receipt that carries its pointer: {:?}",
            ids(&pasada)
        );
        let entradas: BTreeMap<String, Value> = [(
            "T-UNO--PM-z--2".to_string(),
            json!({"id": "T-UNO--PM-z--2", "ticket": "T-UNO", "pm": "PM-z",
                   "project": "/repo", "branch": "dev/T-UNO--PM-z--2"}),
        )]
        .into();
        let tickets = tickets_por_id(&entradas);
        let mundo = RefCell::new(FakeWorld {
            open: Some(true),
            secured: Some((42, "f00d".into())),
            open_prs: Some(BTreeSet::from([7])),
            empty_diff: Some(BTreeSet::from(["h7".to_string()])),
            ..FakeWorld::default()
        });
        let mut efectos = EfectosNulos;
        let mut ctx = Contexto {
            inbox: &inbox,
            ahora: 1_000_000.0,
            po: "claude",
            efectos: &mut efectos,
        };
        let mut registrar = Registrar::new(&mundo, &pasada, &tickets);
        let entry = &entradas["T-UNO--PM-z--2"];
        let mut datos = pasada
            .iter()
            .find(|(id, _)| id == "T-UNO--PM-z--2")
            .map(|(_, datos)| datos.clone())
            .expect("the new receipt");
        assert!(registrar
            .aplica(&mut ctx, entry, &mut datos)
            .expect("aplica"));
        registrar
            .avanzar(&mut ctx, entry, &mut datos)
            .expect("avanza");
        assert_eq!(
            mundo.borrow().closed,
            vec![40],
            "the superseded attempt's open PR is closed"
        );
    }
}
