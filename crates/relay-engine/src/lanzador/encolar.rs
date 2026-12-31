//! `relay inbox lanzar`. Validates the request, decides under the queue lock whether the ticket
//! already has an open request (`vida::estado` with the harness port) and
//! writes `<id>.json` plus its `encolado` receipt. A retry supersedes the
//! ticket's `.blocked` requests.

use crate::lanzador::encolar_reglas::validar;
use relay_engine_base::cola_lanzar::{pedido_abierto, EntradaCola};
use relay_engine_base::lanzador::tick::qdir;
use relay_engine_base::vida::{estado, Observado};
use relay_engine_base::vida_lecturas::{procesados, Lecturas};
use relay_request::recibo_escritor::{actualizar, Cambio};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What enqueuing asks of the harness.
pub trait Puerto {
    /// `Some(running)` for an entry with a session; `None` unobservable.
    fn corriendo(&self, entry: &Value) -> Option<bool>;
    /// `ocupada`/`inactiva`/`muerta` of a session, `None` unobservable.
    fn estado(&self, sid: &str) -> Option<&'static str>;
    /// The last turn of `sid` ended `succeeded`.
    fn turno_ok(&self, sid: &str) -> bool;
    /// A running session that never worked (`nacio_muerta`): it frees its ticket.
    fn nacio_muerta(&self, _entry: &Value) -> bool {
        false
    }
    /// The agent's own latest report of `sid` (ESTADO-POR-HOOKS), `None`
    /// when it never reported.
    fn reporte(&self, _sid: &str) -> Option<relay_log::estado_agente::Reporte> {
        None
    }
}

/// One `relay inbox lanzar` call.
pub struct Pedido<'a> {
    pub root: &'a Path,
    pub ticket: &'a str,
    pub prompt: &'a str,
    pub sender: Option<&'a str>,
    pub retry: bool,
    /// Closed retry cause (RETRY-CAUSA-REVISION): the review list
    /// ([`relay_log::REVISION_CAUSES`]), required when `retry`. `None`
    /// inherits the previous request's `Devuelto` cause when it parses.
    pub cause: Option<&'a str>,
    /// `--retry <sha>`: the rescued commit the new worktree resumes at.
    /// `None` is a plain request (or a bare `--retry` that only supersedes).
    pub retry_sha: Option<&'a str>,
    pub project: Option<&'a str>,
    pub harness: Option<&'a str>,
    /// Model this one request runs on, over `[roles.dev].modelo`.
    pub modelo: Option<&'a str>,
    /// REWORK-POR-MOTOR: the returned order this launch is the next attempt
    /// of. The queue entry keeps that id (order = attempt chain), so the
    /// launcher resumes it as the last `Reintentado` intento.
    pub rework: Option<&'a str>,
}

pub(crate) fn s<'v>(v: &'v Value, k: &str) -> Option<&'v str> {
    v.get(k).and_then(Value::as_str).filter(|t| !t.is_empty())
}

/// Current local instant (`YYYY-MM-DDTHH:MM:SS±HH:MM`) computed
/// in-process — the same base `stamp_local` uses. No `date` child is
/// launched, so this also works on Windows, where there is no `date`.
fn ahora_local() -> String {
    let epoch = relay_core::entorno::epoch_now() as i64;
    relay_core::tiempo::instante_local_de(epoch, relay_core::entorno::local_offset_at(epoch))
}

/// The `date +%Y%m%d%H%M%S` shape of an [`ahora_local`] stamp: date and
/// time with every separator stripped.
fn sello_compacto_de(instante_local: &str) -> String {
    instante_local
        .get(..19)
        .unwrap_or_default()
        .replace(['-', ':', 'T'], "")
}

/// The `date +"%Y-%m-%d %H:%M %z"` shape of an [`ahora_local`] stamp:
/// space instead of `T`, minutes only, offset without its colon.
fn hora_legible_de(instante_local: &str) -> String {
    format!(
        "{} {} {}",
        instante_local.get(..10).unwrap_or_default(),
        instante_local.get(11..16).unwrap_or_default(),
        instante_local
            .get(19..)
            .unwrap_or_default()
            .replace(':', ""),
    )
}

