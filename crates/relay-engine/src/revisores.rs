//! Native reviewers per PR head (REVISORES-AL-REGISTRAR, RONDA-POR-HEAD).
//!
//! When the PR head of a request changes (a `PrAbierta` at a new head, from
//! `registrar-pr` or from a push), the transition asks for
//! `Efecto::LaunchReviewers` and the motor enqueues one review per lens
//! into the launch queue (same queue, same machine quota as a dev). A
//! reviewer runs once, fresh, reading only in the request's worktree at that
//! head, and writes one JSON verdict. The motor records it as
//! `Evento::Revisado` (or `RevisionCaida`).
//!
//! VEREDICTO-COMBINADO: a lens that fell once runs again; when every lens
//! has its fact, [`relay_core::veredicto::combined_verdict`] decides the
//! round once. With `[revisores] decide = "aprobar_fuera_de_zona"` an
//! approval outside every `[firma]` zone and with no deleted assertions
//! records `Approved` from the reviewers; anything else is a shadow decision
//! `relay metricas` measures. A head change discards old verdicts, and without `[revisores]` no review is enqueued at all.

use relay_avisos::envio::{Entorno, Envio};
use relay_config::proyecto::{self, RevisoresCfg};
use relay_core::evento::Confidence;
use relay_core::json::texto;
use relay_core::veredicto::{
    combined_verdict, Combined, Finding, LensOutcome, LensVerdict, Policy,
};
use relay_git::arbol::Git;
use relay_request::recibos;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

use crate::lanzador::reserva;
use relay_engine_base::lanzador::tick::qdir;

/// Role that executes a review (`[roles.revisor]`).
pub const ROL: &str = "revisor";
/// Prefix of a review request id, so it never reads as a dev request.
pub const PREFIJO: &str = "REV-";
/// Reverse lens: what the diff deletes, asserts without replacement.
pub const LENTE_INVERSO: &str = "inverso";
/// Behavior lens: duplicates, edge cases, mixed changes, unmet claims.
pub const LENTE_COMPORTAMIENTO: &str = "comportamiento";
/// Core lens: the declared registry ([hechos]/[fuentes],
/// HECHOS-REGISTRO), only on heads touching a `[firma]` zone and in
/// shadow (it is measured, never read by the combined verdict) until
/// FIRMA-ZONAS.
pub const LENTE_NUCLEO: &str = "nucleo";
/// The prompt template, versioned in this repo (English, no machine paths):
/// every path it needs is filled at render time.
pub const PLANTILLA: &str = include_str!("../../../templates/REVISOR.md");
/// The previous-review section when this lens never judged the order.
const PRIMERA_REVISION: &str = "This is the first review of this order by your lens. Report every \
blocking defect you can find now: a later review only checks what was asked and what changed since.";
/// The rule of a repeat review: it converges on what was asked, and a late
/// find blocks only by the harm it does.
const REVISION_REPETIDA: &str = "Your lens already reviewed this order at another head. Do not \
start over. Check, in this order:

1. Each blocking finding below: is it fixed at the head? One that is not stays `blocking`.
2. The changes since that head: a defect they introduced is judged by the severity rules.
3. A defect that was already there and the previous review missed is `minor`, unless it breaks what \
the ticket asks for in so many words, fails in the ordinary use of the change, breaks what worked \
before for someone who does not use the change, loses data, or lets someone skip a permission or a \
check. Then it is `blocking`, and its evidence names which of these it is.";

/// Reviewer config under `project`, only when it would run something.
#[must_use]
pub fn config(project: &Path) -> Option<RevisoresCfg> {
    proyecto::leer(project)
        .ok()
        .and_then(|c| c.revisores)
        .filter(|c| !c.vigentes().is_empty())
}

/// Is this launch-queue entry a review request?
#[must_use]
pub fn es_entrada(entry: &Value) -> bool {
    entry.get("rol").and_then(Value::as_str) == Some(ROL)
}

/// Is this request id a review round's? The prefix survives where the
/// `rol` field does not (a launch record keeps only the fields of
/// `registrar::CAMPOS`).
#[must_use]
pub fn es_id_revision(id: &str) -> bool {
    id.starts_with(PREFIJO)
}

/// Is this launch record or receipt a review round's, never the dev's own?
/// The `rol` field when it survived, else the request-id prefix (a launch
/// record keeps only the fields of `registrar::CAMPOS`): a reviewer's session
/// is never the dev's life nor its death (DEV-VIDA-INTENTO, caso medido).
#[must_use]
pub fn es_revision(datos: &Value) -> bool {
    es_entrada(datos)
        || datos
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(es_id_revision)
}

/// Request id of one lens over one head: unique per (pedido, head, lens).
#[must_use]
pub fn id(pedido: &str, head: &str, lente: &str) -> String {
    let corto = head.get(..12).unwrap_or(head);
    format!("{PREFIJO}{pedido}--{corto}--{lente}")
}

/// Where review artifacts live, inside the launch queue.
#[must_use]
pub fn dir(root: &Path) -> PathBuf {
    qdir(root).join("revisiones")
}

/// Whether the lens of request `pedido` already wrote its verdict
/// (VIGIA-IGNORA-AUXILIARES), by the one reader ([`veredicto_de`]). The id
/// carries a prefix of the head; the full SHA, which may name the file, is
/// in the queue entry. A retry reads the same output path as its first
/// attempt. A request that is not a review never has a lens verdict,
/// whatever files sit in the directory.
#[must_use]
pub fn veredicto_escrito(root: &Path, pedido: &str) -> bool {
    let base = pedido.strip_suffix(REINTENTO).unwrap_or(pedido);
    let Some((ronda, lente)) = base
        .strip_prefix(PREFIJO)
        .and_then(|resto| resto.rsplit_once("--"))
    else {
        return false;
    };
    let Some((revisado, corto)) = ronda.rsplit_once("--") else {
        return false;
    };
    let entrada = entradas(root)
        .into_iter()
        .find(|e| texto(&e.data, "id") == pedido);
    let head = entrada.as_ref().map_or(corto, |e| texto(&e.data, "head"));
    veredicto_de(&dir(root), revisado, head, lente).is_ok()
}

/// Everything one review round needs, resolved by the caller.
pub struct Encargo<'a> {
    pub root: &'a Path,
    pub pedido: &'a str,
    pub ticket: &'a str,
    pub pm: &'a str,
    pub head: &'a str,
    pub base: &'a str,
    pub project: &'a Path,
    pub gestion: &'a str,
    pub workdir: &'a Path,
    pub harness: &'a str,
    pub modelo: &'a str,
    /// `[firma] zonas` as read by the caller: the one input of
    /// [`crate::firma_nativa::toca_zona_pr`] for the zone lenses.
    pub zonas: &'a [String],
}

/// The queue entries of one review round (any suffix), by id.
pub fn entradas(root: &Path) -> Vec<relay_log::QueueEntry> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    relay_log::show_queue(base.as_ref(), root)
        .into_iter()
        .filter(|e| es_entrada(&e.data))
        .collect()
}

/// A short bounded diff (base...head) for the prompt.
fn diff_acotado(git: &dyn Git, workdir: &Path, base: &str, head: &str) -> String {
    let rango = format!("{base}...{head}");
    let mut texto = match git.correr(workdir, &["diff", "--stat", &rango]) {
        Ok(s) => s,
        Err(e) => return format!("(git diff no disponible: {e})"),
    };
    if let Ok(cuerpo) = git.correr(workdir, &["diff", &rango]) {
        texto.push('\n');
        texto.push_str(&cuerpo);
    }
    acotar(&texto, 1200, 120_000)
}

/// Keeps at most `max_lineas` lines and `max_chars` characters with a marker.
pub(crate) fn acotar(texto: &str, max_lineas: usize, max_chars: usize) -> String {
    acotar_con(
        texto,
        max_lineas,
        max_chars,
        "\n[… recortado: el diff completo se lee con git diff]\n",
    )
}

/// [`acotar`] with the caller's own marker: one bounding rule, several texts.
pub(crate) fn acotar_con(texto: &str, max_lineas: usize, max_chars: usize, marca: &str) -> String {
    let mut salida = String::new();
    for (n, linea) in texto.lines().enumerate() {
        if n >= max_lineas || salida.len() + linea.len() > max_chars {
            salida.push_str(marca);
            break;
        }
        salida.push_str(linea);
        salida.push('\n');
    }
    salida
}

/// The orphan detector over base..head, bounded, plus its parsed output
/// when it is JSON; a missing mcview is said, not hidden. Run once per
/// round: every lens of the head reads the same output.
fn huerfanas(workdir: &Path, base: &str) -> (String, Option<Value>) {
    let salida = std::process::Command::new("mcview")
        .args(["--json", "--diff", base])
        .current_dir(workdir)
        .stdin(std::process::Stdio::null())
        .output();
    match salida {
        Ok(o) if o.status.success() => {
            let texto = String::from_utf8_lossy(&o.stdout);
            (
                acotar(&texto, 200, 40_000),
                serde_json::from_str(texto.trim()).ok(),
            )
        }
        Ok(o) => (
            format!(
                "(mcview salió {}: {})",
                o.status,
                String::from_utf8_lossy(&o.stderr).trim()
            ),
            None,
        ),
        Err(e) => (format!("(mcview no disponible: {e})"), None),
    }
}

/// The changed-code section of the prompt: the functions the delivery
/// asked the dev about and the dev's answer (LENTE-VERIFICA).
fn cambios(e: &Encargo<'_>, salida: Option<&Value>) -> String {
    let afectadas = salida.map(crate::llamadores::de_diff).unwrap_or_default();
    let reporte = relay_engine_servicio::decisiones_entrega::ruta_reporte(
        &json!({"gestion": e.gestion, "ticket": e.ticket}),
    )
    .and_then(|r| std::fs::read_to_string(r).ok());
    crate::llamadores::para_revisar(&afectadas, reporte.as_deref())
}

/// The ticket of the order as its dev received it: what the delivery must do,
/// so a lens can tell a missed request from a case nobody asked for. An order
/// without a ticket file says so.
fn encargado(e: &Encargo<'_>) -> String {
    relay_config::rutas::ruta_ticket(Path::new(e.gestion), e.ticket)
        .and_then(|r| std::fs::read_to_string(r).ok())
        .map_or_else(
            || "(no ticket file: judge the claims of the commit messages)".to_string(),
            |t| acotar_con(&t, 200, 12_000, "\n[… ticket cut here]\n"),
        )
}

/// The previous verdict of `lente` over another head of the same order: its
/// head and its blocking findings. `None` on the first review.
fn veredicto_previo(e: &Encargo<'_>, lente: &str) -> Option<(String, Vec<Finding>)> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(e.root))?;
    let previo = relay_log::consultas::revisiones_de(&base, e.pedido)
        .into_iter()
        .rfind(|r| r.lente == lente && r.head != e.head && r.veredicto.is_some())?;
    let hallazgos = veredicto_de(&dir(e.root), e.pedido, &previo.head, lente)
        .map(|v| v.hallazgos.into_iter().filter(|h| h.blocking).collect())
        .unwrap_or_default();
    Some((previo.head, hallazgos))
}

