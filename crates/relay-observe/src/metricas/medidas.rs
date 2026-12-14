//! Measures 1–3, 7 and 8: lead time (alta→merge plus the typed-event
//! stages), rounds, reds, relaunches and the per-test gate report. Each one
//! names its source and its denominator; missing data is `sin dato`, never
//! an estimate.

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

/// Canonical request-cycle stages (METRICAS-PERT), in order. A stage sample
/// spans two consecutive entries of this list when both were observed for
/// the same request.
const STAGES: [&str; 9] = [
    "Lanzado",
    "Arrancado",
    "Entregado",
    "ARevision",
    "PrAbierta",
    "Firmada",
    "EncoladaMerge",
    "GateTerminado",
    "Cerrado",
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
    let lead = if pares.is_empty() {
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
    let (stages, requests_with_stages) = stage_stats(f, v);
    Medida::nueva(
        "1. Lead time alta→merge",
        format!("{lead}; stages: {stages}"),
        "git log gestión (status.py alta, 90 d) + git log --merges repo + .delivery + eventos.db typed events (stages)",
        format!(
            "tickets con alta y merge en la ventana (n={} de {} merges con ticket); requests with stage events in the window (n={requests_with_stages})",
            pares.len(),
            vistos.len()
        ),
        v,
    )
}

/// Nearest-rank percentile, the same rule `p50_p90` applies in hours.
fn percentile(sorted_minutes: &[f64], q: f64) -> f64 {
    let idx = ((q * sorted_minutes.len() as f64).ceil() as usize).saturating_sub(1);
    sorted_minutes[idx]
}

/// Typed-event stage samples of measure 1 (METRICAS-PERT): per request, the
/// first occurrence (earliest instant) of each canonical stage inside the
/// window; each pair of consecutive stages with both endpoints observed
/// gives one sample in minutes. Returns the rendered stages ordered by
/// total descending (critical path first, canonical order on ties) plus
/// the number of requests with any stage event in the window. A missing
/// or unreadable `eventos.db`, and a window without one complete pair,
/// stay `sin dato` with the reason.
fn stage_stats(f: &Fuentes, v: &Ventana) -> (String, usize) {
    if !f.typed_events_db {
        return (
            format!("{SIN}: typed events (no readable inbox/.relay/eventos.db)"),
            0,
        );
    }
    let mut first: BTreeMap<String, [Option<Ts>; 9]> = BTreeMap::new();
    for event in &f.typed_events {
        let Some(index) = STAGES.iter().position(|stage| *stage == event.kind) else {
            continue;
        };
        let Some(ts) = event.ts.filter(|ts| v.dentro(Some(*ts))) else {
            continue;
        };
        let slots = first.entry(event.request.clone()).or_insert([None; 9]);
        if slots[index].is_none_or(|current| ts < current) {
            slots[index] = Some(ts);
        }
    }
    let requests = first.len();
    let mut samples: Vec<Vec<f64>> = vec![Vec::new(); STAGES.len() - 1];
    for slots in first.values() {
        for (index, pair) in slots.windows(2).enumerate() {
            if let [Some(start), Some(end)] = pair {
                let minutes = (end.utc - start.utc) as f64 / 60.0;
                if minutes >= 0.0 {
                    samples[index].push(minutes);
                }
            }
        }
    }
    if samples.iter().all(Vec::is_empty) {
        return (
            format!("{SIN}: typed-event stages (no complete stage pair in the window)"),
            requests,
        );
    }
    let mut ranked: Vec<(usize, Vec<f64>, f64)> = samples
        .into_iter()
        .enumerate()
        .filter(|(_, values)| !values.is_empty())
        .map(|(index, mut values)| {
            values.sort_by(f64::total_cmp);
            let total: f64 = values.iter().sum();
            (index, values, total)
        })
        .collect();
    ranked.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(&b.0)));
    let text: Vec<String> = ranked
        .iter()
        .map(|(index, values, total)| {
            format!(
                "{}→{} n={} · p50 {:.2} min · p90 {:.2} min · total {:.2} min",
                STAGES[*index],
                STAGES[*index + 1],
                values.len(),
                percentile(values, 0.5),
                percentile(values, 0.9),
                total
            )
        })
        .collect();
    (text.join("; "), requests)
}

