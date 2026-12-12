//! Measures 1–3: lead time, rounds and reds. Each one names its source and
//! its denominator; missing data is `sin dato`, never an estimate.

use super::fecha::Ts;
use super::fuentes::{texto_de, verdad, Fuentes};
use super::{p50_p90, porcentaje, Medida, Ventana, SIN};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

const ETAPAS_MERGE: [&str; 3] = ["mergear", "mergear-total", "main-post-merge"];
const TRAMOS: [&str; 4] = [
    "alta→lanzamiento",
    "lanzamiento→entrega",
    "entrega→firma",
    "firma→merge",
];

fn fecha_de(v: &Value, campo: &str) -> Option<Ts> {
    v.get(campo).and_then(Ts::de_valor)
}

/// 1. Lead time alta→merge with its four legs.
pub fn m1_lead_time(f: &Fuentes, v: &Ventana) -> Medida {
    let mut pares = Vec::new();
    let mut tramos: Vec<Vec<f64>> = vec![Vec::new(); 4];
    let (mut sin_alta, mut vistos) = (0, HashSet::new());
    for m in &f.merges {
        let Some(ticket) = m.ticket.as_ref().filter(|t| !t.is_empty()) else {
            continue;
        };
        if vistos.contains(ticket) || !v.dentro(m.ts) {
            continue;
        }
        vistos.insert(ticket.clone());
        let Some(alta) = f.altas.get(ticket).copied() else {
            sin_alta += 1;
            continue;
        };
        if let Some(h) = Ts::horas(Some(alta), m.ts) {
            pares.push(h);
        }
        let e = m.entrega.clone().unwrap_or(Value::Null);
        let lanz = fecha_de(&e, "created");
        let entrega_ts = f.commits.get(&texto_de(e.get("commit"))).copied().flatten();
        let firma = e.get("revision").and_then(|r| fecha_de(r, "fecha"));
        let puntos = [
            (Some(alta), lanz),
            (lanz, entrega_ts),
            (entrega_ts, firma),
            (firma, m.ts),
        ];
        for (i, (ini, fin)) in puntos.into_iter().enumerate() {
            if let Some(h) = Ts::horas(ini, fin) {
                tramos[i].push(h);
            }
        }
    }
    let valor = if pares.is_empty() {
        format!(
            "{SIN}: lead time alta→merge (sin altas crucadas con merges; sin alta en {sin_alta} tickets)"
        )
    } else {
        let t: Vec<String> = TRAMOS
            .iter()
            .zip(&tramos)
            .map(|(n, vals)| {
                let r = if vals.is_empty() {
                    format!("{SIN}: sin pares observados")
                } else {
                    p50_p90(vals)
                };
                format!("{n} {r}")
            })
            .collect();
        format!("{}; tramos: {}", p50_p90(&pares), t.join("; "))
    };
    Medida::nueva(
        "1. Lead time alta→merge",
        valor,
        "git log gestión (status.py alta, 90 d) + git log --merges repo + .delivery",
        format!(
            "tickets con alta y merge en la ventana (n={} de {} merges con ticket)",
            pares.len(),
            vistos.len()
        ),
        v,
    )
}

