//! Per-PR efficiency rows for the panel block (PANEL-EFICIENCIA-PR).
//!
//! Same inputs as measures 2 and 4, never a second calculation: dev sessions
//! come from [`Fuentes::sesiones_dev_por_pr`], returns from
//! [`medidas::devoluciones_por_pr`][super::medidas], PM/PO window sums from
//! [`suma_pm_po`][super::despliegue::suma_pm_po], every token total through
//! the [`LectorTokens`][super::despliegue::LectorTokens] port over the single
//! source, and USD through the project tariffs like the token section does.
//! What differs from the headlines is only the scope: m2/m4 aggregate a
//! window, this module keeps one row per PR (dev counts the PR life between
//! launch and merge, PM/PO prorate the block span the same way m4 prorates
//! its window, returns count every return ever attributed to the PR).

use super::despliegue::{suma_pm_po, LectorTokens, SesionRegistro};
use super::fuentes::Fuentes;
use super::medidas::devoluciones_por_pr;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// One PR the block shows: merged ones carry their merge instant, open ones
/// their launch instant. The bridge gathers these from git and the receipts;
/// token and return numbers always come from [`Fuentes`] and the port.
#[derive(Debug, Clone)]
pub struct EntradaPr {
    /// Pull request number.
    pub pr: i64,
    /// Owning ticket, when the branch or receipt names one.
    pub ticket: Option<String>,
    /// Open (no merge yet) instead of merged.
    pub abierta: bool,
    /// Merge instant (epoch seconds) of a merged PR.
    pub merge_s: Option<f64>,
    /// Launch instant (epoch seconds), when known.
    pub lanzamiento_s: Option<f64>,
    /// Net added lines of the merge diff, when git answered.
    pub lineas_netas: Option<i64>,
}

/// One role column: tokens and USD, or the honest reason instead of a zero.
#[derive(Debug, Clone, Default)]
pub struct DatoRol {
    /// Input plus output tokens (`None` without data, never zero).
    pub tokens: Option<f64>,
    /// Cache tokens beside the total.
    pub cache: Option<f64>,
    /// USD at the model tariffs (`None` without tariff or data).
    pub usd: Option<f64>,
    /// Why the numbers miss (`None` when they stand).
    pub razon: Option<String>,
}

impl DatoRol {
    fn json(&self) -> Value {
        json!({
            "tokens": self.tokens,
            "cache": self.cache,
            "usd": self.usd,
            "razon": self.razon.clone().map_or(Value::Null, Value::from),
        })
    }
}

/// One PR efficiency row.
#[derive(Debug, Clone)]
pub struct FilaPr {
    /// Pull request number.
    pub pr: i64,
    /// Owning ticket, when known.
    pub ticket: Option<String>,
    /// `mergeada` or `abierta`.
    pub estado: &'static str,
    /// Dev, PM and PO role columns.
    pub dev: DatoRol,
    /// Dev, PM and PO role columns.
    pub pm: DatoRol,
    /// Dev, PM and PO role columns.
    pub po: DatoRol,
    /// Known-role USD sum (`None` when no role prices).
    pub usd_total: Option<f64>,
    /// Dev sessions attributed to the PR.
    pub sesiones_dev: usize,
    /// Of those, sessions without a single window row.
    pub sesiones_sin_lectura: usize,
    /// Returns by closed cause, ever attributed to the PR.
    pub devoluciones: BTreeMap<String, usize>,
    /// Net added lines of the merge diff, when git answered.
    pub lineas_netas: Option<i64>,
    /// Launch-to-merge hours, when both stamps exist.
    pub lanzamiento_merge_h: Option<f64>,
}

impl FilaPr {
    fn json(&self) -> Value {
        json!({
            "pr": self.pr,
            "ticket": self.ticket.clone().map_or(Value::Null, Value::from),
            "estado": self.estado,
            "dev": self.dev.json(),
            "pm": self.pm.json(),
            "po": self.po.json(),
            "usd_total": self.usd_total,
            "sesiones_dev": self.sesiones_dev,
            "sesiones_sin_lectura": self.sesiones_sin_lectura,
            "devoluciones": self.devoluciones,
            "lineas_netas": self.lineas_netas,
            "lanzamiento_merge_h": self.lanzamiento_merge_h,
        })
    }
}

