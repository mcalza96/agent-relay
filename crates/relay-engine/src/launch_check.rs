//! RUST-60: the launch checks of `dev_worktree` `prepare`, ported from
//! `worktree/delivery.py` (`_exigir_fila_lanzable`,
//! `_exigir_predecesores_cerrados`). Messages keep the Python wording: PMs
//! read them in the launch notice.

#![forbid(unsafe_code)]

use crate::lanzables::deps_crudos;
use crate::proyeccion::rutas::glob_simple;
use crate::proyeccion::{estado_escrito, filas_status};
use crate::puente_plan::plan_oportunidades;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Written states a launch refuses (`deferred`/`dropped` by hand, `closed` synced from main).
const NOT_LAUNCHABLE: [&str; 3] = ["deferred", "dropped", "closed"];

/// An owner exception cited in the row: `[decisión-dueño] M-NNN` or `decisiones/<file>.md`.
#[must_use]
pub fn cites_exception(text: &str) -> bool {
    let lower = text.to_lowercase();
    let decision = [
        "[decisión-dueño]",
        "[decision-dueño]",
        "[decisión-dueno]",
        "[decision-dueno]",
    ];
    for marca in decision {
        let mut desde = 0;
        while let Some(i) = lower[desde..].find(marca) {
            let resto = lower[desde + i + marca.len()..].trim_start();
            if resto.starts_with("m-") && resto[2..].starts_with(|c: char| c.is_ascii_digit()) {
                return true;
            }
            desde += i + marca.len();
        }
    }
    lower.match_indices("decisiones/").any(|(i, _)| {
        let resto = &lower[i + "decisiones/".len()..];
        let nombre: String = resto
            .chars()
            .take_while(|c| c.is_alphanumeric() || "_./-".contains(*c))
            .collect();
        nombre.len() > 3 && nombre.ends_with(".md")
    })
}

/// A message or decision reference (`M-3002`, `D-24`): never a predecessor.
fn is_reference(dep: &str) -> bool {
    let mut partes = dep.splitn(2, '-');
    let (Some(p), Some(n)) = (partes.next(), partes.next()) else {
        return false;
    };
    (p.eq_ignore_ascii_case("m") || p.eq_ignore_ascii_case("d"))
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
}

fn cell(celdas: &[String], i: usize) -> &str {
    celdas.get(i).map(String::as_str).unwrap_or("")
}

/// The launch refusal for `ticket`, or `None` when it may launch.
///
/// Predecessors first (over every own row): a cited owner exception admits
/// them, references are not predecessors, and a predecessor with no row
/// anywhere is fail-closed. Then one row in `epic-*/STATUS.md` is required
/// (none and several refuse); `retry` skips the state, never the single row.
#[must_use]
pub fn refusal(gestion: &Path, ticket: &str, linea: Option<&str>, retry: bool) -> Option<String> {
    let filas = filas_status(gestion);
    let mut by_ticket: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (_, id, celdas) in &filas {
        by_ticket
            .entry(id.clone())
            .or_default()
            .push(celdas.clone());
    }
    let own = by_ticket.get(ticket).cloned().unwrap_or_default();
    let written = |c: &[String]| estado_escrito(cell(c, 3));
    if !own.is_empty() && !own.iter().any(|c| cites_exception(&c.join(" "))) {
        // Closed rows, archived tickets and predecessors integrated in the
        // request's open line (`plan.oportunidades`, the launchables' view).
        let closed: BTreeSet<String> = plan_oportunidades(&json!({
            "filas": filas.iter().map(|(e, t, c)| json!([e, t, c])).collect::<Vec<_>>(),
            "gestion": gestion.to_string_lossy(),
            "entry": {"linea": linea},
        }))
        .ok()
        .and_then(|v| {
            v.get("cerrados").and_then(Value::as_array).map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
        })
        .unwrap_or_default();
        let deps: BTreeSet<String> = own
            .iter()
            .flat_map(|c| deps_crudos(cell(c, 2), ticket))
            .filter(|d| !is_reference(d))
            .collect();
        if let Some(d) = deps
            .iter()
            .find(|d| !by_ticket.contains_key(*d) && !closed.contains(*d))
        {
            return Some(format!("dependencia inexistente {d}: corrige la fila"));
        }
        let open: Vec<&str> = deps
            .iter()
            .filter(|d| !closed.contains(*d))
            .map(String::as_str)
            .collect();
        if !open.is_empty() {
            return Some(format!(
                "{ticket} no se lanza: predecesor abierto {}; cita [decisión-dueño] M-NNN o \
                 decisiones/<archivo>.md en la fila, o espera a que cierre",
                open.join(", ")
            ));
        }
    }
    if !has_status(gestion) {
        return None;
    }
    match own.len() {
        0 => {
            return Some(format!(
                "agrega la fila de {ticket} en epic-*/STATUS.md antes de lanzar"
            ))
        }
        1 => {}
        n => {
            return Some(format!(
                "{ticket} tiene {n} filas en epic-*/STATUS.md; lanzar exige una sola"
            ))
        }
    }
    if retry {
        return None;
    }
    written(&own[0])
        .filter(|e| NOT_LAUNCHABLE.contains(&e.as_str()))
        .map(|e| {
            format!(
                "la fila de {ticket} está en «{e}»; no es lanzable \
                 (deferred/dropped son a mano, closed se deriva de main)"
            )
        })
}

