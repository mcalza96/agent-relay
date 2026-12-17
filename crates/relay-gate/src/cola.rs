#![forbid(unsafe_code)]
//! Merge queue as a projection: one attempt per entry, relocated by fusion.
//!
//! The queue is a view over the JSONL rows the drainer owns. Every state
//! decision is pure over [`Entrada`] so the Python bridge, the native CLI
//! and the property tests share one implementation. I4 (RUST-42): a merge
//! entry always has a run in course, a turn in line or a wait with reason;
//! [`invariante_i4`] checks it and the proptest in `tests/cola.rs` holds it
//! over any enqueue/finish/relocate sequence.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::carriles;
use crate::Error;

/// States with pending or running work; anything else is terminal.
pub const VIVOS: &[&str] = &["encolado", "corriendo"];
/// A merged entry replaced by a newer delivery.
pub const REEMPLAZADO: &str = "reemplazado";
/// The only queue types, in claim priority order.
pub const TIPOS: &[&str] = &["merge", "entrega"];
/// Row left by a child that died without a verdict: infrastructure failure.
pub const SIN_VEREDICTO: &str = "sin veredicto";
/// Cap of waited tests recorded on a wait (ROJO-ATRIBUIDO).
pub const TOPE_ESPERA_TESTS: usize = 3;
/// Wait marker on a merge row held for a missing signature
/// (FIRMA-REENCOLA-MERGE): `resto["espera"]` is this, the head stays on
/// the row, and [`MOTIVO_ESPERA_FIRMA`] is the I4 reason.
pub const ESPERA_FIRMA: &str = "firma";
/// Reason of a merge row waiting for a signature (`espera: firma`).
pub const MOTIVO_ESPERA_FIRMA: &str = "espera: firma";
/// Mark on a row already requeued for its signature, so a later signature
/// for the same head does not requeue it again.
pub const REENCOLADO_FIRMA: &str = "reencolado_firma";

/// Whether a merge verdict complains about missing signatures (the recipe
/// of `firmar::exigir`: `faltan aprobaciones …`), never about tests.
#[must_use]
pub fn falta_firma(detalle: &str) -> bool {
    detalle.to_lowercase().contains("faltan aprobaciones")
}

/// A queue row. Known keys are typed; the rest survives in [`Entrada::resto`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entrada {
    /// `G-<seq>`.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub id: String,
    /// Monotonic per file.
    #[serde(default)]
    pub seq: u64,
    /// Project path (absolute).
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub proyecto: String,
    /// The sha under gate (`None` until its fusion exists; the written
    /// row keeps JSON null, as the Python bridge did).
    #[serde(default)]
    pub sha: Option<String>,
    /// PR head (merges).
    #[serde(default)]
    pub head: Option<String>,
    /// Forge PR number (merges).
    #[serde(default)]
    pub pr: Option<u64>,
    /// `merge` or `entrega`.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub tipo: String,
    /// Gate stage (`merge`, `entrega`, …).
    #[serde(default)]
    pub etapa: Option<String>,
    /// `bug` sorts before `mejora`.
    #[serde(default)]
    pub clase: Option<String>,
    /// Request ticket.
    #[serde(default)]
    pub ticket: Option<String>,
    /// Who queued it.
    #[serde(default)]
    pub quien: Option<String>,
    /// `encolado`, `corriendo`, `espera` or a terminal state.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub estado: String,
    /// Enqueue time, epoch seconds.
    #[serde(default)]
    pub encolado_ts: f64,
    /// Consecutive failures of this logical run.
    #[serde(default)]
    pub reintentos: u64,
    /// Main sha the wait hangs on (ROJO-ATRIBUIDO).
    #[serde(default)]
    pub espera_main_sha: Option<String>,
    /// Main tests already red (capped).
    #[serde(default)]
    pub espera_tests: Vec<String>,
    /// Verdict left by the child running this attempt.
    #[serde(default)]
    pub veredicto: Option<VerdictoFila>,
    /// Everything else (root, request_id, motivo, detalle, …) untouched.
    #[serde(flatten)]
    pub resto: Map<String, Value>,
}

/// Verdict of the running attempt, written by the child.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerdictoFila {
    /// `ok`, `rojo`, `error`, …
    #[serde(default)]
    pub estado: String,
    /// Human detail.
    #[serde(default)]
    pub detalle: String,
    /// Epoch seconds when the child wrote it.
    #[serde(default)]
    pub ts: f64,
}

