//! Measures 4–6: cost per PR (tokens by role), deployment and owner decisions.

use super::fuentes::Fuentes;
use super::mensajes::{AL_DUENO, DECISION};
use super::{Medida, Ventana, SIN};
use crate::observar::tokens::Puerto;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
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

/// Sums `entrada`+`salida` (and `cache` apart) of `sesiones` through the
/// reader, splitting readable totals from the sessions without data.
fn sumar_sesiones(lector: &LectorTokens, sesiones: &BTreeSet<String>) -> ((i64, i64), usize) {
    let mut es = 0i64;
    let mut cache = 0i64;
    let mut sin_lectura = 0usize;
    for sid in sesiones {
        match lector.puerto.totales(sid) {
            Some(t) => {
                es += t.entrada + t.salida;
                cache += t.cache;
            }
            None => sin_lectura += 1,
        }
    }
    ((es, cache), sin_lectura)
}

/// 4. Cost per merged PR by role (METRICAS-POR-PR): dev tokens from the
///    harness store sessions of the PR's pedidos (input+output, cache apart);
///    PM and PO tokens from the sampler deltas in the window, prorated per PR.
///    Sessions of a harness without a reader answer `sin dato` naming it.
pub fn m4_costo(f: &Fuentes, v: &Ventana, lector: Option<LectorTokens>) -> Medida {
    let mut prs: BTreeSet<i64> = BTreeSet::new();
    for m in &f.merges {
        if v.dentro(m.ts) {
            prs.insert(m.pr);
        }
    }
    let fuente = "harness store en solo lectura (sesiones dev) + .sesiones/tokens.jsonl (muestreo pm/po) + eventos.db (sesiones, Arrancado, PrAbierta)";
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
    let mut muestras_ajenas: BTreeSet<String> = BTreeSet::new();
    let mut pm = (0i64, 0i64);
    let mut po = (0i64, 0i64);
    let mut n_pm = 0usize;
    let mut n_po = 0usize;
    for m in &f.muestras {
        if !v.dentro(m.ts) {
            continue;
        }
        if !m.harness.is_empty() && m.harness != lector.harness {
            muestras_ajenas.insert(m.harness.clone());
            continue;
        }
        match m.rol.as_str() {
            "pm" => {
                pm.0 += m.entrada + m.salida;
                pm.1 += m.cache;
                n_pm += 1;
            }
            "po" => {
                po.0 += m.entrada + m.salida;
                po.1 += m.cache;
                n_po += 1;
            }
            _ => {}
        }
    }
    ajenos.extend(muestras_ajenas);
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
        let ((es, cache), sin) = sumar_sesiones(&lector, &sids);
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
    Medida::nueva(
        "4. Costo por PR",
        format!("dev por PR (e+s · cache): {}", partes.join(" · ")),
        fuente,
        format!(
            "merges de la ventana (n={}); sesiones dev leídas {leidas}/{total_sesiones}; muestras pm/po en ventana (pm={n_pm}, po={n_po})",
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

/// Incremental cache of joined token rows behind one [`LectorTokens`]
/// (TOKENS-FUENTE-UNICA): every panel window filters the same rows by time.
///
/// Each refresh reads only what is new — the opencode port by timestamp
/// cursor, the claude port by file offset behind its own cache — and the
/// rows already read stay cached, keyed by `(harness, session, row id)`,
/// so a boundary re-read never double counts. Summing stays with the
/// caller: this cache only reads and joins, never estimates.
#[derive(Debug, Default)]
pub struct CacheTokens {
    /// `(harness, session)` to newest message time already read.
    cursores: HashMap<(String, String), f64>,
    /// `(harness, session, row id)` to `[ts, row]` payload pairs.
    filas: HashMap<(String, String, String), (f64, Value)>,
}

impl CacheTokens {
    /// Empty cache: the first refresh reads every registered session whole.
    #[must_use]
    pub fn nuevo() -> Self {
        Self::default()
    }

    /// Refreshes through `lector` over its registry entries and answers
    /// every cached row as `[ts, row]` payload pairs, oldest first. `row`
    /// carries `sesion`, `rol`, `buzon` (null for devs), `harness`,
    /// `modelo` (null when the store names none) and the flat
    /// `entrada`/`cache`/`salida` trio.
    pub fn refrescar(&mut self, lector: &LectorTokens, registro: &[SesionRegistro]) -> Vec<Value> {
        for entrada in registro {
            let clave = (lector.harness.to_string(), entrada.sesion.clone());
            let desde = self.cursores.get(&clave).copied();
            let mut max = desde.unwrap_or(f64::NEG_INFINITY);
            for m in lector.puerto.mensajes(&entrada.sesion, desde) {
                max = max.max(m.ts);
                let fila = json!({
                    "sesion": m.sesion,
                    "rol": entrada.rol,
                    "buzon": entrada.buzon.clone().map_or(Value::Null, Value::from),
                    "harness": lector.harness,
                    "modelo": m.modelo.map_or(Value::Null, Value::from),
                    "entrada": m.entrada, "cache": m.cache, "salida": m.salida,
                });
                self.filas
                    .insert((clave.0.clone(), clave.1.clone(), m.id), (m.ts, fila));
            }
            if max.is_finite() {
                self.cursores.insert(clave, max);
            }
        }
        let mut pares: Vec<(f64, Value)> =
            self.filas.values().map(|(t, f)| (*t, f.clone())).collect();
        pares.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        pares.into_iter().map(|(t, f)| json!([t, f])).collect()
    }

    /// Oldest cached row time, or `None` without rows (coverage floor).
    #[must_use]
    pub fn desde_min(&self) -> Option<f64> {
        self.filas.values().map(|(t, _)| *t).reduce(f64::min)
    }
}
