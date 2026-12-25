//! Measures 4–6: cost per PR (tokens by role), deployment and owner decisions.

use super::fuentes::Fuentes;
use super::mensajes::{AL_DUENO, DECISION};
use super::{Medida, Ventana, SIN};
use crate::observar::tokens::Puerto;
use crate::pulso::countable_model;
use relay_harness::sesiones::{entry_id, load, truthy, SessionEvent, EVENT_LOG};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Token reader behind the harness adapter (METRICAS-POR-PR): the core only
/// sums and attributes, never names harnesses. `opencode` reads its store
/// read-only; a session of another harness without a reader answers
/// `sin dato` naming it.
pub struct LectorTokens<'a> {
    /// Harness this reader serves (the store it reads).
    pub harness: &'static str,
    /// Port into the harness store.
    pub puerto: &'a dyn Puerto,
}

/// Sums `entrada`+`salida` (and `cache` apart) of the window totals of
/// `sids` straight through the port: one per-session total each, never the
/// rows. Sessions without a single window row count as unread; the caller
/// names them per PR. Window models collect in `modelos` (named ones only)
/// through the bounded model aggregate, so the caller can name those
/// without a tariff without re-reading the rows.
fn sum_session_rows(
    lector: &LectorTokens,
    sids: &BTreeSet<String>,
    start: f64,
    end: f64,
    modelos: &mut BTreeSet<String>,
) -> ((i64, i64), usize) {
    let mut es = 0i64;
    let mut cache = 0i64;
    let mut unread = 0usize;
    for sid in sids {
        match lector.puerto.totales_ventana(sid, start, end) {
            Some((entrada, cache_sesion, salida)) => {
                es += entrada + salida;
                cache += cache_sesion;
            }
            None => unread += 1,
        }
        collect_window_models(lector, sid, start, end, modelos);
    }
    ((es, cache), unread)
}

/// Collects the named window models of one session for the `sin tarifa`
/// list: only countable names land in `modelos` (`<synthetic>` and empty
/// never list; model-less rows never name anything).
fn collect_window_models(
    lector: &LectorTokens,
    sid: &str,
    start: f64,
    end: f64,
    modelos: &mut BTreeSet<String>,
) {
    for modelo in lector.puerto.modelos_ventana(sid, start, end) {
        if !modelo.is_empty() && countable_model(Some(modelo.as_str())) {
            modelos.insert(modelo);
        }
    }
}

/// Window cost of one role (PANEL-EFICIENCIA-PR): `(e+s, cache)` plus the
/// sessions with at least one window row.
#[derive(Debug, Clone, Copy, Default)]
pub struct SumaRol {
    /// Input plus output tokens in the window.
    pub es: i64,
    /// Cache tokens in the window.
    pub cache: i64,
    /// Sessions with at least one window row.
    pub sesiones: usize,
}

/// PM/PO window sums over an explicit registry slice (PANEL-EFICIENCIA-PR):
/// every entry of this harness sums its per-session window total (never the
/// rows), grouped by role; entries of another harness come back as `ajenos`
/// naming it. m4 and the panel PR block share it: one aggregation, never
/// two.
pub fn suma_pm_po(
    registry: &[SesionRegistro],
    lector: &LectorTokens,
    inicio_s: f64,
    fin_s: f64,
) -> (SumaRol, SumaRol, BTreeSet<String>) {
    let mut ajenos: BTreeSet<String> = BTreeSet::new();
    let mut pm = SumaRol::default();
    let mut po = SumaRol::default();
    for entrada in registry {
        if entrada.rol != "pm" && entrada.rol != "po" {
            continue;
        }
        if entrada.harness != lector.harness {
            ajenos.insert(entrada.harness.clone());
            continue;
        }
        let Some((e, c, s)) = lector
            .puerto
            .totales_ventana(&entrada.sesion, inicio_s, fin_s)
        else {
            continue;
        };
        let suma = if entrada.rol == "pm" {
            &mut pm
        } else {
            &mut po
        };
        suma.es += e + s;
        suma.cache += c;
        suma.sesiones += 1;
    }
    (pm, po, ajenos)
}

