//! One read of every source; all metrics share the window.
//!
//! Read-only over the management tree, git (injected) and `gh` (injected).
//! A source that cannot be read leaves its field empty: the metric then says
//! `sin dato`, it never estimates.

use super::fecha::Ts;
use super::mensajes::{leer_mensajes, leer_rollback, Mensaje};
use super::{Gh, Ventana};
use relay_git::Git;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const REPO_POR_DEFECTO: &str = "agent-relay";

/// A merge commit of a pull request (sync merges are not counted).
#[derive(Debug, Clone)]
pub struct Merge {
    pub sha: String,
    pub ts: Option<Ts>,
    pub pr: i64,
    pub rama: String,
    pub ticket: Option<String>,
    pub entrega: Option<Value>,
}

/// A gate event row with its parsed start.
#[derive(Debug, Clone)]
pub struct Gate {
    pub ts: Option<Ts>,
    pub dato: Value,
}

impl Gate {
    pub fn texto(&self, campo: &str) -> &str {
        self.dato.get(campo).and_then(Value::as_str).unwrap_or("")
    }
}

/// One typed `eventos` row of the request cycle (METRICAS-PERT): the
/// request id, the event kind, its parsed instant and, for `Descartado`,
/// the recorded reason. `reason` comes from the typed payload
/// (`datos.<kind>.motivo`, falling back to a flat `datos.motivo`); it is
/// `None` when the row carries none, never invented. `sesion` is the owning
/// session of an `Arrancado` row and `pr` the PR number of a `PrAbierta`
/// row (`None` for every other kind): what measures 2 and 4 attribute with.
#[derive(Debug, Clone)]
pub struct TypedEvent {
    pub request: String,
    pub kind: String,
    pub ts: Option<Ts>,
    pub reason: Option<String>,
    pub sesion: Option<String>,
    pub pr: Option<i64>,
    /// Who recorded the row (`eventos.actor`): a PM line, the PO or a tool.
    pub actor: String,
}

/// One wake delivery with the send of the message it woke for.
#[derive(Debug, Clone)]
pub struct Despertar {
    pub buzon: String,
    pub id: String,
    /// Send instant of the message (`mensaje.enviado`); `None` when its fact
    /// was retired.
    pub enviado: Option<Ts>,
    /// Delivery instant of the wake (`aviso.despertado`).
    pub entregado: Ts,
}

/// Everything all the measures read.
#[derive(Default)]
pub struct Fuentes {
    pub gestion: PathBuf,
    pub entregas: Vec<Value>,
    pub repo: Option<PathBuf>,
    pub altas: BTreeMap<String, Ts>,
    pub merges: Vec<Merge>,
    pub commits: HashMap<String, Option<Ts>>,
    pub gates: Vec<Gate>,
    pub mensajes: Vec<Mensaje>,
    pub releases: Option<Vec<Value>>,
    /// Repository `releases` was read from.
    pub releases_repo: String,
    pub rollback: usize,
    pub head: Option<String>,
    pub cambios: Vec<(Option<Ts>, String)>,
    /// Typed cycle events (`Lanzado` … `Cerrado`, `Devuelto`, `Descartado`)
    /// read from `inbox/.relay/eventos.db`; empty when the database is absent.
    pub typed_events: Vec<TypedEvent>,
    /// Whether `eventos.db` existed and answered the typed-events query.
    /// Distinguishes "no database" from "database without rows", so both
    /// measures can say exactly why they have no data.
    pub typed_events_db: bool,
    /// Session-registry harness by session id (`sesiones` table): which
    /// harness owns each dev session. Empty without a readable database.
    pub sesiones_harness: BTreeMap<String, String>,
    /// Model names with a known tariff (the effective `[precios]` table:
    /// the machine table with the gestion config overriding per entry):
    /// port models outside this set list as `sin tarifa`. Empty when
    /// neither can be read (then every named model lists).
    pub tarifas: BTreeSet<String>,
    /// Wake deliveries (`aviso.despertado`) with the send of their message
    /// (`mensaje.enviado`), earliest delivery per message.
    pub despertares: Vec<Despertar>,
}

/// Python truthiness of an optional JSON value.
pub fn verdad(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// `str(value)` for the fields the receipts carry.
pub fn texto_de(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".into(),
        Some(Value::String(s)) => s.clone(),
        Some(otro) => otro.to_string(),
    }
}

