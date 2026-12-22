//! One line per gate (RUST-66 B): ports `linea_estado`, `_fila_resultado`,
//! `_una_linea` and `_sufijo_entrega` from `scripts/gate/gate_status.py`.
//! Live rows give place and wait; finished rows take their result from the
//! book (the gate events) by `gate_id`, else by sha with start ≥ enqueue.

use crate::cola::{orden_clase, orden_tipo, Entrada, VIVOS};
use relay_core::json::texto;
use relay_core::reloj::{minutos_despiertos, FuenteReposo};
use serde_json::Value;

/// One line, no breaks, cut at `ancho` with an ellipsis.
#[must_use]
pub fn una_linea(texto: &str, ancho: usize) -> String {
    let plano = texto.split_whitespace().collect::<Vec<_>>().join(" ");
    if plano.chars().count() <= ancho {
        return plano;
    }
    plano.chars().take(ancho - 1).collect::<String>() + "…"
}

fn resto<'a>(p: &'a Entrada, k: &str) -> &'a str {
    p.resto.get(k).and_then(Value::as_str).unwrap_or("")
}

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

/// Candidate book rows of a request: by `gate_id`, else by sha with start ≥ enqueue.
fn candidatas<'a>(libro: &'a [Value], p: &Entrada) -> Vec<&'a Value> {
    let por_id: Vec<&Value> = libro
        .iter()
        .filter(|f| !p.id.is_empty() && texto(f, "gate_id") == p.id)
        .collect();
    if por_id.is_empty() {
        // The book keys its rows by the tested tree, so a merge row matches
        // by its fusion, never by the PR head in `sha` (`Entrada::arbol_probado`).
        let probado = p.arbol_probado().unwrap_or_default().to_lowercase();
        let encolado = resto(p, "encolado");
        libro
            .iter()
            .filter(|f| {
                !probado.is_empty()
                    && (texto(f, "sha").to_lowercase() == probado
                        || texto(f, "sha_dev").to_lowercase() == probado)
                    && (encolado.is_empty() || texto(f, "inicio") >= encolado)
            })
            .collect()
    } else {
        por_id
    }
}

/// The finished book row of the queue row, if any.
#[must_use]
pub fn fila_resultado<'a>(libro: &'a [Value], p: &Entrada) -> Option<&'a Value> {
    candidatas(libro, p)
        .into_iter()
        .max_by(|a, b| texto(a, "inicio").cmp(texto(b, "inicio")))
}

/// Harvest: the latest registered *verdict* row of the book for the request's
/// exact tree. Infra rows never count, so the latest verdict wins over a
/// later stale row instead of the latest row winning over the verdict.
#[must_use]
pub fn cosecha_veredicto(libro: &[Value], p: &Entrada) -> Option<(String, String)> {
    candidatas(libro, p)
        .into_iter()
        .filter_map(|f| {
            crate::book::veredicto_cosechable(f)
                .map(|veredicto| (texto(f, "inicio").to_string(), veredicto))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, veredicto)| veredicto)
}

/// What the line needs beyond the row: the queue, the book, the clock.
pub struct Contexto<'a> {
    pub cola: &'a [Entrada],
    pub libro: &'a [Value],
    pub ahora: f64,
    pub reposo: &'a dyn FuenteReposo,
    /// The engine integrates the delivery (`motor = true` in the contract).
    pub motor_integra: bool,
}

