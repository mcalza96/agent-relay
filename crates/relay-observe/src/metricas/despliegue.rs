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

const RELEASES_REPO: &str = "mcalza96/agent-relay-releases";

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
    let mut sesiones: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for e in &f.typed_events {
        if e.kind != "Arrancado" {
            continue;
        }
        let (Some(pr), Some(sid)) = (f.pr_de_pedido(&e.request), e.sesion.clone()) else {
            continue;
        };
        if prs.contains(&pr) {
            sesiones.entry(pr).or_default().insert(sid);
        }
    }
    // Every session must belong to the reader's harness (an empty record
    // names the owning store, like the sampler's port): another harness
    // without a reader answers `sin dato` naming it.
    let mut ajenos: BTreeSet<String> = BTreeSet::new();
    for sids in sesiones.values() {
        for sid in sids {
            let harness = f.sesiones_harness.get(sid).map_or("", String::as_str);
            if !harness.is_empty() && harness != lector.harness {
                ajenos.insert(harness.to_string());
            }
        }
    }
    let mut foreign_pm_po: BTreeSet<String> = BTreeSet::new();
    let po_buzon = po_mailbox(&f.gestion);
    let registry = session_registry(&f.gestion, &po_buzon);
    let readable: Vec<SesionRegistro> = registry
        .iter()
        .filter(|e| (e.rol == "pm" || e.rol == "po") && e.harness == lector.harness)
        .cloned()
        .collect();
    for e in &registry {
        if (e.rol == "pm" || e.rol == "po") && e.harness != lector.harness {
            foreign_pm_po.insert(e.harness.clone());
        }
    }
    // PM/PO cost comes from the per-session window totals (never the
    // rows): one total per session of this harness, summed by role. Window
    // models collect alongside for the `sin tarifa` list below, through the
    // bounded model aggregate (never the rows).
    let (start, end) = (v.inicio.utc as f64, v.fin.utc as f64);
    let mut pm = (0i64, 0i64);
    let mut po = (0i64, 0i64);
    let mut n_pm = 0usize;
    let mut n_po = 0usize;
    // Every named, countable model seen in the window: those without a
    // known tariff list by name below; unattributable rows never list.
    let mut vistos: BTreeSet<String> = BTreeSet::new();
    for entrada in &readable {
        let Some((e, c, s)) = lector.puerto.totales_ventana(&entrada.sesion, start, end) else {
            continue;
        };
        match entrada.rol.as_str() {
            "pm" => {
                pm.0 += e + s;
                pm.1 += c;
                n_pm += 1;
            }
            "po" => {
                po.0 += e + s;
                po.1 += c;
                n_po += 1;
            }
            _ => {}
        }
        collect_window_models(&lector, &entrada.sesion, start, end, &mut vistos);
    }
    ajenos.extend(foreign_pm_po);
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
    if n_pm == 0 {
        partes.push("pm/ventana por PR: sin dato (sin muestreo en ventana)".to_string());
    } else {
        partes.push(format!("pm/ventana por PR: {}", prorrateo(pm)));
    }
    if n_po == 0 {
        partes.push("po/ventana por PR: sin dato (sin muestreo en ventana)".to_string());
    } else {
        partes.push(format!("po/ventana por PR: {}", prorrateo(po)));
    }
    // Models seen in the window without a known tariff list by name so
    // their tariff can be added; unattributable rows (no model) never list.
    let sin_tarifa: Vec<String> = vistos
        .iter()
        .filter(|m| !f.tarifas.contains(m.as_str()))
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
        format!("gh release list -R {RELEASES_REPO} (solo lectura) + logs de rollback"),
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