/// 4. Cost per merged PR by role (METRICAS-POR-PR): every role sums the same
///    store message rows the panel reads, through the port, inside the
///    window. Dev sessions of the PR's pedidos add input+output (cache
///    apart); PM and PO sessions add theirs, prorated per PR. Sessions of
///    a harness without a reader answer `sin dato` naming it.
pub fn m4_costo(f: &Fuentes, v: &Ventana, lector: Option<LectorTokens>) -> Medida {
    let mut prs: BTreeSet<i64> = BTreeSet::new();
    for m in &f.merges {
        if v.dentro(m.ts) {
            prs.insert(m.pr);
        }
    }
    let fuente = "harness store message rows (dev/pm/po sessions in the window) + eventos.db (sesiones, Arrancado, PrAbierta)";
    if prs.is_empty() {
        return Medida::nueva(
            "4. Costo por PR",
            format!("{SIN}: tokens por PR (sin merges en la ventana)"),
            fuente,
            "merges de la ventana (n=0)".to_string(),
            v,
        );
    }
    let Some(lector) = lector else {
        return Medida::nueva(
            "4. Costo por PR",
            format!("{SIN}: tokens por PR (sin lector de tokens del harness)"),
            fuente,
            format!("merges de la ventana (n={})", prs.len()),
            v,
        );
    };
    // Dev sessions per PR (same attribution as measure 2).
    let sesiones = f.sesiones_dev_por_pr(&prs);
    // Every dev session must belong to the reader's harness (an empty
    // record names the owning store, like the sampler's port): another
    // harness without a reader answers `sin dato` naming it. A foreign
    // PM/PO harness never voids the readable dev cost: its own tramo
    // below answers `sin dato` naming it.
    let mut ajenos: BTreeSet<String> = BTreeSet::new();
    for sids in sesiones.values() {
        for sid in sids {
            let harness = f.sesiones_harness.get(sid).map_or("", String::as_str);
            if !harness.is_empty() && harness != lector.harness {
                ajenos.insert(harness.to_string());
            }
        }
    }
    let po_buzon = po_mailbox(&f.gestion);
    let registry = session_registry(&f.gestion, &po_buzon);
    // PM/PO cost comes from the per-session window totals (never the
    // rows): one total per session of this harness, summed by role. Window
    // models collect alongside for the `sin tarifa` list below, through the
    // bounded model aggregate (never the rows).
    let (start, end) = (v.inicio.utc as f64, v.fin.utc as f64);
    let (pm_suma, po_suma, _foreign_pm_po) = suma_pm_po(&registry, &lector, start, end);
    // Foreign PM/PO harnesses by role (`suma_pm_po` merges them): each
    // role's own tramo names its unread harness instead of blanking
    // the whole measure.
    let mut pm_ajenos: BTreeSet<String> = BTreeSet::new();
    let mut po_ajenos: BTreeSet<String> = BTreeSet::new();
    for entrada in &registry {
        if entrada.harness == lector.harness {
            continue;
        }
        match entrada.rol.as_str() {
            "pm" => {
                pm_ajenos.insert(entrada.harness.clone());
            }
            "po" => {
                po_ajenos.insert(entrada.harness.clone());
            }
            _ => {}
        }
    }
    let (pm, po) = ((pm_suma.es, pm_suma.cache), (po_suma.es, po_suma.cache));
    let (n_pm, n_po) = (pm_suma.sesiones, po_suma.sesiones);
    // Every named, countable model seen in the window: those without a
    // known tariff list by name below; unattributable rows never list.
    let mut vistos: BTreeSet<String> = BTreeSet::new();
    for entrada in &registry {
        if (entrada.rol == "pm" || entrada.rol == "po") && entrada.harness == lector.harness {
            collect_window_models(&lector, &entrada.sesion, start, end, &mut vistos);
        }
    }
    if !ajenos.is_empty() {
        let lista: Vec<&String> = ajenos.iter().collect();
        return Medida::nueva(
            "4. Costo por PR",
            format!(
                "{SIN}: tokens por PR (harness sin lectura: {})",
                lista
                    .iter()
                    .map(|h| h.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            fuente,
            format!("merges de la ventana (n={})", prs.len()),
            v,
        );
    }
    let n = prs.len() as f64;
    let mut partes: Vec<String> = Vec::new();
    let mut leidas = 0usize;
    let mut total_sesiones = 0usize;
    for pr in &prs {
        let sids = sesiones.get(pr).cloned().unwrap_or_default();
        total_sesiones += sids.len();
        if sids.is_empty() {
            partes.push(format!("{pr} sin sesiones"));
            continue;
        }
        let ((es, cache), sin) = sum_session_rows(&lector, &sids, start, end, &mut vistos);
        leidas += sids.len() - sin;
        if sin == sids.len() {
            partes.push(format!("{pr} sin lectura ({sin})"));
        } else if sin > 0 {
            partes.push(format!("{pr} e+s={es} cache={cache} (sin lectura: {sin})"));
        } else {
            partes.push(format!("{pr} e+s={es} cache={cache}"));
        }
    }
    let prorrateo = |total: (i64, i64)| {
        format!(
            "e+s={:.1} cache={:.1}",
            total.0 as f64 / n,
            total.1 as f64 / n
        )
    };
    // Each role keeps its own tramo: a foreign harness answers
    // `sin dato` naming it there, never blanking the dev cost above;
    // a readable part of the same role still prorates.
    let tramo_rol =
        |rol: &str, total: (i64, i64), leidas_rol: usize, ajenos_rol: &BTreeSet<String>| {
            let nombres = ajenos_rol
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if ajenos_rol.is_empty() {
                if leidas_rol == 0 {
                    format!("{rol}/ventana por PR: sin dato (sin muestreo en ventana)")
                } else {
                    format!("{rol}/ventana por PR: {}", prorrateo(total))
                }
            } else if leidas_rol == 0 {
                format!("{rol}/ventana por PR: sin dato (harness sin lectura: {nombres})")
            } else {
                format!(
                    "{rol}/ventana por PR: {} (sin dato: {nombres})",
                    prorrateo(total)
                )
            }
        };
    partes.push(tramo_rol("pm", pm, n_pm, &pm_ajenos));
    partes.push(tramo_rol("po", po, n_po, &po_ajenos));
    // Models seen in the window without a known tariff list by name so
    // their tariff can be added; unattributable rows (no model) never list.
    let sin_tarifa: Vec<String> = vistos
        .iter()
        .filter(|m| !super::fuentes::tarifa_conocida(&f.tarifas, m.as_str()))
        .cloned()
        .collect();
    if !sin_tarifa.is_empty() {
        partes.push(format!("sin tarifa: {}", sin_tarifa.join(", ")));
    }
    Medida::nueva(
        "4. Costo por PR",
        format!("dev por PR (e+s · cache): {}", partes.join(" · ")),
        fuente,
        format!(
            "merges de la ventana (n={}); sesiones dev leídas {leidas}/{total_sesiones}; filas pm/po en ventana (pm={n_pm}, po={n_po})",
            prs.len()
        ),
        v,
    )
}

/// 5a internal and 5b external deployment.
pub fn m5_despliegue(f: &Fuentes, v: &Ventana, skill_root: Option<&Path>) -> Vec<Medida> {
    let dentro: Vec<_> = f
        .merges
        .iter()
        .filter(|m| v.dentro(m.ts))
        .filter_map(|m| m.ts)
        .collect();
    let mut por_dia: BTreeMap<String, usize> = BTreeMap::new();
    for t in &dentro {
        *por_dia.entry(t.fecha()).or_insert(0) += 1;
    }
    let cal = v.calendario();
    let head12 = f
        .head
        .as_deref()
        .filter(|h| !h.is_empty())
        .map(|h| h.chars().take(12).collect::<String>());
    let skill = match (skill_root, &head12) {
        (Some(r), Some(h)) if r.join(h).exists() => format!("sí ({h})"),
        _ => format!("{SIN}: marca de SKILL-SIGUE-MAIN en el head de main"),
    };
    let dias: Vec<String> = por_dia.iter().map(|(d, n)| format!("{d}={n}")).collect();
    let interno = Medida::nueva(
        "5a. Despliegue interno (main)",
        format!(
            "{:.1}/día merges (n={}; por día {}) · skill local en head: {skill}",
            dentro.len() as f64 / cal as f64,
            dentro.len(),
            if dias.is_empty() {
                "0".into()
            } else {
                dias.join(", ")
            }
        ),
        "git log --merges repo + ~/.agent-relay/skill/<head12>",
        format!("fechas calendario que toca la ventana (n={cal})"),
        v,
    );
    let mut valor = match &f.releases {
        None => format!("{SIN}: releases externas (gh release list sin respuesta)"),
        Some(r) if r.is_empty() => "0 releases: sin despliegue externo".to_string(),
        Some(r) => {
            let rec: Vec<String> = r
                .iter()
                .filter(|x| v.dentro(x.get("publishedAt").and_then(super::fecha::Ts::de_valor)))
                .map(|x| super::fuentes::texto_de(x.get("tagName")))
                .collect();
            format!(
                "{} releases en la ventana · lead time commit→release {}",
                rec.len(),
                if rec.is_empty() {
                    format!("{SIN}: fecha de commit del tag")
                } else {
                    rec.join(", ")
                }
            )
        }
    };
    if f.rollback > 0 {
        valor += &format!(" · rollback: {} registro(s)", f.rollback);
    } else {
        valor += &format!(" · rollback: {SIN}: registro de relay update --rollback");
    }
    let externo = Medida::nueva(
        "5b. Despliegue a usuarios externos",
        valor,
        format!(
            "gh release list -R {} (solo lectura) + logs de rollback",
            f.releases_repo
        ),
        format!(
            "releases publicadas en la ventana (n={} de {})",
            f.releases.as_ref().map_or(0, Vec::len),
            if f.releases.is_none() {
                "sin dato"
            } else {
                "gh"
            }
        ),
        v,
    );
    vec![interno, externo]
}

/// 6. Owner decisions per calendar day.
pub fn m6_decisiones(f: &Fuentes, v: &Ventana) -> Medida {
    let mut por_dia: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    for m in f.mensajes.iter().filter(|m| v.dentro(Some(m.ts))) {
        let c = &mut por_dia.entry(m.ts.fecha()).or_default()[usize::from(m.clase == DECISION)];
        *c += 1;
    }
    let total = |i: usize| por_dia.values().map(|c| c[i]).sum::<usize>() as f64;
    let cal = v.calendario();
    let dias = if cal > 0 {
        cal
    } else {
        por_dia.len().max(1) as i64
    };
    let detalle: Vec<String> = por_dia
        .iter()
        .map(|(d, c)| format!("{d}:{{'{AL_DUENO}': {}, '{DECISION}': {}}}", c[0], c[1]))
        .collect();
    let valor = format!(
        "a dueño {:.2}/día · decisión dueño {:.2}/día · por día {}",
        total(0) / dias as f64,
        total(1) / dias as f64,
        if detalle.is_empty() {
            format!("{SIN}: mensajes con fecha en la ventana")
        } else {
            detalle.join(", ")
        }
    );
    Medida::nueva(
        "6. Decisiones del dueño",
        valor,
        "inbox/*.md + avisos de estado en eventos.db (fecha del mensaje, no mtime; un aviso difundido cuenta una vez)",
        format!("fechas calendario de la ventana (n={cal}; con mensajes {})", por_dia.len()),
        v,
    )
}

/// One registered session to read (TOKENS-FUENTE-UNICA): the caller builds
/// this from the session registry (live bindings, rotated sessions and the
/// event-store table), so mailbox and role need no second source.
#[derive(Debug, Clone)]
pub struct SesionRegistro {
    /// Session id in its harness store.
    pub sesion: String,
    /// `dev`, `pm` or `po` (lowercase, like the old sampler rows).
    pub rol: String,
    /// Mailbox owning the session (`None` for dev launches).
    pub buzon: Option<String>,
    /// Harness owning the store (`opencode` or `claude`).
    pub harness: String,
}

/// Mailbox of the PO role under the config governing `gestion`, through the
/// single resolver of `relay-config` (walk-up, management declaration first,
/// historic `PO` only when nothing is declared).
#[must_use]
pub fn po_mailbox(gestion: &Path) -> String {
    relay_config::po_de_en(gestion)
}

/// Every session to read token rows for: live mailbox bindings first, then
/// the sessions a rotation left behind (same mailbox, old id, still
/// history), then the event-store table (dev launches and the legacy
/// backfill). Deduped by `(session, role)`: one registry row owns each
/// message, so no twin can appear downstream.
#[must_use]
pub fn session_registry(gestion: &Path, po: &str) -> Vec<SesionRegistro> {
    let inbox = gestion.join("inbox");
    let mut out: Vec<SesionRegistro> = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut push = |sesion: &str, rol: &str, buzon: Option<&str>, harness: &str| {
        if !sesion.is_empty() && seen.insert((sesion.to_string(), rol.to_string())) {
            out.push(SesionRegistro {
                sesion: sesion.to_string(),
                rol: rol.to_string(),
                buzon: buzon.map(str::to_string),
                harness: if harness.is_empty() {
                    "opencode".to_string()
                } else {
                    harness.to_string()
                },
            });
        }
    };
    if let Ok(records) = load(&inbox) {
        let mut mailboxes: Vec<&String> = records.keys().collect();
        mailboxes.sort();
        for buzon in mailboxes {
            let entry = &records[buzon];
            if truthy(entry.get("creating")) {
                continue;
            }
            let (Some(sid), rol) = (entry_id(entry), if buzon == po { "po" } else { "pm" }) else {
                continue;
            };
            push(
                sid,
                rol,
                Some(buzon),
                entry.get("harness").and_then(Value::as_str).unwrap_or(""),
            );
        }
    }
    if let Ok(text) = std::fs::read_to_string(inbox.join(EVENT_LOG)) {
        for line in text.lines() {
            let Ok(ev) = serde_json::from_str::<SessionEvent>(line) else {
                continue;
            };
            if let SessionEvent::Rotated {
                buzon,
                previous,
                harness,
                ..
            } = ev
            {
                push(
                    &previous,
                    if buzon == po { "po" } else { "pm" },
                    Some(&buzon),
                    &harness,
                );
            }
        }
    }
    if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) {
        for row in relay_log::consultas::sesiones_todas(Some(&base), gestion) {
            let (Some(sid), Some(rol)) = (
                row.get("sesion").and_then(Value::as_str),
                row.get("rol").and_then(Value::as_str),
            ) else {
                continue;
            };
            push(
                sid,
                rol,
                row.get("buzon").and_then(Value::as_str),
                row.get("harness").and_then(Value::as_str).unwrap_or(""),
            );
        }
    }
    out.sort_by(|a, b| {
        (a.buzon.clone().unwrap_or_default(), &a.rol, &a.sesion).cmp(&(
            b.buzon.clone().unwrap_or_default(),
            &b.rol,
            &b.sesion,
        ))
    });
    out
}