/// Index of the round in `...-R<N>` (N ≥ 2) inside a report stem.
fn ronda_de(stem: &str) -> Option<i64> {
    for (i, _) in stem.match_indices("-R") {
        let r = &stem[i + 2..];
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        let sigue_palabra = r[n..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        if n > 0 && !r.starts_with(['0', '1']) && !sigue_palabra {
            return r[..n].parse().ok();
        }
    }
    None
}

/// 2. Deliveries per merged ticket and first-time yield.
pub fn m2_rondas(f: &Fuentes, v: &Ventana) -> Medida {
    let tickets: BTreeSet<String> = f
        .merges
        .iter()
        .filter(|m| v.dentro(m.ts))
        .filter_map(|m| m.ticket.clone().filter(|t| !t.is_empty()))
        .collect();
    let mut por_ticket: BTreeMap<String, i64> = BTreeMap::new();
    let entregas: Vec<&Value> = f
        .entregas
        .iter()
        .filter(|e| {
            tickets.contains(&texto_de(e.get("ticket"))) && v.dentro(fecha_de(e, "created"))
        })
        .collect();
    for e in &entregas {
        *por_ticket.entry(texto_de(e.get("ticket"))).or_insert(0) += 1;
    }
    for dir in super::mensajes::subdirs(&f.gestion, "epic-") {
        for ruta in super::mensajes::archivos(&dir.join("reports"), "md") {
            let (Some(nombre), Some(stem)) = (
                ruta.file_name().and_then(|n| n.to_str()),
                ruta.file_stem().and_then(|n| n.to_str()),
            ) else {
                continue;
            };
            for t in &tickets {
                let es = nombre
                    .strip_prefix(t.as_str())
                    .is_some_and(|r| r.starts_with(['-', ' ']));
                if let (true, Some(r)) = (es, ronda_de(stem)) {
                    let e = por_ticket.entry(t.clone()).or_insert(0);
                    *e = (*e).max(r);
                }
            }
        }
    }
    let conocidos: BTreeMap<&String, &i64> = por_ticket.iter().filter(|(_, n)| **n > 0).collect();
    let primeros = conocidos.values().filter(|n| ***n == 1).count();
    let mut causas: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &entregas {
        let rev = e.get("revision").cloned().unwrap_or(Value::Null);
        let veredicto = rev.get("veredicto").and_then(Value::as_str).unwrap_or("");
        if veredicto.to_lowercase() != "devuelve" {
            continue;
        }
        let motivo = rev.get("motivo").and_then(Value::as_str).unwrap_or("");
        let causa = if motivo.contains("PREFIRMA-MECANICA") {
            "PREFIRMA-MECANICA"
        } else {
            "sin clasificar"
        };
        *causas.entry(causa).or_insert(0) += 1;
    }
    let valor = if conocidos.is_empty() {
        format!("{SIN}: rondas por ticket (sin recibos ni reportes R2 en la ventana)")
    } else {
        let rondas: Vec<String> = conocidos.iter().map(|(t, n)| format!("{t}={n}")).collect();
        let dev: Vec<String> = causas.iter().map(|(c, n)| format!("{c}={n}")).collect();
        let dev = if dev.is_empty() {
            format!("{SIN}: veredicto de devolución en recibos")
        } else {
            dev.join(", ")
        };
        format!(
            "a la primera {} · rondas: {} · devoluciones: {dev}",
            porcentaje(Some(primeros as i64), conocidos.len() as i64),
            rondas.join(", ")
        )
    };
    Medida::nueva(
        "2. Rondas / rendimiento a la primera",
        valor,
        "inbox/.lanzar/*.delivery + epic-*/reports/*-R2..Rn.md",
        format!(
            "tickets mergeados con entrega observable (n={} de {})",
            conocidos.len(),
            tickets.len()
        ),
        v,
    )
}

fn senal_de_falla(asunto: &str) -> bool {
    let a = asunto.to_lowercase();
    a.contains("revert") || a.contains("main rojo")
}

/// 3. Reds per PR, change failure rate and main recovery.
pub fn m3_rojos(f: &Fuentes, v: &Ventana) -> Medida {
    let mut grupos: BTreeMap<(String, String), bool> = BTreeMap::new();
    for g in &f.gates {
        if !v.dentro(g.ts) || !ETAPAS_MERGE.contains(&g.texto("etapa")) || !verdad(g.dato.get("pr"))
        {
            continue;
        }
        let head = if verdad(g.dato.get("head")) {
            g.dato.get("head")
        } else {
            g.dato.get("sha")
        };
        let clave = (texto_de(g.dato.get("pr")), texto_de(head));
        let rojo = grupos.entry(clave).or_insert(false);
        *rojo |= g.texto("resultado") == "rojo";
    }
    let con_rojo = grupos.values().filter(|r| **r).count();
    let mut merges: Vec<(Ts, &str)> = f
        .merges
        .iter()
        .filter_map(|m| {
            m.ts.filter(|t| v.dentro(Some(*t)))
                .map(|t| (t, m.sha.as_str()))
        })
        .collect();
    merges.sort_by_key(|(t, _)| *t);
    let es_rojo_main = |g: &&super::fuentes::Gate| {
        g.texto("etapa") == "main-post-merge" && g.texto("resultado") == "rojo"
    };
    let mut senales: Vec<Ts> = f
        .cambios
        .iter()
        .filter(|(_, a)| senal_de_falla(a))
        .filter_map(|(t, _)| *t)
        .collect();
    senales.extend(f.gates.iter().filter(es_rojo_main).filter_map(|g| g.ts));
    let mut fallidos = HashSet::new();
    for ts in senales {
        // One signal blames ONE merge: the latest one in the 24 h before it.
        let mut previo: Option<(Ts, &str)> = None;
        for (m, sha) in &merges {
            if *m <= ts && ts.utc <= m.utc + 86_400 && previo.is_none_or(|(p, _)| *m > p) {
                previo = Some((*m, sha));
            }
        }
        if let Some((_, sha)) = previo {
            fallidos.insert(sha);
        }
    }
    let mut rojos: Vec<Ts> = f
        .gates
        .iter()
        .filter(es_rojo_main)
        .filter(|g| v.dentro(g.ts))
        .filter_map(|g| g.ts)
        .collect();
    rojos.sort();
    let recuperacion = match rojos.first() {
        None => format!("{SIN}: main rojo en la ventana"),
        Some(primero) => {
            let verde = f.gates.iter().find(|g| {
                g.ts.is_some_and(|t| t > *primero)
                    && g.texto("etapa") == "main-post-merge"
                    && ["ok", "verde", "ok-incremental"].contains(&g.texto("resultado"))
            });
            match verde.and_then(|g| Ts::horas(Some(*primero), g.ts)) {
                Some(h) => format!("{h:.2} h"),
                None => format!("{SIN}: main verde tras el rojo"),
            }
        }
    };
    let valor = format!(
        "rojos por PR {} · fallas de cambio {} · recuperación {recuperacion}",
        porcentaje(Some(con_rojo as i64), grupos.len() as i64),
        porcentaje(Some(fallidos.len() as i64), merges.len() as i64)
    );
    Medida::nueva(
        "3. Rojos por PR / fallas de cambio",
        valor,
        "gate events in eventos.db (PR+head, etapas merge) + git log --merges (señal revert/main rojo → último merge en 24 h)",
        format!("PRs con gate de merge en la ventana (n={}); merges (n={})", grupos.len(), merges.len()),
        v,
    )
}