/// The previous-review section: on a repeat review, what this lens asked for
/// and what the delivery changed since, over the files the order touches.
fn revision_previa(e: &Encargo<'_>, lente: &str, git: &dyn Git) -> String {
    let Some((head, hallazgos)) = veredicto_previo(e, lente) else {
        return PRIMERA_REVISION.to_string();
    };
    let pedidos = if hallazgos.is_empty() {
        "(none)".to_string()
    } else {
        hallazgos
            .iter()
            .map(|h| format!("- {}: {}", h.location(), h.evidence))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let rango = format!("{}...{}", e.base, e.head);
    let cambio = git
        .correr(e.workdir, &["diff", "--name-only", &rango])
        .and_then(|lista| {
            let mut args = vec!["diff", head.as_str(), e.head, "--"];
            args.extend(lista.lines());
            git.correr(e.workdir, &args)
        })
        .map_or_else(
            |x| format!("(git diff not available: {x})"),
            |t| acotar(&t, 600, 60_000),
        );
    format!(
        "{REVISION_REPETIDA}\n\n### Blocking findings of the review of {head}\n\n{pedidos}\n\n\
         ### Changes since {head}\n\n{cambio}"
    )
}

/// The guide of one lens (English, the prompt's language).
#[must_use]
pub fn lente_guia(lente: &str) -> String {
    match lente {
        LENTE_INVERSO => "Reverse walk of what the diff deletes. For every product symbol whose \
caller or test the diff removes, answer whether a product use remains with \
`mcview --orient <symbol>`: its firm-evidence users count as product uses, ambiguous-name \
matches do not settle it alone; not its definition, a `use`/`pub use`, an `impl` of its own \
type, a comment or a test. Cite the mcview line in each finding. Use \
`git grep -n -w <symbol> <head> -- crates` only to confirm a case mcview does not resolve, or \
if `mcview` is not on PATH in the worktree, in which case fall back to `git grep`: there is \
no broken lens without mcview. Also: an assertion removed without a replacement assertion covering the same behavior \
is a coverage finding. Enum variants, constructors and fields count too. Then account for every \
assertion the diff removes from a test file: one `candados` entry per removed assertion line \
(shape in Output), `replaced` when another assertion covers the same behavior, `dead_code` when \
the code it covered has no use left (`usos` 0), `covers_live` when that code is still live. Never \
classify an assertion you did not see removed."
            .to_string(),
        LENTE_COMPORTAMIENTO => "Behavior: verify, do not explore. The section «Changed code» \
lists every existing function whose body the diff changed and that is called from outside the \
diff, with the dev's answer for each. (1) For each listed function, read its listed callers and \
check the dev's answer: does every caller still get what it needs from the new behavior? (2) Edge \
cases of the functions the diff changes or adds: empty, one element, error path, boundary, and \
the other arms of a `match` or `if` the diff touched. (3) Mixed changes: unrelated edits hidden in \
the same commit. (4) Claims: what the commit message says it does versus what the diff does. Do \
not search the repository for duplicates: the delivery already checked them. Reading scope: \
the diff, the listed callers of «Changed code» and the files those callers name — nothing \
wider by default. Any read or search outside that scope is only to confirm a finding you \
already have, and the finding says so."
            .to_string(),
        LENTE_NUCLEO => "Core lens: one fact, one owner; one source, one reader. The \
registry in «Registro vigente» is the law, checked against the diff and the files it \
touches: a second decider of a registered fact, a second reader or writer of a \
registered source, or a new unregistered external source read or fact decided is a \
finding. Every finding needs archivo:línea in the head and literal evidence; no \
style preferences and no generic missing tests."
            .to_string(),
        otra => format!(
            "Lens `{otra}`: report only defects the diff supports, each with archivo:línea and \
literal evidence."
        ),
    }
}

/// The `nucleo` guide with the declared registry appended
/// (HECHOS-REGISTRO): the lens judges against `[hechos]`/`[fuentes]` as
/// read from the project's `proyecto.toml` today, never against a
/// second copy in prose. An absent registry is said, not hidden.
#[must_use]
pub fn guia_nucleo_con_registro(registro: &str) -> String {
    let cuerpo = if registro.trim().is_empty() {
        "(sin registro declarado: [hechos]/[fuentes] ausentes en proyecto.toml)"
    } else {
        registro.trim()
    };
    format!(
        "{}\n\n## Registro vigente ([hechos]/[fuentes])\n\n{cuerpo}",
        lente_guia(LENTE_NUCLEO)
    )
}

/// Renders the template: every `{{clave}}` of the template is replaced, in one
/// pass, so a value that carries a placeholder of its own (a diff of this very
/// template) arrives as written. Unknown ones are left.
#[must_use]
pub fn render(plantilla: &str, datos: &[(&str, &str)]) -> String {
    let mut salida = String::new();
    let mut resto = plantilla;
    while let Some((antes, despues)) = resto.split_once("{{") {
        salida.push_str(antes);
        let hueco = despues.split_once("}}").and_then(|(clave, cola)| {
            let (_, valor) = datos.iter().find(|(c, _)| *c == clave)?;
            Some((*valor, cola))
        });
        if let Some((valor, cola)) = hueco {
            salida.push_str(valor);
            resto = cola;
        } else {
            salida.push_str("{{");
            resto = despues;
        }
    }
    salida + resto
}

/// The lenses one head runs: the deciding ones and the zone extras in
/// shadow. ONE selection: the round, the signature wait and the metrics
/// read it, never a second copy of «which lenses apply to this head».
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lentes {
    /// Every lens of the head, deciding first.
    pub lentes: Vec<String>,
    /// The zone extras: measured, never read by the combined verdict.
    pub sombra: Vec<String>,
}

/// The lenses `head` runs under `cfg`: `vigentes`, plus `vigentes_zona` (in
/// shadow) when the head touches a `[firma]` zone.
#[must_use]
pub fn lentes_del_head(
    cfg: &RevisoresCfg,
    project: &Path,
    head: &str,
    zonas: &[String],
    git: &dyn Git,
) -> Lentes {
    let mut lentes = cfg.vigentes();
    let mut sombra = Vec::new();
    if lentes.is_empty() {
        return Lentes { lentes, sombra };
    }
    if !cfg.lentes_zona.is_empty() && crate::firma_nativa::toca_zona_pr(project, head, zonas, git) {
        for lente in cfg.vigentes_zona() {
            if !lentes.contains(&lente) {
                lentes.push(lente.clone());
            }
            sombra.push(lente);
        }
    }
    Lentes { lentes, sombra }
}

/// Enqueues one review per lens for `e.head`, after retiring the pending
/// reviews of an older head of the same request.
///
/// Every request is a normal launch-queue entry (`rol = revisor`) with the
/// request's worktree as its directory and its output path as `expected`;
/// the read-only rules travel in the prompt as instructions (the session
/// guard has no rule for the reviewer role, so nothing blocks a write there)
/// and the prompt is written beside it. Idempotent: a lens already queued for
/// this head is not queued twice.
///
/// `lentes_zona` are extra lenses for a head touching a `[firma]` zone
/// (LENTE-NUCLEO). They run in shadow: the entry lists them in
/// `lentes_sombra`, so the round records and measures their facts but the
/// combined verdict and the one decision point do not read them until
/// FIRMA-ZONAS.
pub fn encolar(cfg: &RevisoresCfg, e: &Encargo<'_>, git: &dyn Git) -> Result<Vec<String>, String> {
    let Lentes { lentes, sombra } = lentes_del_head(cfg, e.project, e.head, e.zonas, git);
    if lentes.is_empty() {
        return Ok(Vec::new());
    }
    if !e.workdir.is_dir() {
        return Err(format!(
            "no existe el worktree del pedido {} ({})",
            e.pedido,
            e.workdir.display()
        ));
    }
    superseder(e.root, e.pedido, e.head)?;
    let dir = dir(e.root);
    std::fs::create_dir_all(&dir).map_err(|x| format!("{}: {x}", dir.display()))?;
    let ya: Vec<relay_log::QueueEntry> = entradas(e.root);
    let mut ids = Vec::new();
    let cuando = relay_engine_base::consumidor::ahora_iso();
    let encargo = encargado(e);
    // One diff and one mcview run per round, shared by its lenses.
    let mut ronda: Option<(String, String, String)> = None;
    for lente in &lentes {
        let id = id(e.pedido, e.head, lente);
        if ya.iter().any(|x| {
            x.data.get("id").and_then(Value::as_str) == Some(id.as_str())
                && !x.suffix.ends_with(relay_log::DISCARDED_SUFFIX)
        }) {
            ids.push(id);
            continue;
        }
        let salida = dir.join(format!("{id}.json"));
        let prompt = dir.join(format!("{id}.prompt.md"));
        // HECHOS-REGISTRO: the core lens receives the registry in force,
        // read once per round from the project's config.
        let guia = if lente == LENTE_NUCLEO {
            guia_nucleo_con_registro(
                &proyecto::leer(e.project)
                    .map(|c| c.registro_hechos())
                    .unwrap_or_default(),
            )
        } else {
            lente_guia(lente)
        };
        let destino = salida.to_string_lossy().to_string();
        let (diff, huer, cambios) = ronda.get_or_insert_with(|| {
            let (huer, json) = huerfanas(e.workdir, e.base);
            (
                diff_acotado(git, e.workdir, e.base, e.head),
                huer,
                cambios(e, json.as_ref()),
            )
        });
        let texto = render(
            PLANTILLA,
            &[
                ("ticket", e.ticket),
                ("pedido", e.pedido),
                ("base", e.base),
                ("head", e.head),
                ("lente", lente),
                ("lente_guia", &guia),
                ("diff", diff),
                ("huerfanas", huer),
                ("cambios", cambios),
                ("encargo", &encargo),
                ("previa", &revision_previa(e, lente, git)),
                ("salida", &destino),
            ],
        );
        std::fs::write(&prompt, texto).map_err(|x| format!("{}: {x}", prompt.display()))?;
        let mut m = Map::new();
        for (k, v) in [
            // The bracketed id is what the stop reads to tell this lens's run
            // from the dev's and from its retry (`sesion::pids_corrida`).
            (
                "title",
                json!(format!(
                    "revisor {lente} {} [{id}]",
                    &e.head[..12.min(e.head.len())]
                )),
            ),
            ("id", json!(id)),
            ("rol", json!(ROL)),
            ("revisado", json!(e.pedido)),
            ("lente", json!(lente)),
            ("lentes", json!(lentes)),
            ("lentes_sombra", json!(sombra)),
            ("head", json!(e.head)),
            ("base", json!(e.base)),
            ("ticket", json!(e.ticket)),
            ("pm", json!(e.pm)),
            ("project", json!(e.project.to_string_lossy())),
            ("gestion", json!(e.gestion)),
            ("directory", json!(e.workdir.to_string_lossy())),
            ("harness", json!(e.harness)),
            ("modelo", json!(e.modelo)),
            ("expected", json!(salida.to_string_lossy())),
            ("prompt", json!(prompt.to_string_lossy())),
            ("status", json!("pending")),
            ("created", json!(cuando)),
        ] {
            m.insert(k.to_string(), v);
        }
        let ruta = qdir(e.root).join(format!("{id}.json"));
        reserva::escribir(e.root, &ruta, &Value::Object(m), &cuando)?;
        ids.push(id);
    }
    Ok(ids)
}

/// The review entries of `pedido` still in the queue (pending or claimed).
fn de_pedido(root: &Path, pedido: &str) -> Vec<relay_log::QueueEntry> {
    entradas(root)
        .into_iter()
        .filter(|e| {
            e.data.get("revisado").and_then(Value::as_str) == Some(pedido)
                && !e.suffix.ends_with(relay_log::DISCARDED_SUFFIX)
        })
        .collect()
}

/// Writes the discarded row of one review entry `datos`, with `motivo` and
/// the `extra` fields, then removes its live file `ruta`: the one discard
/// writer of a review (new head, terminal request, processed claim).
fn descartar(
    root: &Path,
    datos: &Value,
    ruta: Option<&Path>,
    motivo: &str,
    extra: &[(&str, Value)],
) -> Result<(), String> {
    let id = texto(datos, "id");
    if id.is_empty() {
        return Ok(());
    }
    let mut nuevos = datos.clone();
    if let Some(m) = nuevos.as_object_mut() {
        m.insert("status".into(), json!("descartado"));
        m.insert("motivo".into(), json!(motivo));
        for (k, v) in extra {
            m.insert((*k).to_string(), v.clone());
        }
    }
    let destino = qdir(root).join(format!("{id}{}", relay_log::DISCARDED_SUFFIX));
    reserva::escribir(
        root,
        &destino,
        &nuevos,
        &relay_engine_base::consumidor::ahora_iso(),
    )?;
    if let Some(ruta) = ruta.filter(|r| !r.as_os_str().is_empty()) {
        let _ = std::fs::remove_file(ruta);
    }
    Ok(())
}

/// Retires the pending reviews of other heads of `pedido`: a review of a head
/// that is no longer the registered one is obsolete by construction. Claims
/// already running are left to finish; their result is discarded on arrival
/// by the head check.
fn superseder(root: &Path, pedido: &str, head: &str) -> Result<(), String> {
    for entrada in de_pedido(root, pedido) {
        if entrada.data.get("head").and_then(Value::as_str) == Some(head)
            || entrada.suffix.ends_with(relay_log::CLAIM_SUFFIX)
        {
            continue;
        }
        descartar(
            root,
            &entrada.data,
            Some(&entrada.path),
            "head nuevo registrado",
            &[("superseded_by_head", json!(head))],
        )?;
    }
    Ok(())
}

/// Runs the engine's `StopReviewers` effect (REVISOR-MUERE-CON-PEDIDO): a
/// merged, closed or discarded `pedido` keeps no review. Every pending round
/// is retired; a claimed one first has its session stopped through
/// `detener` (production: [`detener_sesion`]). A claim whose stop is
/// unproven stays and is named in the error, so the outbox row retries.
pub fn detener_ronda(
    root: &Path,
    pedido: &str,
    detener: &dyn Fn(&Value) -> Result<(), String>,
) -> Result<(), String> {
    let mut sin_prueba = Vec::new();
    for entrada in de_pedido(root, pedido) {
        let corre = entrada.suffix.ends_with(relay_log::CLAIM_SUFFIX)
            && !texto(&entrada.data, "session").is_empty();
        if corre {
            if let Err(e) = detener(&entrada.data) {
                sin_prueba.push(format!("{}: {e}", texto(&entrada.data, "id")));
                continue;
            }
        }
        descartar(
            root,
            &entrada.data,
            Some(&entrada.path),
            "pedido terminal",
            &[],
        )?;
    }
    if sin_prueba.is_empty() {
        Ok(())
    } else {
        Err(sin_prueba.join("; "))
    }
}

/// Stops one reviewer's session through the harness that runs it, with the
/// process its launch recorded.
pub fn detener_sesion(entry: &Value) -> Result<(), String> {
    match relay_harness::fabrica::detener_de_recibo(
        texto(entry, "harness"),
        texto(entry, "session"),
        texto(entry, "id"),
        crate::reacciones::proceso_dev(entry),
    ) {
        relay_core::proceso::Detencion::Probada(_) => Ok(()),
        relay_core::proceso::Detencion::SinPrueba(razon) => Err(razon),
    }
}

/// Records the reviewer session on its queue entry (a review is not a pedido
/// transition: no receipt moves, the claim keeps the session) and in the
/// sessions registry.
pub fn registrar_lanzamiento(
    root: &Path,
    entry: &Value,
    sid: &str,
    harness: &str,
    dev: Option<u32>,
    cuando: &str,
) -> Result<(), String> {
    let mut datos = entry.clone();
    if let Some(m) = datos.as_object_mut() {
        m.insert("session".into(), json!(sid));
        m.insert("status".into(), json!("launching"));
        m.insert("fase".into(), json!("revisando"));
        // The same launch record a dev receipt keeps: a harness without a
        // session store reads the reviewer by its process.
        if let Some((pid, desde)) = dev.and_then(|p| relay_core::proceso::inicio(p).map(|t| (p, t)))
        {
            m.insert("dev".into(), json!({"pid": pid, "inicio": desde}));
        }
    }
    let ruta = PathBuf::from(texto(entry, "_path"));
    reserva::escribir(root, &ruta, &datos, cuando)?;
    let arbol = ["directory", "project"]
        .iter()
        .find_map(|k| entry.get(*k).and_then(Value::as_str))
        .unwrap_or("");
    if let Some(hash) = relay_gate::arbol_config::hash_archivos(Path::new(arbol)) {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
        let rol = format!("{ROL}-{}", texto(entry, "ticket"));
        relay_log::sesiones::registrar(&base, &rol, &hash, None, harness, sid, cuando)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Harness and model of the reviewer role in force under `conf`: the
/// declared `[roles.revisor]` values, else the dev harness and no model.
/// The one resolution for the first enqueue and for a fallen lens's retry.
fn harness_modelo_revisor(conf: &proyecto::ProyectoConfig, project: &Path) -> (String, String) {
    let roles = conf.roles_vigentes();
    let harness = relay_config::roles::harness(&roles, ROL)
        .map(str::to_string)
        .unwrap_or_else(|| crate::lanzador::elegir::default_dev_harness(project));
    let modelo = relay_config::roles::modelo(&roles, ROL)
        .map(str::to_string)
        .unwrap_or_default();
    (harness, modelo)
}

/// Ensures the detached worktree of an own request (`--pedido-propio`)
/// stands at `head`, in the directory its launch record already names:
/// nothing creates it at registration, so the round creates it here, and
/// a new head moves it instead of leaving the reviewers on the old tree.
/// The tree is this round's alone: a checkout there discards whatever a
/// reviewer left behind, never the supervisor's own checkout, whose
/// branch this request merely names. A path that exists and is no linked
/// worktree fails closed instead of being checked out blind.
fn asegurar_worktree_propio(
    git: &dyn Git,
    project: &Path,
    workdir: &Path,
    head: &str,
) -> Result<(), String> {
    if workdir.is_dir() {
        if workdir.join(".git").is_file() {
            let actual = git
                .correr(workdir, &["rev-parse", "HEAD"])
                .map_err(|e| {
                    format!(
                        "no se pudo leer el HEAD del worktree {}: {e}",
                        workdir.display()
                    )
                })?
                .trim()
                .to_string();
            if actual == head {
                return Ok(());
            }
            git.correr(workdir, &["checkout", "-q", "--detach", "-f", head])
                .map_err(|e| {
                    format!(
                        "no se pudo mover el worktree {} al head {head}: {e}",
                        workdir.display()
                    )
                })?;
            // `checkout -f` discards tracked changes but never untracked
            // files a reviewer left behind; without `-x` the clean keeps
            // ignored build output, so the next round starts on this
            // head's tree alone.
            return git
                .correr(workdir, &["clean", "-fdq"])
                .map(|_| ())
                .map_err(|e| {
                    format!(
                        "no se pudo limpiar el worktree {} tras moverlo al head {head}: {e}",
                        workdir.display()
                    )
                });
        }
        // An empty leftover directory is no worktree yet; a non-empty path
        // that is not one is never emptied blind.
        let vacio = std::fs::read_dir(workdir)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if !vacio {
            return Err(format!(
                "la ruta {} existe y no es un worktree vinculado: no se puede revisar el head {head}",
                workdir.display()
            ));
        }
        let _ = std::fs::remove_dir(workdir);
    }
    if let Some(parent) = workdir.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("no se pudo crear {}: {e}", parent.display()))?;
    }
    let ruta = workdir.to_string_lossy().into_owned();
    git.correr(project, &["worktree", "add", "--detach", &ruta, head])
        .map(|_| ())
        .map_err(|e| {
            format!(
                "no se pudo crear el worktree {} en el head {head}: {e}",
                workdir.display()
            )
        })
}

/// Leaves in the own worktree the marker the launcher leaves in a dev's one,
/// with the launch record's own values: the close compares the two and
/// refuses a worktree that names nobody.
fn marcar_worktree_propio(git: &dyn Git, dir: &Path, entry: &Value) -> Result<(), String> {
    let marca = ["id", "project", "branch", "base", "gestion", "directory"]
        .iter()
        .filter_map(|k| entry.get(*k).map(|v| ((*k).to_string(), v.clone())))
        .collect();
    crate::lanzador::preparar::escribir_marca(git, dir, &marca)
        .map_err(|e| format!("no se pudo marcar el worktree {}: {e}", dir.display()))
}

/// Runs the engine's `LaunchReviewers` effect (RONDA-POR-HEAD): with
/// `[revisores]` declared, enqueues the round for `head` of `pedido`. A head
/// that is no longer the current one, or an order that left the PR stages
/// (merged, closed, discarded), has nothing to review. The launch record
/// names the project, ticket and worktree; the diff base is where the head's
/// work starts against `origin/main` (the launch base when it cannot be
/// resolved), one base for the diff and the orphan detector: a branch behind
/// main is not charged main's own changes.
pub fn lanzar_ronda(
    root: &Path,
    pedido: &str,
    head: &str,
    git: &dyn Git,
) -> Result<Vec<String>, String> {
    use relay_core::estado::Estado;
    if relay_log::head_vigente_at(root, pedido).as_deref() != Some(head) {
        return Ok(Vec::new());
    }
    let pid = relay_core::ids::PedidoId::nuevo(pedido).map_err(|e| e.to_string())?;
    let estado = relay_log::connect_if_present(&relay_log::ruta_db(root))
        .and_then(|b| relay_log::proyeccion::leer(&b, &pid).ok().flatten())
        .map(|p| p.estado().clone());
    // Only an open head is reviewed: an approved, queued or merged one has
    // nothing left to review (REVISION-ANTES-DE-FIRMA).
    if !matches!(estado, Some(Estado::PrAbierta { .. })) {
        return Ok(Vec::new());
    }
    let entry = relay_log::launches_at(root)
        .into_iter()
        .rev()
        .find(|e| texto(e, "id") == pedido)
        .ok_or_else(|| format!("{pedido}: sin registro de lanzamiento"))?;
    let project = Path::new(texto(&entry, "project"));
    let Some(cfg) = config(project) else {
        return Ok(Vec::new());
    };
    // An approval in force over the head, recorded before the projection
    // catches up, leaves nothing to review either.
    if sin_revision(root, pedido, head, project, git).is_some() {
        return Ok(Vec::new());
    }
    let base = relay_git::base_de_trabajo(git, project, relay_git::MAIN_REF, head)
        .unwrap_or_else(|| texto(&entry, "base").to_string());
    let conf = proyecto::leer(project).map_err(|e| e.to_string())?;
    let (harness, modelo) = harness_modelo_revisor(&conf, project);
    let zonas: &[String] = conf
        .firma
        .as_ref()
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    // An own request's directory is only annotated at registration: the
    // round creates its detached worktree at `head` (or moves it there)
    // before anything reads from it. Failure goes back as the error; the
    // drain pass turns it into the supervisor's notice.
    if crate::pedido_propio::es_id_propio(pedido) {
        let dir = Path::new(texto(&entry, "directory"));
        asegurar_worktree_propio(git, project, dir, head)?;
        marcar_worktree_propio(git, dir, &entry)?;
    }
    let e = Encargo {
        root,
        pedido,
        ticket: texto(&entry, "ticket"),
        pm: texto(&entry, "pm"),
        head,
        base: &base,
        project,
        gestion: texto(&entry, "gestion"),
        workdir: Path::new(texto(&entry, "directory")),
        harness: &harness,
        modelo: &modelo,
        zonas,
    };
    encolar(&cfg, &e, git)
}

/// A parsed reviewer verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Veredicto {
    pub pedido: String,
    pub head: String,
    pub lente: String,
    pub veredicto: String,
    pub hallazgos: Vec<Finding>,
    /// The lens's confidence; absent reads as `Low`.
    pub confidence: Confidence,
}

impl Veredicto {
    /// Findings of severity `blocking`.
    #[must_use]
    pub fn n_blocking(&self) -> u32 {
        u32::try_from(self.hallazgos.iter().filter(|h| h.blocking).count()).unwrap_or(u32::MAX)
    }
}

/// Parses the reviewer JSON. Invalid JSON, a missing head/lens or an unknown
/// verdict is an error (the caller records a failed review); `devuelve`
/// without one concrete finding is also invalid (a vote needs evidence), and
/// so is `high` confidence with something left in `no_verificado`. An unknown
/// confidence or severity spelling is invalid too.
pub fn leer_veredicto(salida: &str) -> Result<Veredicto, String> {
    let v: Value =
        serde_json::from_str(salida.trim()).map_err(|e| format!("JSON inválido: {e}"))?;
    let campo = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let head = campo("head_revisado");
    if head.is_empty() {
        return Err("falta head_revisado".into());
    }
    let lente = campo("lente");
    if lente.is_empty() {
        return Err("falta lente".into());
    }
    let veredicto = campo("veredicto");
    if veredicto != "ok" && veredicto != "devuelve" {
        return Err(format!("veredicto desconocido {veredicto:?}"));
    }
    let confidence = match v.get("confidence").and_then(Value::as_str) {
        None => Confidence::Low,
        Some(c) => Confidence::parse(c.trim()).ok_or(format!("confidence desconocida {c:?}"))?,
    };
    let no_verificado = v
        .get("no_verificado")
        .and_then(Value::as_array)
        .is_some_and(|xs| {
            xs.iter()
                .any(|x| x.as_str().map_or(!x.is_null(), |t| !t.trim().is_empty()))
        });
    if confidence == Confidence::High && no_verificado {
        return Err("confidence high con no_verificado: lo no verificado baja la confianza".into());
    }
    let hallazgos: Vec<Finding> = v
        .get("hallazgos")
        .and_then(Value::as_array)
        .map(|xs| {
            xs.iter()
                .filter_map(|h| {
                    let archivo = h
                        .get("archivo")
                        .and_then(Value::as_str)
                        .or_else(|| h.get("archivo_linea").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string();
                    let linea = h.get("linea").and_then(Value::as_u64).or_else(|| {
                        h.get("archivo_linea")
                            .and_then(Value::as_str)
                            .and_then(|t| t.rsplit(':').next().and_then(|n| n.parse().ok()))
                    });
                    let evidencia = h
                        .get("evidencia")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let severity = match h.get("severity").and_then(Value::as_str) {
                        // Fail closed: a finding without a severity is blocking.
                        None | Some("blocking") => Ok(true),
                        Some("minor") => Ok(false),
                        Some(otra) => Err(format!("severity desconocida {otra:?}")),
                    };
                    (!archivo.is_empty()).then(|| {
                        severity.map(|blocking| Finding {
                            file: archivo,
                            line: linea,
                            evidence: evidencia,
                            blocking,
                        })
                    })
                })
                .collect::<Result<_, _>>()
        })
        .transpose()?
        .unwrap_or_default();
    if veredicto == "devuelve" && hallazgos.is_empty() {
        return Err("devuelve sin hallazgos: un voto necesita evidencia".into());
    }
    match v.get("candados") {
        None | Some(Value::Null) => {}
        Some(Value::Array(xs)) => xs.iter().try_for_each(validar_candado)?,
        Some(_) => return Err("candados no es una lista".into()),
    }
    Ok(Veredicto {
        pedido: campo("pedido"),
        head,
        lente,
        veredicto,
        hallazgos,
        confidence,
    })
}

/// Whether `donde` is an `archivo:línea` location with a numeric line.
fn ubicacion(donde: &str) -> bool {
    donde
        .rsplit_once(':')
        .is_some_and(|(archivo, linea)| !archivo.is_empty() && linea.parse::<u64>().is_ok())
}

/// Checks one `candados` entry of the inverse lens's verdict: the removed
/// line, its class, the class's payload (`donde` or `usos`) and the evidence.
/// The supervisor reads the entries in the verdict file before authorizing
/// with `--candados-ok`.
fn validar_candado(x: &Value) -> Result<(), String> {
    let campo = |k: &str| x.get(k).and_then(Value::as_str).unwrap_or("").trim();
    // A pasted diff line carries its `-`.
    let afirmacion = campo("assert").trim_start_matches('-').trim();
    if campo("archivo").is_empty() || afirmacion.is_empty() {
        return Err("candado sin archivo o assert".into());
    }
    match campo("clase") {
        clase @ ("replaced" | "covers_live") => {
            if !ubicacion(campo("donde")) {
                return Err(format!("candado {clase} sin donde archivo:línea"));
            }
        }
        "dead_code" => {
            if x.get("usos").and_then(Value::as_u64) != Some(0) {
                return Err("candado dead_code sin usos = 0".into());
            }
        }
        otra => return Err(format!("clase de candado desconocida {otra:?}")),
    }
    if campo("evidencia").is_empty() {
        return Err("candado sin evidencia".into());
    }
    Ok(())
}

/// What processing one finished review did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Procesado {
    /// Head no longer current: the verdict was discarded, no event.
    Descartado,
    /// The verdict was recorded.
    Registrado(Veredicto),
    /// No verdict: recorded as a failed review.
    Caido(String),
}

struct EventoRevision<'a> {
    pedido: &'a str,
    head: &'a str,
    lente: &'a str,
    veredicto: Option<&'a Veredicto>,
    motivo: &'a str,
}

impl EventoRevision<'_> {
    fn registrar(&self, root: &Path) -> Result<(), String> {
        use relay_core::entorno::{Reloj, Sistema};
        use relay_core::evento::{Actor, Evento, Instante};
        use relay_core::ids::{PedidoId, Sha};
        let pid = PedidoId::nuevo(self.pedido).map_err(|e| e.to_string())?;
        let head = Sha::nuevo(self.head).map_err(|e| e.to_string())?;
        let ahora = Sistema.ahora();
        let en = Instante::nuevo(ahora.as_str()).map_err(|e| e.to_string())?;
        let actor = Actor::nuevo(ROL).map_err(|e| e.to_string())?;
        let evento = match self.veredicto {
            Some(v) => Evento::Revisado {
                pedido: pid,
                head,
                lente: self.lente.to_string(),
                veredicto: v.veredicto.clone(),
                n_hallazgos: u32::try_from(v.hallazgos.len()).unwrap_or(u32::MAX),
                actor,
                en,
                confidence: Some(v.confidence),
                n_blocking: v.n_blocking(),
            },
            None => Evento::RevisionCaida {
                pedido: pid,
                head,
                lente: self.lente.to_string(),
                motivo: self.motivo.to_string(),
                actor,
                en,
            },
        };
        registrar_evento(root, self.pedido, &evento)
    }
}

/// Summary of one decided round for the supervisor's notice: each lens, its findings
/// and what the combined verdict did.
fn resumen(dir: &Path, pedido: &str, head: &str, lentes: &[String], decision: &str) -> String {
    let corto = head.get(..12).unwrap_or(head);
    let mut lineas = vec![format!("[revisión] {} head {corto}:", pedido)];
    let mut hallazgos = Vec::new();
    for lente in lentes {
        match veredicto_de(dir, pedido, head, lente) {
            Ok(v) => {
                lineas.push(format!(
                    "- {}: {} ({} hallazgos)",
                    v.lente,
                    v.veredicto,
                    v.hallazgos.len()
                ));
                for h in v.hallazgos {
                    hallazgos.push(format!("- {} {}: {}", v.lente, h.location(), h.evidence));
                }
            }
            Err(motivo) => lineas.push(format!("- {lente}: revisión no disponible ({motivo})")),
        }
    }
    lineas.extend(hallazgos);
    lineas.push(format!("Veredicto combinado: {decision}"));
    lineas.join("\n")
}

/// The verdict file of one lens over `head`: the expected
/// `REV-<pedido>--<head12>--<lente>.json`, or, when that file does not
/// exist, the same name with the full SHA of `head` (a lens sometimes
/// writes the full SHA it was given in the prompt instead of the 12-char
/// prefix of the path). The one path rule for whoever reads or removes a
/// verdict file: [`veredicto_de`], the round's reception in [`procesar`] and
/// [`reintentar`].
fn archivo_veredicto(dir: &Path, pedido: &str, head: &str, lente: &str) -> PathBuf {
    let esperado = dir.join(format!("{}.json", id(pedido, head, lente)));
    if esperado.exists() {
        return esperado;
    }
    dir.join(format!("{PREFIJO}{pedido}--{head}--{lente}.json"))
}

/// The verdict file of one lens over `head`, parsed: the one reader of a
/// `REV-<pedido>--<head12>--<lente>.json` file, shared by the round summary
/// and by the rework's findings (`crate::rework::hallazgos`).
pub(crate) fn veredicto_de(
    dir: &Path,
    pedido: &str,
    head: &str,
    lente: &str,
) -> Result<Veredicto, String> {
    let ruta = archivo_veredicto(dir, pedido, head, lente);
    std::fs::read_to_string(&ruta)
        .map_err(|e| e.to_string())
        .and_then(|t| leer_veredicto(&t))
}

/// Suffix of the queue id of the one retry of a fallen lens.
const REINTENTO: &str = "--retry";