/// Whether any `epic-*/STATUS.md` exists (fixtures without a gestion skip the row check).
fn has_status(gestion: &Path) -> bool {
    std::fs::read_dir(gestion).is_ok_and(|rd| {
        rd.filter_map(Result::ok).any(|e| {
            e.file_name().to_string_lossy().starts_with("epic-")
                && e.path().join("STATUS.md").is_file()
        })
    })
}

/// The ticket of a request: its field, else the id prefix before `--`.
#[must_use]
pub fn ticket_of(id: &str, ticket: Option<&str>) -> String {
    ticket.filter(|t| !t.is_empty()).map_or_else(
        || id.split("--").next().unwrap_or("").to_string(),
        str::to_string,
    )
}

/// The launch refusal when the ticket already runs elsewhere: the open
/// pedido or the live dev session, named so nobody launches blind twice.
/// `None` when the ticket is free. Short, with the id, like the old
/// `lanzar` message it replaces.
#[must_use]
pub fn live_refusal(ticket: &str, pedido: Option<&str>, sesion: Option<&str>) -> Option<String> {
    let pedido = pedido.filter(|p| !p.is_empty());
    let sesion = sesion.filter(|s| !s.is_empty());
    let detalle = match (pedido, sesion) {
        (Some(p), Some(s)) => format!("{p} con dev vivo {s}"),
        (Some(p), None) => format!("{p} no observable"),
        (None, Some(s)) => format!("dev vivo {s}"),
        (None, None) => return None,
    };
    Some(format!(
        "en cola, no reintentes, mira inbox/.lanzar/log (ticket {ticket} abierto: {detalle})"
    ))
}

/// `request.check_duplicado`: `{ticket, pedido_abierto?, sesion_viva?}` → `{error}` (null when free).
pub fn op_check_duplicado(payload: &Value) -> Result<Value, String> {
    let ticket = payload.get("ticket").and_then(Value::as_str).unwrap_or("");
    let pedido = payload.get("pedido_abierto").and_then(Value::as_str);
    let sesion = payload.get("sesion_viva").and_then(Value::as_str);
    Ok(json!({"error": live_refusal(ticket, pedido, sesion)}))
}

/// Row-creation data when the ticket has no STATUS row: the `status.py alta`
/// inputs, so the caller creates it instead of refusing. `None` with a row
/// (never duplicates) or without any STATUS table (fixtures skip the check,
/// like `refusal`).
#[must_use]
pub fn falta_fila(gestion: &Path, ticket: &str) -> Option<Value> {
    if !has_status(gestion) || ticket.is_empty() {
        return None;
    }
    if filas_status(gestion).iter().any(|(_, id, _)| id == ticket) {
        return None;
    }
    Some(json!({"ticket": ticket, "titulo": titulo_ticket(gestion, ticket)}))
}

/// Title of the ticket file (`epic-*/tickets/{T}.md`, first `#` line without
/// the id prefix): the `status.py alta` title; the id itself when unreadable.
fn titulo_ticket(gestion: &Path, ticket: &str) -> String {
    let patron = gestion.join("epic-*");
    let mut rutas: Vec<_> = glob_simple(&patron)
        .unwrap_or_default()
        .iter()
        .map(|e| e.join("tickets").join(format!("{ticket}.md")))
        .filter(|r| r.is_file())
        .collect();
    rutas.sort();
    let texto = rutas
        .first()
        .and_then(|r| std::fs::read_to_string(r).ok())
        .unwrap_or_default();
    let titulo = texto
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with('#'))
        .map_or_else(
            || ticket.to_string(),
            |l| l.trim_start_matches('#').trim().to_string(),
        );
    let sin_id = titulo
        .strip_prefix(ticket)
        .map_or_else(|| titulo.clone(), |r| r.trim().to_string());
    let limpio = sin_id
        .trim_start_matches(['·', '-', ':', ' '])
        .trim()
        .to_string();
    if limpio.is_empty() {
        ticket.to_string()
    } else {
        limpio
    }
}

/// `request.check_launch`: `{gestion, id, ticket?, linea?, retry?}` → `{error}` (null when it may launch).
pub fn op_check_launch(payload: &Value) -> Result<Value, String> {
    let gestion = payload
        .get("gestion")
        .and_then(Value::as_str)
        .ok_or_else(|| "request.check_launch: missing `gestion`".to_string())?;
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
    let ticket = ticket_of(id, payload.get("ticket").and_then(Value::as_str));
    if ticket.is_empty() {
        return Ok(json!({"error": null, "sin_fila": null}));
    }
    let retry = payload
        .get("retry")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let linea = payload
        .get("linea")
        .and_then(Value::as_str)
        .filter(|l| !l.is_empty());
    let raiz = Path::new(gestion);
    Ok(
        json!({"error": refusal(raiz, &ticket, linea, retry), "sin_fila": falta_fila(raiz, &ticket)}),
    )
}