/// Every delivery receipt: the live table first, the files only for gap
/// ids (FUENTE-UNICA-R1). Without an event DB the files answer, exactly
/// like the old live-only walk on fixtures without archived receipts.
/// A database that exists but holds no live receipts yet (for example one
/// created by a gate event, FUENTE-UNICA-S5) also leaves the files
/// answering: the table has nothing to vote with.
fn leer_entregas(gestion: &Path) -> Vec<Value> {
    let inbox = gestion.join("inbox");
    let db = inbox.join(".relay").join("eventos.db");
    if db.is_file() {
        if let Ok(base) = relay_log::conectar(&db) {
            if let Ok(vivos) = relay_log::consultas::vivos(&base) {
                let ids: Vec<relay_core::ids::PedidoId> = vivos
                    .iter()
                    .filter_map(|id| relay_core::ids::PedidoId::nuevo(id).ok())
                    .collect();
                if !ids.is_empty() {
                    if let Ok(lote) = relay_log::mostrar_recibos(Some(&base), &inbox, &ids) {
                        return lote
                            .into_values()
                            .flatten()
                            .filter(Value::is_object)
                            .collect();
                    }
                }
            }
        }
    }
    relay_log::mostrar_todos(None, &inbox)
        .unwrap_or_default()
        .into_values()
        .filter(Value::is_object)
        .collect()
}

fn repo_desde_entregas(gestion: &Path, entregas: &[Value]) -> Option<PathBuf> {
    let mut orden: Vec<&Value> = entregas.iter().collect();
    orden.sort_by_key(|e| std::cmp::Reverse(texto_de(e.get("created"))));
    for e in orden {
        if !verdad(e.get("project")) {
            continue;
        }
        let c = PathBuf::from(texto_de(e.get("project")));
        if c.join(".git").exists() {
            return Some(c);
        }
    }
    let c = gestion.parent()?.join(REPO_POR_DEFECTO);
    c.join(".git").exists().then_some(c)
}

/// `status.py alta <TICKET>` in a commit subject.
fn ticket_de_alta(asunto: &str) -> Option<&str> {
    const CLAVE: &str = "status.py alta";
    let mut desde = 0;
    while let Some(i) = asunto[desde..].find(CLAVE) {
        let resto = &asunto[desde + i + CLAVE.len()..];
        let sin = resto.trim_start();
        if sin.len() < resto.len() && sin.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            let n = sin
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(sin.len());
            return Some(&sin[..n]);
        }
        desde += i + CLAVE.len();
    }
    None
}

/// `dev/<TICKET>--PM-` branch name: the shortest ticket that fits.
fn ticket_de_rama(rama: &str) -> Option<String> {
    let valido = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for (i, _) in rama.match_indices("dev/") {
        let r = &rama[i + 4..];
        if !r.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            continue;
        }
        for (n, c) in r.char_indices() {
            if !valido(c) {
                break;
            }
            if n >= 1 && r[n..].starts_with("--PM-") {
                return Some(r[..n].to_string());
            }
        }
    }
    None
}

/// `Merge pull request #N from owner/branch`: number and branch.
fn pr_de_asunto(asunto: &str) -> Option<(i64, &str)> {
    let r = asunto.strip_prefix("Merge pull request #")?;
    let n = r.bytes().take_while(u8::is_ascii_digit).count();
    let pr = r[..n].parse().ok()?;
    let (dueno, rama) = r[n..].strip_prefix(" from ")?.split_once('/')?;
    let rama = rama.split_whitespace().next()?;
    (!dueno.is_empty()).then_some((pr, rama))
}

fn leer_altas(git: &dyn Git, gestion: &Path, v: &Ventana) -> BTreeMap<String, Ts> {
    let mut altas = BTreeMap::new();
    if !gestion.join(".git").exists() {
        return altas;
    }
    let desde = format!("--since={}", v.inicio.mas(-90 * 86_400).iso());
    let args = ["log", &desde, "--format=%cI|%s", "--grep=status.py alta"];
    let Ok(salida) = git.correr(gestion, &args) else {
        return altas;
    };
    for linea in salida.lines() {
        let Some((ts, asunto)) = linea.split_once('|') else {
            continue;
        };
        if let (Some(t), Some(ticket)) = (Ts::parse(ts), ticket_de_alta(asunto)) {
            let e = altas.entry(ticket.to_string()).or_insert(t);
            if t < *e {
                *e = t;
            }
        }
    }
    altas
}