/// The lenses the round of `entry` asked for.
fn lentes_de(entry: &Value) -> Vec<String> {
    entry
        .get("lentes")
        .and_then(Value::as_array)
        .map(|xs| {
            xs.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The lenses of `entry` that run in shadow (LENTE-NUCLEO): measured, never
/// read by the combined verdict. An entry without the field has none.
fn sombra_de(entry: &Value) -> Vec<String> {
    entry
        .get("lentes_sombra")
        .and_then(Value::as_array)
        .map(|xs| {
            xs.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The lenses of `entry` the round decides with: everything but the shadow
/// ones.
fn deciden_de(entry: &Value) -> Vec<String> {
    let sombra = sombra_de(entry);
    lentes_de(entry)
        .into_iter()
        .filter(|l| !sombra.contains(l))
        .collect()
}

/// The round of `entry`'s head as the combined verdict reads it: one lens
/// verdict per requested lens with a recorded fact. The last fact of a lens
/// wins; a lens whose last fact is a fall counts its falls over this head.
fn ronda(root: &Path, entry: &Value, lentes: &[String]) -> Vec<LensVerdict> {
    let pedido = texto(entry, "revisado");
    let head = texto(entry, "head");
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return Vec::new();
    };
    let hechos: Vec<relay_log::consultas::Revision> =
        relay_log::consultas::revisiones_de(&base, pedido)
            .into_iter()
            .filter(|r| r.head == head)
            .collect();
    let dir = dir(root);
    let mut out = Vec::new();
    for lente in lentes {
        let de_lente: Vec<&relay_log::consultas::Revision> =
            hechos.iter().filter(|r| &r.lente == lente).collect();
        let Some(ultimo) = de_lente.last() else {
            continue;
        };
        let outcome = match &ultimo.veredicto {
            Some(v) => LensOutcome::Voted {
                approves: v == "ok",
                confidence: ultimo.confidence,
                n_blocking: ultimo.n_blocking,
                findings: veredicto_de(&dir, pedido, head, lente)
                    .map(|v| v.hallazgos)
                    .unwrap_or_default(),
            },
            None => LensOutcome::Fell {
                times: u32::try_from(de_lente.iter().filter(|r| r.veredicto.is_none()).count())
                    .unwrap_or(u32::MAX),
            },
        };
        out.push(LensVerdict {
            lens: lente.clone(),
            outcome,
        });
    }
    out
}

/// Last word of one lens over a head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LenteEstado {
    /// A verdict was written.
    Veredicto {
        veredicto: String,
        hallazgos: u32,
        blocking: u32,
    },
    /// It fell without a verdict: still missing.
    Caida,
    /// No fact yet.
    SinHecho,
}

impl LenteEstado {
    /// Whether the lens wrote a verdict.
    #[must_use]
    pub fn escrita(&self) -> bool {
        matches!(self, Self::Veredicto { .. })
    }
}

/// How the signature wait of one head stands (REVISION-ANTES-DE-FIRMA).
#[derive(Debug, Clone, PartialEq)]
pub struct Espera {
    /// Lenses configured for the head, in round order.
    pub lentes: Vec<String>,
    /// Last state of each lens, same order as `lentes`.
    pub estados: Vec<LenteEstado>,
    /// Lenses without a verdict yet.
    pub faltan: Vec<String>,
    /// Minutes left before the request goes out without them (0: expired).
    pub restan_min: u64,
    /// The request is due: every lens answered or the wait expired.
    pub debida: bool,
    /// Moment the round closed (its last lens fact) or expired
    /// (`espera_max_min`): where the signature step's clock starts
    /// (REVISION-ANTES-DE-FIRMA item 7). `None` while it runs.
    pub cierre_s: Option<f64>,
}

/// One head the signature wait reads.
pub struct EsperaHead<'a> {
    pub root: &'a Path,
    pub project: &'a Path,
    pub pedido: &'a str,
    pub head: &'a str,
    pub cfg: &'a RevisoresCfg,
    pub zonas: &'a [String],
    pub git: &'a dyn Git,
}

/// The signature wait of `c.head`: the lenses `c.cfg` configures for it,
/// their last fact, and the minutes left of `[revisores] espera_max_min`
/// counted from the head's `PrAbierta`. `None` without lenses to wait for or
/// without a registration to count from.
#[must_use]
pub fn espera_firma(c: &EsperaHead<'_>, ahora_s: f64) -> Option<Espera> {
    let (root, project, pedido, head) = (c.root, c.project, c.pedido, c.head);
    if c.cfg.vigentes().is_empty() || pedido.is_empty() || head.is_empty() {
        return None;
    }
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root))?;
    let inicio = relay_log::consultas::pr_abierta_ts(&base, pedido, head)
        .and_then(|ts| relay_core::tiempo::parsear_iso(&ts))?;
    let hechos: Vec<relay_log::consultas::Revision> =
        relay_log::consultas::revisiones_de(&base, pedido)
            .into_iter()
            .filter(|r| r.head == head)
            .collect();
    drop(base);
    let Lentes { lentes, .. } = lentes_del_head(c.cfg, project, head, c.zonas, c.git);
    let mut estados = Vec::new();
    let mut faltan = Vec::new();
    for lente in &lentes {
        let estado = match hechos.iter().rfind(|r| &r.lente == lente) {
            Some(r) => match &r.veredicto {
                Some(v) => LenteEstado::Veredicto {
                    veredicto: v.clone(),
                    hallazgos: r.n_hallazgos,
                    blocking: r.n_blocking,
                },
                None => LenteEstado::Caida,
            },
            None => LenteEstado::SinHecho,
        };
        if !estado.escrita() {
            faltan.push(lente.clone());
        }
        estados.push(estado);
    }
    let fin = inicio + c.cfg.espera_max_min() as f64 * 60.0;
    let restan_min = ((fin - ahora_s) / 60.0).ceil().max(0.0) as u64;
    let debida = faltan.is_empty() || ahora_s >= fin;
    // The round's close: the last fact of the configured lenses, or the
    // expiry when one never answered. A late verdict does not move a round
    // the expiry already released, and the clock never starts in the future.
    let ultimo = lentes
        .iter()
        .filter_map(|lente| {
            hechos
                .iter()
                .rfind(|r| &r.lente == lente)
                .and_then(|r| relay_core::tiempo::parsear_iso(&r.ts))
        })
        .reduce(f64::max);
    let cierre_s = debida.then(|| {
        if faltan.is_empty() {
            ultimo.map_or(ahora_s, |t| t.min(fin)).min(ahora_s)
        } else {
            fin.min(ahora_s)
        }
    });
    Some(Espera {
        lentes,
        estados,
        faltan,
        restan_min,
        debida,
        cierre_s,
    })
}

/// The signature wait of one PR head over every delivered order of `pr`
/// ([`recibos::pedidos_de_pr`]): the missing lenses of all rounds, in round
/// order and without duplicates, the longest wait left, and whether every
/// round is due. `esperas` keeps each order's round for the notice. One
/// reader for `aprobar` and the signature request: they never enumerate the
/// PR's orders for themselves.
#[derive(Debug, Clone, PartialEq)]
pub struct EsperaPr {
    pub faltan: Vec<String>,
    pub restan_min: u64,
    pub debida: bool,
    pub esperas: Vec<(String, Espera)>,
    /// Latest round close among the PR's orders, once every round is due:
    /// the signature step's clock origin (item 7). `None` while one runs.
    pub desde_s: Option<f64>,
}

/// One PR head the signature wait reads: every delivered order of `pr`.
pub struct EsperaPrHead<'a> {
    pub root: &'a Path,
    pub project: &'a Path,
    pub pr: u64,
    pub head: &'a str,
    pub cfg: &'a RevisoresCfg,
    pub zonas: &'a [String],
    pub git: &'a dyn Git,
}

#[must_use]
pub fn espera_de_pr(c: &EsperaPrHead<'_>, ahora_s: f64) -> EsperaPr {
    let mut out = EsperaPr {
        faltan: Vec::new(),
        restan_min: 0,
        debida: true,
        esperas: Vec::new(),
        desde_s: None,
    };
    for pedido in recibos::pedidos_de_pr(c.root, c.pr) {
        let Some(e) = espera_firma(
            &EsperaHead {
                root: c.root,
                project: c.project,
                pedido: &pedido,
                head: c.head,
                cfg: c.cfg,
                zonas: c.zonas,
                git: c.git,
            },
            ahora_s,
        ) else {
            continue;
        };
        if !e.debida {
            out.debida = false;
            out.restan_min = out.restan_min.max(e.restan_min);
            for lente in &e.faltan {
                if !out.faltan.contains(lente) {
                    out.faltan.push(lente.clone());
                }
            }
        }
        if let Some(t) = e.cierre_s {
            out.desde_s = Some(out.desde_s.map_or(t, |d| d.max(t)));
        }
        out.esperas.push((pedido, e));
    }
    if !out.debida {
        out.desde_s = None;
    }
    out
}

/// One line of evidence, cut on a char boundary.
fn una_linea(texto: &str) -> String {
    const TOPE: usize = 160;
    let linea = texto.lines().next().unwrap_or("").trim();
    if linea.chars().count() <= TOPE {
        return linea.to_string();
    }
    format!("{}…", linea.chars().take(TOPE).collect::<String>())
}

/// The review block that travels with the signature request: each lens's
/// verdict, its findings (`archivo:línea` + one line; the blocking ones
/// first, the minor ones marked as notes, since nothing else shows them to
/// the signer) and the lenses that did not answer.
#[must_use]
pub fn resumen_firma(root: &Path, pedido: &str, head: &str, e: &Espera) -> String {
    let corto = head.get(..12).unwrap_or(head);
    let mut lineas = vec![format!("revisión head {corto}:")];
    for (lente, estado) in e.lentes.iter().zip(&e.estados) {
        match estado {
            LenteEstado::Veredicto {
                veredicto,
                hallazgos,
                blocking,
            } => {
                lineas.push(format!(
                    "- {lente}: {veredicto} ({hallazgos} hallazgos, {blocking} blocking)"
                ));
                if *hallazgos > 0 {
                    if let Ok(mut v) = veredicto_de(&dir(root), pedido, head, lente) {
                        v.hallazgos.sort_by_key(|h| !h.blocking);
                        for h in &v.hallazgos {
                            lineas.push(format!(
                                "  - {}{}: {}",
                                if h.blocking { "" } else { "note · " },
                                h.location(),
                                una_linea(&h.evidence)
                            ));
                        }
                    }
                }
            }
            LenteEstado::Caida => lineas.push(format!("- {lente}: sin veredicto (revisión caída)")),
            LenteEstado::SinHecho => lineas.push(format!("- {lente}: sin respuesta")),
        }
    }
    lineas.join("\n")
}

/// The combined-verdict policy of `entry`'s project: `[revisores]
/// confianza_min` when declared, high otherwise (the `Policy` default).
fn policy_de(entry: &Value) -> Policy {
    let project = Path::new(texto(entry, "project"));
    let min_confidence = proyecto::leer(project)
        .ok()
        .and_then(|c| c.revisores)
        .map_or(Confidence::High, |r| r.confianza_min());
    Policy { min_confidence }
}

/// Evaluates the round of `entry` after one of its facts was recorded: a
/// lens that fell once runs again; a complete round is decided once. The
/// shadow lenses (LENTE-NUCLEO) are not read here: their facts are recorded
/// and measured, nothing more, until FIRMA-ZONAS.
fn cerrar_ronda(
    root: &Path,
    entry: &Value,
    entorno: &dyn Entorno,
    git: &dyn Git,
) -> Result<(), String> {
    let lentes = deciden_de(entry);
    if lentes.is_empty() {
        return Ok(());
    }
    let ronda = ronda(root, entry, &lentes);
    let veredicto = combined_verdict(&ronda, &policy_de(entry));
    if let Combined::Retry(caidas) = &veredicto {
        for lente in caidas {
            reintentar(root, entry, lente)?;
        }
        return Ok(());
    }
    if ronda.len() < lentes.len() {
        return Ok(());
    }
    decidir(root, entry, entorno, git, &lentes, &veredicto)
}

/// Enqueues the one retry of `lente` over `entry`'s head: same prompt and
/// output path (a stale output is removed first, under either name), its own
/// queue id, and the harness/modelo in force now ([`harness_modelo_revisor`],
/// or the fallen entry's when the config cannot be read). Never
/// a second retry: an entry with that id, in any stage, already is it.
fn reintentar(root: &Path, entry: &Value, lente: &str) -> Result<(), String> {
    let pedido = texto(entry, "revisado");
    let head = texto(entry, "head");
    let base_id = id(pedido, head, lente);
    let rid = format!("{base_id}{REINTENTO}");
    if entradas(root).iter().any(|e| texto(&e.data, "id") == rid) {
        return Ok(());
    }
    let dir = dir(root);
    let salida = dir.join(format!("{base_id}.json"));
    let _ = std::fs::remove_file(&salida);
    // With the expected name gone, the rule yields the full-SHA one.
    let _ = std::fs::remove_file(archivo_veredicto(&dir, pedido, head, lente));
    let cuando = relay_engine_base::consumidor::ahora_iso();
    let mut m = Map::new();
    for k in [
        "rol",
        "revisado",
        "lentes",
        "lentes_sombra",
        "head",
        "base",
        "ticket",
        "pm",
        "project",
        "gestion",
        "directory",
        "harness",
        "modelo",
    ] {
        if let Some(v) = entry.get(k) {
            m.insert(k.to_string(), v.clone());
        }
    }
    // The retry starts on the harness/modelo in force now, not the fallen
    // entry's. An unreadable config keeps the copied values above.
    let project = Path::new(texto(entry, "project"));
    if let Ok(conf) = proyecto::leer(project) {
        let (harness, modelo) = harness_modelo_revisor(&conf, project);
        m.insert("harness".to_string(), json!(harness));
        m.insert("modelo".to_string(), json!(modelo));
    }
    for (k, v) in [
        // Its own bracketed id, like the first attempt: the stop of the retry
        // reads it, and the stop of the original lens does not match it.
        (
            "title",
            json!(format!(
                "revisor {lente} {} [{rid}] (retry)",
                &head[..12.min(head.len())]
            )),
        ),
        ("id", json!(rid)),
        ("lente", json!(lente)),
        ("expected", json!(salida.to_string_lossy())),
        (
            "prompt",
            json!(dir.join(format!("{base_id}.prompt.md")).to_string_lossy()),
        ),
        ("status", json!("pending")),
        ("created", json!(cuando)),
    ] {
        m.insert(k.to_string(), v);
    }
    reserva::escribir(
        root,
        &qdir(root).join(format!("{rid}.json")),
        &Value::Object(m),
        &cuando,
    )
    .map(|_| ())
}