/// A new entry to enqueue (times come from the caller, never the clock).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Nuevo {
    /// Project path.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub proyecto: String,
    /// Nombre corto (basename) for display rows.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub nombre: String,
    /// The sha under gate (`None` until its fusion exists; reads JSON null).
    #[serde(default)]
    pub sha: Option<String>,
    /// `merge` or `entrega`.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub tipo: String,
    /// PR head (merges).
    #[serde(default)]
    pub head: Option<String>,
    /// PR number (merges).
    #[serde(default)]
    pub pr: Option<u64>,
    /// Ticket, clase, quien, etapa and gate_base.
    #[serde(default)]
    pub ticket: Option<String>,
    /// Clase (`mejora`, `bug`).
    #[serde(default)]
    pub clase: Option<String>,
    /// Who queued it.
    #[serde(default)]
    pub quien: Option<String>,
    /// Stage.
    #[serde(default)]
    pub etapa: Option<String>,
    /// Extra row keys (root, request_id, origen, …).
    #[serde(default)]
    pub extra: Map<String, Value>,
    /// Enqueue time, epoch seconds.
    #[serde(default)]
    pub ahora_ts: f64,
    /// Enqueue time, ISO display.
    #[serde(default, deserialize_with = "crate::nulo::texto")]
    pub ahora_iso: String,
}

/// Outcome of [`encolar`]: the row plus the replaced delivery, if any.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Encolado {
    /// Index of the live row in the updated queue.
    pub indice: usize,
    /// The displaced delivery row (`REEMPLAZADO`), to kill if running.
    pub reemplazo: Option<Entrada>,
}

/// Whether `p` is a merge row of the same project, PR and stage as `nuevo`.
fn misma_pr(p: &Entrada, nuevo: &Nuevo) -> bool {
    // The full project path rides in `resto["project"]` (`proyecto` is the
    // display basename); either matches the incoming project.
    let proyecto_vivo = p
        .resto
        .get("project")
        .and_then(Value::as_str)
        .unwrap_or(p.proyecto.as_str());
    p.tipo == "merge"
        && proyecto_vivo == nuevo.proyecto
        && p.pr == nuevo.pr
        && p.etapa.as_deref() == nuevo.etapa.as_deref()
}

/// Live-duplicate key of `encolar` (`approvals.mismo_pedido`).
fn mismo_pedido(p: &Entrada, nuevo: &Nuevo) -> bool {
    if nuevo.tipo != "merge" {
        return p.sha == nuevo.sha && p.etapa.as_deref() == nuevo.etapa.as_deref();
    }
    if !misma_pr(p, nuevo) {
        return false;
    }
    match (fila_head(p), nuevo.head.as_deref()) {
        (Some(vivo), Some(nuevo_head)) if vivo != nuevo_head => return false,
        _ => {}
    }
    // One gate without OK must not swallow a request that brings it.
    for campo in ["candados_ok", "sin_rojo"] {
        let viejo = relay_core::json::es_verdad(p.resto.get(campo));
        let trae = relay_core::json::es_verdad(nuevo.extra.get(campo));
        if trae && !viejo {
            return false;
        }
    }
    true
}

fn fila_head(p: &Entrada) -> Option<&str> {
    p.head.as_deref().or_else(|| {
        p.resto
            .get("head")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    })
}

/// The merge head of a row: the typed field, else the `head` extra.
#[must_use]
pub fn head_de(p: &Entrada) -> Option<&str> {
    fila_head(p)
}

/// Validates the `## Transiciones` section of a delivery row's report
/// (MAQUINA-CONTRATO-C). The single pure check lives in
/// `relay_core::maquina::report_transitions_with_catalog` and its one Spanish rendering
/// next to `TransitionsError` (`render_refusal_es`, the same one
/// `registrar-pr` validation uses); this only forwards the verdict as a
/// gate rejection reason. `shown` names the report for the reader; `maquina`
/// carries the validated commit's own `docs/MAQUINA.md` text (`None` uses the
/// compiled catalog, when the commit brings no such file). An unparseable
/// catalog fails closed through the same refusal.
pub fn require_report_transitions(
    report: &str,
    shown: &str,
    maquina: Option<&str>,
) -> Result<(), Error> {
    let verdict = match maquina {
        Some(md) => relay_core::maquina::report_transitions_with_maquina(report, md),
        None => relay_core::maquina::report_transitions(report),
    };
    verdict
        .map(|_| ())
        .map_err(|e| Error::Payload(format!("gate: {}", e.render_refusal_es(Some(shown)))))
}