/// PRs of the batch this row runs in (`lote: [pr…]`), if any.
fn lote_prs(p: &Entrada) -> Vec<u64> {
    p.resto
        .get("lote")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| {
                    v.as_u64()
                        .or_else(|| v.as_i64().and_then(|n| u64::try_from(n).ok()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `en lote con #a, #b` for a batched row, else empty.
fn sufijo_lote(p: &Entrada) -> String {
    let prs = lote_prs(p);
    if prs.is_empty() {
        return String::new();
    }
    let lista = prs
        .iter()
        .map(|n| format!("#{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(" en lote con {lista}")
}

fn sufijo_entrega(integra: bool) -> &'static str {
    if integra {
        "verde; el motor integra"
    } else {
        "integra y lanza el siguiente"
    }
}

/// The status line of a gate.
#[must_use]
pub fn linea_estado(p: &Entrada, c: &Contexto) -> String {
    let id = if p.id.is_empty() { "?" } else { &p.id };
    let mut que = if p.tipo.is_empty() {
        "?".to_string()
    } else {
        p.tipo.clone()
    };
    if let Some(pr) = p.pr {
        que += &format!(" PR #{pr}");
    }
    if let Some(t) = p.ticket.as_deref().filter(|t| !t.is_empty()) {
        que += &format!(" {t}");
    }
    let quien = p
        .quien
        .as_deref()
        .filter(|q| !q.is_empty())
        .unwrap_or("sin-dueno");
    let cabecera = format!("{id} {que}{} ({quien})", sufijo_lote(p));
    let estado = if p.estado.is_empty() { "?" } else { &p.estado };
    let despierto = |a: f64, b: f64| minutos_despiertos(a, b, c.reposo) * 60.0;
    if VIVOS.contains(&estado) {
        let mut vivos: Vec<&Entrada> = c
            .cola
            .iter()
            .filter(|q| VIVOS.contains(&q.estado.as_str()))
            .collect();
        vivos.sort_by(|a, b| {
            (
                orden_tipo(&a.tipo),
                orden_clase(a.clase.as_deref()),
                a.encolado_ts,
                a.seq,
            )
                .partial_cmp(&(
                    orden_tipo(&b.tipo),
                    orden_clase(b.clase.as_deref()),
                    b.encolado_ts,
                    b.seq,
                ))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let lugar = vivos.iter().position(|q| q.id == p.id).map_or(1, |i| i + 1);
        if estado == "encolado" {
            let espera = despierto(p.encolado_ts, c.ahora);
            return format!(
                "{cabecera}: encolado, lugar {lugar} de {}, espera {espera:.0} s",
                vivos.len()
            );
        }
        // Every claimed row carries `inicio_ts`; the ISO `inicio` is never the only one.
        let inicio = num(p.resto.get("inicio_ts")).unwrap_or(c.ahora);
        let hace = despierto(inicio, c.ahora);
        let espera =
            num(p.resto.get("espera_s")).unwrap_or_else(|| despierto(p.encolado_ts, inicio));
        return format!("{cabecera}: corriendo hace {hace:.0} s (espera {espera:.0} s)");
    }
    let sha = p.sha.clone().unwrap_or_default();
    if p.tipo == "entrega" && resto(p, "encolado").is_empty() {
        let corto: String = sha.chars().take(12).collect();
        let linea = format!("gate {id} {estado}: entrega sobre {corto}");
        return if estado == "ok" {
            format!("{linea}: {}", sufijo_entrega(c.motor_integra))
        } else {
            linea
        };
    }
    let mut partes = vec![format!("{cabecera}: {estado}")];
    let primero = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_string()
        } else {
            a.to_string()
        }
    };
    let detalle = if let Some(f) = fila_resultado(c.libro, p) {
        let tests = f.get("tests").cloned().unwrap_or(Value::Null);
        let corridos = tests
            .get("corridos")
            .or_else(|| tests.get("tests"))
            .cloned();
        let mut resumen = match corridos {
            Some(v) if v.as_f64().is_some_and(|n| n != 0.0) => format!("{v} tests"),
            _ => String::new(),
        };
        let fallos: Vec<String> = f
            .get("fallos")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .or_else(|| tests.get("nombres").and_then(Value::as_array))
            .map(|a| {
                a.iter()
                    .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if !fallos.is_empty() {
            let mut nombres = fallos
                .iter()
                .take(2)
                .map(|n| una_linea(n, 70))
                .collect::<Vec<_>>()
                .join(", ");
            if fallos.len() > 2 {
                nombres += &format!(" y {} más", fallos.len() - 2);
            }
            let plural = if fallos.len() == 1 { "" } else { "s" };
            let t = format!("{} fallo{plural}: {nombres}", fallos.len());
            resumen = if resumen.is_empty() {
                t
            } else {
                format!("{resumen}, {t}")
            };
        }
        if !resumen.is_empty() {
            partes.push(resumen);
        }
        let dur = num(f.get("duracion_s"))
            .filter(|d| *d != 0.0)
            .or_else(|| num(f.get("total_s")));
        let esp = num(f.get("espera_s")).or_else(|| num(p.resto.get("espera_s")));
        if dur.is_some() || esp.is_some() {
            partes.push(format!(
                "{:.0} s (espera {:.0} s)",
                dur.unwrap_or(0.0),
                esp.unwrap_or(0.0)
            ));
        }
        let de = primero(&primero(texto(f, "sha_dev"), texto(f, "sha")), &sha);
        if !de.is_empty() {
            partes.push(de.chars().take(12).collect());
        }
        if !texto(f, "log").is_empty() {
            partes.push(format!("log {}", texto(f, "log")));
        }
        primero(
            &primero(texto(f, "motivo"), texto(f, "detalle")),
            &primero(resto(p, "detalle"), resto(p, "motivo")),
        )
    } else {
        if !sha.is_empty() {
            partes.push(sha.chars().take(12).collect());
        }
        primero(resto(p, "detalle"), resto(p, "motivo"))
    };
    if !detalle.is_empty() {
        partes.push(una_linea(&detalle, 90));
    }
    let linea = partes.join(" · ");
    if estado == "ok" && p.tipo == "entrega" {
        return format!("{linea}: {}", sufijo_entrega(c.motor_integra));
    }
    linea
}