fn leer_merges(git: &dyn Git, repo: &Path, v: &Ventana, entregas: &[Value]) -> Vec<Merge> {
    let desde = format!("--since={}", v.inicio.iso());
    let args = ["log", "--merges", &desde, "--format=%H|%cI|%s"];
    let salida = git.correr(repo, &args).unwrap_or_default();
    let mut merges = Vec::new();
    for linea in salida.lines() {
        let p: Vec<&str> = linea.splitn(3, '|').collect();
        let [sha, ts, asunto] = p[..] else { continue };
        let Some((pr, rama)) = pr_de_asunto(asunto) else {
            continue;
        };
        let mut m = Merge {
            sha: sha.into(),
            ts: Ts::parse(ts),
            pr,
            rama: rama.into(),
            ticket: ticket_de_rama(rama),
            entrega: None,
        };
        // Later receipts win, like the dict comprehensions of the Python.
        let por_pr = entregas
            .iter()
            .rev()
            .find(|e| verdad(e.get("pr")) && e.get("pr").and_then(Value::as_i64) == Some(pr));
        let por_rama = entregas.iter().rev().find(|e| {
            verdad(e.get("branch")) && e.get("branch").and_then(Value::as_str) == Some(rama)
        });
        if let Some(e) = por_pr.or(por_rama) {
            if verdad(e.get("ticket")) {
                m.ticket = Some(texto_de(e.get("ticket")));
            }
            m.entrega = Some(e.clone());
        }
        merges.push(m);
    }
    merges
}

fn leer_commits(
    git: &dyn Git,
    repo: Option<&Path>,
    entregas: &[Value],
) -> HashMap<String, Option<Ts>> {
    let shas: BTreeSet<String> = entregas
        .iter()
        .filter(|e| verdad(e.get("commit")))
        .map(|e| texto_de(e.get("commit")))
        .collect();
    let mut tiempos = HashMap::new();
    let Some(repo) = repo.filter(|_| !shas.is_empty()) else {
        return tiempos;
    };
    let shas: Vec<String> = shas.into_iter().collect();
    for tanda in shas.chunks(100) {
        let mut args = vec!["log", "--no-walk", "--format=%H|%cI"];
        args.extend(tanda.iter().map(String::as_str));
        for linea in git.correr(repo, &args).unwrap_or_default().lines() {
            if let Some((sha, ts)) = linea.split_once('|') {
                tiempos.insert(sha.to_string(), Ts::parse(ts));
            }
        }
    }
    tiempos
}

/// Event kinds of the request cycle, the return fact and the discard fact:
/// the only `eventos.tipo` values measures 1 (stages), 2 (rounds) and 7
/// (relaunches) read.
pub const TYPED_EVENT_KINDS: [&str; 13] = [
    "Lanzado",
    "Arrancado",
    "Entregado",
    "ARevision",
    "PrAbierta",
    "RevisionPm",
    "Firmada",
    "Approved",
    "EncoladaMerge",
    "GateTerminado",
    "Cerrado",
    "Devuelto",
    "Descartado",
];