/// Heading a delivery report must carry to name what the dev decided
/// outside the ticket. Single source: [`DECISIONES`], defined here, so the
/// engine and the gate refuse with the same words.
pub const DECISIONES: &str = "Decisiones fuera del ticket";

/// Placeholders `delivery_check::plantilla` writes that the dev must replace
/// (REPORTE-SIN-PLANTILLA): one `(section, marker)` pair per section with
/// filler. Single source: the template builds from this and
/// [`report_problems`] refuses any marker that is still in the report, one
/// problem per section.
pub const MARCADORES_PLANTILLA: &[(&str, &str)] = &[
    ("Cambios", "<describe aquí qué cambió>"),
    (
        "Evidencia",
        "<describe aquí cómo se verificó: comandos y salidas>",
    ),
    ("Transiciones", "<describe aquí el cambio>"),
    (
        "Qué mirar con sesión",
        "<anota aquí lo que necesite sesión o captura; el PO lo muestra al dueño>",
    ),
];

/// Whether `text` carries a `## {title}` heading (same match as
/// `delivery_check::section`: the title right after `##`, nothing else on
/// the line).
fn has_section(text: &str, title: &str) -> bool {
    text.lines().any(|line| {
        line.strip_prefix("##")
            .and_then(|rest| rest.trim_start().strip_prefix(title))
            .is_some_and(|rest| rest.trim().is_empty())
    })
}

/// Every problem of a delivery report at once (ENTREGA-REPORTE-DE-UNA,
/// REPORTE-SIN-PLANTILLA):
/// it exists, it cites the delivered SHA, it names the decisions section,
/// its `## Transiciones` holds when the project requires it, and no
/// [`MARCADORES_PLANTILLA`] filler is left (one problem per section). `report`
/// is `None` when the file is missing; `shown` names it for the reader;
/// `corto` is the delivered short SHA (`None`/empty skips the cite check);
/// `requires_transitions` is `relay_config::project_requires_transitions`
/// for the row's project; `maquina` carries the validated commit's own
/// `docs/MAQUINA.md` text (`None` uses the compiled catalog, when the commit
/// brings no such file). An unparseable catalog is one more problem, with
/// the reason the parse gives. Callers (`delivery_check::report_cites`,
/// `cola_io`) add only their own prefix around the joined problems.
#[must_use]
pub fn report_problems(
    report: Option<&str>,
    shown: &str,
    corto: Option<&str>,
    requires_transitions: bool,
    maquina: Option<&str>,
) -> Vec<String> {
    let corto = corto.filter(|s| !s.is_empty());
    let Some(text) = report else {
        return vec![match corto {
            Some(sha) => {
                format!("falta el reporte {shown}: escríbelo con el SHA {sha} antes de entregar")
            }
            None => format!("falta el reporte {shown}: escríbelo antes de entregar"),
        }];
    };
    let mut problems = Vec::new();
    if let Some(sha) = corto {
        if !text.contains(sha) {
            problems.push(format!("el reporte {shown} no cita el SHA entregado {sha}"));
        }
    }
    if !has_section(text, DECISIONES) {
        problems.push(format!(
            "el reporte {shown} no trae `## {DECISIONES}`: lista lo que decidiste sin que \
             el ticket lo pidiera (dependencias, compatibilidad, alcance) o escribe «Ninguna»."
        ));
    }
    if requires_transitions {
        let verdict = match maquina {
            Some(md) => relay_core::maquina::report_transitions_with_maquina(text, md),
            None => relay_core::maquina::report_transitions(text),
        };
        if let Err(transitions) = verdict {
            problems.push(transitions.render_refusal_es(Some(shown)));
        }
    }
    let mut marcadas: Vec<&str> = Vec::new();
    for (seccion, marcador) in MARCADORES_PLANTILLA {
        if text.contains(marcador) && !marcadas.contains(seccion) {
            marcadas.push(seccion);
            problems.push(format!(
                "el reporte {shown} trae relleno sin tocar en `## {seccion}`: \
                 reemplaza «{marcador}» por el contenido real."
            ));
        }
    }
    problems
}