/// Mailbox of the PO role under the config governing `gestion`: the same
/// walk-up `avisos_real::config_de` does (first folder up declaring
/// `.agent-relay` or `.scrum.toml`, never above its git checkout),
/// falling back to the historic `PO` mailbox.
#[must_use]
pub fn po_mailbox(gestion: &Path) -> String {
    let mut dir = gestion.to_path_buf();
    loop {
        let declares = dir.join(".agent-relay").is_dir() || dir.join(".scrum.toml").is_file();
        if declares {
            if let Ok(cfg) = relay_config::proyecto::leer(&dir) {
                return relay_config::rutas::po_de(&cfg);
            }
        }
        if dir.join(".git").exists() || !dir.pop() {
            return relay_config::roles::PO_POR_DEFECTO.to_string();
        }
    }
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

/// Nearest-rank median of `v` (the same rule `p50_p90` applies), or `None`
/// when empty.
fn mediana(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[((0.5 * v.len() as f64).ceil() as usize).saturating_sub(1)])
}

/// Dev-session turns, medida 8 (TURNOS-AGRUPADOS): median turns, initial
/// and final context, and tool calls per turn over the dev sessions
/// launched in the window. Per-session numbers come from the harness store
/// detail the adapter already reads (turns, context, tools), never from the
/// agent.
pub fn m8_turnos(f: &Fuentes, v: &Ventana, lector: Option<&LectorTokens>) -> Medida {
    const FUENTE: &str = "harness store session detail (turnos, contexto, herramientas), sólo lectura + eventos.db (Arrancado)";
    if !f.typed_events_db {
        return Medida::nueva(
            "8. Turnos dev",
            format!("{SIN}: turnos por sesión (sin readable inbox/.relay/eventos.db)"),
            FUENTE,
            "sesiones dev lanzadas en la ventana (n=0)".to_string(),
            v,
        );
    }
    let mut sesiones: BTreeSet<String> = BTreeSet::new();
    for e in &f.typed_events {
        if e.kind != "Arrancado" {
            continue;
        }
        if !v.dentro(e.ts) {
            continue;
        }
        if let Some(sid) = e.sesion.clone().filter(|s| !s.is_empty()) {
            sesiones.insert(sid);
        }
    }
    let denominador = format!("sesiones dev lanzadas en la ventana (n={})", sesiones.len());
    let Some(lector) = lector else {
        return Medida::nueva(
            "8. Turnos dev",
            format!("{SIN}: turnos por sesión (sin lector de turnos del harness)"),
            FUENTE,
            denominador,
            v,
        );
    };
    if sesiones.is_empty() {
        return Medida::nueva(
            "8. Turnos dev",
            format!("{SIN}: turnos por sesión (sin sesiones dev en la ventana)"),
            FUENTE,
            denominador,
            v,
        );
    }
    let mut turnos: Vec<f64> = Vec::new();
    let mut inicial: Vec<f64> = Vec::new();
    let mut fin: Vec<f64> = Vec::new();
    let mut por_turno: Vec<f64> = Vec::new();
    let mut ciegas = 0usize;
    for sid in &sesiones {
        let Some(t) = lector.puerto.turnos(sid) else {
            ciegas += 1;
            continue;
        };
        turnos.push(t.turnos as f64);
        if let Some(c) = t.contexto_inicial {
            inicial.push(c as f64);
        }
        if let Some(c) = t.contexto_final {
            fin.push(c as f64);
        }
        if t.turnos > 0 {
            por_turno.push(t.llamadas as f64 / t.turnos as f64);
        }
    }
    let leidas = sesiones.len() - ciegas;
    if leidas == 0 {
        return Medida::nueva(
            "8. Turnos dev",
            format!("{SIN}: turnos por sesión (sin lectura: {ciegas})"),
            FUENTE,
            denominador,
            v,
        );
    }
    let muestra = |v: Option<f64>| v.map_or("sin dato".to_string(), |m| format!("{m:.1}"));
    Medida::nueva(
        "8. Turnos dev",
        format!(
            "sesiones dev leídas {leidas}/{} · turnos p50 {} · contexto inicial p50 {} · contexto final p50 {} · llamadas por turno p50 {}",
            sesiones.len(),
            muestra(mediana(turnos)),
            muestra(mediana(inicial)),
            muestra(mediana(fin)),
            muestra(mediana(por_turno)),
        ),
        FUENTE,
        denominador,
        v,
    )
}