/// Gate row inputs of the mechanical check, gathered caller-side from
/// `gates.jsonl` (the single `verde` predicate decides over them).
#[derive(Debug, Clone, Default)]
pub struct FilaMecanica {
    /// Row start (`inicio`): the latest row of the head decides.
    pub inicio: String,
    /// Book result (`resultado`).
    pub resultado: String,
    /// Gated head (`sha`).
    pub sha: String,
    /// Skipped counts (`sin`).
    pub sin: Vec<String>,
    /// Gate mode (`modo`).
    pub modo: Option<String>,
    /// `"tests" in fila` (for `verde`).
    pub tiene_tests: bool,
    /// `fila["tests"] is None` (for `verde`).
    pub tests_nulo: bool,
    /// Inherited-red overlap (`_cruza_completa_pre_fix`, for `verde`).
    pub cruza: bool,
    /// No named failing test: a test red is never mechanical.
    pub fallos_vacios: bool,
    /// Red phase from the row's log (`[fase-roja]`), if any.
    pub fase: Option<String>,
}

/// Whether `fase` is one of the mechanical phases: exact or cut to the 120
/// characters `[fase-roja]` keeps, either way.
fn es_mecanica(fase: &str, mecanicas: &[String]) -> bool {
    let fase = fase.trim();
    if fase.is_empty() {
        return false;
    }
    mecanicas.iter().any(|m| {
        let m = m.trim();
        !m.is_empty() && (m == fase || fase.contains(m) || m.contains(fase))
    })
}

/// The mechanical refusal of a relaunch (PM-MECHANICAL-BY-CODE 2), or `None`
/// when it may launch.
///
/// A green head without delivery is delivered by the PM from its worktree,
/// never relaunched; a red whose only failing phase the project declares
/// mechanical (`[retoque] fases`) is fixed with `retocar`. Anything else
/// (delivered, unknown, infra red, test red, non-mechanical phase) launches.
/// An empty head or attempt fails open: nothing mechanical is known.
#[must_use]
pub fn rechazo_mecanico(
    root: &str,
    intento: &str,
    cabeza: &str,
    entregado: bool,
    filas: &[FilaMecanica],
    mecanicas: &[String],
) -> Option<String> {
    if intento.is_empty() || cabeza.is_empty() {
        return None;
    }
    let ultima = filas
        .iter()
        .filter(|f| f.sha == cabeza)
        .max_by_key(|f| f.inicio.clone())?;
    if relay_gate::verdict::es_verde(
        &ultima.resultado,
        Some(&ultima.sha),
        &ultima.sin,
        ultima.modo.as_deref(),
        ultima.tiene_tests,
        ultima.tests_nulo,
        ultima.cruza,
    ) {
        if entregado {
            return None;
        }
        let corto = &cabeza[..12.min(cabeza.len())];
        return Some(format!(
            "el intento {intento} dejó {corto} en verde sin entregar: entrega tú desde su \
             worktree: `relay dev_worktree entregar {root} --pedido {intento} --commit {cabeza}`"
        ));
    }
    if !relay_gate::verdict::es_rojo(&ultima.resultado) || !ultima.fallos_vacios || entregado {
        return None;
    }
    let fase = ultima.fase.as_deref().unwrap_or("");
    if !es_mecanica(fase, mecanicas) {
        return None;
    }
    Some(format!(
        "el intento {intento} solo falla en fase mecánica ({fase}): retoque mecánico: \
         `relay dev_worktree retocar {root} --pedido {intento}`"
    ))
}

/// `request.check_mecanico`: `{root, intento, cabeza, entregado, filas,
/// mecanicas}` → `{"rechazo": str|null}`.
pub fn op_check_mecanico(payload: &Value) -> Result<Value, String> {
    let texto = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let lista = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let filas: Vec<FilaMecanica> = payload
        .get("filas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|f| FilaMecanica {
                    inicio: texto(f, "inicio"),
                    resultado: texto(f, "resultado"),
                    sha: texto(f, "sha"),
                    sin: lista(f, "sin"),
                    modo: f.get("modo").and_then(Value::as_str).map(str::to_string),
                    tiene_tests: f
                        .get("tiene_tests")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    tests_nulo: f
                        .get("tests_nulo")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    cruza: f.get("cruza").and_then(Value::as_bool).unwrap_or(false),
                    fallos_vacios: f
                        .get("fallos_vacios")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    fase: f.get("fase").and_then(Value::as_str).map(str::to_string),
                })
                .collect()
        })
        .unwrap_or_default();
    let mecanicas: Vec<String> = payload
        .get("mecanicas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "rechazo": rechazo_mecanico(
            payload.get("root").and_then(Value::as_str).unwrap_or(""),
            payload.get("intento").and_then(Value::as_str).unwrap_or(""),
            payload.get("cabeza").and_then(Value::as_str).unwrap_or(""),
            payload.get("entregado").and_then(Value::as_bool).unwrap_or(false),
            &filas,
            &mecanicas,
        ),
    }))
}