/// Nearest-rank percentile, the same rule `p50_p90` applies.
fn percentil(mut valores: Vec<f64>, q: f64) -> Option<f64> {
    if valores.is_empty() {
        return None;
    }
    valores.sort_by(f64::total_cmp);
    let idx = ((q * valores.len() as f64).ceil() as usize).saturating_sub(1);
    Some(valores[idx])
}

/// Median of the known values, ignoring the missing ones.
fn mediana(valores: &[Option<f64>]) -> Option<f64> {
    percentil(valores.iter().filter_map(|v| *v).collect::<Vec<_>>(), 0.5)
}

/// Median row over the merged PRs only: open ones never move it.
fn mediana_json(filas: &[FilaPr]) -> Value {
    let mergeadas: Vec<&FilaPr> = filas.iter().filter(|f| f.estado == "mergeada").collect();
    let num: Vec<Option<f64>> = mergeadas.iter().map(|f| f.dev.tokens).collect();
    let pm: Vec<Option<f64>> = mergeadas.iter().map(|f| f.pm.tokens).collect();
    let po: Vec<Option<f64>> = mergeadas.iter().map(|f| f.po.tokens).collect();
    let usd: Vec<Option<f64>> = mergeadas.iter().map(|f| f.usd_total).collect();
    let ses: Vec<Option<f64>> = mergeadas
        .iter()
        .map(|f| Some(f.sesiones_dev as f64))
        .collect();
    let dev: Vec<Option<f64>> = mergeadas
        .iter()
        .map(|f| Some(f.devoluciones.values().sum::<usize>() as f64))
        .collect();
    let lin: Vec<Option<f64>> = mergeadas
        .iter()
        .map(|f| f.lineas_netas.map(|v| v as f64))
        .collect();
    let hor: Vec<Option<f64>> = mergeadas.iter().map(|f| f.lanzamiento_merge_h).collect();
    let entera = |v: Option<f64>| v.map(|x| x.round() as i64);
    json!({
        "n": mergeadas.len(),
        "dev_tokens": mediana(&num),
        "pm_tokens": mediana(&pm),
        "po_tokens": mediana(&po),
        "usd_total": mediana(&usd),
        "sesiones_dev": entera(mediana(&ses)),
        "devoluciones": entera(mediana(&dev)),
        "lineas_netas": mediana(&lin),
        "lanzamiento_merge_h": mediana(&hor),
    })
}

/// One session's window trio with the model that produced it (`None` when
/// the store named none).
type GrupoModelo = (Option<String>, (i64, i64, i64));

/// USD of a per-model trio at the project tariffs; `(known, sin_tarifa)`:
/// models without a tariff add their tokens to `sin_tarifa` instead of
/// pricing them. `None` without a single priced model.
fn usd_por_modelo(grupos: &[GrupoModelo], precios: &Value) -> (Option<f64>, i64) {
    let mut usd = 0.0;
    let mut precio_alguno = false;
    let mut sin_tarifa = 0i64;
    for (modelo, (e, c, s)) in grupos {
        let tarifa = modelo
            .as_deref()
            .and_then(|m| crate::pulso::tarifa(precios, Some(m)));
        match tarifa {
            Some(t) => {
                usd += (*e as f64 * t[0] + *c as f64 * t[1] + *s as f64 * t[2]) / 1_000_000.0;
                precio_alguno = true;
            }
            None => sin_tarifa += e + c + s,
        }
    }
    (precio_alguno.then_some(usd), sin_tarifa)
}

/// Dev window of one PR: launch to merge, or the 90 days before the merge
/// (or now, for an open PR without a launch) when the launch is unknown.
fn ventana_pr(entrada: &EntradaPr, ahora_s: f64) -> (f64, f64) {
    let fin = entrada.merge_s.unwrap_or(ahora_s);
    let inicio = entrada.lanzamiento_s.unwrap_or(fin - 90.0 * 86_400.0);
    (inicio, fin)
}