pub(crate) fn real(p: &Path) -> PathBuf {
    relay_core::fs::canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

/// `_infer_expected`: `<epic>/reports/<T>.md` from the prompt's epic folder.
/// Components, never text: a Windows prompt path is spelled with `\`, so
/// searching the display string for `/epic-` missed it and dropped the field.
fn esperado(ticket: &str, prompt: &Path) -> Option<String> {
    let mut componentes = prompt.components().peekable();
    let mut primero = true;
    while let Some(componente) = componentes.next() {
        let epic = componente.as_os_str().to_string_lossy();
        // Not the first component: the epic folder lives under a parent
        // (the old `/epic-` search required that leading separator).
        if !primero && epic.starts_with("epic-") && componentes.peek().is_some() {
            return Some(format!("{epic}/reports/{ticket}.md"));
        }
        primero = false;
    }
    None
}

/// The sources [`estado_de`] decides over, read once for a whole pass
/// (LANZAR-SIN-RECORRER-TODO): the queue/gate/signatures read
/// ([`Lecturas`]), the processed sessions, one connection for the receipts
/// and the launch-log ids as a set. Building it is the only reading; the
/// decision itself never touches the disk beyond the receipt lookup
/// through that connection. When the event base file exists but does not
/// open, [`Fuentes::error_base`] names it (the connection stays `None`,
/// so a legacy-file fallback still answers for direct callers;
/// `lanzar_auto` refuses the pass instead).
pub struct Fuentes {
    root: PathBuf,
    lecturas: Lecturas,
    procesados: BTreeSet<String>,
    base: Option<rusqlite::Connection>,
    ids: BTreeSet<String>,
    error_base: Option<String>,
}

impl Fuentes {
    /// Reads every source of `root` once; `ids` is the launch-log id set.
    #[must_use]
    pub fn leer(root: &Path, ids: BTreeSet<String>) -> Self {
        let ruta = relay_log::ruta_db(root);
        let (base, error_base) = if !ruta.is_file() {
            (None, None)
        } else {
            match relay_log::conectar(&ruta) {
                Ok(base) => (Some(base), None),
                Err(error) => (
                    None,
                    Some(format!(
                        "base de eventos {} no abre: {error}",
                        ruta.display()
                    )),
                ),
            }
        };
        Self {
            root: root.to_path_buf(),
            lecturas: Lecturas::leer(root),
            procesados: procesados(root),
            base,
            ids,
            error_base,
        }
    }

    /// [`Fuentes::leer`] with the id set taken from a launch `log`.
    #[must_use]
    pub fn desde_log(root: &Path, log: &[Value]) -> Self {
        let ids = log
            .iter()
            .filter_map(|e| s(e, "id").map(str::to_string))
            .collect();
        Self::leer(root, ids)
    }

    /// Why the event base does not open, when its file exists.
    #[must_use]
    pub fn error_base(&self) -> Option<&str> {
        self.error_base.as_deref()
    }
}

/// The motor state of one entry (`store.estado_recibo`) over sources
/// already read ([`Fuentes`]): one decision function, no re-reading copy.
pub fn estado_de(e: &Value, fuentes: &Fuentes, p: &dyn Puerto) -> String {
    let (pid, ticket) = (s(e, "id"), s(e, "ticket"));
    // Shared reader over the caller's one connection (row first, legacy
    // gaps inside relay-log).
    let recibo =
        pid.and_then(|x| relay_log::receipt_at_en(fuentes.base.as_ref(), &fuentes.root, x));
    let o = Observado {
        recibo: recibo.as_ref(),
        en_cola: &|| fuentes.lecturas.en_cola(pid, ticket),
        lanzado: &|| pid.is_some_and(|x| fuentes.ids.contains(x)),
        en_gate: &|| fuentes.lecturas.en_gate(pid, ticket),
        procesado: &|sid| fuentes.procesados.contains(sid),
        firmado: &|pr| fuentes.lecturas.firmado(pr),
        corriendo: &|| p.corriendo(e),
        nacio_muerta: &|| p.nacio_muerta(e),
    };
    estado(e, &o).0.nombre().to_string()
}

/// Queue entries of `ticket` at the given stages, served from the table:
/// fileless rows answer, legacy files without a row still fill the gaps,
/// ordered by name.
fn cola_de(root: &Path, ticket: &str, sufijos: &[&str]) -> Vec<(PathBuf, Value)> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    relay_log::show_queue(base.as_ref(), root)
        .into_iter()
        .filter(|e| sufijos.contains(&e.suffix.as_str()))
        .filter(|e| s(&e.data, "ticket") == Some(ticket))
        .map(|e| (e.path, e.data))
        .collect()
}

fn id_de(ruta: &Path, v: &Value) -> String {
    s(v, "id").map_or_else(
        || {
            let n = ruta.file_name().unwrap_or_default().to_string_lossy();
            n.split(".json").next().unwrap_or("").to_string()
        },
        str::to_string,
    )
}

/// `pedido_abierto` over the gathered entries, ignoring `excluir`: a rework
/// relaunches the very order its queue entry is for, so that order never
/// blocks itself.
pub fn abierto_sin(
    root: &Path,
    ticket: &str,
    retry: bool,
    p: &dyn Puerto,
    excluir: Option<&str>,
) -> Option<String> {
    let log = relay_log::launches_at(root);
    // Fresh sources on every call: under `encolar`'s launch lock this
    // never reuses a snapshot taken earlier in the pass (LANZAR-SIN-RECORRER-TODO 3).
    let fuentes = Fuentes::desde_log(root, &log);
    let sufijos: &[&str] = if retry {
        &[".json", ".json.claim"]
    } else {
        &[".json", ".json.claim", ".json.blocked"]
    };
    // Review requests share the queue but are not dev requests of the
    // ticket: they never make it look "already open" (nor block a retry).
    let cola: Vec<EntradaCola> = cola_de(root, ticket, sufijos)
        .iter()
        .filter(|(_, v)| !crate::revisores::es_revision(v))
        .filter(|(r, v)| Some(id_de(r, v).as_str()) != excluir)
        .map(|(r, v)| EntradaCola {
            id: id_de(r, v),
            ticket: Some(ticket.into()),
            estado: estado_de(v, &fuentes, p),
        })
        .collect();
    let resueltos: Vec<EntradaCola> = log
        .iter()
        .filter(|e| s(e, "ticket") == Some(ticket) && !crate::revisores::es_revision(e))
        .filter(|e| s(e, "id") != excluir)
        .map(|e| EntradaCola {
            id: s(e, "id").unwrap_or("").into(),
            ticket: Some(ticket.into()),
            estado: estado_de(e, &fuentes, p),
        })
        .collect();
    if let Some(id) = pedido_abierto(&cola, &resueltos, ticket, retry) {
        return Some(id);
    }
    // A parked order's receipt reads terminal while the machine still
    // waits (`Escalated`, or `Devuelto` with its rework on the way): the
    // stored projection decides, in the one place both launch paths ask.
    // A retry relaunches over it as before, so it never blocks here.
    if retry {
        return None;
    }
    let mut ids: Vec<String> = cola
        .iter()
        .chain(resueltos.iter())
        .map(|e| e.id.clone())
        .collect();
    ids.dedup();
    crate::proyeccion::recibos::pedido_bloqueado_en_proyeccion(root, &ids)
}