/// Reason recorded in a typed payload: `datos.<kind>.motivo` first (the
/// shape `registrar` stores), then a flat `datos.motivo`.
fn reason_of(datos: &Value, kind: &str) -> Option<String> {
    datos
        .get(kind)
        .and_then(|inner| inner.get("motivo"))
        .or_else(|| datos.get("motivo"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Owning session recorded in a typed payload (`datos.<kind>.sesion`, the
/// shape `Arrancado` stores). `None` for kinds without one, never invented.
fn sesion_of(datos: &Value, kind: &str) -> Option<String> {
    datos
        .get(kind)
        .and_then(|inner| inner.get("sesion"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// PR number recorded in a typed payload (`datos.<kind>.pr`, the shape
/// `PrAbierta` stores). `None` for kinds without one, never invented.
fn pr_of(datos: &Value, kind: &str) -> Option<i64> {
    datos
        .get(kind)
        .and_then(|inner| inner.get("pr"))
        .and_then(Value::as_i64)
}

/// Reads the typed cycle events from `inbox/.relay/eventos.db` without
/// ever creating the file (a metrics run is read-only). The second return
/// value says whether a readable database answered: `false` covers both
/// an absent file and a query failure, and the measures report it as
/// `sin dato` with that reason. Timestamps go through [`Ts::parse`], so
/// both stored shapes (`2026-12-13 18:30 +0000` and
/// `2026-12-12T21:11:09Z`) parse through the one existing parser.
fn read_typed_events(gestion: &Path) -> (Vec<TypedEvent>, bool) {
    let inbox = gestion.join("inbox");
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) else {
        return (Vec::new(), false);
    };
    let kinds = TYPED_EVENT_KINDS
        .iter()
        .map(|k| format!("'{k}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT pedido, tipo, datos, ts, actor FROM eventos WHERE tipo IN ({kinds}) ORDER BY id"
    );
    let Ok(mut consulta) = base.prepare(&sql) else {
        return (Vec::new(), false);
    };
    let filas = consulta.query_map([], |fila| {
        let request: String = fila.get(0)?;
        let kind: String = fila.get(1)?;
        let datos: String = fila.get(2)?;
        let ts: String = fila.get(3)?;
        let actor: String = fila.get(4)?;
        Ok((request, kind, datos, ts, actor))
    });
    let Ok(filas) = filas else {
        return (Vec::new(), false);
    };
    let mut events = Vec::new();
    for fila in filas {
        let Ok((request, kind, datos_text, ts_text, actor)) = fila else {
            return (Vec::new(), false);
        };
        let datos: Value = serde_json::from_str(&datos_text).unwrap_or(Value::Null);
        events.push(TypedEvent {
            sesion: sesion_of(&datos, &kind),
            pr: pr_of(&datos, &kind),
            reason: reason_of(&datos, &kind),
            ts: Ts::parse(&ts_text),
            actor,
            request,
            // A legacy `Firmada` is the same stage as `Approved`.
            kind: relay_core::evento::tipo_vigente(&kind).to_string(),
        });
    }
    (events, true)
}

/// Wake deliveries paired with the send of their message, read-only over
/// `eventos.db` (`aviso.despertado` + `mensaje.enviado`). Earliest delivery
/// per message wins; a message whose send fact was retired keeps
/// `enviado = None`, counted apart by the measure.
fn leer_despertares(gestion: &Path) -> Vec<Despertar> {
    let inbox = gestion.join("inbox");
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) else {
        return Vec::new();
    };
    let Ok(mut consulta) = base.prepare(
        "SELECT pedido, tipo, datos, ts FROM eventos
          WHERE tipo IN ('mensaje.enviado', 'aviso.despertado') ORDER BY id",
    ) else {
        return Vec::new();
    };
    let Ok(filas) = consulta.query_map([], |fila| {
        Ok((
            fila.get::<_, String>(0)?,
            fila.get::<_, String>(1)?,
            fila.get::<_, String>(2)?,
            fila.get::<_, String>(3)?,
        ))
    }) else {
        return Vec::new();
    };
    let mut enviados: HashMap<(String, String), Ts> = HashMap::new();
    let mut entregas: BTreeMap<(String, String), Ts> = BTreeMap::new();
    for (pedido, tipo, datos, ts) in filas.flatten() {
        let Some(cuando) = Ts::parse(&ts) else {
            continue;
        };
        if tipo == "mensaje.enviado" {
            let Some(buzon) = pedido.strip_prefix("buzon:") else {
                continue;
            };
            let id = serde_json::from_str::<Value>(&datos)
                .ok()
                .and_then(|d| d.get("id").and_then(Value::as_str).map(str::to_string));
            if let Some(id) = id {
                enviados
                    .entry((buzon.to_string(), id))
                    .and_modify(|t| *t = (*t).min(cuando))
                    .or_insert(cuando);
            }
        } else {
            let Some((buzon, id)) = pedido
                .strip_prefix("aviso:")
                .and_then(|resto| resto.split_once(':'))
            else {
                continue;
            };
            entregas
                .entry((buzon.to_string(), id.to_string()))
                .and_modify(|t| *t = (*t).min(cuando))
                .or_insert(cuando);
        }
    }
    entregas
        .into_iter()
        .map(|((buzon, id), entregado)| {
            let enviado = enviados.get(&(buzon.clone(), id.clone())).copied();
            Despertar {
                buzon,
                id,
                enviado,
                entregado,
            }
        })
        .collect()
}

/// Session-registry harness by session id, read-only over `eventos.db`
/// (`sesiones` table). An unreadable or absent database reads empty: the
/// caller then says `sin dato`, it never estimates.
fn leer_sesiones_harness(gestion: &Path) -> BTreeMap<String, String> {
    let inbox = gestion.join("inbox");
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) else {
        return BTreeMap::new();
    };
    relay_log::consultas::sesiones(&base)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| {
            let sesion = v
                .get("sesion")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())?;
            let harness = v
                .get("harness")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Some((sesion.to_string(), harness))
        })
        .collect()
}

/// Model names with a known tariff: the keys of the effective `[precios]`
/// table (the machine table with the gestion config overriding per entry).
/// Read-only; an unreadable config reads as no known tariff.
fn leer_tarifas(gestion: &Path) -> BTreeSet<String> {
    relay_config::precios_efectivos(gestion)
        .keys()
        .cloned()
        .collect()
}

/// Whether `modelo` has a known tariff: the full store id first, then the
/// bare id without the `<proveedor>/` prefix (TARIFAS-UNA-FUENTE). The
/// panel keeps showing the full id; only the lookup strips the prefix.
#[must_use]
pub(crate) fn tarifa_conocida(tarifas: &BTreeSet<String>, modelo: &str) -> bool {
    if tarifas.contains(modelo) {
        return true;
    }
    modelo
        .split_once('/')
        .is_some_and(|(_, resto)| tarifas.contains(resto))
}

impl Fuentes {
    /// Reads every source once. `repo` overrides the discovered repository.
    pub fn reunir(
        gestion: &Path,
        repo: Option<&Path>,
        v: &Ventana,
        git: &dyn Git,
        gh: &dyn Gh,
    ) -> Fuentes {
        let entregas = leer_entregas(gestion);
        let repo = repo
            .map(Path::to_path_buf)
            .or_else(|| repo_desde_entregas(gestion, &entregas));
        let gates = relay_log::gate::rows_for(gestion)
            .into_iter()
            .map(|dato| Gate {
                ts: dato.get("inicio").and_then(Ts::de_valor),
                dato,
            })
            .collect();
        let rep = repo.as_deref();
        let desde = format!("--since={}", v.inicio.iso());
        let cambios = rep
            .map(|r| {
                git.correr(r, &["log", &desde, "--format=%cI|%s"])
                    .unwrap_or_default()
            })
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('|'))
            .map(|(ts, asunto)| (Ts::parse(ts), asunto.to_string()))
            .collect();
        let (typed_events, typed_events_db) = read_typed_events(gestion);
        let releases = gh.releases(rep);
        Fuentes {
            typed_events,
            typed_events_db,
            sesiones_harness: leer_sesiones_harness(gestion),
            tarifas: leer_tarifas(gestion),
            despertares: leer_despertares(gestion),
            gestion: gestion.to_path_buf(),
            altas: leer_altas(git, gestion, v),
            merges: rep
                .map(|r| leer_merges(git, r, v, &entregas))
                .unwrap_or_default(),
            commits: leer_commits(git, rep, &entregas),
            gates,
            mensajes: leer_mensajes(gestion),
            releases_repo: releases.repo,
            releases: releases.list.and_then(|t| {
                let t = if t.is_empty() { "[]".to_string() } else { t };
                serde_json::from_str::<Value>(&t).ok()?.as_array().cloned()
            }),
            rollback: leer_rollback(gestion, v),
            head: rep.map(|r| git.correr(r, &["rev-parse", "HEAD"]).unwrap_or_default()),
            cambios,
            entregas,
            repo,
        }
    }

    /// PR number owning `pedido` (METRICAS-POR-PR): the direct `PrAbierta`
    /// event first (a retry pedido names its own PR), else the ticket prefix
    /// when every merge of that ticket names one single PR. `None` when the
    /// pedido names no PR and its ticket stays unattributed: the caller then
    /// says `sin dato`, it never estimates.
    pub fn pr_de_pedido(&self, pedido: &str) -> Option<i64> {
        if let Some(pr) = self
            .typed_events
            .iter()
            .rev()
            .find(|e| e.kind == "PrAbierta" && e.request == pedido)
            .and_then(|e| e.pr)
        {
            return Some(pr);
        }
        let ticket = pedido.split("--").next().filter(|t| !t.is_empty())?;
        let mut prs = BTreeSet::new();
        for m in &self.merges {
            if m.ticket.as_deref() == Some(ticket) {
                prs.insert(m.pr);
            }
        }
        (prs.len() == 1).then(|| prs.into_iter().next()).flatten()
    }

    /// Dev sessions per PR in `prs` (PANEL-EFICIENCIA-PR): distinct
    /// `Arrancado` sessions of the pedidos the PR owns (direct `PrAbierta`,
    /// else the ticket prefix). A session counts for every PR it worked,
    /// exactly once each. m2 and the panel PR block share it: one
    /// attribution, never two.
    pub fn sesiones_dev_por_pr(&self, prs: &BTreeSet<i64>) -> BTreeMap<i64, BTreeSet<String>> {
        let mut sesiones: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
        for e in &self.typed_events {
            if e.kind != "Arrancado" {
                continue;
            }
            let (Some(pr), Some(sid)) = (self.pr_de_pedido(&e.request), e.sesion.clone()) else {
                continue;
            };
            if prs.contains(&pr) {
                sesiones.entry(pr).or_default().insert(sid);
            }
        }
        sesiones
    }
}