/// Builds every row of the block. `pm_po` is the same registry slice m4
/// reads (PM/PO entries of every harness); the block span covers the oldest
/// PR life to now and PM/PO prorate over the merged PRs shown, exactly like
/// m4 prorates its window.
pub fn calcular(
    entradas: &[EntradaPr],
    f: &Fuentes,
    lector: Option<LectorTokens>,
    precios: &Value,
    pm_po: &[SesionRegistro],
    ahora_s: f64,
) -> Value {
    let prs: BTreeSet<i64> = entradas.iter().map(|e| e.pr).collect();
    let sesiones = f.sesiones_dev_por_pr(&prs);
    let devoluciones = devoluciones_por_pr(f, &prs);
    // Block span for the PM/PO proration: the oldest PR life to now.
    let inicio_bloque = entradas
        .iter()
        .map(|e| ventana_pr(e, ahora_s).0)
        .reduce(f64::min)
        .unwrap_or(ahora_s);
    let (pm_suma, po_suma, ajenos_pm_po) = match &lector {
        Some(l) => {
            let (pm, po, ajenos) = suma_pm_po(pm_po, l, inicio_bloque, ahora_s);
            (Some(pm), Some(po), ajenos)
        }
        None => (None, None, BTreeSet::new()),
    };
    let n_mergeadas = entradas.iter().filter(|e| !e.abierta).count().max(1) as f64;
    let mut filas: Vec<FilaPr> = Vec::new();
    for entrada in entradas {
        let (inicio, fin) = ventana_pr(entrada, ahora_s);
        let sids: BTreeSet<String> = sesiones.get(&entrada.pr).cloned().unwrap_or_default();
        let mut dev = DatoRol::default();
        let mut sin_lectura = 0usize;
        let mut ajenos: BTreeSet<String> = BTreeSet::new();
        let mut grupos_dev: Vec<GrupoModelo> = Vec::new();
        match &lector {
            None => dev.razon = Some("sin dato: sin lector de tokens del harness".to_string()),
            Some(l) => {
                if sids.is_empty() {
                    dev.razon = Some("sin dato: sin sesiones dev".to_string());
                } else {
                    for sid in &sids {
                        let harness = f.sesiones_harness.get(sid).map_or("", String::as_str);
                        if !harness.is_empty() && harness != l.harness {
                            ajenos.insert(harness.to_string());
                            continue;
                        }
                        let grupos = l.puerto.ventana_por_modelo(sid, inicio, fin);
                        if grupos.is_empty() {
                            sin_lectura += 1;
                        }
                        grupos_dev.extend(grupos);
                    }
                    if !ajenos.is_empty() {
                        let lista: Vec<&str> =
                            ajenos.iter().map(String::as_str).collect::<Vec<_>>();
                        dev.razon = Some(format!(
                            "sin dato: harness sin lectura: {}",
                            lista.join(", ")
                        ));
                    } else if grupos_dev.is_empty() {
                        dev.razon = Some(format!(
                            "ciego: {} {} sin lectura en ventana",
                            sin_lectura,
                            if sin_lectura == 1 {
                                "sesión"
                            } else {
                                "sesiones"
                            }
                        ));
                    } else {
                        let es: i64 = grupos_dev.iter().map(|(_, (i, _, s))| i + s).sum();
                        let cache_total: i64 = grupos_dev.iter().map(|(_, (_, c, _))| c).sum();
                        dev.tokens = Some(es as f64);
                        dev.cache = Some(cache_total as f64);
                        let (usd, sin_tarifa) = usd_por_modelo(&grupos_dev, precios);
                        dev.usd = usd;
                        if usd.is_none() {
                            dev.razon = Some("sin tarifa: modelos sin precio".to_string());
                        } else if sin_lectura > 0 || sin_tarifa > 0 {
                            dev.razon = Some(format!(
                                "parcial: {sin_lectura} sin lectura, {sin_tarifa} tokens sin tarifa"
                            ));
                        }
                    }
                }
            }
        }
        // PM/PO prorate the block-span sums over the merged PRs shown.
        let mut pm = DatoRol::default();
        let mut po = DatoRol::default();
        match (&lector, &pm_suma, &po_suma) {
            (None, _, _) => {
                pm.razon = Some("sin dato: sin lector de tokens del harness".to_string());
                po.razon = Some("sin dato: sin lector de tokens del harness".to_string());
            }
            (Some(_), Some(pm_s), Some(po_s)) if ajenos_pm_po.is_empty() => {
                // Priced per model below; the shared sums pin the tokens.
                pm.tokens = Some(pm_s.es as f64 / n_mergeadas);
                pm.cache = Some(pm_s.cache as f64 / n_mergeadas);
                po.tokens = Some(po_s.es as f64 / n_mergeadas);
                po.cache = Some(po_s.cache as f64 / n_mergeadas);
                if pm_s.sesiones == 0 {
                    pm.tokens = None;
                    pm.cache = None;
                    pm.razon = Some("sin dato: sin filas pm en ventana".to_string());
                }
                if po_s.sesiones == 0 {
                    po.tokens = None;
                    po.cache = None;
                    po.razon = Some("sin dato: sin filas po en ventana".to_string());
                }
            }
            _ => {
                let lista: Vec<&str> = ajenos_pm_po.iter().map(String::as_str).collect::<Vec<_>>();
                pm.razon = Some(format!(
                    "sin dato: harness sin lectura: {}",
                    lista.join(", ")
                ));
                po.razon = Some(format!(
                    "sin dato: harness sin lectura: {}",
                    lista.join(", ")
                ));
            }
        }
        // USD prices the same window rows per model (the panel port answers
        // from the store, the same source as the sums above).
        if let Some(l) = &lector {
            if ajenos_pm_po.is_empty() {
                for (rol, nombre) in [(&mut pm, "pm"), (&mut po, "po")] {
                    if rol.tokens.is_none() {
                        continue;
                    }
                    let mut grupos: Vec<GrupoModelo> = Vec::new();
                    for entrada_reg in pm_po.iter().filter(|e| e.rol == nombre) {
                        if entrada_reg.harness != l.harness {
                            continue;
                        }
                        grupos.extend(l.puerto.ventana_por_modelo(
                            &entrada_reg.sesion,
                            inicio_bloque,
                            ahora_s,
                        ));
                    }
                    let (usd, sin_tarifa) = usd_por_modelo(&grupos, precios);
                    // Prorated like the tokens above.
                    rol.usd = usd.map(|u| u / n_mergeadas);
                    if rol.usd.is_none() && rol.tokens.is_some() {
                        rol.razon = Some("sin tarifa: modelos sin precio".to_string());
                    } else if sin_tarifa > 0 {
                        let previo = rol.razon.take();
                        let extra = format!(
                            "parcial: {} tokens sin tarifa",
                            (sin_tarifa as f64 / n_mergeadas).round() as i64
                        );
                        rol.razon = Some(match previo {
                            Some(p) => format!("{p}; {extra}"),
                            None => extra,
                        });
                    }
                }
            }
        }
        let usd_total = [dev.usd, pm.usd, po.usd]
            .into_iter()
            .flatten()
            .reduce(|a, b| a + b);
        let devoluciones_pr: BTreeMap<String, usize> = devoluciones
            .get(&entrada.pr)
            .map(|eventos| {
                let mut causas: BTreeMap<String, usize> = BTreeMap::new();
                for (causa, _) in eventos {
                    *causas.entry(causa.clone()).or_insert(0) += 1;
                }
                causas
            })
            .unwrap_or_default();
        let lanzamiento_merge_h = match (entrada.lanzamiento_s, entrada.merge_s) {
            (Some(ini), Some(fin)) if fin >= ini => Some((fin - ini) / 3600.0),
            _ => None,
        };
        filas.push(FilaPr {
            pr: entrada.pr,
            ticket: entrada.ticket.clone(),
            estado: if entrada.abierta {
                "abierta"
            } else {
                "mergeada"
            },
            dev,
            pm,
            po,
            usd_total,
            sesiones_dev: sids.len(),
            sesiones_sin_lectura: sin_lectura,
            devoluciones: devoluciones_pr,
            lineas_netas: entrada.lineas_netas,
            lanzamiento_merge_h,
        });
    }
    filas.sort_by_key(|f| f.pr);
    let mediana = mediana_json(&filas);
    let n_abiertas = entradas.iter().filter(|e| e.abierta).count();
    let nota = format!(
        "dev: vida de cada PR (lanzamiento→merge); pm/po: ventana del bloque prorrateada entre {} mergeadas; \
         devoluciones: todas las atribuidas a la PR (m2 cuenta la ventana); mediana sobre mergeadas",
        entradas.len() - n_abiertas
    );
    json!({
        "filas": filas.iter().map(FilaPr::json).collect::<Vec<_>>(),
        "mediana": mediana,
        "nota": nota,
    })
}