/// `_review_pending`: a fresh report, or a succeeded last turn whose dev
/// is gone. Whether it is gone is [`crate::reacciones::viveza_de`]'s answer
/// (VIVEZA-RESTO): an idle session whose recorded process still runs is
/// still working, and an unobservable one proves nothing.
fn revision_pendiente(root: &Path, e: &Value, p: &dyn Puerto) -> bool {
    if let (Some(exp), Some(ts)) = (s(e, "expected"), s(e, "ts")) {
        let reporte = real(root).parent().unwrap_or(root).join(exp);
        let desde = relay_core::tiempo::parsear_iso(ts);
        let mtime = std::fs::metadata(&reporte)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64());
        if let (Some(d), Some(m)) = (desde, mtime) {
            if m >= d {
                return true;
            }
        }
    }
    s(e, "session")
        .is_some_and(|sid| viveza(e, p) == crate::reacciones::Viveza::Muerta && p.turno_ok(sid))
}

/// The one liveness answer for a launch entry, through `p`.
fn viveza(e: &Value, p: &dyn Puerto) -> crate::reacciones::Viveza {
    crate::reacciones::viveza_de(
        e,
        Some(p),
        relay_core::proceso::viva,
        relay_core::proceso::sigue,
    )
}

fn cambio(a: &str, datos: Map<String, Value>) -> Cambio {
    Cambio {
        a: Some(a.into()),
        datos,
        ..Cambio::default()
    }
}

/// Whether the predecessor already delivered (typed `Entregado` or later).
/// The stored projection is authoritative when one exists; a legacy
/// receipt without history falls back to its raw `status`.
fn con_entrega(root: &Path, pid: &str, status: Option<&str>) -> bool {
    use relay_core::estado::Estado as EstadoMaquina;
    if let Some(base) = relay_engine_base::receipt_base::base(root) {
        if let Ok(pid_t) = relay_core::ids::PedidoId::nuevo(pid) {
            if let Ok(Some(p)) = relay_log::proyeccion::leer(&base, &pid_t) {
                return matches!(
                    p.estado(),
                    EstadoMaquina::Entregado
                        | EstadoMaquina::EnRevision
                        | EstadoMaquina::PrAbierta { .. }
                        | EstadoMaquina::Approved { .. }
                        | EstadoMaquina::EnColaMerge
                        | EstadoMaquina::Mergeado
                );
            }
        }
    }
    matches!(
        status.map(relay_log::consultas::normalizar),
        Some(
            "en_gate"
                | "delivered"
                | "entregado"
                | "verified"
                | "registrado"
                | "firmado"
                | "integrado"
                | "mergeado"
        )
    )
}

/// `_superseder_bloqueado`: the `.blocked` request goes terminal with the
/// relaunch cause (RELANZAR-MOTIVO), so the per-day reader can count it.
///
/// The landing state follows whether the predecessor delivered
/// (RETRY-DESDE-TRABAJANDO): with a delivery it is returned
/// (`Devuelto`/`superseded`, valid from `Entregado` on); without one —
/// `Encolado`, `Trabajando`, `Detenido` or `Caido` — it is discarded
/// (`Descartado`/`descartado`, valid from every pre-delivery state, and
/// the truth: there was no delivery to return). The table is not loosened;
/// the event is chosen to fit the state the predecessor is actually in.
pub fn superseder(root: &Path, pid: &str, nuevo: &str, cause: Option<&str>) -> Result<(), String> {
    let doc = relay_engine_base::receipt_base::show(root, pid);
    let actual = doc
        .as_ref()
        .and_then(|r| s(r, "status").map(str::to_string));
    if actual
        .as_deref()
        .is_some_and(relay_log::consultas::es_final)
    {
        let _ = std::fs::remove_file(qdir(root).join(format!("{pid}.json.blocked")));
        return Ok(());
    }
    let destino = if con_entrega(root, pid, actual.as_deref()) {
        "superseded"
    } else {
        "descartado"
    };
    let mut d = Map::new();
    d.insert("superseded_by".into(), json!(nuevo));
    match cause {
        Some(cause) => {
            d.insert("causa".into(), json!(cause));
        }
        None => {
            // The typed terminal event (`Devuelto`/`Descartado`) demands a
            // motivo; when the caller relaunches without one (plain
            // relaunch, PR inheritance) and the receipt carries none of
            // motivo/causa/error, stamp the replacement itself as motivo.
            let tiene_motivo = ["motivo", "causa", "error"].iter().any(|k| {
                doc.as_ref()
                    .and_then(|v| v.get(*k))
                    .and_then(Value::as_str)
                    .is_some_and(|t| !t.is_empty())
            });
            if !tiene_motivo {
                d.insert("motivo".into(), json!(format!("reemplazado por {nuevo}")));
            }
        }
    }
    actualizar(root, pid, &cambio(destino, d), "lanzar")?;
    // The transition landed in the table: retire the blocked compat file so
    // the queue enumeration cannot resurrect the superseded stage.
    let _ = std::fs::remove_file(qdir(root).join(format!("{pid}.json.blocked")));
    // The transition frees what the request owned, as `entregar` does: a
    // superseded worktree has nobody left to work in it (RESOURCES-LIFECYCLE).
    let puerto = crate::recursos::puerto_real(root);
    crate::recursos::on_terminal(root, pid, &relay_git::arbol::GitCli, Some(&puerto));
    Ok(())
}