/// Enqueue and return; a live `(sha, etapa)` returns the existing row.
///
/// A newer `entrega` for the same ticket takes the place of a live one
/// (`REEMPLAZADO`); a running one reports its owner so the caller kills it.
pub fn encolar(pedidos: &mut Vec<Entrada>, nuevo: Nuevo) -> Result<Encolado, Error> {
    if !TIPOS.contains(&nuevo.tipo.as_str()) {
        return Err(Error::Payload(format!(
            "tipo de gate desconocido: '{}'",
            nuevo.tipo
        )));
    }
    for (indice, p) in pedidos.iter().enumerate() {
        // A merge of the same PR with a pending close returns the existing
        // row whatever its state: the close, not a second gate, owns it.
        if nuevo.tipo == "merge"
            && nuevo.pr.is_some()
            && p.pr == nuevo.pr
            && relay_core::json::es_verdad(p.resto.get("cierre-pendiente"))
            && (nuevo.ticket.is_none() || p.ticket == nuevo.ticket)
        {
            return Ok(Encolado {
                indice,
                reemplazo: None,
            });
        }
        if !VIVOS.contains(&p.estado.as_str()) {
            continue;
        }
        if mismo_pedido(p, &nuevo) {
            return Ok(Encolado {
                indice,
                reemplazo: None,
            });
        }
    }
    let seq = pedidos.iter().map(|p| p.seq).max().unwrap_or(0) + 1;
    if nuevo.tipo == "entrega" && nuevo.ticket.is_some() {
        let vieja = pedidos.iter().position(|p| {
            p.ticket == nuevo.ticket && p.tipo == "entrega" && VIVOS.contains(&p.estado.as_str())
        });
        if let Some(j) = vieja {
            let habia_dueno = pedidos[j]
                .resto
                .get("dueno")
                .and_then(Value::as_i64)
                .is_some();
            pedidos[j].estado = REEMPLAZADO.to_string();
            pedidos[j].resto.insert(
                "reemplazado_por".to_string(),
                Value::String(format!("G-{seq}")),
            );
            let mut fila = nueva_fila(seq, &nuevo);
            if habia_dueno {
                fila.resto
                    .insert("matar_dueno".to_string(), Value::Bool(true));
            }
            pedidos.push(fila);
            let indice = pedidos.len() - 1;
            return Ok(Encolado {
                indice,
                reemplazo: Some(pedidos[j].clone()),
            });
        }
    }
    // A new head of the same PR replaces its waiting merge rows: the old
    // head can only end in «el head cambió», after a whole gate. A running
    // row is left alone; the chain refuses its stale head before the gate.
    let mut reemplazo = None;
    if nuevo.tipo == "merge" && nuevo.pr.is_some() {
        if let Some(head) = nuevo.head.as_deref() {
            for p in pedidos.iter_mut() {
                if p.estado == "encolado"
                    && misma_pr(p, &nuevo)
                    && fila_head(p).is_some_and(|viejo| viejo != head)
                {
                    p.estado = REEMPLAZADO.to_string();
                    p.resto.insert(
                        "reemplazado_por".to_string(),
                        Value::String(format!("G-{seq}")),
                    );
                    p.resto.insert(
                        "detalle".to_string(),
                        Value::String(format!("head {head} registrado en G-{seq}: sin gate")),
                    );
                    reemplazo.get_or_insert_with(|| p.clone());
                }
            }
        }
    }
    pedidos.push(nueva_fila(seq, &nuevo));
    Ok(Encolado {
        indice: pedidos.len() - 1,
        reemplazo,
    })
}

fn nueva_fila(seq: u64, nuevo: &Nuevo) -> Entrada {
    let mut resto = nuevo.extra.clone();
    resto.remove("root");
    let mut fila = Entrada {
        id: format!("G-{seq}"),
        seq,
        proyecto: nuevo.nombre.clone(),
        sha: nuevo.sha.clone(),
        head: nuevo.head.clone(),
        pr: nuevo.pr,
        tipo: nuevo.tipo.clone(),
        etapa: nuevo.etapa.clone(),
        clase: nuevo.clase.clone(),
        ticket: nuevo.ticket.clone(),
        quien: nuevo.quien.clone(),
        estado: "encolado".to_string(),
        encolado_ts: nuevo.ahora_ts,
        reintentos: 0,
        espera_main_sha: None,
        espera_tests: Vec::new(),
        veredicto: None,
        resto: Map::new(),
    };
    fila.resto
        .insert("project".to_string(), Value::String(nuevo.proyecto.clone()));
    for (k, v) in nuevo.extra.clone() {
        if k != "project" {
            fila.resto.insert(k, v);
        }
    }
    let _ = resto;
    fila
}