/// Closed return cause of a `Devuelto`/`Descartado` event reason, or the
/// honest bucket for anything else (a free-text motive, a retry stamp, or
/// no reason at all): the only motives the list ever names.
fn causa_devolucion(reason: Option<&str>) -> String {
    match reason {
        Some(r) if relay_log::REVISION_CAUSES.contains(&r) => r.to_string(),
        _ => "sin clasificar".to_string(),
    }
}

/// 2. Dev sessions per merged PR, returns by cause (`Devuelto` and
///    `Descartado` events) and first-time yield over every merge in the
///    window — not only the ones with a delivery on file.
pub fn m2_rondas(f: &Fuentes, v: &Ventana) -> Medida {
    let mut prs: BTreeSet<i64> = BTreeSet::new();
    for m in &f.merges {
        if v.dentro(m.ts) {
            prs.insert(m.pr);
        }
    }
    let denominador = format!("PRs mergeadas en la ventana (n={})", prs.len());
    if prs.is_empty() {
        return Medida::nueva(
            "2. Rondas / rendimiento a la primera",
            format!("{SIN}: rondas por PR (sin merges en la ventana)"),
            "git log --merges repo",
            denominador,
            v,
        );
    }
    if !f.typed_events_db {
        return Medida::nueva(
            "2. Rondas / rendimiento a la primera",
            format!("{SIN}: rondas por PR (sin readable inbox/.relay/eventos.db)"),
            "inbox/.relay/eventos.db eventos (Arrancado, PrAbierta, Devuelto, Descartado)",
            denominador,
            v,
        );
    }
    // Dev sessions per PR: distinct `Arrancado` sessions of the pedidos the
    // PR owns (direct `PrAbierta`, else the ticket prefix). A session counts
    // for every PR it worked, exactly once each.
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
    // Returns by cause: `Devuelto` and `Descartado` events in the window
    // counted once each, by closed cause. A merge is first-time when no
    // return event was ever attributed to its PR (a retry keeps the ticket
    // prefix, so its returns still blame the PR).
    let mut causas: BTreeMap<String, usize> = BTreeMap::new();
    let mut con_devolucion: BTreeSet<i64> = BTreeSet::new();
    for e in &f.typed_events {
        if e.kind != "Devuelto" && e.kind != "Descartado" {
            continue;
        }
        let Some(pr) = f.pr_de_pedido(&e.request) else {
            continue;
        };
        if !prs.contains(&pr) {
            continue;
        }
        con_devolucion.insert(pr);
        if v.dentro(e.ts) {
            *causas
                .entry(causa_devolucion(e.reason.as_deref()))
                .or_insert(0) += 1;
        }
    }
    let primera = prs.iter().filter(|pr| !con_devolucion.contains(pr)).count();
    let detalle: Vec<String> = prs
        .iter()
        .map(|pr| format!("{pr}={}", sesiones.get(pr).map_or(0, BTreeSet::len)))
        .collect();
    let media = sesiones.values().map(BTreeSet::len).sum::<usize>() as f64 / prs.len() as f64;
    let dev = if causas.is_empty() {
        "0 en la ventana".to_string()
    } else {
        causas
            .iter()
            .map(|(c, n)| format!("{c}={n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Medida::nueva(
        "2. Rondas / rendimiento a la primera",
        format!(
            "a la primera {} · sesiones dev por PR (media {media:.1}): {} · devoluciones: {dev}",
            porcentaje(Some(primera as i64), prs.len() as i64),
            detalle.join(", ")
        ),
        "eventos.db (Arrancado, PrAbierta, Devuelto, Descartado) + git log --merges repo",
        denominador,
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

/// Ticket of a request id: the id without its `--PM-…` suffix
/// (`FOO--PM-calidad--20260101-1` → `FOO`). An id without that suffix is
/// its own ticket; an empty prefix is no ticket at all.
fn ticket_of_request(request: &str) -> Option<String> {
    let ticket = match request.split_once("--PM-") {
        Some((prefix, _)) => prefix,
        None => request,
    };
    (!ticket.is_empty()).then(|| ticket.to_string())
}

/// Discard reason with every run of ASCII digits normalised to one `N`
/// (`atascado: lanzado 21600s` → `atascado: lanzado Ns`), so the same
/// cause at different thresholds groups as one reason.
fn normalize_reason(reason: &str) -> String {
    let mut out = String::with_capacity(reason.len());
    let mut in_digits = false;
    for c in reason.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                out.push('N');
            }
            in_digits = true;
        } else {
            out.push(c);
            in_digits = false;
        }
    }
    out
}

/// Relaunches by ticket and discards by reason (measure 7), from
/// the typed `Lanzado`/`Descartado` events inside the window. A request
/// is a distinct `pedido` with a `Lanzado` event; its ticket is the id
/// without the `--PM-…` suffix. Missing data stays `sin dato`.
pub fn m7_relaunches(f: &Fuentes, v: &Ventana) -> Medida {
    if !f.typed_events_db {
        return Medida::nueva(
            "7. Relaunches / discards",
            format!("{SIN}: relaunches (no readable inbox/.relay/eventos.db)"),
            "inbox/.relay/eventos.db eventos (Lanzado, Descartado)",
            "Lanzado requests and Descartado events in the window (n=0)".to_string(),
            v,
        );
    }
    let mut requests: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut discards: BTreeMap<String, usize> = BTreeMap::new();
    let mut discard_total = 0usize;
    for event in &f.typed_events {
        if !v.dentro(event.ts) {
            continue;
        }
        match event.kind.as_str() {
            "Lanzado" => {
                if let Some(ticket) = ticket_of_request(&event.request) {
                    requests
                        .entry(ticket)
                        .or_default()
                        .insert(event.request.clone());
                }
            }
            "Descartado" => {
                discard_total += 1;
                let reason = event
                    .reason
                    .as_deref()
                    .map(normalize_reason)
                    .unwrap_or_else(|| "(no reason recorded)".to_string());
                *discards.entry(reason).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    let request_total: usize = requests.values().map(BTreeSet::len).sum();
    if request_total == 0 && discard_total == 0 {
        return Medida::nueva(
            "7. Relaunches / discards",
            format!("{SIN}: relaunches (no Lanzado or Descartado events in the window)"),
            "inbox/.relay/eventos.db eventos (Lanzado, Descartado)",
            "Lanzado requests and Descartado events in the window (n=0)".to_string(),
            v,
        );
    }
    let relaunched = requests.values().filter(|set| set.len() > 1).count();
    let extra: usize = requests
        .values()
        .map(|set| set.len().saturating_sub(1))
        .sum();
    let mut top: Vec<(&String, usize)> = requests
        .iter()
        .map(|(ticket, set)| (ticket, set.len()))
        .collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let top_text = if top.is_empty() {
        format!("{SIN}: Lanzado events in the window")
    } else {
        top.iter()
            .take(5)
            .map(|(ticket, n)| format!("{ticket}={n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut by_reason: Vec<(&String, usize)> = discards.iter().map(|(r, n)| (r, *n)).collect();
    by_reason.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let discards_text = if by_reason.is_empty() {
        format!("{SIN}: Descartado events in the window")
    } else {
        by_reason
            .iter()
            .map(|(reason, n)| format!("{reason}={n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Medida::nueva(
        "7. Relaunches / discards",
        format!(
            "{relaunched} ticket(s) with >1 request · {extra} extra request(s) · top: {top_text} · discards: {discards_text}"
        ),
        "inbox/.relay/eventos.db eventos (Lanzado, Descartado)",
        format!(
            "Lanzado requests in the window (n={request_total}); tickets (n={}); Descartado events (n={discard_total})",
            requests.len()
        ),
        v,
    )
}

/// 8. Per-test gate report (GATE-INFORME-TESTS).
///
/// One measure per project with gate runs in the window. Each names the
/// time split (suite vs preparation vs queue), the 10 slowest tests with
/// their share of the suite, and the flaky tests with failure counts and
/// SHAs. A project without JUnit data says `sin dato` with the reason,
/// never an estimate.
pub fn m8_tests(f: &Fuentes, v: &Ventana) -> Vec<Medida> {
    use relay_gate::informe_tests as informe;
    let mut by_project: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for gate in &f.gates {
        if !v.dentro(gate.ts) {
            continue;
        }
        let project = gate.texto("proyecto");
        if project.is_empty() {
            continue;
        }
        by_project
            .entry(project.to_string())
            .or_default()
            .push(&gate.dato);
    }
    if by_project.is_empty() {
        return vec![Medida::nueva(
            "8. Tests por proyecto",
            format!("{SIN}: tests por proyecto (sin gate runs en la ventana)"),
            "gate book rows (.sesiones/gate-*.jsonl) + .sesiones/duraciones-tests.jsonl",
            format!("gate runs en la ventana (n=0)"),
            v,
        )];
    }
    let since_epoch = v.inicio.utc as f64;
    let mut out = Vec::new();
    for (project, rows) in &by_project {
        let refs: Vec<&Value> = rows.iter().copied().collect();
        let denominador = format!("gate runs en la ventana (n={})", refs.len());
        let has_data = refs.iter().any(|r| informe::has_junit(r));
        if !has_data {
            out.push(Medida::nueva(
                &format!("8. Tests {project}"),
                format!("{}: {}", SIN, informe::no_junit_reason(&refs)),
                "gate book rows (.sesiones/gate-*.jsonl) + .sesiones/duraciones-tests.jsonl",
                denominador,
                v,
            ));
            continue;
        }
        let split = informe::phase_split(&refs);
        let suite_mean = if split.runs > 0 {
            split.suite_s / split.runs as f64
        } else {
            0.0
        };
        let history = informe::load_history(&f.gestion, project, since_epoch);
        let slow = informe::slowest_tests(&refs, &history, suite_mean, informe::SLOWEST_SHOWN);
        let flaky = informe::flaky_tests(&refs, &history);
        let per_test = !history.is_empty()
            || refs.iter().any(|row| {
                row.get("pruebas")
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
            });
        let pct = |part: f64| {
            informe::share(part, split.gate_s)
                .map(|p| format!("{p:.1} %"))
                .unwrap_or_else(|| SIN.to_string())
        };
        let mut valor = format!(
            "{} runs · gate {:.1} s (suite {:.1} s {}, prep {:.1} s {}{}, queue {:.1} s {})",
            split.runs,
            split.gate_s,
            split.suite_s,
            pct(split.suite_s),
            split.prep_s,
            pct(split.prep_s),
            if split.prep_known { "" } else { " (parcial)" },
            split.queue_s,
            pct(split.queue_s),
        );
        if slow.is_empty() {
            valor.push_str(&format!(" · slowest: {SIN}"));
        } else {
            let top: Vec<String> = slow
                .iter()
                .map(|s| {
                    format!(
                        "{} {:.3} s {:.1} % (n={})",
                        s.name, s.mean_s, s.share, s.runs
                    )
                })
                .collect();
            valor.push_str(&format!(" · slowest: {}", top.join("; ")));
        }
        if flaky.is_empty() {
            if per_test {
                valor.push_str(" · flaky: none in window");
            } else {
                valor.push_str(&format!(" · flaky: {SIN} (no per-test detail in window)"));
            }
        } else {
            let names: Vec<String> = flaky
                .iter()
                .map(|t| {
                    let shas: Vec<String> = t
                        .shas
                        .iter()
                        .map(|s| s.chars().take(12).collect())
                        .collect();
                    format!(
                        "{} fails {} ({}){}",
                        t.name,
                        t.fails,
                        shas.join(", "),
                        if t.runner_reported {
                            " [runner-reported]"
                        } else {
                            ""
                        }
                    )
                })
                .collect();
            valor.push_str(&format!(" · flaky: {}", names.join("; ")));
        }
        out.push(Medida::nueva(
            &format!("8. Tests {project}"),
            valor,
            "gate book rows (.sesiones/gate-*.jsonl) + .sesiones/duraciones-tests.jsonl",
            denominador,
            v,
        ));
    }
    out
}