/// Records one reviewer event of `pedido` through the single writer.
fn registrar_evento(
    root: &Path,
    pedido: &str,
    evento: &relay_core::evento::Evento,
) -> Result<(), String> {
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    relay_log::registrar(
        &mut base,
        evento,
        relay_log::Origen::numerado(format!("revisor#{pedido}")),
        None,
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Whether the round of `head` was already decided (its `RoundDecided`).
fn decidida(root: &Path, pedido: &str, head: &str) -> bool {
    relay_log::connect_if_present(&relay_log::ruta_db(root)).is_some_and(|b| {
        relay_log::consultas::round_decisions(&b)
            .iter()
            .any(|r| r.pedido == pedido && r.head == head)
    })
}

/// Whether the head of `entry` removes assertions, by the gate's own scan:
/// the fact `aprobar_fuera_de_zona` refuses to approve over. `Err`: git could
/// not answer, so the round stays undecided and [`procesar`] evaluates it
/// again.
fn tiene_asserts_borrados(entry: &Value, git: &dyn Git) -> Result<bool, String> {
    let head = texto(entry, "head");
    let project = Path::new(texto(entry, "project"));
    if texto(entry, "revisado").is_empty() || head.is_empty() || !project.is_dir() {
        return Ok(false);
    }
    crate::prefirma::borrados_de_pr(git, project, texto(entry, "base"), head)
        .map(|b| !b.is_empty())
        .map_err(|e| format!("deleted assertions not verified: {e}"))
}

/// The net-work reading of `entry`'s head (deleted assertions and deleted
/// functions) in one git pass, or `None` when there is nothing to measure.
/// `Err`: git could not answer, so the round stays undecided.
fn lectura_borrados(
    entry: &Value,
    git: &dyn Git,
) -> Result<Option<relay_gate::borrados::Lectura>, String> {
    let head = texto(entry, "head");
    let project = Path::new(texto(entry, "project"));
    if texto(entry, "revisado").is_empty() || head.is_empty() || !project.is_dir() {
        return Ok(None);
    }
    crate::prefirma::lectura_de_pr(git, project, texto(entry, "base"), head)
        .map(Some)
        .map_err(|e| format!("deleted assertions not verified: {e}"))
}

/// Why the verdict of `head` stays a shadow decision, if it does: `decide
/// = off`, a head in a `[firma]` zone (an unknown diff counts as one), or
/// an order no longer open for review at that head. Only an approval with no
/// deleted assertions escapes the shadow (and, with `[firma]
/// borrados_al_dueno`, an approval whose head deletes functions): returns
/// and escalations always stay in it. `Err`:
/// the deleted assertions could not be read, so nothing is decided yet.
fn sombra(
    root: &Path,
    entry: &Value,
    git: &dyn Git,
    veredicto: &Combined,
) -> Result<Option<String>, String> {
    use relay_config::proyecto::Decide;
    use relay_core::estado::Estado;
    let pedido = texto(entry, "revisado");
    let head = texto(entry, "head");
    let project = Path::new(texto(entry, "project"));
    let conf = proyecto::leer(project).ok();
    let decide = conf
        .as_ref()
        .and_then(|c| c.revisores.as_ref())
        .map(|r| r.decide)
        .unwrap_or_default();
    if decide == Decide::Off {
        return Ok(Some("decisión sombra (decide = off)".to_string()));
    }
    let zonas: &[String] = conf
        .as_ref()
        .and_then(|c| c.firma.as_ref())
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    if crate::firma_nativa::toca_zona_pr(project, head, zonas, git) {
        return Ok(Some("decisión sombra (head en zona [firma])".to_string()));
    }
    let Ok(pid) = relay_core::ids::PedidoId::nuevo(pedido) else {
        return Ok(None);
    };
    let estado = relay_log::connect_if_present(&relay_log::ruta_db(root))
        .and_then(|b| relay_log::proyeccion::leer(&b, &pid).ok().flatten())
        .map(|p| p.estado().clone());
    if let Some(por) = match estado {
        Some(Estado::PrAbierta { head: Some(h), .. }) if h.as_str() == head => None,
        otro => Some(format!(
            "decisión sombra (el pedido ya no espera revisión de este head: {})",
            otro.map_or_else(|| "sin proyección".to_string(), |e| e.nombre().to_string())
        )),
    } {
        return Ok(Some(por));
    }
    if !matches!(veredicto, Combined::Approve) {
        return Ok(Some(
            "shadow decision (decide = aprobar_fuera_de_zona: only approvals decide)".to_string(),
        ));
    }
    // BORRAR-FUNCIONES-AL-DUENO: with `[firma] borrados_al_dueno` a head
    // that deletes functions never signs alone — away window or not (with
    // the window open the technical role decides at `aprobar` instead).
    let borrados_al_dueno = conf
        .as_ref()
        .and_then(|c| c.firma.as_ref())
        .is_some_and(|f| f.borrados_al_dueno);
    if borrados_al_dueno {
        let lectura = lectura_borrados(entry, git)?;
        if let Some(lectura) = lectura {
            if !lectura.funciones.is_empty() {
                let nombres = lectura
                    .funciones
                    .iter()
                    .map(|f| format!("{}::{}", f.ruta, f.nombre))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Ok(Some(format!(
                    "decisión sombra (decide = aprobar_fuera_de_zona: \
                     funciones borradas al dueño: {nombres})"
                )));
            }
            if !lectura.hallados.is_empty() {
                return Ok(Some(
                    "shadow decision (decide = aprobar_fuera_de_zona: deleted assertions)"
                        .to_string(),
                ));
            }
        }
        return Ok(None);
    }
    if tiene_asserts_borrados(entry, git)? {
        return Ok(Some(
            "shadow decision (decide = aprobar_fuera_de_zona: deleted assertions)".to_string(),
        ));
    }
    Ok(None)
}

/// Records the binding decision: `Approved` from the reviewers.
fn aprobar(
    root: &Path,
    pedido: &str,
    head: &str,
    actor: relay_core::evento::Actor,
    en: relay_core::evento::Instante,
) -> Result<(), String> {
    use relay_core::evento::{ApprovalSource, Evento};
    let evento = Evento::Approved {
        pedido: relay_core::ids::PedidoId::nuevo(pedido).map_err(|e| e.to_string())?,
        head: relay_core::ids::Sha::nuevo(head).map_err(|e| e.to_string())?,
        source: ApprovalSource::Reviewers,
        actor,
        en,
        harness: None,
        sesion: None,
        nota: None,
        sin_revisores: None,
    };
    registrar_evento(root, pedido, &evento)
}

/// The PR `pedido` registered.
fn pr_de(root: &Path, pedido: &str) -> Result<Option<u64>, String> {
    relay_log::registered_pr_at(root, pedido)
        .map(|r| r.pr.map(relay_core::ids::NumeroPr::get))
        .map_err(|e| e.to_string())
}

/// Decides a complete round once per (pedido, head): the approval when the
/// project lets the verdict decide over this head, the shadow decision
/// otherwise; then its `RoundDecided` fact and the one notice.
fn decidir(
    root: &Path,
    entry: &Value,
    entorno: &dyn Entorno,
    git: &dyn Git,
    lentes: &[String],
    veredicto: &Combined,
) -> Result<(), String> {
    let pedido = texto(entry, "revisado");
    let head = texto(entry, "head");
    if decidida(root, pedido, head) {
        return Ok(());
    }
    use relay_core::entorno::{Reloj, Sistema};
    use relay_core::evento::{Actor, Evento, Instante};
    let actor = Actor::nuevo(ROL).map_err(|e| e.to_string())?;
    let en = Instante::nuevo(Sistema.ahora().as_str()).map_err(|e| e.to_string())?;
    let rotulo = veredicto.label();
    let (decides, efecto) = match sombra(root, entry, git, veredicto)? {
        Some(por) => (false, por),
        None => match aprobar(root, pedido, head, actor.clone(), en.clone()) {
            Ok(()) => (true, "aprobado por los revisores".to_string()),
            Err(e) => (false, format!("no aplicado: {e}")),
        },
    };
    registrar_evento(
        root,
        pedido,
        &Evento::RoundDecided {
            pedido: relay_core::ids::PedidoId::nuevo(pedido).map_err(|e| e.to_string())?,
            head: relay_core::ids::Sha::nuevo(head).map_err(|e| e.to_string())?,
            decision: rotulo.clone(),
            decides,
            efecto: efecto.clone(),
            actor,
            en,
        },
    )?;
    let decision = format!("{rotulo} → {efecto}");
    let dir = dir(root);
    let cuerpo = resumen(&dir, pedido, head, lentes, &decision);
    let objeto = format!("revision:{pedido}");
    let hecho = format!("revisor:{pedido}:{head}");
    let envio = Envio {
        clase: "resultado",
        remitente: ROL,
        texto: &cuerpo,
        ticket: Some(texto(entry, "ticket")).filter(|t| !t.is_empty()),
        pm: Some(texto(entry, "pm")).filter(|t| !t.is_empty()),
        objeto: Some(&objeto),
        head: Some(head),
        hecho: Some(&hecho),
        ..Envio::default()
    };
    if let Err(e) = relay_avisos::envio::enviar(root, &envio, entorno) {
        // The decision is already recorded; a notice that cannot go out is
        // said and does not undo it.
        eprintln!("revisor: aviso al supervisor no enviado: {e}");
    }
    Ok(())
}

/// Processes the finished reviews of the queue: one claim per review.
///
/// Pending requests of a head that no longer needs a review are discarded
/// first ([`podar`]). A claim whose head is no longer registered, or whose
/// order closed, is discarded with that motive, never as a failed review.
/// With an output file, the verdict is recorded (or the failure, when the
/// JSON is invalid). Without one, a dead session and an unobservable claim
/// past its limit count as a failed review; a live one is waited on while
/// its head lives, up to the same per-attempt cap as a dev
/// (`[topes] intento_tope_s`): past it the session is stopped through
/// `detener` (production: [`detener_sesion`]) and the round records the
/// failure, so a hung review never holds its slot forever.
/// Liveness is `viveza` (production: [`crate::reacciones::viveza_de`], the
/// one owner; an idle session whose recorded process still runs is alive).
/// Every path retires the claim. A recorded fact evaluates the round
/// (VEREDICTO-COMBINADO): `git` reads whether the head touches a zone.
pub fn procesar(
    root: &Path,
    viveza: &dyn Fn(&Value) -> crate::reacciones::Viveza,
    detener: &dyn Fn(&Value) -> Result<(), String>,
    entorno: &dyn Entorno,
    git: &dyn Git,
    ahora_s: f64,
) {
    if let Err(e) = podar(root, git) {
        eprintln!("revisor: poda no aplicada: {e}");
    }
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let (reclamos, resto): (Vec<_>, Vec<_>) = relay_log::show_queue(base.as_ref(), root)
        .into_iter()
        .filter(|e| es_entrada(&e.data))
        .partition(|e| e.suffix.ends_with(relay_log::CLAIM_SUFFIX));
    // The list is a snapshot: no read connection stays open while the loop
    // writes events and queue rows.
    drop(base);
    for entrada in &resto {
        redecidir(root, &entrada.data, entorno, git);
    }
    for entrada in reclamos {
        let entry = &entrada.data;
        let pedido = texto(entry, "revisado");
        let head = texto(entry, "head");
        if pedido.is_empty() || head.is_empty() {
            retirar(root, entry, "entrada de revisión incompleta");
            continue;
        }
        let vigente = relay_log::head_vigente_at(root, pedido);
        if vigente.as_deref() != Some(head) {
            retirar(root, entry, "head ya no vigente");
            continue;
        }
        if cerrado(root, pedido) {
            retirar(root, entry, "pedido terminal: la revisión se detiene");
            continue;
        }
        let esperado = archivo_veredicto(&dir(root), pedido, head, texto(entry, "lente"));
        let salida = std::fs::read_to_string(&esperado).ok();
        let resultado = match salida {
            Some(texto) => recibir(root, entry, &texto, entorno, git),
            None => {
                let sesion = texto(entry, "session");
                use crate::reacciones::Viveza;
                let vivo = if sesion.is_empty() {
                    Viveza::NoConsultable(crate::reacciones::Razon::SinReporte)
                } else {
                    viveza(entry)
                };
                let ts = relay_core::tiempo::parsear_iso(&entrada.ts).unwrap_or(ahora_s);
                match vivo {
                    // Only a dead session (its process ended) has finished
                    // without a verdict.
                    Viveza::Muerta => caer(
                        root,
                        entry,
                        "la sesión terminó sin escribir su veredicto",
                        entorno,
                        git,
                    ),
                    // A live session is waited on while its head lives, but
                    // not past the per-attempt cap a dev gets
                    // (DEV-VIDA-INTENTO point 4): a hung review that the
                    // harness still reports alive would hold its slot
                    // forever. Past `[topes] intento_tope_s` the session is
                    // stopped through the product path and the round
                    // records the failure.
                    Viveza::Viva if ahora_s - ts > tope_intento(entry) => match detener(entry) {
                        Ok(()) => caer(
                            root,
                            entry,
                            "la revisión excedió el tope de vida",
                            entorno,
                            git,
                        ),
                        // An unproven stop keeps the claim, like
                        // `detener_ronda`: retiring it would leave the
                        // session running unmanaged.
                        Err(e) => {
                            eprintln!("revisor {}: no se pudo detener: {e}", texto(entry, "id"));
                            continue;
                        }
                    },
                    Viveza::Viva => continue,
                    Viveza::NoConsultable(_) => {
                        // No session yet: an expired claim never started.
                        // With an unobservable session, wait up to two hours.
                        let limite = if sesion.is_empty() {
                            relay_engine_base::lanzador::reconciliar::LIMITE_CLI_S
                        } else {
                            LIMITE_REVISION_S
                        };
                        if ahora_s - ts < limite {
                            continue;
                        }
                        caer(
                            root,
                            entry,
                            "la revisión agotó su tiempo sin veredicto",
                            entorno,
                            git,
                        )
                    }
                }
            }
        };
        match resultado {
            Ok(procesado) => {
                let motivo = match &procesado {
                    Procesado::Descartado => "head ya no vigente",
                    Procesado::Registrado(_) => "revisado",
                    Procesado::Caido(_) => "revisión caída",
                };
                retirar(root, entry, motivo);
            }
            Err(e) => {
                // Open failure: the claim is retired with the reason and the
                // review never runs again (it is not a delivery). Its round
                // stays undecided and `redecidir` evaluates it next pass.
                eprintln!("revisor {}: {e}", texto(entry, "id"));
                let ruta = entry.get("_path").and_then(Value::as_str).map(Path::new);
                let motivo = format!("revisión no procesada: {e}");
                let _ = descartar(root, entry, ruta, &motivo, &[(UNDECIDED, json!(true))]);
            }
        }
    }
}

/// Field of a retired review whose round could not be decided.
const UNDECIDED: &str = "undecided";

/// Evaluates again the round a retired review left [`UNDECIDED`] (git could
/// not read the deleted assertions, say), from the facts already recorded.
/// It ends when the round is decided or its head no longer matters.
fn redecidir(root: &Path, entry: &Value, entorno: &dyn Entorno, git: &dyn Git) {
    let pedido = texto(entry, "revisado");
    let head = texto(entry, "head");
    if entry.get(UNDECIDED).is_none()
        || relay_log::head_vigente_at(root, pedido).as_deref() != Some(head)
        || cerrado(root, pedido)
        || decidida(root, pedido, head)
    {
        return;
    }
    if let Err(e) = cerrar_ronda(root, entry, entorno, git) {
        eprintln!("revisor {}: {e}", texto(entry, "id"));
    }
}

/// Whether the order of `pedido` reached a state that keeps no review:
/// merged, closed or discarded.
fn cerrado(root: &Path, pedido: &str) -> bool {
    use relay_core::estado::Estado;
    let Ok(pid) = relay_core::ids::PedidoId::nuevo(pedido) else {
        return false;
    };
    relay_log::connect_if_present(&relay_log::ruta_db(root))
        .and_then(|b| relay_log::proyeccion::leer(&b, &pid).ok().flatten())
        .is_some_and(|p| {
            matches!(
                p.estado(),
                Estado::Mergeado | Estado::Cerrado | Estado::Descartado
            )
        })
}

/// Why `head` of `pedido` no longer needs a review, if it does not: a head
/// that is no longer current, an order outside `PrAbierta` (approved,
/// queued, merged, closed, discarded) or an approval in force that the
/// merge decision would enqueue. `None`: the round still matters.
pub fn sin_revision(
    root: &Path,
    pedido: &str,
    head: &str,
    project: &Path,
    git: &dyn Git,
) -> Option<String> {
    if relay_log::head_vigente_at(root, pedido).as_deref() != Some(head) {
        return Some("head ya no vigente".to_string());
    }
    if let Ok(pid) = relay_core::ids::PedidoId::nuevo(pedido) {
        use relay_core::estado::Estado;
        let estado = relay_log::connect_if_present(&relay_log::ruta_db(root))
            .and_then(|b| relay_log::proyeccion::leer(&b, &pid).ok().flatten())
            .map(|p| p.estado().clone());
        match estado {
            None | Some(Estado::PrAbierta { .. }) => {}
            Some(otro) => return Some(format!("pedido fuera de revisión ({})", otro.nombre())),
        }
    }
    // An approval in force over this head leaves nothing to review, even
    // before the projection catches up.
    let pr = pr_de(root, pedido).ok().flatten()?;
    let juicio = crate::firma_nativa::Juicio {
        project,
        root,
        pr,
        sha: head,
        git,
    };
    let cobertura = crate::firma_nativa::firma_que_cubre(&juicio)
        .ok()
        .flatten()?;
    let cfg = proyecto::leer(project).ok();
    let zonas: &[String] = cfg
        .as_ref()
        .and_then(|c| c.firma.as_ref())
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    use relay_core::merge_decision::{
        merge_decision, Approval, Candados, Decision, MergeFacts, Precheck,
    };
    let facts = MergeFacts {
        head: Some(head.to_string()),
        approval: Some(Approval {
            head: cobertura.head,
            source: cobertura.source,
        }),
        in_zone: crate::firma_nativa::toca_zona_pr(project, head, zonas, git),
        precheck: Precheck::Passed,
        candados: Candados::SinSello,
    };
    (merge_decision(&facts) == Decision::Enqueue).then(|| "head ya aprobado".to_string())
}

/// Discards the PENDING review requests of a head that no longer needs a
/// review (see [`sin_revision`]). A running claim is left to finish: a
/// review is not cut while its head is live (past `[topes] intento_tope_s`
/// [`procesar`] stops it); the order's close stops it. Answers how many were
/// discarded.
pub fn podar(root: &Path, git: &dyn Git) -> Result<usize, String> {
    let mut n = 0;
    for entrada in entradas(root) {
        if entrada.suffix != ".json" {
            continue;
        }
        let (pedido, head) = (
            texto(&entrada.data, "revisado"),
            texto(&entrada.data, "head"),
        );
        if pedido.is_empty() || head.is_empty() {
            continue;
        }
        let project = PathBuf::from(texto(&entrada.data, "project"));
        if !project.is_dir() {
            continue;
        }
        let Some(motivo) = sin_revision(root, pedido, head, &project, git) else {
            continue;
        };
        descartar(root, &entrada.data, Some(&entrada.path), &motivo, &[])?;
        n += 1;
    }
    Ok(n)
}

/// Hours a review may stay claimed without a verdict before it counts as
/// failed: an unobservable session. A live one waits while its head lives,
/// up to [`tope_intento`].
pub const LIMITE_REVISION_S: f64 = 7200.0;

/// Hard cap of one live review attempt: the project's
/// `[topes] intento_tope_s`, the same value a dev attempt gets
/// (DEV-VIDA-INTENTO point 4); the default when the project cannot be read.
fn tope_intento(entry: &Value) -> f64 {
    entry
        .get("project")
        .and_then(Value::as_str)
        .and_then(|p| proyecto::leer(Path::new(p)).ok())
        .map_or_else(
            || relay_config::topes::Topes::default().intento_tope_s,
            |c| c.topes.intento_tope_s,
        )
}

/// Records a failed lens (no verdict) and closes the round if it was last.
fn caer(
    root: &Path,
    entry: &Value,
    motivo: &str,
    entorno: &dyn Entorno,
    git: &dyn Git,
) -> Result<Procesado, String> {
    // The last line of the fallen run (a signal shutdown, a provider error)
    // goes into the recorded cause now: retention prunes a terminal
    // session's logs (`.out` whole; `.err` but a `discarded` tail), so the
    // event must carry the diagnosis on its own.
    let motivo = match causa_de_logs(root, texto(entry, "id")) {
        Some(causa) => format!("{motivo} · {causa}"),
        None => motivo.to_string(),
    };
    EventoRevision {
        pedido: texto(entry, "revisado"),
        head: texto(entry, "head"),
        lente: texto(entry, "lente"),
        veredicto: None,
        motivo: &motivo,
    }
    .registrar(root)?;
    cerrar_ronda(root, entry, entorno, git)?;
    Ok(Procesado::Caido(motivo))
}

/// Bytes of a session log read from its end: a log can weigh GBs and only
/// its last line is used.
const COLA_LOG_BYTES: u64 = 4 << 20;

/// Last non-empty line of the fallen session's logs (`.err` first, else
/// `.out`), bounded: what the harness or CLI printed when it ended.
fn causa_de_logs(root: &Path, id: &str) -> Option<String> {
    let out = relay_core::logs_dev::ruta_out(&qdir(root), id);
    let err = relay_core::logs_dev::ruta_err(&out);
    let cola = |ruta: &Path| {
        leer_ultimo_tramo(ruta)?
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim().chars().take(300).collect::<String>())
    };
    cola(&err).or_else(|| cola(&out))
}

/// The tail of `ruta`, at most [`COLA_LOG_BYTES`] and lossily decoded: the
/// read is bounded because a session log can weigh GBs.
fn leer_ultimo_tramo(ruta: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(ruta).ok()?;
    let largo = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(largo.saturating_sub(COLA_LOG_BYTES)))
        .ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Records one review result entry: the event and, when the round closed,
/// the supervisor's notice.
fn recibir(
    root: &Path,
    entry: &Value,
    salida: &str,
    entorno: &dyn Entorno,
    git: &dyn Git,
) -> Result<Procesado, String> {
    let pedido = texto(entry, "revisado");
    let head = texto(entry, "head");
    let lente = texto(entry, "lente");
    let veredicto = match leer_veredicto(salida) {
        Ok(v) if v.head == head => v,
        Ok(_) => return Ok(Procesado::Descartado),
        Err(motivo) => return caer(root, entry, &motivo, entorno, git),
    };
    EventoRevision {
        pedido,
        head,
        lente,
        veredicto: Some(&veredicto),
        motivo: "",
    }
    .registrar(root)?;
    cerrar_ronda(root, entry, entorno, git)?;
    Ok(Procesado::Registrado(veredicto))
}

/// Retires a processed claim: the terminal queue row, then the claim file.
fn retirar(root: &Path, entry: &Value, motivo: &str) {
    let ruta = entry.get("_path").and_then(Value::as_str).map(Path::new);
    let _ = descartar(root, entry, ruta, motivo, &[]);
}

/// One line for `revisar ok`: the reviewer verdicts of the current head, or
/// «revisión en curso/no disponible».
#[must_use]
pub fn linea_para_revisar(root: &Path, pedido: &str) -> String {
    let head = relay_log::head_vigente_at(root, pedido);
    let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) else {
        return "Revisores: revisión en curso/no disponible".to_string();
    };
    let mut partes = Vec::new();
    for r in relay_log::consultas::revisiones_de(&base, pedido) {
        if Some(r.head.as_str()) != head.as_deref() {
            continue;
        }
        partes.push(match r.veredicto {
            Some(v) => format!(
                "{} {} ({} hallazgos) confianza {}",
                r.lente,
                v,
                r.n_hallazgos,
                r.confidence.as_str()
            ),
            None => format!(
                "{} revisión caída ({})",
                r.lente,
                r.motivo.unwrap_or_default()
            ),
        });
    }
    if partes.is_empty() {
        "Revisores: revisión en curso/no disponible".to_string()
    } else {
        format!("Revisores: {}", partes.join(" · "))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pruebas {
    use super::*;
    use crate::reacciones::Viveza;
    use relay_core::ids::PedidoId;
    use relay_git::arbol::GitCli;

    fn entorno() -> relay_avisos::testkit::EntornoFalso {
        relay_avisos::testkit::EntornoFalso {
            destinos: vec!["PM-1".to_string()],
            asistente: "PO".to_string(),
            ventana_s: 0.0,
            epoch: std::cell::Cell::new(0.0),
            cuando: "2026-12-19 00:00 +0000".to_string(),
            ..relay_avisos::testkit::EntornoFalso::default()
        }
    }

    /// A stop that always proves: the tests below never reach a real session.
    fn no_detener(_: &Value) -> Result<(), String> {
        Ok(())
    }

    /// A management/inbox, an app checkout and the request's worktree.
    struct Caso {
        _d: tempfile::TempDir,
        root: PathBuf,
        project: PathBuf,
        gestion: String,
        workdir: PathBuf,
    }

    fn caso(revisores: Option<&str>) -> Caso {
        let d = tempfile::tempdir().unwrap();
        let base = relay_core::fs::canonical(d.path()).unwrap();
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        let project = base.join("app");
        let workdir = base.join("worktree");
        for dir in [&root, &project, &workdir] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
        std::fs::write(
            project.join(".agent-relay/proyecto.toml"),
            format!(
                "gestion = '{}'\nui = false\n{}",
                gestion.display(),
                revisores.unwrap_or("")
            ),
        )
        .unwrap();
        Caso {
            _d: d,
            root,
            project,
            gestion: gestion.to_string_lossy().to_string(),
            workdir,
        }
    }

    const CONFIG: &str = "[revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n";

    const CONFIG_ZONA: &str = "[revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n\
                               lentes_zona = [\"nucleo\"]\n[firma]\nzonas = [\"crates/relay-core/**\"]\n";

    fn cfg() -> RevisoresCfg {
        RevisoresCfg {
            n: 2,
            lentes: vec![LENTE_INVERSO.into(), LENTE_COMPORTAMIENTO.into()],
            ..RevisoresCfg::default()
        }
    }

    fn cfg_zona() -> RevisoresCfg {
        RevisoresCfg {
            lentes_zona: vec![LENTE_NUCLEO.into()],
            ..cfg()
        }
    }

    fn head(c: char) -> String {
        c.to_string().repeat(40)
    }

    fn encargo<'a>(c: &'a Caso, head: &'a str) -> Encargo<'a> {
        Encargo {
            root: &c.root,
            pedido: "P-1",
            ticket: "T-1",
            pm: "PM-1",
            head,
            base: "0123456789abcdef0123456789abcdef01234567",
            project: &c.project,
            gestion: &c.gestion,
            workdir: &c.workdir,
            harness: "opencode",
            modelo: "m",
            zonas: &[],
        }
    }

    fn cola(c: &Caso) -> Vec<relay_log::QueueEntry> {
        entradas(&c.root)
    }

    /// Seeds the registration receipt of `P-1` with `head` as its PR head,
    /// through the importer (the same projection the real registration leaves).
    fn sembrar_pedido(c: &Caso, head: &str) {
        let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let pid = PedidoId::nuevo("P-1").unwrap();
        let doc = json!({
            "id": "P-1", "status": "delivered", "pr": 7, "pr_head": head,
            "commit": head, "ticket": "T-1", "branch": "dev/T-1", "base": head,
            "intento": "I-1", "project": c.project.to_string_lossy(),
            "directory": c.workdir.to_string_lossy(),
        });
        relay_engine_base::receipt_base::sembrar_si_sin_proyeccion(
            &mut base,
            &c.root,
            &pid,
            &doc,
            "2026-12-19T00:00:00Z",
            "test",
            &format!("test/{head}#1"),
        )
        .unwrap();
    }

    #[test]
    fn vigentes_trims_to_n_without_duplicates() {
        let cfg = RevisoresCfg {
            n: 2,
            lentes: vec![
                "inverso".into(),
                " ".into(),
                "inverso".into(),
                "comportamiento".into(),
                "x".into(),
            ],
            ..RevisoresCfg::default()
        };
        assert_eq!(cfg.vigentes(), ["inverso", "comportamiento"]);
        assert!(RevisoresCfg::default().vigentes().is_empty());
        // The zone lenses are trimmed, deduplicated and never repeat a
        // declared one; they do not count against `n`.
        let con_zona = RevisoresCfg {
            lentes_zona: vec![
                " ".into(),
                "nucleo".into(),
                "nucleo".into(),
                "inverso".into(),
            ],
            ..cfg
        };
        assert_eq!(con_zona.vigentes_zona(), ["nucleo"]);
    }

    #[test]
    fn the_template_has_no_machine_paths() {
        for needle in ["/Users/", "/home/", "mcalzadilla", "agent-relay-gestion"] {
            assert!(!PLANTILLA.contains(needle), "template leaks {needle}");
        }
    }

    // CONFIANZA-CALIBRADA: the example JSON carries no copyable confidence
    // level, and each level is defined in one line.
    #[test]
    fn the_template_example_confidence_is_a_placeholder() {
        assert!(PLANTILLA.contains("\"confidence\": \"<high|medium|low>\""));
        assert!(!PLANTILLA.contains("\"confidence\": \"medium\""));
        assert!(PLANTILLA.contains(
            "`high` = you verified every point of your lens and `no_verificado` is empty"
        ));
    }

    // LENTE-GRAVEDAD-DEFINIDA: the template names what a `blocking`
    // finding is — a diff-caused, code-verified break of a kind that
    // must not come back `ok` — and ties it to a `devuelve` verdict,
    // while style and effect-free duplication stay `minor`.
    #[test]
    fn the_template_says_a_verified_diff_break_is_always_blocking() {
        for aguja in [
            "A finding caused by the diff and verified in the code is always `blocking` if it:",
            "stops a test that ran before from running, or makes it skip silently;",
            "breaks a command, flag, template or usage doc, or contradicts what the head accepts;",
            "leaves stale state (a marker, receipt, generated file or installed variable)",
            "that survives and is read as current.",
            "With a `blocking` finding the verdict is `devuelve`.",
            "Style, duplication",
            "without effect and improvements remain `minor`.",
        ] {
            assert!(PLANTILLA.contains(aguja), "plantilla omite: {aguja}");
        }
    }

    // The signer reads the notes too: a minor finding returns nothing, so the
    // request is the only place that shows it, after the blocking ones.
    #[test]
    fn the_signature_request_lists_the_notes_after_the_blocking_findings() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        std::fs::create_dir_all(dir(&c.root)).unwrap();
        std::fs::write(
            dir(&c.root).join(format!("{}.json", id("P-1", &h, LENTE_COMPORTAMIENTO))),
            json!({
                "pedido": "P-1", "head_revisado": h, "lente": LENTE_COMPORTAMIENTO,
                "veredicto": "devuelve", "confidence": "high",
                "hallazgos": [
                    {"archivo": "b.rs", "linea": 2, "evidencia": "a rare input", "severity": "minor"},
                    {"archivo": "a.rs", "linea": 1, "evidencia": "asked: x", "severity": "blocking"},
                ],
            })
            .to_string(),
        )
        .unwrap();
        let espera = Espera {
            lentes: vec![LENTE_COMPORTAMIENTO.to_string()],
            estados: vec![LenteEstado::Veredicto {
                veredicto: "devuelve".to_string(),
                hallazgos: 2,
                blocking: 1,
            }],
            faltan: Vec::new(),
            restan_min: 0,
            debida: true,
            cierre_s: None,
        };
        let texto = resumen_firma(&c.root, "P-1", &h, &espera);
        let (a, b) = (
            texto.find("  - a.rs:1: asked: x"),
            texto.find("  - note \u{b7} b.rs:2: a rare input"),
        );
        assert!(a.is_some() && a < b, "{texto}");
    }

    // The template says the limits are instructions, not a guard: no rule
    // enforces read-only for the reviewer role today.
    #[test]
    fn the_template_does_not_promise_a_guard_for_the_reviewer() {
        assert!(PLANTILLA.contains("no guard rule"));
        assert!(!PLANTILLA.contains("the guard blocks"));
    }

    // LENTE-VERIFICA: the behavior lens checks the listed callers and the
    // dev's answers; the duplicate hunt belongs to the delivery map.
    #[test]
    fn the_behavior_guide_verifies_and_does_not_hunt_duplicates() {
        let guia = lente_guia(LENTE_COMPORTAMIENTO);
        assert!(guia.contains("Changed code"), "{guia}");
        assert!(
            guia.contains("Do not search the repository for duplicates"),
            "{guia}"
        );
        assert!(!guia.contains("search by purpose"), "{guia}");
    }

    // LENTES-CON-MCVIEW: the reverse lens answers «does a product use
    // remain?» with `mcview --orient` first; `git grep` only confirms a
    // case mcview does not resolve, and is the fallback when mcview is
    // not on PATH in the worktree.
    #[test]
    fn the_reverse_guide_asks_mcview_first_and_falls_back_to_git_grep() {
        let guia = lente_guia(LENTE_INVERSO);
        assert!(guia.contains("`mcview --orient <symbol>`"), "{guia}");
        assert!(guia.contains("firm-evidence"), "{guia}");
        assert!(guia.contains("ambiguous-name"), "{guia}");
        assert!(
            guia.find("`mcview --orient <symbol>`")
                < guia.find("`git grep -n -w <symbol> <head> -- crates`"),
            "mcview is the first step, git grep is not ordered first: {guia}"
        );
        assert!(!guia.contains("confirm with `git grep"), "{guia}");
        assert!(
            guia.contains("only to confirm a case mcview does not resolve"),
            "{guia}"
        );
        assert!(guia.contains("not on PATH"), "{guia}");
        assert!(guia.contains("fall back to `git grep`"), "{guia}");
        assert!(guia.contains("Cite the mcview line"), "{guia}");
    }

    // LENTES-CON-MCVIEW: the behavior lens names its reading scope in
    // the guide; anything outside it only confirms a finding already
    // had, and the finding says so.
    #[test]
    fn the_behavior_guide_caps_reading_to_its_scope() {
        let guia = lente_guia(LENTE_COMPORTAMIENTO);
        assert!(guia.contains("Reading scope"), "{guia}");
        assert!(guia.contains("the diff"), "{guia}");
        assert!(guia.contains("listed callers of «Changed code»"), "{guia}");
        assert!(guia.contains("files those callers name"), "{guia}");
        assert!(
            guia.contains("only to confirm a finding you already have"),
            "{guia}"
        );
        assert!(guia.contains("the finding says so"), "{guia}");
    }

    // LENTES-CON-MCVIEW: the rendered reviewer template names the
    // read-only mcview structural queries among its allowed tools.
    #[test]
    fn the_rendered_template_names_the_mcview_queries() {
        let renderizada = render(PLANTILLA, &[("lente", LENTE_INVERSO)]);
        for aguja in ["`mcview --orient <symbol>`", "`mcview --exists <draft>`"] {
            assert!(renderizada.contains(aguja), "plantilla: {renderizada}");
        }
        assert!(!renderizada.contains("code-reading tools"), "{renderizada}");
    }

    // LENTE-NUCLEO (d, HECHOS-REGISTRO): la guía ya no lista invariantes
    // en prosa; manda el registro (un hecho, un dueño; una fuente, un
    // lector), exige archivo:línea por hallazgo y no nombra harness.
    #[test]
    fn la_guia_de_nucleo_manda_el_registro_y_no_nombra_harness() {
        let guia = lente_guia(LENTE_NUCLEO);
        for aguja in ["one fact, one owner", "one source, one reader"] {
            assert!(guia.contains(aguja), "la guía cita {aguja}: {guia}");
        }
        assert!(guia.contains("archivo:línea"), "{guia}");
        assert!(!guia.contains("harness"), "{guia}");
        let con_registro = guia_nucleo_con_registro("hecho_x = modulo_x::dueno");
        assert!(
            con_registro.contains("Registro vigente")
                && con_registro.contains("hecho_x = modulo_x::dueno"),
            "{con_registro}"
        );
        assert!(
            guia_nucleo_con_registro("").contains("sin registro declarado"),
            "sin registro se dice, no se esconde"
        );
    }

    #[test]
    fn a_verdict_needs_its_head_and_evidence() {
        let ok = r#"{"pedido":"P","head_revisado":"abc1234","lente":"inverso","veredicto":"ok","hallazgos":[]}"#;
        let v = leer_veredicto(ok).unwrap();
        assert_eq!(v.veredicto, "ok");
        let sin_head = r#"{"pedido":"P","lente":"inverso","veredicto":"ok"}"#;
        assert!(leer_veredicto(sin_head)
            .unwrap_err()
            .contains("head_revisado"));
        let sin_evidencia = r#"{"pedido":"P","head_revisado":"abc1234","lente":"inverso","veredicto":"devuelve","hallazgos":[]}"#;
        assert!(leer_veredicto(sin_evidencia)
            .unwrap_err()
            .contains("sin hallazgos"));
        let con = r#"{"pedido":"P","head_revisado":"abc1234","lente":"inverso","veredicto":"devuelve","hallazgos":[{"archivo":"a.rs","linea":3,"evidencia":"e"}]}"#;
        assert_eq!(
            leer_veredicto(con).unwrap().hallazgos[0].location(),
            "a.rs:3"
        );
    }

    #[test]
    fn veredicto_escrito_solo_cuando_el_archivo_parsea() {
        let root = tempfile::tempdir().unwrap();
        let pedido = id("P-1", &head('a'), "inverso");
        assert!(!veredicto_escrito(root.path(), &pedido));
        let ruta = dir(root.path()).join(format!("{pedido}.json"));
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        std::fs::write(&ruta, "no json").unwrap();
        assert!(
            !veredicto_escrito(root.path(), &pedido),
            "un archivo ilegible no es un veredicto escrito"
        );
        std::fs::write(
            &ruta,
            r#"{"pedido":"P-1","head_revisado":"abc1234","lente":"inverso","veredicto":"ok","hallazgos":[]}"#,
        )
        .unwrap();
        assert!(veredicto_escrito(root.path(), &pedido));
        // The one retry reads the same output path as its first attempt.
        assert!(veredicto_escrito(
            root.path(),
            &format!("{pedido}{REINTENTO}")
        ));
        // A request that is not a review never has a lens verdict.
        assert!(!veredicto_escrito(root.path(), "P-1"));
    }

    // (a) registrar un head encola n peticiones, una por lente.
    #[test]
    fn registrar_un_head_encola_una_peticion_por_lente() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        let ids = encolar(&cfg(), &encargo(&c, &h), &GitCli).unwrap();
        assert_eq!(ids.len(), 2, "{ids:?}");
        let e = cola(&c);
        assert_eq!(e.len(), 2);
        for x in &e {
            assert_eq!(x.data["rol"], "revisor");
            assert_eq!(x.data["head"], h);
            assert_eq!(x.data["revisado"], "P-1");
            assert_eq!(x.data["harness"], "opencode");
            // The launched title carries the bracketed request id: the stop
            // of this lens reads it (`sesion::pids_corrida`).
            assert_eq!(
                x.data["title"].as_str().unwrap(),
                format!(
                    "revisor {} {} [{}]",
                    x.data["lente"].as_str().unwrap(),
                    &h[..12],
                    x.data["id"].as_str().unwrap()
                )
            );
            let expected = Path::new(x.data["expected"].as_str().unwrap());
            assert_eq!(expected.parent(), Some(dir(&c.root).as_path()));
            let prompt = std::fs::read_to_string(x.data["prompt"].as_str().unwrap()).unwrap();
            assert!(prompt.contains("TO: revisor-T-1"), "{prompt}");
            assert!(prompt.contains(&h), "the head is in the prompt");
            assert!(!prompt.contains("{{"), "no placeholder survives:\n{prompt}");
            assert!(prompt.contains("## Changed code"), "{prompt}");
        }
        // Idempotent: the same head is not queued twice.
        encolar(&cfg(), &encargo(&c, &h), &GitCli).unwrap();
        assert_eq!(cola(&c).len(), 2);
    }

    // A diff of the template itself carries its placeholders: they arrive as
    // written, whatever the order of the values; an unknown one stays.
    #[test]
    fn a_value_with_a_placeholder_is_not_filled_again() {
        let salida = render(
            "{{diff}}|{{previa}}|{{otra}}",
            &[("diff", "+{{previa}} {{"), ("previa", "P {{diff}}")],
        );
        assert_eq!(salida, "+{{previa}} {{|P {{diff}}|{{otra}}");
    }

    // A repeat review gets the ticket, its own previous blocking findings and
    // the rule that a late find blocks only by its harm; the other lens, which
    // never judged the order, still gets the first-review text.
    #[test]
    fn a_repeat_review_carries_what_its_lens_asked_before() {
        use relay_core::testkit::repo::git;
        let c = caso(Some(CONFIG));
        let tickets = Path::new(&c.gestion).join("epic-x/tickets");
        std::fs::create_dir_all(&tickets).unwrap();
        std::fs::write(tickets.join("T-1.md"), "# T-1 \u{b7} the requested thing\n").unwrap();
        // A real checkout: the changes since the previous head come from git.
        let base = git::init(&c.workdir, "a.rs", "start\n").unwrap();
        let h1 = git::commit_file(&c.workdir, "a.rs", "first try\n", "one").unwrap();
        let h2 = git::commit_file(&c.workdir, "a.rs", "second try\n", "two").unwrap();
        sembrar_pedido(&c, &h1);
        std::fs::create_dir_all(dir(&c.root)).unwrap();
        std::fs::write(
            dir(&c.root).join(format!("{}.json", id("P-1", &h1, LENTE_COMPORTAMIENTO))),
            json!({
                "pedido": "P-1", "head_revisado": h1, "lente": LENTE_COMPORTAMIENTO,
                "veredicto": "devuelve", "confidence": "high",
                "hallazgos": [
                    {"archivo": "src/a.rs", "linea": 7, "evidencia": "the empty case panics", "severity": "blocking"},
                    {"archivo": "src/b.rs", "linea": 9, "evidencia": "a nicer name", "severity": "minor"},
                ],
            })
            .to_string(),
        )
        .unwrap();
        let evento: relay_core::evento::Evento = serde_json::from_value(json!({"Revisado": {
            "pedido": "P-1", "head": h1, "lente": LENTE_COMPORTAMIENTO, "veredicto": "devuelve",
            "n_hallazgos": 2, "n_blocking": 1, "confidence": "high",
            "actor": "r", "en": "2027-01-01T00:00:00Z"
        }}))
        .unwrap();
        registrar_evento(&c.root, "P-1", &evento).unwrap();
        let e = Encargo {
            base: &base,
            ..encargo(&c, &h2)
        };
        encolar(&cfg(), &e, &GitCli).unwrap();
        let prompt = |lente: &str| {
            std::fs::read_to_string(
                dir(&c.root).join(format!("{}.prompt.md", id("P-1", &h2, lente))),
            )
            .unwrap()
        };
        let repetida = prompt(LENTE_COMPORTAMIENTO);
        assert!(repetida.contains("the requested thing"), "{repetida}");
        assert!(
            repetida.contains("src/a.rs:7: the empty case panics"),
            "{repetida}"
        );
        assert!(!repetida.contains("a nicer name"), "{repetida}");
        assert!(repetida.contains(REVISION_REPETIDA), "{repetida}");
        assert!(repetida.contains("-first try\n+second try"), "{repetida}");
        let primera = prompt(LENTE_INVERSO);
        assert!(primera.contains(PRIMERA_REVISION), "{primera}");
        assert!(!primera.contains("the empty case panics"), "{primera}");
    }

    // (b) un head nuevo anula las revisiones pendientes del anterior.
    #[test]
    fn un_head_nuevo_anula_las_revisiones_del_anterior() {
        let c = caso(Some(CONFIG));
        let (h1, h2) = (head('a'), head('b'));
        encolar(&cfg(), &encargo(&c, &h1), &GitCli).unwrap();
        encolar(&cfg(), &encargo(&c, &h2), &GitCli).unwrap();
        let e = cola(&c);
        let viejas: Vec<_> = e
            .iter()
            .filter(|x| x.data["head"].as_str() == Some(h1.as_str()))
            .collect();
        assert_eq!(viejas.len(), 2);
        for x in viejas {
            assert!(x.suffix.ends_with(".discarded"), "{}", x.suffix);
            assert_eq!(x.data["status"], "descartado");
            assert_eq!(x.data["motivo"], "head nuevo registrado");
        }
        assert_eq!(
            e.iter()
                .filter(|x| x.data["head"].as_str() == Some(h2.as_str()) && x.suffix == ".json")
                .count(),
            2
        );
    }

    // RECIBO-QUITA-CAMPOS: requeueing a discarded review (same deterministic
    // id) writes a fresh document that does not name the dead attempt's
    // session/fase/dev/motivo, so none of them is inherited from the
    // discarded row through the merge.
    #[test]
    fn reencolar_una_revision_descartada_nace_sin_los_campos_del_intento() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        let rid = id("P-1", &h, LENTE_INVERSO);
        let descartada = json!({
            "id": rid, "rol": ROL, "revisado": "P-1", "head": h,
            "lente": LENTE_INVERSO, "lentes": [LENTE_INVERSO],
            "ticket": "T-1", "pm": "PM-1",
            "status": "descartado", "motivo": "head nuevo registrado",
            "session": "ses_vieja", "fase": "revisando",
            "dev": {"pid": 4242, "inicio": "2026-12-19T00:00:00Z"},
        });
        let destino = qdir(&c.root).join(format!("{rid}{}", relay_log::DISCARDED_SUFFIX));
        reserva::escribir(&c.root, &destino, &descartada, "2026-12-19T00:00:00Z").unwrap();
        encolar(&cfg(), &encargo(&c, &h), &GitCli).unwrap();
        let fila = cola(&c)
            .into_iter()
            .find(|x| x.data["id"].as_str() == Some(rid.as_str()))
            .unwrap();
        assert_eq!(fila.suffix, ".json", "{}", fila.data);
        for clave in ["session", "fase", "dev", "motivo"] {
            assert!(
                fila.data.get(clave).is_none(),
                "{clave} heredado del intento descartado: {}",
                fila.data
            );
        }
        let guardada = relay_log::receipt_at(&c.root, &rid).unwrap();
        for clave in ["session", "fase", "dev", "motivo"] {
            assert!(
                guardada.get(clave).is_none(),
                "{clave} en la fila: {guardada}"
            );
        }
    }

    // LENTE-NUCLEO (a): un head que toca una zona [firma] suma la lente
    // nucleo, más allá de `n`, marcada en sombra.
    #[test]
    fn un_head_en_zona_suma_la_lente_nucleo_en_sombra() {
        let c = caso(Some(CONFIG_ZONA));
        let h = head('a');
        let zonas = vec!["crates/relay-core/**".to_string()];
        let git = git_con(&h, "crates/relay-core/src/a.rs");
        let e = Encargo {
            zonas: &zonas,
            ..encargo(&c, &h)
        };
        let ids = encolar(&cfg_zona(), &e, &git).unwrap();
        assert_eq!(ids.len(), 3, "{ids:?}");
        assert!(
            ids.iter()
                .any(|i| i.ends_with(&format!("--{LENTE_NUCLEO}"))),
            "{ids:?}"
        );
        for x in cola(&c) {
            assert_eq!(lentes_de(&x.data).len(), 3, "{}", x.data);
            assert_eq!(sombra_de(&x.data), [LENTE_NUCLEO], "{}", x.data);
        }
    }

    // LENTE-NUCLEO (b): un head fuera de toda zona [firma] no la suma.
    #[test]
    fn un_head_fuera_de_zona_no_suma_la_lente_nucleo() {
        let c = caso(Some(CONFIG_ZONA));
        let h = head('a');
        let zonas = vec!["crates/relay-core/**".to_string()];
        let git = git_con(&h, "docs/x.md");
        let e = Encargo {
            zonas: &zonas,
            ..encargo(&c, &h)
        };
        let ids = encolar(&cfg_zona(), &e, &git).unwrap();
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(
            !ids.iter()
                .any(|i| i.ends_with(&format!("--{LENTE_NUCLEO}"))),
            "{ids:?}"
        );
        for x in cola(&c) {
            assert!(sombra_de(&x.data).is_empty(), "{}", x.data);
        }
    }

    // (c) un JSON con head_revisado viejo se descarta, sin evento.
    #[test]
    fn un_json_con_head_viejo_se_descarta() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        let entry = json!({
            "id": id("P-1", &h, LENTE_INVERSO), "rol": ROL, "revisado": "P-1",
            "head": h, "lente": LENTE_INVERSO, "lentes": [LENTE_INVERSO],
            "ticket": "T-1", "pm": "PM-1",
            "expected": dir(&c.root).join("x.json").to_string_lossy(),
        });
        let salida = json!({
            "pedido": "P-1", "head_revisado": head('b'), "lente": LENTE_INVERSO,
            "veredicto": "ok", "hallazgos": [],
        })
        .to_string();
        assert_eq!(
            recibir(&c.root, &entry, &salida, &entorno(), &GitCli).unwrap(),
            Procesado::Descartado
        );
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        assert!(relay_log::consultas::revisiones_de(&base, "P-1").is_empty());
    }

    // The accepted path: matching head records `Revisado` (with its count)
    // and closes the round with the one notice.
    #[test]
    fn un_veredicto_del_head_vigente_se_registra_y_avisa_la_ronda() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let entry = json!({
            "id": id("P-1", &h, LENTE_INVERSO), "rol": ROL, "revisado": "P-1",
            "head": h, "lente": LENTE_INVERSO, "lentes": [LENTE_INVERSO],
            "ticket": "T-1", "pm": "PM-1",
        });
        let salida = json!({
            "pedido": "P-1", "head_revisado": h, "lente": LENTE_INVERSO,
            "veredicto": "devuelve",
            "hallazgos": [{"archivo": "a.rs", "linea": 3, "evidencia": "sin llamador"}],
        })
        .to_string();
        assert!(matches!(
            recibir(&c.root, &entry, &salida, &entorno(), &GitCli).unwrap(),
            Procesado::Registrado(_)
        ));
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let revs = relay_log::consultas::revisiones_de(&base, "P-1");
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].veredicto.as_deref(), Some("devuelve"));
        assert_eq!(revs[0].n_hallazgos, 1);
        assert_eq!(
            eventos(&c, "RoundDecided").len(),
            1,
            "one decision per (pedido, head)"
        );
        // The PM line shows the verdict.
        let linea = linea_para_revisar(&c.root, "P-1");
        assert!(linea.contains("inverso devuelve (1 hallazgos)"), "{linea}");
    }

    /// Records one verdict of `P-1` at a fresh head and returns its facts.
    fn registrar_salida(salida: &Value) -> Vec<relay_log::consultas::Revision> {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let entry = json!({
            "id": id("P-1", &h, LENTE_INVERSO), "rol": ROL, "revisado": "P-1",
            "head": h, "lente": LENTE_INVERSO, "lentes": [LENTE_INVERSO],
            "ticket": "T-1", "pm": "PM-1",
        });
        let mut salida = salida.clone();
        salida["head_revisado"] = json!(h);
        let hecho = recibir(&c.root, &entry, &salida.to_string(), &entorno(), &GitCli).unwrap();
        assert!(matches!(hecho, Procesado::Registrado(_)), "{hecho:?}");
        let linea = linea_para_revisar(&c.root, "P-1");
        assert!(linea.contains("confianza"), "the PM line shows it: {linea}");
        revisiones(&c)
    }

    // REVISOR-CONFIANZA (a): the verdict's confidence reaches `Revisado`.
    #[test]
    fn a_verdict_with_confidence_is_recorded_in_revisado() {
        let revs = registrar_salida(&json!({
            "pedido": "P-1", "lente": LENTE_INVERSO, "veredicto": "ok",
            "confidence": "medium", "hallazgos": [],
        }));
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].confidence, Confidence::Medium);
    }

    // REVISOR-CONFIANZA (b): unverified items forbid `high` confidence.
    #[test]
    fn high_confidence_with_unverified_items_is_an_invalid_verdict() {
        let salida = json!({
            "pedido": "P", "head_revisado": "abc1234", "lente": "inverso",
            "veredicto": "ok", "confidence": "high", "hallazgos": [],
            "no_verificado": ["could not run the binary"],
        })
        .to_string();
        let err = leer_veredicto(&salida).unwrap_err();
        assert!(err.contains("no_verificado"), "{err}");
        // The same verdict at medium is accepted.
        let medio = salida.replace("\"high\"", "\"medium\"");
        assert_eq!(
            leer_veredicto(&medio).unwrap().confidence,
            Confidence::Medium
        );
    }

    // REVISOR-CONFIANZA (d): `n_blocking` counts only `blocking` findings.
    #[test]
    fn n_blocking_counts_only_blocking_findings() {
        let revs = registrar_salida(&json!({
            "pedido": "P-1", "lente": LENTE_INVERSO, "veredicto": "devuelve",
            "confidence": "high",
            "hallazgos": [
                {"archivo": "a.rs", "linea": 1, "evidencia": "e", "severity": "blocking"},
                {"archivo": "b.rs", "linea": 2, "evidencia": "e", "severity": "minor"},
                {"archivo": "c.rs", "linea": 3, "evidencia": "e", "severity": "minor"},
                {"archivo": "d.rs", "linea": 4, "evidencia": "e", "severity": "blocking"},
            ],
        }));
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].n_hallazgos, 4);
        assert_eq!(revs[0].n_blocking, 2);
    }

    // A finding without `severity` counts as blocking: a reviewer that forgets
    // the field cannot lower the gravity of what it found.
    #[test]
    fn a_finding_without_severity_counts_as_blocking() {
        let revs = registrar_salida(&json!({
            "pedido": "P-1", "lente": LENTE_INVERSO, "veredicto": "devuelve",
            "confidence": "medium",
            "hallazgos": [{"archivo": "a.rs", "linea": 1, "evidencia": "e"}],
        }));
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].n_blocking, 1);
    }

    // (d) revisor caído: evento de caída y aviso, sin bloquear el pedido.
    #[test]
    fn un_revisor_caido_avisa_y_no_bloquea() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let rid = id("P-1", &h, LENTE_INVERSO);
        let datos = json!({
            "id": rid, "rol": ROL, "revisado": "P-1", "head": h,
            "lente": LENTE_INVERSO, "lentes": [LENTE_INVERSO],
            "ticket": "T-1", "pm": "PM-1", "harness": "opencode",
            "session": "ses_1", "status": "launching",
            "expected": dir(&c.root).join("no-existe.json").to_string_lossy(),
        });
        reserva::escribir(
            &c.root,
            &qdir(&c.root).join(format!("{rid}.json.claim")),
            &datos,
            "2026-12-19T00:00:00Z",
        )
        .unwrap();
        let estado = |_: &Value| Viveza::Muerta;
        procesar(&c.root, &estado, &no_detener, &entorno(), &GitCli, 1.0);
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let revs = relay_log::consultas::revisiones_de(&base, "P-1");
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].veredicto, None, "a failure, not a vote");
        assert!(revs[0]
            .motivo
            .as_deref()
            .unwrap_or("")
            .contains("sin escribir su veredicto"));
        // The order kept its state and the claim was retired.
        assert_eq!(
            relay_log::head_vigente_at(&c.root, "P-1").as_deref(),
            Some(h.as_str())
        );
        assert!(cola(&c)
            .iter()
            .all(|e| !e.suffix.ends_with(relay_log::CLAIM_SUFFIX)));
        let linea = linea_para_revisar(&c.root, "P-1");
        assert!(linea.contains("revisión caída"), "{linea}");
    }

    // (d2) una revisión colgada que el harness reporta viva no ocupa el cupo
    // para siempre: pasado `[topes] intento_tope_s` (el mismo tope de vida de
    // un dev) la sesión se detiene por el camino de producto y la ronda
    // registra la caída. Antes se esperaba sin plazo mientras el head viviera.
    #[test]
    fn una_sesion_viva_pasado_el_tope_se_detiene_y_se_retira() {
        let c = caso(Some(CONFIG));
        std::fs::write(
            c.project.join(".agent-relay/proyecto.toml"),
            format!(
                "gestion = '{}'\nui = false\n{CONFIG}[topes]\nintento_tope_s = 100\n",
                c.gestion
            ),
        )
        .unwrap();
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        let estado = |_: &Value| Viveza::Viva;
        let pedidas: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
        let detener = |e: &Value| {
            pedidas.borrow_mut().push(texto(e, "id").to_string());
            Ok(())
        };
        // Bajo el tope se espera y el reclamo sigue.
        procesar(&c.root, &estado, &detener, &entorno(), &GitCli, ts + 99.0);
        assert!(revisiones(&c).is_empty());
        assert!(cola(&c)
            .iter()
            .any(|e| e.suffix.ends_with(relay_log::CLAIM_SUFFIX)));
        // Pasado el tope: se detiene la sesión y se retira la entrada.
        procesar(&c.root, &estado, &detener, &entorno(), &GitCli, ts + 101.0);
        assert_eq!(pedidas.into_inner(), vec![id("P-1", &h, LENTE_INVERSO)]);
        let revs = revisiones(&c);
        assert_eq!(revs.len(), 1);
        assert!(
            revs[0]
                .motivo
                .as_deref()
                .unwrap_or("")
                .contains("tope de vida"),
            "{revs:?}"
        );
        assert!(cola(&c)
            .iter()
            .all(|e| !e.suffix.ends_with(relay_log::CLAIM_SUFFIX)));
    }

    // (d2b) una parada sin prueba conserva el reclamo (como detener_ronda):
    // retirarlo dejaría la sesión viva sin dueño.
    #[test]
    fn una_parada_sin_prueba_conserva_el_reclamo() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        let estado = |_: &Value| Viveza::Viva;
        let detener = |_: &Value| Err("sin prueba".to_string());
        procesar(
            &c.root,
            &estado,
            &detener,
            &entorno(),
            &GitCli,
            ts + 100_000.0,
        );
        assert!(revisiones(&c).is_empty());
        assert!(cola(&c)
            .iter()
            .any(|e| e.suffix.ends_with(relay_log::CLAIM_SUFFIX)));
    }

    /// Writes a launched claim for `lente` of `P-1` at `h`, waiting on
    /// `expected`; returns the claim timestamp in seconds.
    fn reclamo(c: &Caso, h: &str, lente: &str, lentes: &[&str], cuando: &str) -> f64 {
        let rid = id("P-1", h, lente);
        let datos = json!({
            "id": rid, "rol": ROL, "revisado": "P-1", "head": h,
            "lente": lente, "lentes": lentes,
            "ticket": "T-1", "pm": "PM-1", "harness": "opencode",
            "session": format!("ses_{lente}"), "status": "launching",
            "project": c.project.to_string_lossy(),
            "expected": dir(&c.root).join(format!("{rid}.json")).to_string_lossy(),
        });
        reserva::escribir(
            &c.root,
            &qdir(&c.root).join(format!("{rid}.json.claim")),
            &datos,
            cuando,
        )
        .unwrap();
        relay_core::tiempo::parsear_iso(cuando).unwrap()
    }

    fn revisiones(c: &Caso) -> Vec<relay_log::consultas::Revision> {
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        relay_log::consultas::revisiones_de(&base, "P-1")
    }

    fn escribir_veredicto(c: &Caso, h: &str, lente: &str) {
        let salida = json!({
            "pedido": "P-1", "head_revisado": h, "lente": lente,
            "veredicto": "ok", "hallazgos": [],
        });
        std::fs::create_dir_all(dir(&c.root)).unwrap();
        std::fs::write(
            dir(&c.root).join(format!("{}.json", id("P-1", h, lente))),
            salida.to_string(),
        )
        .unwrap();
    }

    // (a) una sesión inactiva (entre pasos de un turno vivo) sin JSON antes
    // del tope no cae: se espera como a una ocupada.
    #[test]
    fn una_sesion_inactiva_sin_json_antes_del_tope_no_cae() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        let estado = |_: &Value| Viveza::Viva;
        procesar(
            &c.root,
            &estado,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 10.0,
        );
        assert!(revisiones(&c).is_empty(), "an idle session is waited on");
        assert!(cola(&c)
            .iter()
            .any(|e| e.suffix.ends_with(relay_log::CLAIM_SUFFIX)));
    }

    // (b) una sesión muerta sin JSON cae una sola vez.
    #[test]
    fn una_sesion_muerta_sin_json_cae_una_vez() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        let estado = |_: &Value| Viveza::Muerta;
        procesar(
            &c.root,
            &estado,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 10.0,
        );
        procesar(
            &c.root,
            &estado,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 20.0,
        );
        let revs = revisiones(&c);
        assert_eq!(revs.len(), 1, "one failure, not one per tick");
        assert!(revs[0]
            .motivo
            .as_deref()
            .unwrap_or("")
            .contains("sin escribir su veredicto"));
    }

    /// Writes a verdict file named with the full SHA of `nombre` (the lens
    /// wrote the full SHA it was given, not the 12-char prefix), whose
    /// content says `head_revisado`.
    fn escribir_veredicto_sha_completo(c: &Caso, nombre: &str, lente: &str, head_revisado: &str) {
        let salida = json!({
            "pedido": "P-1", "head_revisado": head_revisado, "lente": lente,
            "veredicto": "ok", "hallazgos": [],
        });
        std::fs::create_dir_all(dir(&c.root)).unwrap();
        std::fs::write(
            dir(&c.root).join(format!("{PREFIJO}P-1--{nombre}--{lente}.json")),
            salida.to_string(),
        )
        .unwrap();
    }

    // VEREDICTO-SHA-COMPLETO (1): `archivo_veredicto` is the expected name
    // when it exists and the full-SHA name when it does not.
    #[test]
    fn el_archivo_del_veredicto_es_el_esperado_o_el_del_sha_completo() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        let esperado = dir(&c.root).join(format!("{}.json", id("P-1", &h, LENTE_INVERSO)));
        let completo = dir(&c.root).join(format!("{PREFIJO}P-1--{h}--{LENTE_INVERSO}.json"));
        assert_eq!(
            archivo_veredicto(&dir(&c.root), "P-1", &h, LENTE_INVERSO),
            completo,
            "without the expected file, the full-SHA name"
        );
        std::fs::create_dir_all(dir(&c.root)).unwrap();
        std::fs::write(&esperado, "{}").unwrap();
        std::fs::write(&completo, "{}").unwrap();
        assert_eq!(
            archivo_veredicto(&dir(&c.root), "P-1", &h, LENTE_INVERSO),
            esperado,
            "the expected file wins when it exists"
        );
    }

    // RESTOS-FINALES: a verdict under the full SHA of the head in the queue
    // entry counts as written; the one of another head does not.
    #[test]
    fn un_veredicto_con_el_sha_completo_cuenta_como_escrito() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        let pedido = id("P-1", &h, LENTE_INVERSO);
        reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        escribir_veredicto_sha_completo(&c, &head('b'), LENTE_INVERSO, &head('b'));
        assert!(!veredicto_escrito(&c.root, &pedido));
        escribir_veredicto_sha_completo(&c, &h, LENTE_INVERSO, &h);
        assert!(veredicto_escrito(&c.root, &pedido));
    }

    // VEREDICTO-SHA-COMPLETO (2): `veredicto_de` reads the full-SHA file of
    // this head and never the one of another head.
    #[test]
    fn veredicto_de_lee_el_sha_completo_y_no_el_de_otro_head() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        escribir_veredicto_sha_completo(&c, &h, LENTE_INVERSO, &h);
        let v = veredicto_de(&dir(&c.root), "P-1", &h, LENTE_INVERSO).unwrap();
        assert_eq!(v.head, h);
        assert!(
            veredicto_de(&dir(&c.root), "P-1", &head('b'), LENTE_INVERSO).is_err(),
            "the full SHA of another head is not this head's verdict"
        );
    }

    // VEREDICTO-SHA-COMPLETO (2+3): the reception in `procesar` reads the
    // full-SHA file through the same rule, and a finished session with
    // that verdict records `Revisado`, never `RevisionCaida`.
    #[test]
    fn un_veredicto_con_el_sha_completo_en_el_nombre_se_registra() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        escribir_veredicto_sha_completo(&c, &h, LENTE_INVERSO, &h);
        procesar(
            &c.root,
            &|_: &Value| Viveza::Muerta,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 10.0,
        );
        let revs = revisiones(&c);
        assert_eq!(revs.len(), 1, "{revs:?}");
        assert_eq!(revs[0].veredicto.as_deref(), Some("ok"), "{revs:?}");
        assert!(revs[0].motivo.is_none(), "no RevisionCaida: {revs:?}");
    }

    // VEREDICTO-SHA-COMPLETO (3): the content is validated as today — a
    // full-SHA file whose `head_revisado` is another head is discarded,
    // with no fact recorded.
    #[test]
    fn un_sha_completo_con_head_revisado_viejo_se_descarta() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        escribir_veredicto_sha_completo(&c, &h, LENTE_INVERSO, &head('b'));
        procesar(
            &c.root,
            &|_: &Value| Viveza::Muerta,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 10.0,
        );
        assert!(
            revisiones(&c).is_empty(),
            "a stale head_revisado records no fact: {:?}",
            revisiones(&c)
        );
    }

    // VEREDICTO-SHA-COMPLETO (cómo probar): the full-SHA file of another
    // head is not read; a finished session without its verdict falls as
    // today.
    #[test]
    fn el_sha_completo_de_otro_head_no_se_lee_y_la_sesion_cae() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        escribir_veredicto_sha_completo(&c, &head('b'), LENTE_INVERSO, &head('b'));
        procesar(
            &c.root,
            &|_: &Value| Viveza::Muerta,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 10.0,
        );
        let revs = revisiones(&c);
        assert_eq!(revs.len(), 1, "{revs:?}");
        assert_eq!(revs[0].veredicto, None, "a failure, not a vote");
        assert!(revs[0]
            .motivo
            .as_deref()
            .unwrap_or("")
            .contains("sin escribir su veredicto"));
    }

    // (c) dos lentes del mismo pedido: cuando una escribe su JSON y termina,
    // la otra (inactiva entre pasos en ese tick) sigue y escribe el suyo.
    #[test]
    fn dos_lentes_una_termina_y_la_otra_sigue() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let lentes = [LENTE_INVERSO, LENTE_COMPORTAMIENTO];
        let cuando = "2026-12-19T00:00:00Z";
        let ts = reclamo(&c, &h, LENTE_INVERSO, &lentes, cuando);
        reclamo(&c, &h, LENTE_COMPORTAMIENTO, &lentes, cuando);
        escribir_veredicto(&c, &h, LENTE_INVERSO);
        let estado = |e: &Value| {
            if texto(e, "lente") == LENTE_INVERSO {
                Viveza::Muerta
            } else {
                Viveza::Viva
            }
        };
        procesar(
            &c.root,
            &estado,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 10.0,
        );
        let revs = revisiones(&c);
        assert_eq!(revs.len(), 1, "{revs:?}");
        assert_eq!(revs[0].lente, LENTE_INVERSO);
        escribir_veredicto(&c, &h, LENTE_COMPORTAMIENTO);
        procesar(
            &c.root,
            &estado,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 20.0,
        );
        let revs = revisiones(&c);
        assert_eq!(revs.len(), 2, "{revs:?}");
        assert!(
            revs.iter().all(|r| r.veredicto.as_deref() == Some("ok")),
            "{revs:?}"
        );
    }

    // (d) una sesión no observable pasado el tope cae con el motivo de tiempo
    // agotado: no hay prueba de que corra.
    #[test]
    fn una_sesion_no_observable_pasado_el_tope_cae_por_tiempo() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        let estado = |_: &Value| Viveza::NoConsultable(crate::reacciones::Razon::SinReporte);
        procesar(
            &c.root,
            &estado,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + LIMITE_REVISION_S + 1.0,
        );
        let revs = revisiones(&c);
        assert_eq!(revs.len(), 1);
        let motivo = revs[0].motivo.as_deref().unwrap_or("");
        assert!(motivo.contains("agotó su tiempo"), "{motivo}");
    }

    // (d3) el lanzamiento guarda el proceso: un harness sin lector de sesión
    // se observa por él.
    #[test]
    fn el_lanzamiento_del_revisor_guarda_su_proceso() {
        let c = caso(Some(CONFIG));
        let rid = id("P-1", &head('a'), LENTE_INVERSO);
        let ruta = qdir(&c.root).join(format!("{rid}.json.claim"));
        let entry = json!({
            "id": rid, "rol": ROL, "revisado": "P-1", "head": head('a'),
            "lente": LENTE_INVERSO, "ticket": "T-1", "pm": "PM-1",
            "directory": c.workdir.to_string_lossy(),
            "project": c.project.to_string_lossy(),
            "_path": ruta.to_string_lossy(),
        });
        let yo = std::process::id();
        registrar_lanzamiento(
            &c.root,
            &entry,
            "ses_1",
            "claude",
            Some(yo),
            "2026-12-19T00:00:00Z",
        )
        .unwrap();
        let guardado = cola(&c)
            .into_iter()
            .find(|e| e.data["session"] == "ses_1")
            .map(|e| e.data)
            .unwrap();
        assert_eq!(guardado["dev"]["pid"], yo);
    }

    // (e) sin [revisores] no se encola nada.
    #[test]
    fn sin_config_de_revisores_no_se_encola_nada() {
        let c = caso(None);
        lanzar_p1(&c);
        sembrar_pedido(&c, &head('a'));
        let ids = lanzar_ronda(&c.root, "P-1", &head('a'), &GitCli).unwrap();
        assert!(ids.is_empty(), "{ids:?}");
        assert!(cola(&c).is_empty());
    }

    /// Writes the launch record of `P-1` (the fields the round reads).
    fn lanzar_p1(c: &Caso) {
        let entrada = json!({
            "id": "P-1", "ticket": "T-1", "pm": "PM-1", "branch": "dev/T-1",
            "base": "0123456789abcdef0123456789abcdef01234567",
            "project": c.project.to_string_lossy(), "gestion": c.gestion,
            "directory": c.workdir.to_string_lossy(),
        });
        std::fs::create_dir_all(c.root.join(".lanzar")).unwrap();
        std::fs::write(c.root.join(".lanzar/log"), format!("{entrada}\n")).unwrap();
    }

    /// A `PrAbierta` of `P-1` at `head` written straight as an event, the way
    /// a push or a cohort re-place lands it (no `registrar-pr`).
    fn pr_abierta(c: &Caso, head: &str) {
        pr_abierta_en(c, head, "2026-12-19T00:01:00Z");
    }

    /// [`pr_abierta`] at an explicit instant.
    fn pr_abierta_en(c: &Caso, head: &str, ts: &str) {
        use relay_core::evento::{Actor, Evento, Instante};
        use relay_core::ids::{NumeroPr, Sha};
        let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let evento = Evento::PrAbierta {
            pedido: PedidoId::nuevo("P-1").unwrap(),
            pr: NumeroPr::nuevo(7).unwrap(),
            head: Sha::nuevo(head).unwrap(),
            actor: Actor::nuevo("empujar").unwrap(),
            en: Instante::nuevo(ts).unwrap(),
        };
        relay_log::registrar(
            &mut base,
            &evento,
            relay_log::Origen::numerado("test/push"),
            None,
        )
        .unwrap();
    }

    /// Runs the engine's event-scoped effects pass once.
    fn pasar_efectos(c: &Caso) {
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        relay_avisos::drenar::entregar_avisos(
            &base,
            &c.root,
            1_800_000_000,
            &crate::efectos_motor::EfectosMotor::new(&c.root),
        )
        .unwrap();
    }

    /// Pending (not discarded) reviewer requests per head.
    fn pendientes(c: &Caso, h: &str) -> usize {
        cola(c)
            .iter()
            .filter(|x| x.data["head"].as_str() == Some(h) && x.suffix == ".json")
            .count()
    }

    // RONDA-POR-HEAD (a): a head that moves without a successful
    // `registrar-pr` (a push whose registration is refused afterwards) still
    // gets its round: the round is the engine's effect of the new head.
    #[test]
    fn a_new_head_without_registration_enqueues_its_round() {
        let c = caso(Some(CONFIG));
        lanzar_p1(&c);
        let (h1, h2) = (head('a'), head('b'));
        sembrar_pedido(&c, &h1);
        pr_abierta(&c, &h2);
        pasar_efectos(&c);
        assert_eq!(pendientes(&c, &h2), 2, "{:?}", cola(&c));
        assert_eq!(pendientes(&c, &h1), 0, "the old head is not reviewed");
    }

    // BASE-DIFF-LENTES: the round's base is where the branch left main, not
    // main's tip. A branch behind main must not be charged main's own later
    // changes: the two-point orphan detector read them as the branch's work
    // and the inverse lens reported a false «revived» blocker (#2220).
    #[test]
    fn a_branch_behind_main_reviews_only_its_own_work() {
        let c = caso(Some(CONFIG));
        lanzar_p1(&c);
        let h = head('a');
        let (main, base) = (head('b'), head('c'));
        sembrar_pedido(&c, &h);
        pr_abierta(&c, &h);
        let git = relay_git::arbol::FalsoGit::default()
            // main moved on after the branch left it.
            .con("rev-parse origin/main", Ok(&format!("{main}\n")))
            .con(
                &format!("merge-base refs/remotes/origin/main {h}"),
                Ok(&format!("{base}\n")),
            )
            // the branch's own work, from its base...
            .con(
                &format!("diff --stat {base}...{h}"),
                Ok(" propio.rs | 1 +\n"),
            )
            .con(&format!("diff {base}...{h}"), Ok("+ propio\n"))
            // ...and what main changed afterwards, which is not the branch's.
            .con(
                &format!("diff --stat {main}...{h}"),
                Ok(" en_tienda.rs | 1 -\n"),
            )
            .con(&format!("diff {main}...{h}"), Ok("- en_tienda\n"));
        let ids = lanzar_ronda(&c.root, "P-1", &h, &git).unwrap();
        assert!(!ids.is_empty(), "la ronda se encola");
        let entrada = cola(&c)
            .into_iter()
            .find(|e| e.data["id"] == json!(ids[0]))
            .map(|e| e.data)
            .unwrap();
        assert_eq!(
            entrada["base"],
            json!(base),
            "la base es el merge-base, no la punta de main"
        );
        let prompt = std::fs::read_to_string(entrada["prompt"].as_str().unwrap()).unwrap();
        assert!(prompt.contains("propio"), "{prompt}");
        assert!(
            !prompt.contains("en_tienda"),
            "lo que main cambió después de la base no es de la rama: {prompt}"
        );
    }

    // RONDA-POR-HEAD (b): reviewer, signature and merge read one head for
    // the same PR, the order's last `PrAbierta`, even when the receipt was
    // not rewritten (a cohort re-place lands only the event).
    #[test]
    fn reviewer_signature_and_merge_read_the_same_head() {
        let c = caso(Some(CONFIG));
        let (h1, h2) = (head('a'), head('b'));
        sembrar_pedido(&c, &h1);
        pr_abierta(&c, &h2);
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let eventos = relay_log::head_vigente(&base, "P-1").unwrap();
        assert_eq!(eventos.as_deref(), Some(h2.as_str()));
        // The signature judgement and the merge (`merge_cli`,
        // `merge_auto`) read the PR head through `head_registrado`.
        assert_eq!(
            relay_request::recibos::head_registrado(&c.root, 7).unwrap(),
            eventos
        );
        // The reviewer keeps only a verdict of that same head.
        let entry = json!({
            "id": id("P-1", &h2, LENTE_INVERSO), "rol": ROL, "revisado": "P-1",
            "head": h2, "lente": LENTE_INVERSO, "lentes": [LENTE_INVERSO],
            "ticket": "T-1", "pm": "PM-1",
        });
        let salida = json!({
            "pedido": "P-1", "head_revisado": h2, "lente": LENTE_INVERSO,
            "veredicto": "ok", "hallazgos": [],
        })
        .to_string();
        assert!(matches!(
            recibir(&c.root, &entry, &salida, &entorno(), &GitCli).unwrap(),
            Procesado::Registrado(_)
        ));
    }

    // RONDA-POR-HEAD (c): the same head registered twice is one round, even
    // when the first one fell: relaunching a fallen round is another act.
    #[test]
    fn the_same_head_twice_is_one_round() {
        let c = caso(Some(CONFIG));
        lanzar_p1(&c);
        let (h1, h2) = (head('a'), head('b'));
        sembrar_pedido(&c, &h1);
        pr_abierta(&c, &h2);
        pasar_efectos(&c);
        for x in cola(&c) {
            let mut d = x.data.clone();
            d["_path"] = json!(x.path.to_string_lossy());
            retirar(&c.root, &d, "cayó");
        }
        assert_eq!(pendientes(&c, &h2), 0, "the round fell");
        pr_abierta(&c, &h2);
        pasar_efectos(&c);
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let rondas: i64 = base
            .query_row(
                "SELECT COUNT(*) FROM outbox WHERE clave LIKE '%:revisores:' || ?1",
                [h2.as_str()],
                |f| f.get(0),
            )
            .unwrap();
        assert_eq!(rondas, 1);
        assert_eq!(pendientes(&c, &h2), 0, "no second round for the same head");
    }

    const DECIDE_ZONA: &str = "[revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n\
                               lentes_zona = [\"nucleo\"]\ndecide = \"aprobar_fuera_de_zona\"\n\
                               [firma]\nzonas = [\"crates/relay-core/**\"]\n";

    const DECIDE_MEDIUM: &str = "[revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n\
                                 decide = \"aprobar_fuera_de_zona\"\nconfianza_min = \"medium\"\n\
                                 [firma]\nzonas = [\"crates/relay-core/**\"]\n";

    const DECIDE: &str = "[revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n\
                                  decide = \"aprobar_fuera_de_zona\"\n\
                                  [firma]\nzonas = [\"crates/relay-core/**\"]\n";

    const DECIDE_BORRADOS: &str =
        "[revisores]\nn = 2\nlentes = [\"inverso\", \"comportamiento\"]\n\
         decide = \"aprobar_fuera_de_zona\"\n\
         [firma]\nzonas = [\"crates/relay-core/**\"]\nborrados_al_dueno = true\n";

    /// A git double whose diff of `head` against main touches `archivo`.
    fn git_con(head: &str, archivo: &str) -> relay_git::arbol::FalsoGit {
        relay_git::arbol::FalsoGit::default().con(
            &format!("diff --name-only refs/remotes/origin/main...{head}"),
            Ok(archivo),
        )
    }

    /// Records the verdict of each `(lens, verdict, confidence, findings)`
    /// over `P-1` at `h`, as the queue does once each lens wrote its JSON.
    /// `lentes` is the round's list and `sombra` the lenses it does not read.
    fn votar_con(
        c: &Caso,
        h: &str,
        lentes: &[&str],
        sombra: &[&str],
        votos: &[(&str, &str, &str, Value)],
        git: &dyn Git,
    ) {
        std::fs::create_dir_all(dir(&c.root)).unwrap();
        for (lente, veredicto, confidence, hallazgos) in votos {
            let salida = json!({
                "pedido": "P-1", "head_revisado": h, "lente": lente,
                "veredicto": veredicto, "confidence": confidence, "hallazgos": hallazgos,
            })
            .to_string();
            std::fs::write(
                dir(&c.root).join(format!("{}.json", id("P-1", h, lente))),
                &salida,
            )
            .unwrap();
            let entry = json!({
                "id": id("P-1", h, lente), "rol": ROL, "revisado": "P-1",
                "head": h, "lente": lente, "lentes": lentes, "lentes_sombra": sombra,
                "ticket": "T-1", "pm": "PM-1",
                "project": c.project.to_string_lossy(),
            });
            let hecho = recibir(&c.root, &entry, &salida, &entorno(), git).unwrap();
            assert!(matches!(hecho, Procesado::Registrado(_)), "{hecho:?}");
        }
    }

    /// The round of the two declared lenses, no shadow lens.
    fn votar(c: &Caso, h: &str, votos: &[(&str, &str, &str, Value)], git: &dyn Git) {
        votar_con(
            c,
            h,
            &[LENTE_INVERSO, LENTE_COMPORTAMIENTO],
            &[],
            votos,
            git,
        );
    }

    /// The order's stored events of `tipo`, payloads only.
    fn eventos(c: &Caso, tipo: &str) -> Vec<Value> {
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let mut q = base
            .prepare("SELECT datos FROM eventos WHERE pedido = 'P-1' AND tipo = ?1 ORDER BY id")
            .unwrap();
        q.query_map([tipo], |f| f.get::<_, String>(0))
            .unwrap()
            .map(|d| serde_json::from_str::<Value>(&d.unwrap()).unwrap()[tipo].clone())
            .collect()
    }

    fn estado_p1(c: &Caso) -> &'static str {
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        relay_log::proyeccion::leer(&base, &PedidoId::nuevo("P-1").unwrap())
            .unwrap()
            .unwrap()
            .estado()
            .nombre()
    }

    fn ok() -> Value {
        json!([])
    }

    fn bloqueante() -> Value {
        json!([{"archivo": "a.rs", "linea": 3, "evidencia": "sin llamador", "severity": "blocking"}])
    }

    // CONFIANZA-CALIBRADA: with `confianza_min = "medium"` a unanimous round
    // of medium `ok` votes (no blocking findings) approves as the reviewers.
    #[test]
    fn two_medium_oks_approve_when_confianza_min_is_medium() {
        let c = caso(Some(DECIDE_MEDIUM));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con_borrados(&h).con(&format!("diff --unified=3 {BASE} {h} --"), Ok(""));
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "medium", ok()),
                (LENTE_COMPORTAMIENTO, "ok", "medium", ok()),
            ],
            &git,
        );
        let aprobadas = eventos(&c, "Approved");
        assert_eq!(aprobadas.len(), 1, "{aprobadas:?}");
        assert_eq!(aprobadas[0]["source"], "reviewers");
        assert_eq!(estado_p1(&c), "Approved");
    }

    // CONFIANZA-CALIBRADA: without the key the threshold stays `high`, so
    // the same unanimous medium round escalates as low confidence.
    #[test]
    fn two_medium_oks_escalate_low_confidence_without_confianza_min() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con(&h, "docs/x.md");
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "medium", ok()),
                (LENTE_COMPORTAMIENTO, "ok", "medium", ok()),
            ],
            &git,
        );
        assert!(eventos(&c, "Approved").is_empty());
        assert_eq!(estado_p1(&c), "PrAbierta");
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decision"], "escalate:low_confidence");
    }

    // VEREDICTO-COMBINADO (c): with `decide` absent (`off`) nothing moves the
    // order.
    #[test]
    fn with_decide_off_nothing_transitions() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con(&h, "docs/x.md");
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "devuelve", "high", bloqueante()),
                (LENTE_COMPORTAMIENTO, "devuelve", "high", bloqueante()),
            ],
            &git,
        );
        assert!(eventos(&c, "Devuelto").is_empty());
        assert!(eventos(&c, "Approved").is_empty());
        assert_eq!(estado_p1(&c), "PrAbierta");
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decision"], "return");
        assert_eq!(decididas[0]["decides"], false);
        assert!(
            decididas[0]["efecto"]
                .as_str()
                .unwrap()
                .contains("decide = off"),
            "{decididas:?}"
        );
    }

    // DECIDE-FUERA-DE-ZONA: an approval outside every zone and with no
    // deleted assertions decides, as `Approved` from the reviewers.
    #[test]
    fn approve_only_outside_the_zones_approves_without_deleted_assertions() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con_borrados(&h).con(&format!("diff --unified=3 {BASE} {h} --"), Ok(""));
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "high", ok()),
                (LENTE_COMPORTAMIENTO, "ok", "high", ok()),
            ],
            &git,
        );
        let aprobadas = eventos(&c, "Approved");
        assert_eq!(aprobadas.len(), 1, "{aprobadas:?}");
        assert_eq!(aprobadas[0]["source"], "reviewers");
        assert_eq!(aprobadas[0]["head"], h);
        assert_eq!(estado_p1(&c), "Approved");
    }

    // DECIDE-FUERA-DE-ZONA: a head in a `[firma]` zone stays shadow even
    // when every lens approves.
    #[test]
    fn approve_only_outside_the_zones_stays_shadow_in_a_firma_zone() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con(&h, "crates/relay-core/src/a.rs");
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "high", ok()),
                (LENTE_COMPORTAMIENTO, "ok", "high", ok()),
            ],
            &git,
        );
        assert!(eventos(&c, "Approved").is_empty());
        assert_eq!(estado_p1(&c), "PrAbierta");
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decides"], false);
        assert!(
            decididas[0]["efecto"]
                .as_str()
                .unwrap()
                .contains("zona [firma]"),
            "{decididas:?}"
        );
    }

    // DECIDE-FUERA-DE-ZONA: deleted assertions keep the approval in shadow,
    // even classified as replaced.
    #[test]
    fn approve_only_outside_the_zones_stays_shadow_with_deleted_assertions() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con_borrados(&h);
        votar(&c, &h, &[(LENTE_COMPORTAMIENTO, "ok", "high", ok())], &git);
        votar_inverso(
            &c,
            &h,
            "high",
            json!([{"archivo": "tests/test_x.py", "assert": "assert uno",
                    "clase": "replaced", "donde": "tests/test_y.py:3",
                    "evidencia": "the same check moved to test_y"}]),
            &git,
        );
        assert!(
            eventos(&c, "Approved").is_empty(),
            "deleted assertions: no approval"
        );
        assert_eq!(estado_p1(&c), "PrAbierta");
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decides"], false);
        assert!(
            decididas[0]["efecto"]
                .as_str()
                .unwrap()
                .contains("deleted assertions"),
            "{decididas:?}"
        );
    }

    // BORRAR-FUNCIONES-AL-DUENO (puntos 3 y 4): con la clave, una función
    // borrada fuera de zona mantiene la aprobación en sombra y el motivo
    // la nombra con su archivo.
    #[test]
    fn con_borrados_al_dueno_una_funcion_borrada_queda_en_sombra_y_se_nombra() {
        let c = caso(Some(DECIDE_BORRADOS));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con_borrados(&h).con(
            &format!("diff --unified=3 {BASE} {h} --"),
            Ok(BORRADO_FUNCION),
        );
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "high", ok()),
                (LENTE_COMPORTAMIENTO, "ok", "high", ok()),
            ],
            &git,
        );
        assert!(
            eventos(&c, "Approved").is_empty(),
            "función borrada: sin aprobación automática"
        );
        assert_eq!(estado_p1(&c), "PrAbierta");
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decides"], false);
        let efecto = decididas[0]["efecto"].as_str().unwrap_or_default();
        assert!(efecto.contains("viejo"), "{efecto}");
        assert!(efecto.contains("src/a.rs"), "{efecto}");
    }

    // Punto 3: sin la clave (apagada por defecto) el mismo head se aprueba
    // solo como hoy.
    #[test]
    fn sin_borrados_al_dueno_una_funcion_borrada_se_aprueba_como_hoy() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con_borrados(&h).con(
            &format!("diff --unified=3 {BASE} {h} --"),
            Ok(BORRADO_FUNCION),
        );
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "high", ok()),
                (LENTE_COMPORTAMIENTO, "ok", "high", ok()),
            ],
            &git,
        );
        let aprobadas = eventos(&c, "Approved");
        assert_eq!(aprobadas.len(), 1, "{aprobadas:?}");
        assert_eq!(estado_p1(&c), "Approved");
    }

    // PREFIRMA-DIFF-NETO: a git failure while closing the round approves
    // nothing and decides nothing; once git answers, the round is decided
    // from the facts already recorded, with no new review.
    #[test]
    fn an_unreadable_diff_leaves_the_round_undecided_until_git_answers() {
        for (diff, aprobadas) in [("", 1), (BORRADO, 0)] {
            let c = caso(Some(DECIDE));
            let h = head('a');
            sembrar_pedido(&c, &h);
            let clave = format!("diff --unified=3 {BASE} {h} --");
            let roto = git_con_borrados(&h).con(&clave, Err("transient"));
            let sano = git_con_borrados(&h).con(&clave, Ok(diff));
            votar(&c, &h, &[(LENTE_COMPORTAMIENTO, "ok", "high", ok())], &roto);
            let lentes = [LENTE_INVERSO, LENTE_COMPORTAMIENTO];
            let ts = reclamo(&c, &h, LENTE_INVERSO, &lentes, "2026-12-19T00:00:00Z");
            let salida = json!({
                "pedido": "P-1", "head_revisado": h, "lente": LENTE_INVERSO,
                "veredicto": "ok", "confidence": "high", "hallazgos": [],
                "candados": [{"archivo": "tests/test_x.py", "assert": "assert uno",
                              "clase": "replaced", "donde": "tests/test_y.py:3",
                              "evidencia": "the same check moved to test_y"}],
            });
            std::fs::write(
                dir(&c.root).join(format!("{}.json", id("P-1", &h, LENTE_INVERSO))),
                salida.to_string(),
            )
            .unwrap();
            let pasada = |git: &dyn Git| {
                procesar(
                    &c.root,
                    &|_| Viveza::Muerta,
                    &no_detener,
                    &entorno(),
                    git,
                    ts + 10.0,
                );
            };
            for _ in 0..2 {
                pasada(&roto);
                assert!(eventos(&c, "Approved").is_empty(), "{diff}");
                assert!(eventos(&c, "RoundDecided").is_empty(), "{diff}");
            }
            for _ in 0..2 {
                pasada(&sano);
                assert_eq!(eventos(&c, "Approved").len(), aprobadas, "{diff}");
                assert_eq!(eventos(&c, "RoundDecided").len(), 1, "{diff}");
            }
            assert_eq!(revisiones(&c).len(), 2, "no lens recorded twice");
        }
    }

    // DECIDE-FUERA-DE-ZONA: returns stay in shadow; nothing is returned and
    // no rework is relaunched.
    #[test]
    fn approve_only_outside_the_zones_keeps_returns_in_shadow() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con(&h, "docs/x.md");
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "devuelve", "high", bloqueante()),
                (LENTE_COMPORTAMIENTO, "devuelve", "high", bloqueante()),
            ],
            &git,
        );
        assert!(eventos(&c, "Devuelto").is_empty());
        assert!(eventos(&c, "Approved").is_empty());
        assert_eq!(estado_p1(&c), "PrAbierta");
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decision"], "return");
        assert_eq!(decididas[0]["decides"], false);
    }

    // DECIDE-FUERA-DE-ZONA: a disagreement stays in shadow.
    #[test]
    fn approve_only_outside_the_zones_keeps_escalations_in_shadow() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con(&h, "docs/x.md");
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "high", ok()),
                (LENTE_COMPORTAMIENTO, "devuelve", "high", bloqueante()),
            ],
            &git,
        );
        assert!(eventos(&c, "Approved").is_empty());
        assert!(eventos(&c, "Devuelto").is_empty());
        assert_eq!(estado_p1(&c), "PrAbierta");
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decision"], "escalate:reviewers_disagree");
        assert_eq!(decididas[0]["decides"], false);
    }

    // LENTE-NUCLEO (c): el Revisado de nucleo se registra (REVISORES-MEDIDOS
    // lo lee) pero ni el veredicto combinado ni el punto único lo leen.
    #[test]
    fn el_revisado_de_nucleo_no_cambia_la_decision() {
        let c = caso(Some(DECIDE_ZONA));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con(&h, "crates/relay-core/src/a.rs");
        let lentes = [LENTE_INVERSO, LENTE_COMPORTAMIENTO, LENTE_NUCLEO];
        // nucleo vota antes de la última lente que decide: si entrara a la
        // ronda, el combinado sería una discrepancia, no una aprobación.
        votar_con(
            &c,
            &h,
            &lentes,
            &[LENTE_NUCLEO],
            &[
                (LENTE_INVERSO, "ok", "high", ok()),
                (LENTE_NUCLEO, "devuelve", "high", bloqueante()),
                (LENTE_COMPORTAMIENTO, "ok", "high", ok()),
            ],
            &git,
        );
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decision"], "approve", "{decididas:?}");
        let base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let revs = relay_log::consultas::revisiones_de(&base, "P-1");
        assert!(
            revs.iter()
                .any(|r| r.lente == LENTE_NUCLEO && r.veredicto.as_deref() == Some("devuelve")),
            "{revs:?}"
        );
    }

    // A lens that falls once runs again (its own queue id, its stale output
    // removed); a second fall escalates the round.
    #[test]
    fn a_fallen_lens_is_retried_once_then_escalates() {
        let c = caso(Some(DECIDE));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let git = git_con(&h, "docs/x.md");
        votar(&c, &h, &[(LENTE_INVERSO, "ok", "high", ok())], &git);
        let entry = json!({
            "id": id("P-1", &h, LENTE_COMPORTAMIENTO), "rol": ROL, "revisado": "P-1",
            "head": h, "lente": LENTE_COMPORTAMIENTO,
            "lentes": [LENTE_INVERSO, LENTE_COMPORTAMIENTO],
            "ticket": "T-1", "pm": "PM-1", "project": c.project.to_string_lossy(),
        });
        let salida = dir(&c.root).join(format!("{}.json", id("P-1", &h, LENTE_COMPORTAMIENTO)));
        let completo = dir(&c.root).join(format!("{PREFIJO}P-1--{h}--{LENTE_COMPORTAMIENTO}.json"));
        for ruta in [&salida, &completo] {
            std::fs::write(ruta, "no es json").unwrap();
        }
        recibir(&c.root, &entry, "no es json", &entorno(), &git).unwrap();
        let rid = format!("{}{REINTENTO}", id("P-1", &h, LENTE_COMPORTAMIENTO));
        let reintentos: Vec<_> = cola(&c)
            .into_iter()
            .filter(|e| e.data["id"] == rid.as_str())
            .collect();
        assert_eq!(reintentos.len(), 1, "{:?}", cola(&c));
        assert_eq!(reintentos[0].data["lente"], LENTE_COMPORTAMIENTO);
        // The retry's title carries its own bracketed id, not the lens's.
        assert_eq!(
            reintentos[0].data["title"].as_str().unwrap(),
            format!(
                "revisor {LENTE_COMPORTAMIENTO} {} [{rid}] (retry)",
                &h[..12]
            )
        );
        assert!(!salida.exists(), "the stale output is removed");
        assert!(!completo.exists(), "also under the full SHA");
        assert!(
            eventos(&c, "RoundDecided").is_empty(),
            "the round is not complete"
        );
        // The retry falls too: the round escalates, nothing transitions.
        caer(&c.root, &entry, "murió", &entorno(), &git).unwrap();
        assert_eq!(
            cola(&c)
                .iter()
                .filter(|e| e.data["id"] == rid.as_str())
                .count(),
            1,
            "never a second retry"
        );
        let decididas = eventos(&c, "RoundDecided");
        assert_eq!(decididas.len(), 1, "{decididas:?}");
        assert_eq!(decididas[0]["decision"], "escalate:unclassified_failure");
        assert_eq!(estado_p1(&c), "PrAbierta");
    }

    /// Enqueues one round on the old harness/modelo and returns the
    /// `LENTE_INVERSO` entry as queued.
    fn encolar_con_viejo(c: &Caso, h: &str) -> Value {
        let e = Encargo {
            harness: "harness-viejo",
            modelo: "modelo-viejo",
            ..encargo(c, h)
        };
        encolar(&cfg(), &e, &GitCli).unwrap();
        cola(c)
            .into_iter()
            .find(|x| x.data["lente"].as_str() == Some(LENTE_INVERSO))
            .unwrap()
            .data
    }

    fn el_reintento(c: &Caso, h: &str) -> Value {
        let rid = format!("{}{REINTENTO}", id("P-1", h, LENTE_INVERSO));
        cola(c)
            .into_iter()
            .find(|x| x.data["id"].as_str() == Some(rid.as_str()))
            .unwrap()
            .data
    }

    // A fallen lens's retry starts on the harness/modelo in force when it
    // is enqueued, not the ones the fallen entry was queued with; the rest
    // of the entry rides along unchanged.
    #[test]
    fn el_reintento_usa_el_harness_y_modelo_vigentes() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        let entry = encolar_con_viejo(&c, &h);
        assert_eq!(entry["harness"], "harness-viejo", "{entry}");
        assert_eq!(entry["modelo"], "modelo-viejo", "{entry}");
        std::fs::write(
            c.project.join(".agent-relay/proyecto.toml"),
            format!(
                "gestion = '{}'\nui = false\n{CONFIG}[roles.revisor]\n\
                 harness = \"harness-nuevo\"\nmodelo = \"modelo-nuevo\"\n",
                c.gestion
            ),
        )
        .unwrap();
        reintentar(&c.root, &entry, LENTE_INVERSO).unwrap();
        let retry = el_reintento(&c, &h);
        assert_eq!(retry["harness"], "harness-nuevo", "{retry}");
        assert_eq!(retry["modelo"], "modelo-nuevo", "{retry}");
        for k in [
            "rol",
            "revisado",
            "lentes",
            "lentes_sombra",
            "head",
            "base",
            "ticket",
            "pm",
            "project",
            "gestion",
            "directory",
        ] {
            assert_eq!(retry[k], entry[k], "{k} cambiado: {retry}");
        }
        assert_eq!(retry["status"], "pending", "{retry}");
        assert_eq!(retry["lente"], LENTE_INVERSO, "{retry}");
        assert_eq!(
            retry["id"].as_str(),
            Some(format!("{}{REINTENTO}", id("P-1", &h, LENTE_INVERSO)).as_str()),
            "{retry}"
        );
    }

    // With the project config unreadable, the retry keeps the fallen
    // entry's harness/modelo.
    #[test]
    fn el_reintento_conserva_harness_y_modelo_si_la_configuracion_no_se_lee() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        let entry = encolar_con_viejo(&c, &h);
        std::fs::write(
            c.project.join(".agent-relay/proyecto.toml"),
            "esto no es toml [\n",
        )
        .unwrap();
        reintentar(&c.root, &entry, LENTE_INVERSO).unwrap();
        let retry = el_reintento(&c, &h);
        assert_eq!(retry["harness"], "harness-viejo", "{retry}");
        assert_eq!(retry["modelo"], "modelo-viejo", "{retry}");
    }

    // REVISOR-MUERE-CON-PEDIDO: a review claim of `P-1` that has no session
    // yet, `lente` at `h`.
    fn reclamo_sin_sesion(c: &Caso, h: &str, lente: &str) {
        let rid = id("P-1", h, lente);
        let datos = json!({
            "id": rid, "rol": ROL, "revisado": "P-1", "head": h,
            "lente": lente, "lentes": [lente],
            "ticket": "T-1", "pm": "PM-1", "harness": "falso",
            "status": "launching",
            "expected": dir(&c.root).join(format!("{rid}.json")).to_string_lossy(),
        });
        reserva::escribir(
            &c.root,
            &qdir(&c.root).join(format!("{rid}.json.claim")),
            &datos,
            "2026-12-19T00:00:00Z",
        )
        .unwrap();
    }

    fn cerrar_p1(c: &Caso) {
        use relay_core::evento::{Actor, Evento, Instante};
        let mut base = relay_log::conectar(&relay_log::ruta_db(&c.root)).unwrap();
        let evento = Evento::Cerrado {
            pedido: PedidoId::nuevo("P-1").unwrap(),
            actor: Actor::nuevo("mergear").unwrap(),
            en: Instante::nuevo("2026-12-19T00:02:00Z").unwrap(),
        };
        relay_log::registrar(
            &mut base,
            &evento,
            relay_log::Origen::numerado("test/cerrar"),
            None,
        )
        .unwrap();
    }

    // REVISOR-MUERE-CON-PEDIDO (a): closing the order retires its reviewers
    // through the engine's effects, and no `RevisionCaida` lands afterwards.
    #[test]
    fn a_closed_order_retires_its_reviewers_and_records_no_failure() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        reclamo_sin_sesion(&c, &h, LENTE_INVERSO);
        cerrar_p1(&c);
        pasar_efectos(&c);
        let vivas: Vec<_> = cola(&c)
            .into_iter()
            .filter(|e| !e.suffix.ends_with(relay_log::DISCARDED_SUFFIX))
            .map(|e| e.name)
            .collect();
        assert!(vivas.is_empty(), "the close retired the round: {vivas:?}");
        let tarde = 1_800_000_000.0;
        procesar(
            &c.root,
            &|_: &Value| Viveza::Muerta,
            &no_detener,
            &entorno(),
            &GitCli,
            tarde,
        );
        assert!(revisiones(&c).is_empty(), "{:?}", revisiones(&c));
    }

    // REVISOR-MUERE-CON-PEDIDO (b): a claim that outlived its closed order
    // (the stop is still unproven) records no failure: the table rejects it.
    #[test]
    fn a_late_claim_of_a_closed_order_records_no_failure() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let ts = reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        cerrar_p1(&c);
        procesar(
            &c.root,
            &|_: &Value| Viveza::Muerta,
            &no_detener,
            &entorno(),
            &GitCli,
            ts + 10.0,
        );
        assert!(revisiones(&c).is_empty(), "{:?}", revisiones(&c));
        assert!(
            cola(&c)
                .iter()
                .all(|e| !e.suffix.ends_with(relay_log::CLAIM_SUFFIX)),
            "the claim is retired all the same"
        );
    }

    // REVISOR-MUERE-CON-PEDIDO (c): the stop reaches a running reviewer's
    // session; an unproven stop keeps its claim for the next pass.
    #[test]
    fn stopping_the_reviewers_stops_each_running_session() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let lentes = [LENTE_INVERSO, LENTE_COMPORTAMIENTO];
        reclamo(&c, &h, LENTE_INVERSO, &lentes, "2026-12-19T00:00:00Z");
        reclamo(
            &c,
            &h,
            LENTE_COMPORTAMIENTO,
            &lentes,
            "2026-12-19T00:00:00Z",
        );
        let pedidas = std::cell::RefCell::new(Vec::new());
        let detener = |e: &Value| {
            pedidas.borrow_mut().push(texto(e, "session").to_string());
            if texto(e, "lente") == LENTE_INVERSO {
                Ok(())
            } else {
                Err("sin prueba".to_string())
            }
        };
        let err = detener_ronda(&c.root, "P-1", &detener).unwrap_err();
        assert!(err.contains("sin prueba"), "{err}");
        let mut pedidas = pedidas.into_inner();
        pedidas.sort();
        assert_eq!(pedidas, ["ses_comportamiento", "ses_inverso"]);
        let reclamos: Vec<_> = cola(&c)
            .into_iter()
            .filter(|e| e.suffix.ends_with(relay_log::CLAIM_SUFFIX))
            .map(|e| texto(&e.data, "lente").to_string())
            .collect();
        assert_eq!(reclamos, [LENTE_COMPORTAMIENTO], "only the unproven stays");
        detener_ronda(&c.root, "P-1", &|_: &Value| Ok(())).unwrap();
        assert!(cola(&c)
            .iter()
            .all(|e| e.suffix.ends_with(relay_log::DISCARDED_SUFFIX)));
    }

    // REVISOR-MUERE-CON-PEDIDO (d): a live reviewer never makes its ticket
    // "in progress": the board leaves review receipts out.
    #[test]
    fn the_board_leaves_reviewers_out() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        reclamo(
            &c,
            &h,
            LENTE_INVERSO,
            &[LENTE_INVERSO],
            "2026-12-19T00:00:00Z",
        );
        let gestion = Path::new(&c.gestion);
        let epic = gestion.join("epic-x");
        std::fs::create_dir_all(&epic).unwrap();
        std::fs::write(
            epic.join("STATUS.md"),
            "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
             |---|---|---|---|---|---|---|\n\
             | T-1 x | PM-1 | — | reported | dev | — | 2026-12-19 |\n",
        )
        .unwrap();
        let rid = id("P-1", &h, LENTE_INVERSO);
        let tablero = crate::tablero::tablero_de(gestion);
        assert!(
            !tablero.recibos.contains_key(&rid),
            "no receipt of a reviewer"
        );
        assert!(
            tablero.lanzamientos.iter().all(|l| texto(l, "id") != rid),
            "no launch of a reviewer"
        );
        assert!(!tablero.vivos.contains(&rid));
    }

    const MAIN: &str = "1111111111111111111111111111111111111111";
    const BASE: &str = "2222222222222222222222222222222222222222";

    /// A diff removing one assertion line from a test file.
    const BORRADO: &str = "diff --git a/tests/test_x.py b/tests/test_x.py\n\
--- a/tests/test_x.py\n\
+++ b/tests/test_x.py\n\
@@ -1,2 +1,1 @@\n\
 def test_x():\n\
-    assert uno\n";

    /// A diff removing one function definition from a non-test file.
    const BORRADO_FUNCION: &str = "diff --git a/src/a.rs b/src/a.rs\n\
--- a/src/a.rs\n\
+++ b/src/a.rs\n\
@@ -1,2 +1,1 @@\n\
-fn viejo() {}\n\
 fn queda() {}\n";

    /// `git_con` plus the reads of the deleted-assertions scan and of the
    /// gate's own lock rule over the same head.
    fn git_con_borrados(h: &str) -> relay_git::arbol::FalsoGit {
        git_con(h, "docs/x.md")
            .con(
                "for-each-ref --format=%(objectname) refs/remotes/origin/main",
                Ok(MAIN),
            )
            .con("rev-parse refs/remotes/origin/main", Ok(MAIN))
            .con(&format!("rev-parse {h}^{{commit}}"), Ok(h))
            .con(&format!("merge-base {MAIN} {h}"), Ok(BASE))
            .con(&format!("diff --unified=3 {BASE} {h} --"), Ok(BORRADO))
    }

    /// The inverse lens's verdict with its `candados` classification,
    /// written and recorded as the queue does.
    fn votar_inverso(c: &Caso, h: &str, confidence: &str, candados: Value, git: &dyn Git) {
        let lentes = [LENTE_INVERSO, LENTE_COMPORTAMIENTO];
        let salida = json!({
            "pedido": "P-1", "head_revisado": h, "lente": LENTE_INVERSO,
            "veredicto": "ok", "confidence": confidence, "hallazgos": [],
            "candados": candados,
        })
        .to_string();
        std::fs::create_dir_all(dir(&c.root)).unwrap();
        std::fs::write(
            dir(&c.root).join(format!("{}.json", id("P-1", h, LENTE_INVERSO))),
            &salida,
        )
        .unwrap();
        let entry = json!({
            "id": id("P-1", h, LENTE_INVERSO), "rol": ROL, "revisado": "P-1",
            "head": h, "lente": LENTE_INVERSO, "lentes": lentes,
            "ticket": "T-1", "pm": "PM-1", "project": c.project.to_string_lossy(),
        });
        let hecho = recibir(&c.root, &entry, &salida, &entorno(), git).unwrap();
        assert!(matches!(hecho, Procesado::Registrado(_)), "{hecho:?}");
    }

    #[test]
    fn a_candado_needs_its_class_payload_and_evidence() {
        let h = head('a');
        let json = |c: &str| {
            format!(
                r#"{{"pedido":"P","head_revisado":"{h}","lente":"inverso","veredicto":"ok","candados":[{c}]}}"#
            )
        };
        let ok = |c: &str| leer_veredicto(&json(c));
        assert!(ok(
            r#"{"archivo":"t.rs","assert":"assert x","clase":"replaced","donde":"t.rs:2","evidencia":"e"}"#
        )
        .is_ok());
        assert!(ok(
            r#"{"archivo":"t.rs","assert":"- assert x","clase":"dead_code","usos":0,"evidencia":"e"}"#
        )
        .is_ok());
        for mala in [
            r#"{"archivo":"t.rs","assert":"assert x","clase":"covers_live","donde":"t.rs","evidencia":"e"}"#,
            r#"{"archivo":"t.rs","assert":"assert x","clase":"dead_code","usos":1,"evidencia":"e"}"#,
            r#"{"archivo":"t.rs","assert":"assert x","clase":"muerto","evidencia":"e"}"#,
            r#"{"archivo":"t.rs","assert":"assert x","clase":"replaced","donde":"t.rs:2"}"#,
        ] {
            assert!(ok(mala).is_err(), "{mala}");
        }
    }

    /// A fallen lens records why its run ended from its own logs, before
    /// retention deletes them: stderr wins, stdout is the fallback, bounded.
    #[test]
    fn a_fallen_lens_records_the_last_line_of_its_logs() {
        let c = caso(None);
        let dir = qdir(&c.root);
        std::fs::create_dir_all(&dir).unwrap();
        let id = "REV-T-1--abc--comportamiento";
        let out = relay_core::logs_dev::ruta_out(&dir, id);
        let err = relay_core::logs_dev::ruta_err(&out);
        assert_eq!(causa_de_logs(&c.root, id), None, "no logs, no cause");
        std::fs::write(&out, "{\"type\":\"step\"}\n{\"type\":\"idle\"}\n").unwrap();
        assert_eq!(
            causa_de_logs(&c.root, id).as_deref(),
            Some("{\"type\":\"idle\"}"),
            "stdout is the fallback"
        );
        std::fs::write(&err, "some warning\n\nshutdown started signal=SIGTERM\n\n").unwrap();
        let causa = causa_de_logs(&c.root, id).unwrap();
        assert_eq!(causa, "shutdown started signal=SIGTERM");
        std::fs::write(&err, format!("{}\n", "x".repeat(400))).unwrap();
        assert_eq!(causa_de_logs(&c.root, id).unwrap().chars().count(), 300);
    }

    /// Records the supervisor's approval of `P-1` at `head`.
    fn aprobado(c: &Caso, head: &str) {
        use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
        use relay_core::ids::Sha;
        let evento = Evento::Approved {
            pedido: PedidoId::nuevo("P-1").unwrap(),
            head: Sha::nuevo(head).unwrap(),
            source: ApprovalSource::Supervisor,
            actor: Actor::nuevo("po").unwrap(),
            en: Instante::nuevo("2026-12-19T00:02:00Z").unwrap(),
            harness: None,
            sesion: None,
            nota: None,
            sin_revisores: None,
        };
        registrar_evento(&c.root, "P-1", &evento).unwrap();
    }

    // The wait counts from the head's `PrAbierta` and expires at
    // `[revisores] espera_max_min` (12 by default).
    #[test]
    fn the_signature_wait_expires_at_espera_max_min() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        pr_abierta(&c, &h);
        let inicio = relay_core::tiempo::parsear_iso("2026-12-19T00:01:00Z").unwrap();
        let cfg = cfg();
        let e = espera_firma(
            &EsperaHead {
                root: &c.root,
                project: &c.project,
                pedido: "P-1",
                head: &h,
                cfg: &cfg,
                zonas: &[],
                git: &GitCli,
            },
            inicio + 60.0,
        )
        .unwrap();
        assert_eq!(e.faltan, [LENTE_INVERSO, LENTE_COMPORTAMIENTO]);
        assert_eq!(e.restan_min, 11);
        assert!(!e.debida);
        assert_eq!(e.cierre_s, None, "a running round has no close");
        let e = espera_firma(
            &EsperaHead {
                root: &c.root,
                project: &c.project,
                pedido: "P-1",
                head: &h,
                cfg: &cfg,
                zonas: &[],
                git: &GitCli,
            },
            inicio + 12.0 * 60.0,
        )
        .unwrap();
        assert_eq!(e.restan_min, 0);
        assert!(e.debida, "the wait expired");
        assert_eq!(
            e.cierre_s,
            Some(inicio + 12.0 * 60.0),
            "the expiry closes the round"
        );
    }

    // REVISION-ANTES-DE-FIRMA (addendum 2026-12-21): the signature clock
    // starts at the round's close, never at the registration. While a lens
    // runs there is no close; after the last verdict, the close is its
    // stamp (a round closed before `espera_max_min`).
    #[test]
    fn the_signature_clock_starts_at_the_round_close() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        sembrar_pedido(&c, &h);
        let inicio = relay_core::entorno::epoch_now() - 60.0;
        pr_abierta_en(&c, &h, &relay_core::tiempo::instante_de(inicio));
        let cfg = cfg();
        let espera = |ahora| {
            espera_firma(
                &EsperaHead {
                    root: &c.root,
                    project: &c.project,
                    pedido: "P-1",
                    head: &h,
                    cfg: &cfg,
                    zonas: &[],
                    git: &GitCli,
                },
                ahora,
            )
            .unwrap()
        };
        votar(&c, &h, &[(LENTE_INVERSO, "ok", "high", ok())], &GitCli);
        let e = espera(relay_core::entorno::epoch_now());
        assert!(!e.debida);
        assert_eq!(e.cierre_s, None, "a running round has no close");
        votar(
            &c,
            &h,
            &[(LENTE_COMPORTAMIENTO, "ok", "high", ok())],
            &GitCli,
        );
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&c.root)).unwrap();
        let ultimo: String = base
            .query_row(
                "SELECT MAX(ts) FROM eventos WHERE tipo = 'Revisado' AND pedido = 'P-1'",
                [],
                |f| f.get(0),
            )
            .unwrap();
        drop(base);
        let cerrado = relay_core::tiempo::parsear_iso(&ultimo).unwrap();
        let e = espera(cerrado + 1.0);
        assert!(e.debida);
        assert_eq!(e.cierre_s, Some(cerrado));
    }

    // REVISION-ANTES-DE-FIRMA: the delayed signature request reads the real
    // launch entry (pm, gestion), so the encargo keeps the report path and
    // the report's criteria; the receipt alone carries neither.
    #[test]
    fn el_encargo_de_firma_conserva_la_ruta_del_reporte_y_sus_criterios() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        lanzar_p1(&c);
        sembrar_pedido(&c, &h);
        pr_abierta(&c, &h);
        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "high", json!([])),
                (LENTE_COMPORTAMIENTO, "ok", "high", json!([])),
            ],
            &GitCli,
        );
        // The receipt carries the presign mark already (no second presign)
        // but no gestion: only the launch entry names it.
        let mut datos = Map::new();
        datos.insert("prefirma".into(), json!({"avisos": []}));
        relay_request::recibo_escritor::actualizar(
            &c.root,
            "P-1",
            &relay_request::recibo_escritor::Cambio {
                datos,
                ..Default::default()
            },
            "test",
        )
        .unwrap();
        std::fs::create_dir_all(c.root.join(".agent-relay")).unwrap();
        std::fs::write(
            c.root.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n[roles.tecnica]\nbuzon = \"PO\"\n",
        )
        .unwrap();
        let gestion = Path::new(&c.gestion);
        std::fs::create_dir_all(gestion.join("epic-x/tickets")).unwrap();
        std::fs::write(gestion.join("epic-x/tickets/T-1.md"), "# T-1\n").unwrap();
        std::fs::create_dir_all(gestion.join("epic-x/reports")).unwrap();
        let reporte = gestion.join("epic-x/reports/T-1.md");
        std::fs::write(
            &reporte,
            "# T-1 · reporte\n\n## Criterios\n\n| punto | qué lo hace | test |\n\
             |---|---|---|\n\
             | C1 | espera_firma (revisores.rs::espera_firma) | la_firma_espera_la_ronda \
             (revisores.rs::la_firma_espera_la_ronda) |\n",
        )
        .unwrap();
        relay_engine_entrega::aviso_pr::avisar_firmas(
            &c.root,
            &entorno(),
            &GitCli,
            1_800_000_000.0,
        );
        let buzon = std::fs::read_to_string(c.root.join("PO.md")).unwrap();
        // The path may be shortened by the one-line budget; its file name
        // and the criteria summary only exist when the entry named the gestion.
        let nombre = reporte.file_name().unwrap().to_str().unwrap();
        assert!(
            buzon.contains("ver reporte") && buzon.contains(nombre),
            "{buzon}"
        );
        assert!(buzon.contains("criterios: 1 criterios"), "{buzon}");
    }

    // PREFIRMA-MARCA-TRAS-DEVOLUCION: the presign finds a notice (deleted
    // assert) AND returns the PR (merge conflict). The receipt keeps no mark,
    // so when the round ends the delayed signature request does not skip the
    // presign and sends no signature encargo for the returned PR.
    #[test]
    fn una_prefirma_devuelta_no_deja_marca_ni_encargo_de_firma() {
        use relay_core::testkit::repo::git;

        let c = caso(Some(CONFIG));
        // The project is a real repo: main and a PR head that conflicts with
        // it and removes an assert in the same commit.
        git::init(&c.project, "a.txt", "uno\n").unwrap();
        git::commit_file(
            &c.project,
            "tests/t.rs",
            "assert_eq!(1, 1);\nassert_eq!(2, 2);\n",
            "tests",
        )
        .unwrap();
        let main = git::run(&c.project, &["rev-parse", "HEAD"]);
        git::branch(&c.project, "pr").unwrap();
        std::fs::write(c.project.join("tests/t.rs"), "assert_eq!(1, 1);\n").unwrap();
        let h = git::commit_file(&c.project, "a.txt", "pr\n", "pr").unwrap();
        git::checkout(&c.project, "main").unwrap();
        git::commit_file(&c.project, "a.txt", "main\n", "main").unwrap();
        // The presign measures the PR against main, as in a real project.
        git::run(
            &c.project,
            &["update-ref", "refs/remotes/origin/main", "main"],
        );

        lanzar_p1(&c);
        sembrar_pedido(&c, &h);
        pr_abierta(&c, &h);

        // registrar-pr's presign, at registration.
        let entry = json!({"id": "P-1", "project": c.project.to_str().unwrap(),
                           "base": main, "pm": "PM-1"});
        let data = relay_engine_base::receipt_base::show(&c.root, "P-1").unwrap();
        let s = crate::prefirma::prefirma_de_pr(&GitCli, &entry, &data).unwrap();
        assert!(!s.avisos.is_empty(), "{s:?}");
        assert!(!s.devoluciones.is_empty(), "{s:?}");
        let r = relay_engine_entrega::prefirma_aplicar::aplicar(
            &c.root,
            &entry,
            &data,
            &GitCli,
            &entorno(),
        )
        .unwrap();
        assert!(r.is_none(), "the returned PR emits no notice");
        let recibo = relay_engine_base::receipt_base::show(&c.root, "P-1").unwrap();
        assert_eq!(
            relay_engine_entrega::prefirma_aplicar::marca_de_recibo(&recibo),
            None,
            "{recibo}"
        );
        assert_eq!(recibo["prefirma"]["devuelta"], h, "{recibo}");

        votar(
            &c,
            &h,
            &[
                (LENTE_INVERSO, "ok", "high", json!([])),
                (LENTE_COMPORTAMIENTO, "ok", "high", json!([])),
            ],
            &GitCli,
        );
        std::fs::create_dir_all(c.root.join(".agent-relay")).unwrap();
        std::fs::write(
            c.root.join(".agent-relay/proyecto.toml"),
            "[roles.po]\nbuzon = \"PO\"\n[roles.tecnica]\nbuzon = \"PO\"\n",
        )
        .unwrap();
        // The round ended: two ticks of the delayed signature request over
        // the returned head. The first must not re-run the presign (that
        // would resend the return) and the second must add no receipt
        // event either: the per-head return record skips this head.
        let devoluciones = |root: &Path| {
            std::fs::read_to_string(root.join("PM-1.md"))
                .unwrap_or_default()
                .matches("[bloqueo] prefirma:")
                .count()
        };
        let eventos = |root: &Path| -> i64 {
            let base = relay_log::connect_if_present(&relay_log::ruta_db(root)).unwrap();
            base.query_row(
                "SELECT COUNT(*) FROM eventos WHERE pedido = 'P-1'",
                [],
                |f| f.get(0),
            )
            .unwrap()
        };
        relay_engine_entrega::aviso_pr::avisar_firmas(
            &c.root,
            &entorno(),
            &GitCli,
            1_800_000_000.0,
        );
        assert_eq!(
            devoluciones(&c.root),
            1,
            "one presign return for the returned head"
        );
        let tras_primera = eventos(&c.root);
        relay_engine_entrega::aviso_pr::avisar_firmas(
            &c.root,
            &entorno(),
            &GitCli,
            1_800_000_000.0,
        );
        assert_eq!(devoluciones(&c.root), 1, "the second tick does not resend");
        assert_eq!(
            eventos(&c.root),
            tras_primera,
            "the second tick writes no new receipt event"
        );
        let po = std::fs::read_to_string(c.root.join("PO.md")).unwrap_or_default();
        assert!(!po.contains("[encargo]"), "{po}");
    }

    // An approved head launches no lens: its pending round is discarded
    // before the launcher tick and no new round is enqueued.
    #[test]
    fn an_approved_head_launches_no_reviewer() {
        let c = caso(Some(CONFIG));
        let h = head('a');
        lanzar_p1(&c);
        sembrar_pedido(&c, &h);
        pr_abierta(&c, &h);
        encolar(&cfg(), &encargo(&c, &h), &GitCli).unwrap();
        assert_eq!(pendientes(&c, &h), 2);
        aprobado(&c, &h);
        // The launcher tick prunes before walking the queue.
        procesar(
            &c.root,
            &|_| Viveza::Muerta,
            &no_detener,
            &entorno(),
            &GitCli,
            1.0,
        );
        assert_eq!(pendientes(&c, &h), 0, "{:?}", cola(&c));
        assert!(lanzar_ronda(&c.root, "P-1", &h, &GitCli)
            .unwrap()
            .is_empty());
    }
}