/// Default claim order: merge first, bug first, enqueued, sequence.
#[must_use]
pub fn orden_por_defecto(pedidos: &[Entrada]) -> Vec<String> {
    let mut encolados: Vec<&Entrada> = pedidos.iter().filter(|p| p.estado == "encolado").collect();
    encolados.sort_by(|a, b| {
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
    encolados.iter().map(|p| p.id.clone()).collect()
}

pub(crate) fn orden_tipo(tipo: &str) -> u8 {
    if tipo == "merge" {
        0
    } else {
        1
    }
}

pub(crate) fn orden_clase(clase: Option<&str>) -> u8 {
    if clase == Some("bug") {
        0
    } else {
        1
    }
}

/// The project of a row: `project` (Python writers) or `proyecto`.
fn proyecto_de(p: &Entrada) -> &str {
    p.resto
        .get("project")
        .and_then(Value::as_str)
        .unwrap_or(p.proyecto.as_str())
}

/// Whether the row waits for a signature (`espera: firma`).
fn espera_firma(p: &Entrada) -> bool {
    p.resto.get("espera").and_then(Value::as_str) == Some(ESPERA_FIRMA)
}

/// Claim order between two merges: `bug` first, then enqueue order.
fn antes_que(a: &Entrada, b: &Entrada) -> bool {
    (orden_clase(a.clase.as_deref()), a.encolado_ts, a.seq)
        .partial_cmp(&(orden_clase(b.clase.as_deref()), b.encolado_ts, b.seq))
        .unwrap_or(std::cmp::Ordering::Equal)
        == std::cmp::Ordering::Less
}

/// Batch mates of a merge turn (MERGE-EN-LOTE): the claimed row plus the
/// queue-ordered signed merge rows of the same project at/after it, capped
/// at `tope` (the leader counts). A mate is `encolado` with `pr` + `head`,
/// no `espera: firma` hold, taken by no other batch (`lote_de`) and with a
/// recorded signature (`firmada`). Rows ahead of the leader keep their own
/// turn. A batch of 1 is the caller's single path, never this list.
#[must_use]
pub fn lote_candidatos(
    filas: &[Entrada],
    id: &str,
    firmada: &dyn Fn(u64, &str) -> bool,
    tope: usize,
) -> Vec<String> {
    let Some(lider) = filas.iter().find(|p| p.id == id) else {
        return Vec::new();
    };
    if lider.tipo != "merge" || espera_firma(lider) {
        return Vec::new();
    }
    let firmada_lider = lider
        .pr
        .zip(head_de(lider))
        .is_some_and(|(pr, head)| firmada(pr, head));
    if !firmada_lider {
        return Vec::new();
    }
    let proyecto = proyecto_de(lider);
    let mut salida = vec![lider.id.clone()];
    let orden = orden_por_defecto(filas);
    for oid in orden {
        if salida.len() >= tope.max(1) {
            break;
        }
        let Some(otro) = filas.iter().find(|p| p.id == oid) else {
            continue;
        };
        if otro.id == id || otro.tipo != "merge" || otro.estado != "encolado" {
            continue;
        }
        if proyecto_de(otro) != proyecto || espera_firma(otro) {
            continue;
        }
        if otro.resto.get("lote_de").is_some() {
            continue;
        }
        if antes_que(otro, lider) {
            continue;
        }
        let firmada_otra = otro
            .pr
            .zip(head_de(otro))
            .is_some_and(|(pr, head)| firmada(pr, head));
        if !firmada_otra {
            continue;
        }
        salida.push(otro.id.clone());
    }
    salida
}

/// The first queued entry by priority takes `corriendo` (atomic here).
/// Rows still inside their retry wait (`no_antes_de` in the future,
/// GATE-FETCH-ESPERA) keep their turn but are not claimed: the wait is
/// enforced here, the single `encolado → corriendo` door, so no caller
/// re-implements it.
pub fn reclamar(
    pedidos: &mut [Entrada],
    orden: &[String],
    concurrencia: usize,
    carril: usize,
    ahora: f64,
) -> Option<usize> {
    // Waiting retries never take a slot: they are out of the candidate
    // set, while `corriendo` rows still count for the quota below.
    let vistas: Vec<carriles::Pedido> = pedidos
        .iter()
        .filter(|p| p.estado != "encolado" || crate::cola_reintento::debida(p, ahora))
        .map(|p| carriles::Pedido {
            id: p.id.clone(),
            estado: p.estado.clone(),
            clase: p.tipo.clone(),
            seq: p.seq,
        })
        .collect();
    let elegido = carriles::reclamable(&vistas, concurrencia, carril, orden)?;
    pedidos
        .iter()
        .position(|p| p.id == elegido)
        .filter(|&i| pedidos[i].estado == "encolado")
        .inspect(|&i| {
            pedidos[i].estado = "corriendo".to_string();
        })
}

/// `(estado, detalle)` of the row when the verdict belongs to THIS run.
#[must_use]
pub fn veredicto_de(fila: &Entrada, inicio_ts: f64) -> Option<(String, String)> {
    let v = fila.veredicto.as_ref()?;
    if v.ts >= inicio_ts {
        Some((v.estado.clone(), v.detalle.clone()))
    } else {
        None
    }
}

// Terminal states live in [`cola_estado`](crate::cola_estado) so this file
// stays under 400 lines; they are re-exported here for the old path.
pub use crate::cola_estado::{
    anotar_veredicto, esperar, invariante_i4, retirar, reubicar, terminar, terminar_con_firma,
    Termino,
};

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pruebas {
    use super::{report_problems, DECISIONES, MARCADORES_PLANTILLA};

    const MOSTRADO: &str = "/g/epic-x/reports/T-1.md";
    const CORTO: &str = "abcdef12";
    const VALIDO: &str = "abcdef12\n## Decisiones fuera del ticket\nNinguna.\n\n## Transiciones\n\n- entrega -> Entregado -> ARevision\n";

    #[test]
    fn sin_reporte_hay_un_solo_problema_que_nombra_el_sha() {
        let problems = report_problems(None, MOSTRADO, Some(CORTO), true, None);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("falta el reporte"), "{problems:?}");
        assert!(problems[0].contains(CORTO), "{problems:?}");
    }

    #[test]
    fn sin_sha_y_sin_transiciones_lista_ambos() {
        let text = "# T-1\n\n## Decisiones fuera del ticket\nNinguna.\n";
        let problems = report_problems(Some(text), MOSTRADO, Some(CORTO), true, None);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems[0].contains("no cita el SHA entregado"),
            "{problems:?}"
        );
        assert!(problems[1].contains("## Transiciones"), "{problems:?}");
    }

    #[test]
    fn sin_decisiones_tambien_se_nombra() {
        let text = "abcdef12\n\n## Transiciones\n\n- entrega -> Entregado -> ARevision\n";
        let problems = report_problems(Some(text), MOSTRADO, Some(CORTO), true, None);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(DECISIONES), "{problems:?}");
    }

    #[test]
    fn reporte_completo_no_tiene_problemas() {
        assert_eq!(
            report_problems(Some(VALIDO), MOSTRADO, Some(CORTO), true, None),
            Vec::<String>::new()
        );
    }

    #[test]
    fn sin_exigencia_las_transiciones_no_cuentan() {
        let text = "abcdef12\n## Decisiones fuera del ticket\nNinguna.\n";
        assert_eq!(
            report_problems(Some(text), MOSTRADO, Some(CORTO), false, None),
            Vec::<String>::new()
        );
    }

    #[test]
    fn relleno_sin_tocar_da_un_problema_por_seccion() {
        let mut text = format!("{CORTO}\n\n## {DECISIONES}\nNinguna.\n");
        for (seccion, marcador) in MARCADORES_PLANTILLA {
            if *seccion == DECISIONES {
                continue;
            }
            text.push_str(&format!("\n## {seccion}\n\n{marcador}\n"));
        }
        let problems = report_problems(Some(&text), MOSTRADO, Some(CORTO), false, None);
        assert_eq!(problems.len(), MARCADORES_PLANTILLA.len(), "{problems:?}");
        for (seccion, _) in MARCADORES_PLANTILLA {
            assert!(problems.iter().any(|p| p.contains(seccion)), "{problems:?}");
        }
    }

    #[test]
    fn reporte_sin_marcadores_no_tiene_problemas() {
        let mut text = format!("{CORTO}\n\n## {DECISIONES}\nNinguna.\n");
        for (seccion, _) in MARCADORES_PLANTILLA {
            if *seccion == DECISIONES {
                continue;
            }
            text.push_str(&format!("\n## {seccion}\n\nContenido real.\n"));
        }
        assert_eq!(
            report_problems(Some(&text), MOSTRADO, Some(CORTO), false, None),
            Vec::<String>::new()
        );
    }
}