/// Whether `pid` already stands final: the stored projection through
/// [`relay_log::proyectar_recibo::estado_legacy`] and the one final-state
/// owner ([`relay_log::consultas::es_final`]), falling back to the
/// receipt's raw `status` for a legacy receipt with no projection.
fn recibo_ya_final(root: &Path, pid: &str) -> bool {
    if let Some(estado) = crate::proyeccion::recibos::estado_proyectado(root, pid) {
        return relay_log::consultas::es_final(relay_log::proyectar_recibo::estado_legacy(&estado));
    }
    relay_engine_base::receipt_base::show(root, pid)
        .and_then(|r| s(&r, "status").map(str::to_string))
        .is_some_and(|e| relay_log::consultas::es_final(&e))
}

/// Retire a predecessor for `encolar`: if it went final between the list
/// snapshot and the retirement — its reviewer finished in between, and
/// the write refuses the now-terminal receipt — it counts as already
/// retired instead of sinking a launch whose row is already published.
/// The decision reads the projected state ([`recibo_ya_final`]), never
/// the error text; any other failure stays an error.
fn superseder_previo(
    root: &Path,
    pid: &str,
    nuevo: &str,
    cause: Option<&str>,
) -> Result<(), String> {
    match superseder(root, pid, nuevo, cause) {
        Ok(()) => Ok(()),
        Err(_) if recibo_ya_final(root, pid) => {
            let _ = std::fs::remove_file(qdir(root).join(format!("{pid}.json.blocked")));
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Work worth rescuing in an earlier request (C1): a receipt that already
/// carries a commit (delivered, integrated, …), a dirty worktree, or commits
/// of the worktree over its launch base. Pure over the entry except for the
/// read-only `git` probes; a missing worktree means nothing to rescue only
/// when the receipt carries no commit either.
///
/// `hasta` is the base the relaunch resumes at (AVISO-HEAD-VIGENTE): when the
/// old tip is an ancestor of it, that tip is already carried and only a
/// dirty tree or commits beyond `hasta` still count as work to rescue.
#[must_use]
pub fn trabajo_por_rescatar(root: &Path, entry: &Value, hasta: Option<&str>) -> bool {
    let pid = s(entry, "id").unwrap_or("");
    let dir = s(entry, "directory").unwrap_or("");
    let existe = !dir.is_empty() && Path::new(dir).exists();
    let sucio = || {
        existe
            && relay_core::entorno::entorno_git()
                .args([
                    "-C",
                    dir,
                    "status",
                    "--porcelain",
                    "--untracked-files=all",
                    ":!target/",
                ])
                .output()
                .is_ok_and(|o| {
                    o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty()
                })
    };
    let recibo = (!pid.is_empty())
        .then(|| relay_engine_base::receipt_base::show(root, pid))
        .flatten();
    let punta = recibo.as_ref().and_then(|r| {
        ["commit", "pr_head"]
            .iter()
            .find_map(|k| r.get(*k).and_then(Value::as_str).filter(|v| !v.is_empty()))
    });
    // The worktree answers ancestry while it exists; its commit is in the
    // project's object store anyway, so a retired worktree still answers
    // from there (the retry may run after the old one was superseded).
    let proyecto = s(entry, "project")
        .or_else(|| {
            recibo
                .as_ref()
                .and_then(|r| r.get("project").and_then(Value::as_str))
        })
        .filter(|p| !p.is_empty());
    let repo = if existe {
        Some(Path::new(dir))
    } else {
        proyecto.map(Path::new).filter(|p| p.exists())
    };
    let cubierta = match (hasta, punta, repo) {
        (Some(base), Some(punta), Some(repo)) => {
            !sucio()
                && relay_git::ancestro(&relay_git::arbol::GitCli, repo, punta, base)
                    .unwrap_or(false)
        }
        _ => false,
    };
    if punta.is_some() && !cubierta {
        return true;
    }
    if punta.is_none()
        && recibo
            .as_ref()
            .and_then(|r| r.get("pr"))
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 0)
    {
        return true;
    }
    if !existe {
        return false;
    }
    if sucio() {
        return true;
    }
    let base = hasta
        .filter(|b| !b.is_empty())
        .or_else(|| s(entry, "base").filter(|b| !b.is_empty()));
    let Some(base) = base else {
        return false;
    };
    relay_core::entorno::entorno_git()
        .args(["-C", dir, "rev-list", "--count", &format!("{base}..HEAD")])
        .output()
        .ok()
        .and_then(|o| {
            o.status
                .success()
                .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .and_then(|t| t.parse::<u64>().ok())
        .is_some_and(|n| n > 0)
}

/// Causa del `Devuelto` vigente del `ticket`: la causa de la devolución
/// vigente más reciente (`devolucion::previas`, LANZAR-TRAE-DEVOLUCION).
/// `None` significa sin herencia: el retry se rechaza con el uso exacto.
#[must_use]
pub fn causa_heredada(root: &Path, ticket: &str) -> Option<String> {
    relay_engine_base::lanzador::devolucion::previas(root, ticket, None)
        .into_iter()
        .next()
        .and_then(|d| relay_log::parse_revision_cause(&d.causa).map(str::to_string))
}

/// Causa derivada del último lanzamiento del `ticket` (CAUSA-DERIVADA): el
/// hecho ya registrado en su recibo (corte del vigía, texto de error del
/// proveedor, atasco, detención pedida). `None` cuando no hay hecho que la
/// nombre: el retry sigue rechazándose con el uso exacto.
fn causa_del_predecesor(root: &Path, ticket: &str) -> Option<String> {
    let log = relay_log::launches_at(root);
    let entry = log.iter().rev().find(|e| s(e, "ticket") == Some(ticket))?;
    let pid = s(entry, "id")?;
    let recibo = relay_engine_base::receipt_base::show(root, pid);
    let sesion = recibo
        .as_ref()
        .and_then(|r| r.get("session").and_then(Value::as_str))
        .map(str::to_string)
        .or_else(|| s(entry, "session").map(str::to_string))
        .unwrap_or_default();
    let detencion = recibo.as_ref().is_some_and(|r| {
        r.get("detencion").and_then(Value::as_str) == Some(crate::detencion::DETENIDO)
            || r.get("status")
                .and_then(Value::as_str)
                .is_some_and(|st| relay_log::consultas::normalizar(st) == "detenido")
    });
    let hechos = relay_log::causa_derivada::hechos(
        recibo.as_ref(),
        relay_log::causa_derivada::corte_del_vigia(root, &sesion),
        detencion,
        false,
    );
    relay_log::causa_derivada::derivar(&hechos).map(|c| c.nombre().to_string())
}

/// Tip a retry resumes at when the launch gives no `--retry SHA`: the
/// predecessor's delivered commit, else the tip of its `dev/<id>` branch.
/// The skill promises it («parte de la cabeza del intento anterior»), also
/// after `descartar --detener` kept the branch. `None` when no predecessor
/// recorded one (a first launch, or a branch already gone): the retry then
/// starts from the fresh main as before.
fn punta_del_intento(root: &Path, ticket: &str, log: &[Value]) -> Option<String> {
    let entry = log.iter().rev().find(|e| s(e, "ticket") == Some(ticket))?;
    let pid = s(entry, "id")?;
    let recibo = relay_engine_base::receipt_base::show(root, pid);
    let campo = |k: &str| {
        recibo
            .as_ref()
            .and_then(|r| s(r, k))
            .or_else(|| s(entry, k))
    };
    if let Some(commit) = campo("commit") {
        return Some(commit.to_string());
    }
    let (project, branch) = (campo("project")?, campo("branch")?);
    let salida = relay_core::entorno::entorno_git()
        .args([
            "-C",
            project,
            "rev-parse",
            "--verify",
            &format!("refs/heads/{branch}^{{commit}}"),
        ])
        .output()
        .ok()?;
    salida
        .status
        .success()
        .then(|| String::from_utf8_lossy(&salida.stdout).trim().to_string())
        .filter(|t| !t.is_empty())
}

/// The pre-enqueue checks that do not depend on the turn, with the
/// launcher's own functions: the board verdict of
/// [`crate::launch_check::rechazo_de_pedido`] (an open predecessor waits
/// in the launcher; it does not refuse the enqueue) and, only for a new
/// request, the base checks of [`crate::lanzador::comprobar::Reales`]
/// against fresh `origin/main` (`main_fresco`, as the launcher does: a
/// generated entry not yet committed there refuses here instead of
/// after the id was handed out). A failed fetch cannot judge and does
/// not refuse, as the launch itself retries its preparation then. A
/// retry or rework may run over the previous branch instead of `main`,
/// so its files check stays with the launcher's `prepare`.
pub fn comprobar_previo(q: &Pedido) -> Result<(), String> {
    // The retry-cause gate first, as in `encolar`: its refusal is the
    // exact usage, ahead of every validation below.
    causa_resuelta(q, q.retry || q.rework.is_some())?;
    let (_prompt, project) = validar(q, &relay_git::arbol::GitCli)?;
    let root = real(q.root);
    let retry = q.retry || q.rework.is_some();
    if let Some(gestion) = root.parent() {
        if let Some(r) =
            crate::launch_check::rechazo_de_pedido(gestion, q.ticket, Some(q.ticket), retry)
        {
            if !matches!(r, crate::launch_check::Rechazo::Abiertos { .. }) {
                return Err(r.mensaje(q.ticket));
            }
        }
    }
    if !retry {
        use crate::lanzador::preparar::Comprobaciones;
        let reales = crate::lanzador::comprobar::Reales {
            root: &root,
            git: &relay_git::arbol::GitCli,
        };
        if let Ok(main) = reales.main_fresco(&project) {
            reales.validar_base(&project, &main, &main)?;
        }
    }
    Ok(())
}

/// The closed cause of a retry (see [`encolar`]): the explicit `--causa`
/// when it parses, else the inherited or derived one; the exact usage
/// when a retry has none to count. Resolved before any validation, so
/// `comprobar_previo` asks the same gate in the same order.
fn causa_resuelta(q: &Pedido, retry: bool) -> Result<Option<String>, String> {
    let derivada: Option<String> = if retry && q.cause.is_none() {
        causa_heredada(q.root, q.ticket).or_else(|| causa_del_predecesor(q.root, q.ticket))
    } else {
        None
    };
    if !retry {
        return Ok(None);
    }
    Ok(match q.cause.and_then(relay_log::parse_revision_cause) {
        Some(cause) => Some(cause.to_string()),
        None => match derivada.as_deref() {
            Some(causa) => Some(causa.to_string()),
            None if q.rework.is_some() => None,
            None => return Err(relay_log::launch_usage()),
        },
    })
}

/// Enqueues the request and returns its id, or the refusal text.
pub fn encolar(q: &Pedido, p: &dyn Puerto) -> Result<String, String> {
    // A retry relaunches with a closed cause (RETRY-CAUSA-REVISION): the
    // review list, so rework after a `devuelve` keeps its real cause. The
    // explicit `--causa` wins when it parses; without one the previous
    // request's `Devuelto` cause is inherited, else the cause derived from
    // the recorded fact (CAUSA-DERIVADA). Without any the superseded event
    // could not be counted per day, so the retry is refused.
    // REWORK-POR-MOTOR: relaunching a returned order is a retry, but its
    // cause may be absent (the supervisor's return is free text): the order
    // keeps its id, so nothing is superseded and no cause is demanded.
    let retry = q.retry || q.rework.is_some();
    let cause = causa_resuelta(q, retry)?;
    let (prompt, project) = validar(q, &relay_git::arbol::GitCli)?;
    let root = real(q.root);
    // Read before the queue lock (it gathers the board), reported after the
    // open-order refusals: an order already queued is the first answer.
    let held = if retry {
        None
    } else {
        root.parent()
            .and_then(|gestion| crate::launch_check::held_refusal(gestion, q.ticket))
    };
    let qd = qdir(&root);
    std::fs::create_dir_all(&qd).map_err(|e| e.to_string())?;
    let (uniq, bloqueados, supersedables, conservados) = {
        let _candado = relay_request::candado::candado_lanzar(&root)?;
        let bloqueados: Vec<String> = if retry {
            cola_de(&root, q.ticket, &[".json.blocked"])
                .iter()
                .map(|(r, v)| id_de(r, v))
                .filter(|id| Some(id.as_str()) != q.rework)
                .collect()
        } else {
            Vec::new()
        };
        let log = relay_log::launches_at(&root);
        if retry {
            // RETRY-CON-DEV-VIVO: sin descarte bajo un dev vivo. La misma
            // viveza que el motor usa para `sin-dev-vivo`
            // (`efectos_motor::sesion_viva`, COMPROMISO-DEV-VIVO); nada de
            // lector nuevo. Ocurre antes de reservar el pedido nuevo y de
            // superseder nada, así que el rechazo no encola ni descarta.
            // A reviewer's session writes no code, so it holds no retry back.
            for e in log
                .iter()
                .filter(|e| s(e, "ticket") == Some(q.ticket) && !crate::revisores::es_revision(e))
            {
                let pid = s(e, "id").unwrap_or("");
                if pid.is_empty()
                    || Some(pid) == q.rework
                    || relay_log::consultas::es_final(&estado_crudo(&root, e))
                {
                    continue;
                }
                let doc = relay_engine_base::receipt_base::show(&root, pid);
                let sesion = doc
                    .as_ref()
                    .and_then(|d| d.get("session").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string();
                if !sesion.is_empty()
                    && doc.is_some_and(|d| crate::efectos_motor::sesion_viva(&root, &d))
                {
                    return Err(format!(
                        "retry rechazado: el pedido {pid} tiene su dev vivo (sesión {sesion}); espera a que termine o retíralo primero con `descartar --detener` (relay dev_worktree descartar <inbox> --pedido {pid} --causa <causa> --detener); nada se descarta bajo un dev vivo"
                    ));
                }
            }
        }
        if let Some(a) = abierto_sin(&root, q.ticket, retry, p, q.rework) {
            // An escalated order is the supervisor's to close, by hand:
            // the refusal names `relay resolve` (a `--retry` launch never
            // reaches this branch and proceeds as before).
            if !retry
                && matches!(
                    crate::proyeccion::recibos::estado_proyectado(&root, &a),
                    Some(relay_core::estado::Estado::Escalated { .. })
                )
            {
                return Err(format!(
                    "pedido escalado: el pedido {a} está Escalated y retiene el ticket {}; \
                     resuélvelo con `relay resolve {} {a} return \"<motivo>\"` o \
                     `relay resolve {} {a} discard \"<motivo>\"`; \
                     para relanzar el trabajo con --retry, como hasta ahora",
                    q.ticket,
                    root.display(),
                    root.display()
                ));
            }
            let entrada = log
                .iter()
                .find(|e| s(e, "id") == Some(&a))
                .filter(|e| s(e, "session").is_some());
            let detalle = match entrada.map(|e| (s(e, "session").unwrap_or(""), viveza(e, p))) {
                Some((sid, crate::reacciones::Viveza::Viva)) => format!(" con dev vivo {sid}"),
                Some((_, crate::reacciones::Viveza::NoConsultable(r))) => {
                    format!(" no observable ({})", r.as_str())
                }
                _ => String::new(),
            };
            return Err(format!(
                "en cola, no reintentes: ticket {} abierto en {a}{detalle}; míralo con `relay db pedido {a} --inbox {}`",
                q.ticket,
                root.display()
            ));
        }
        let ids: Vec<String> = log
            .iter()
            .filter_map(|e| s(e, "id").map(str::to_string))
            .collect();
        let previos: Vec<&Value> = log
            .iter()
            .filter(|e| s(e, "ticket") == Some(q.ticket))
            .filter(|e| s(e, "id") != q.rework)
            .filter(|e| !relay_log::consultas::es_final(&estado_crudo(&root, e)))
            .collect();
        if !retry
            && previos
                .last()
                .is_some_and(|e| revision_pendiente(&root, e, p))
        {
            return Err(format!("{} tiene una entrega pendiente de revisión; solo una devolución explícita del supervisor permite --retry", q.ticket));
        }
        if let Some(refusal) = held {
            return Err(refusal);
        }
        let sello = format!(
            "{}-{}",
            sello_compacto_de(&ahora_local()),
            std::process::id()
        );
        let base = format!("{}--{sello}", q.ticket);
        // A rework keeps its order's id: the attempt chain lives on it.
        let mut uniq = q.rework.map_or_else(|| base.clone(), str::to_string);
        if q.rework.is_none() {
            // A fileless table row owns its id too: the candidate id must be
            // free in the queue as served from the base, not only on disk.
            let base_ids: std::collections::BTreeSet<String> = {
                let base = relay_log::connect_if_present(&relay_log::ruta_db(&root));
                relay_log::show_queue(base.as_ref(), &root)
                    .iter()
                    .filter_map(|e| e.name.strip_suffix(&e.suffix).map(str::to_string))
                    .collect()
            };
            let mut n = 0;
            while qd.join(format!("{uniq}.json")).exists()
                || ids.contains(&uniq)
                || base_ids.contains(&uniq)
            {
                n += 1;
                uniq = format!("{base}-{n}");
            }
        }
        let mut data = json!({"id": uniq, "ticket": q.ticket, "prompt": prompt, "from": q.sender.unwrap_or(""),
            "created": hora_legible_de(&ahora_local()), "status": "pending", "retry": retry, "project": project, "harness": q.harness,
            "agente": relay_harness::cli_harness::uuid_sesion()});
        // Retry without an explicit SHA resumes at the previous attempt's
        // head, unless the retry works on an inherited PR branch (that branch
        // is the worktree's start already).
        let hereda_punta = q.retry
            && relay_engine_base::lanzador::rama_pr::reusar(
                &root,
                &json!({"retry": true, "ticket": q.ticket}),
            )
            .is_none();
        let retry_sha = q
            .retry_sha
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                hereda_punta
                    .then(|| punta_del_intento(&root, q.ticket, &log))
                    .flatten()
            });
        if let Some(sha) = retry_sha.as_deref() {
            data["retry_sha"] = json!(sha);
        }
        if let Some(modelo) = q.modelo.filter(|m| !m.is_empty()) {
            data["modelo"] = json!(modelo);
        }
        if let Some(e) = esperado(q.ticket, &prompt) {
            data["expected"] = json!(e);
        }
        let ruta = qd.join(format!("{uniq}.json"));
        // C1: a relaunch supersedes every earlier non-terminal request of the
        // ticket with nothing to rescue (no commit, clean worktree); one with
        // work stays and the supervisor gets a single notice naming it.
        let mut supersedables: Vec<String> = Vec::new();
        let mut conservados: Vec<String> = Vec::new();
        for e in previos {
            let Some(pid) = s(e, "id").map(str::to_string) else {
                continue;
            };
            // AVISO-HEAD-VIGENTE: a retry that resumes at the old tip already
            // carries its work (the probe sees `retry_sha`), and a reviewer's
            // request writes no code to rescue.
            if !crate::revisores::es_revision(e)
                && trabajo_por_rescatar(&root, e, retry_sha.as_deref())
            {
                conservados.push(pid);
            } else {
                supersedables.push(pid);
            }
        }
        // ENCOLAR-SIN-CARRERA: annotate `encolado` BEFORE publishing the
        // queue row, for a fresh launch and a rework alike, under the launch
        // lock already held. The annotation goes through the single queue
        // writer (`reserva::escribir` -> `registrar_recibo`, which decides
        // from the stored typed projection) to the `.delivery` stage: the
        // queue enumeration never serves `.delivery` rows, so no launcher
        // can take the order before the annotation has landed, and if the
        // annotation fails no takeable `.json` row is published at all. The
        // projection decides, not the legacy `status` in the stored row: a
        // rework's row still reads `delivered` after its `Reintentado`
        // event, and only the projection knows it already stands `Encolado`.
        // RECIBO-QUITA-CAMPOS: `data` is a fresh queue document, so the
        // stored attempt's un-named keys leave through `reserva::escribir`,
        // which computes that removal once for every queue write.
        let mut anotacion = data.clone();
        anotacion["status"] = json!("encolado");
        crate::lanzador::reserva::escribir(
            &root,
            &qd.join(format!("{uniq}.delivery")),
            &anotacion,
            &relay_engine_base::consumidor::ahora_iso(),
        )?;
        // Publish step: only now does the `.json` row become visible to the
        // launcher, with `encolado` already annotated above.
        data["status"] = json!("encolado");
        crate::lanzador::reserva::escribir(
            &root,
            &ruta,
            &data,
            &relay_engine_base::consumidor::ahora_iso(),
        )?;
        (uniq, bloqueados, supersedables, conservados)
    };
    for pid in bloqueados {
        superseder_previo(&root, &pid, &uniq, cause.as_deref())?;
    }
    for pid in &supersedables {
        superseder_previo(&root, pid, &uniq, cause.as_deref())?;
    }
    if !conservados.is_empty() {
        let aviso = json!({
            "ticket": q.ticket, "status": "blocked",
            "id": conservados.first().cloned().unwrap_or_default(),
        });
        crate::lanzador::aviso::avisar(
            &root,
            None,
            &aviso,
            &format!(
                "relaunch {uniq} keeps {} with work to rescue ({}): revísalo antes de perderlo",
                if conservados.len() == 1 {
                    "this request"
                } else {
                    "these requests"
                },
                conservados.join(", "),
            ),
        );
    }
    // The `encolado` annotation already landed under the launch lock,
    // before the queue row was published (ENCOLAR-SIN-CARRERA above).
    if q.rework.is_some() {
        // The order keeps its id: a leftover blocked stage of the same id
        // would resurrect beside the fresh queue row.
        let _ = std::fs::remove_file(qd.join(format!("{uniq}.json.blocked")));
    }
    // COMPROMISO C3: launching a dev opens its `ticket:` commitment, held
    // by the dev mailbox and asked by the launching session. The ladder's dev rung times
    // it while it sits idle; a second launch for the same ticket dedups
    // on the open row.
    abrir_compromiso_dev(&root, q.ticket, q.sender.unwrap_or("lanzador"), &uniq);
    Ok(uniq)
}

/// Open the dev's `ticket:` commitment (COMPROMISO C3): holder
/// `dev-<ticket>`, asked by the sender, keyed by the request id. Best-effort:
/// a launch whose commitment cannot open still launches (the sender's
/// own commitment on the ticket keeps the debt).
fn abrir_compromiso_dev(root: &Path, ticket: &str, pm: &str, uniq: &str) {
    let objeto = format!("ticket:{ticket}");
    if !relay_log::compromiso::objeto_valido(&objeto) {
        return;
    }
    let para = format!("dev-{ticket}");
    let cuando = hora_legible_de(&ahora_local());
    if let Ok(base) = relay_log::conectar(&relay_log::ruta_db(root)) {
        // COMPROMISO C4: through the single ensure point, never a direct
        // open — a relaunch for the same ticket merges facts instead.
        let facts = relay_avisos::siguiente::Hechos::default();
        let _ = relay_avisos::compromiso::asegurar_compromiso(
            &base,
            &relay_avisos::compromiso::EnsureRequest {
                holder: &para,
                message_id: uniq,
                sender: pm,
                when: &cuando,
                object: &objeto,
                origin: "lanzador",
                facts: &facts,
            },
        );
    }
}

/// `status_recibo`: the receipt's raw `status`.
fn estado_crudo(root: &Path, e: &Value) -> String {
    s(e, "id")
        .and_then(|x| relay_engine_base::receipt_base::show(root, x))
        .and_then(|r| s(&r, "status").map(str::to_string))
        .unwrap_or_default()
}

/// The production port: the agents' own reports in `eventos.db`
/// (ESTADO-POR-HOOKS) and the machine's session store, which the harness
/// port owns ([`relay_harness::fabrica::Tienda`]); the engine names no
/// harness here.
pub struct PuertoHarness {
    pub root: PathBuf,
    pub tienda: Option<relay_harness::fabrica::Tienda>,
    /// The reports of `root`'s store, read once per port on first use.
    reportes:
        std::sync::OnceLock<std::collections::BTreeMap<String, relay_log::estado_agente::Reporte>>,
}

impl PuertoHarness {
    /// The port over `root` and `tienda`; the reports load lazily.
    #[must_use]
    pub fn new(root: &Path, tienda: Option<relay_harness::fabrica::Tienda>) -> Self {
        Self {
            root: root.to_path_buf(),
            tienda,
            reportes: std::sync::OnceLock::new(),
        }
    }
}

impl Puerto for PuertoHarness {
    fn reporte(&self, sid: &str) -> Option<relay_log::estado_agente::Reporte> {
        self.reportes
            .get_or_init(|| {
                let inbox = relay_core::inbox::resolve_inbox(&self.root);
                relay_log::abrir_lectura(&relay_log::ruta_db(&inbox))
                    .map(|b| relay_log::estado_agente::todos(&b))
                    .unwrap_or_default()
            })
            .get(sid)
            .cloned()
    }
    fn corriendo(&self, entry: &Value) -> Option<bool> {
        crate::lanzador::vivos::corriendo(Some(self), entry)
    }
    fn estado(&self, sid: &str) -> Option<&'static str> {
        use relay_harness::sesion::{Estado as S, ObservarSesion};
        Some(match self.tienda.as_ref()?.estado(sid).ok()? {
            S::Ocupada => "ocupada",
            S::Inactiva => "inactiva",
            S::Muerta => "muerta",
        })
    }
    fn turno_ok(&self, sid: &str) -> bool {
        self.tienda
            .as_ref()
            .and_then(|o| o.ultimo_resultado(sid))
            .is_some_and(|r| r == "succeeded")
    }
    fn nacio_muerta(&self, entry: &Value) -> bool {
        let (Some(o), Some(sid)) = (self.tienda.as_ref(), s(entry, "session")) else {
            return false;
        };
        let desde = s(entry, "project").map_or(self.root.as_path(), Path::new);
        let umbral = crate::avisos_real::config_de(desde)
            .topes
            .ocupada_frescura_s;
        let ahora = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        #[allow(clippy::cast_precision_loss)]
        o.sin_trabajo_desde(sid)
            .is_some_and(|ms| (ahora - ms) as f64 >= umbral * 1000.0)
    }
}

#[cfg(test)]
mod pruebas {
    use super::{hora_legible_de, sello_compacto_de};

    #[test]
    fn local_shapes_keep_the_date_formats_encolar_used() {
        let instante = "2026-12-22T07:39:13-03:00";
        assert_eq!(sello_compacto_de(instante), "20261222073913");
        assert_eq!(hora_legible_de(instante), "2026-12-22 07:39 -0300");
        // Positive offset and midnight keep their sign and zero padding.
        let instante = "2026-01-15T00:05:09+05:30";
        assert_eq!(sello_compacto_de(instante), "20260115000509");
        assert_eq!(hora_legible_de(instante), "2026-01-15 00:05 +0530");
    }
}
