//! RUST-60: the launch checks of `dev_worktree` `prepare`, ported from
//! `worktree/delivery.py` (`_exigir_fila_lanzable`,
//! `_exigir_predecesores_cerrados`). Messages keep the Python wording: PMs
//! read them in the launch notice.

#![forbid(unsafe_code)]

use crate::lanzables::deps_crudos;
use crate::proyeccion::rutas::glob_simple;
use crate::proyeccion::{estado_escrito, filas_status};
use crate::puente_plan::plan_oportunidades;
use relay_git::arbol::Git;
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

/// The `**Madre:**` header marker: the single reader lives in
/// [`madre_en_texto`].
const MADRE_MARCA: &str = "**Madre:**";

/// Whether the ticket text declares `estado: semilla` in its header (before
/// the first `##` section): a seed with nothing to implement yet, detailed
/// when someone closes the gap it waits for.
fn es_semilla_texto(texto: &str) -> bool {
    for linea in texto.lines() {
        let t = linea.trim();
        if t.starts_with("##") {
            break;
        }
        if let Some((clave, valor)) = t.split_once(':') {
            if clave.trim().eq_ignore_ascii_case("estado")
                && valor.trim().eq_ignore_ascii_case("semilla")
            {
                return true;
            }
        }
    }
    false
}

/// `(seeds, child place by ticket)`: one scan of `epic-*/tickets/*.md`.
///
/// Seeds declare `estado: semilla` in the header; a child place is the
/// 1-based position of the ticket among the ids sharing its `**Madre:**`.
#[must_use]
pub fn mapa_orden(gestion: &Path) -> (BTreeSet<String>, BTreeMap<String, (usize, String)>) {
    let mut semillas = BTreeSet::new();
    let mut madres: BTreeMap<String, (String, String)> = BTreeMap::new();
    let patron = gestion.join("epic-*");
    for epica in crate::proyeccion::rutas::glob_simple(&patron).unwrap_or_default() {
        let dir = epica.join("tickets");
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut nombres: Vec<_> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "md"))
            .collect();
        nombres.sort();
        for ruta in nombres {
            let Some(id) = ruta
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let Ok(texto) = std::fs::read_to_string(&ruta) else {
                continue;
            };
            if es_semilla_texto(&texto) {
                semillas.insert(id.clone());
            }
            if let Some((madre_id, madre_ruta)) = madre_en_texto(&texto) {
                madres.insert(id, (madre_id, madre_ruta));
            }
        }
    }
    let mut por_madre: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut ruta_por_madre: BTreeMap<String, String> = BTreeMap::new();
    for (id, (madre_id, madre_ruta)) in &madres {
        por_madre
            .entry(madre_id.clone())
            .or_default()
            .push(id.clone());
        ruta_por_madre
            .entry(madre_id.clone())
            .or_insert_with(|| madre_ruta.clone());
    }
    let mut lugares: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for (madre_id, ids) in &por_madre {
        let ruta = ruta_por_madre
            .get(madre_id)
            .cloned()
            .unwrap_or_else(|| madre_id.clone());
        let mut ids = ids.clone();
        ids.sort();
        for (i, id) in ids.iter().enumerate() {
            lugares.insert(id.clone(), (i + 1, ruta.clone()));
        }
    }
    (semillas, lugares)
}

/// Whether `ticket` is a seed (`estado: semilla` in its header).
#[must_use]
pub fn es_semilla(gestion: &Path, ticket: &str) -> bool {
    mapa_orden(gestion).0.contains(ticket)
}

/// `(position, mother route)` of `ticket` among the ids sharing its
/// `**Madre:**` mother id; `None` when the ticket declares no mother.
#[must_use]
pub fn lugar_entre_hermanos(gestion: &Path, ticket: &str) -> Option<(usize, String)> {
    mapa_orden(gestion).1.remove(ticket)
}

/// The seed/out-of-order refusal for `ticket` (`None` when it may launch):
/// a seed header, or a non-first sibling with an empty `Depende` cell.
/// `retry` never skips either rule.
#[must_use]
pub fn rechazo_orden(gestion: &Path, ticket: &str, depende: &str) -> Option<String> {
    let (semillas, lugares) = mapa_orden(gestion);
    if semillas.contains(ticket) {
        return Some(format!(
            "{ticket} es semilla: detalla el ticket y borra `estado: semilla` antes de lanzar"
        ));
    }
    let (n, madre) = lugares.get(ticket)?;
    if *n > 1 && deps_crudos(depende, ticket).is_empty() {
        return Some(format!(
            "{ticket} es hijo {n} de {madre}: declara Depende (al menos el hermano anterior)"
        ));
    }
    None
}

/// The launch refusal for `ticket`, or `None` when it may launch.
///
/// One row in `epic-*/STATUS.md` is required (none and several refuse),
/// then seeds and out-of-order children refuse, then predecessors (over
/// every own row): a cited owner exception admits them, references are
/// not predecessors, and a predecessor with no row anywhere is
/// fail-closed. `retry` skips the written state, never the rules above.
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
    // Seeds and out-of-order children refuse before the row state: the
    // written state below is the only rule `retry` skips.
    if let Some(motivo) = rechazo_orden(gestion, ticket, cell(&own[0], 2)) {
        return Some(motivo);
    }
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
        // The written cell lags since nothing syncs STATUS anymore
        // (SWEEP-OFF): a predecessor whose delivery is integrated in main
        // is closed by derivation, like the launchables see it.
        let recibos = crate::proyeccion::leer_recibos(&gestion.join("inbox"));
        // A dropped predecessor no longer exists as work: it never closes
        // by delivery (2026-12-09: RUST-90-HARNESS dropped premise-false
        // held RUST-91C).
        let dropped = |d: &str| {
            by_ticket.get(d).is_some_and(|rows| {
                rows.iter()
                    .all(|c| written(c).as_deref() == Some("dropped"))
            })
        };
        let open: Vec<&str> = deps
            .iter()
            .filter(|d| !closed.contains(*d))
            .filter(|d| !dropped(d))
            .filter(|d| {
                crate::proyeccion::tickets::derivacion(
                    d,
                    &recibos,
                    &crate::proyeccion::CliDiffs,
                    gestion,
                ) != crate::proyeccion::tickets::Derivacion::Cerrada
            })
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

/// Mother of a ticket: the id whose route its file declares in
/// `**Madre:** `<ruta>``. `None` without such a declaration or when the
/// ticket file cannot be read (fixtures and motherless tickets launch as
/// before, for `LANZAR-SEMILLA-Y-CADENA` reuse).
#[must_use]
pub fn madre_de(gestion: &Path, ticket: &str) -> Option<String> {
    if ticket.is_empty() {
        return None;
    }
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
        .and_then(|r| std::fs::read_to_string(r).ok())?;
    madre_en_texto(&texto).map(|(id, _)| id)
}

/// Children of a mother ticket: every `epic-*/tickets/*.md` (id by file
/// name) whose `**Madre:** `<ruta>`` points at `ticket`'s route. Sorted,
/// deduplicated. A `X-` prefix alone never makes a mother (GATE-MOTIVO vs
/// GATE-MOTIVO-OCUPADO, PY-CUT-GATE vs PY-CUT-GATE-R1, OBSERVA vs
/// OBSERVA-TABLA): only the `**Madre:**` declaration counts.
#[must_use]
pub fn hijos(gestion: &Path, ticket: &str) -> Vec<String> {
    if ticket.is_empty() {
        return Vec::new();
    }
    let mut hijos = Vec::new();
    let patron = gestion.join("epic-*");
    for epica in glob_simple(&patron).unwrap_or_default() {
        let dir = epica.join("tickets");
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entrada in rd.filter_map(Result::ok) {
            let ruta = entrada.path();
            if ruta.extension().is_none_or(|e| e != "md") {
                continue;
            }
            let id = ruta
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if id.is_empty() || id == ticket {
                continue;
            }
            let Ok(texto) = std::fs::read_to_string(&ruta) else {
                continue;
            };
            if madre_en_texto(&texto).map(|(id, _)| id).as_deref() == Some(ticket) {
                hijos.push(id);
            }
        }
    }
    hijos.sort();
    hijos.dedup();
    hijos
}

/// The mother declared in a ticket file's `**Madre:** `<ruta>`` header line
/// (before the first `##`), if any: `(id, ruta)`. The route identifies the
/// mother by file stem (`epic-x/tickets/MADRE.md` → `MADRE`); a trailing
/// `·` field separator and surrounding backticks are stripped. Single
/// reader of `**Madre:**` for `ENCARGO-OBJETO-CERRABLE` and
/// `LANZAR-SEMILLA-Y-CADENA`.
#[must_use]
pub fn madre_en_texto(texto: &str) -> Option<(String, String)> {
    for linea in texto.lines() {
        if linea.trim().starts_with("##") {
            break;
        }
        let Some(i) = linea.find(MADRE_MARCA) else {
            continue;
        };
        let mut resto = linea[i + MADRE_MARCA.len()..].trim();
        if let Some((antes, _)) = resto.split_once('·') {
            resto = antes.trim();
        }
        let ruta = if resto.contains('`') {
            let inicio = resto.find('`')?;
            let fin = resto[inicio + 1..].find('`')?;
            resto[inicio + 1..inicio + 1 + fin].trim()
        } else {
            resto.trim()
        };
        if ruta.is_empty() {
            continue;
        }
        let nombre = ruta.rsplit('/').next().unwrap_or(ruta);
        let id = nombre.strip_suffix(".md").unwrap_or(nombre).trim();
        if id.is_empty() {
            continue;
        }
        return Some((id.to_string(), ruta.to_string()));
    }
    None
}

/// The refusal of `ticket:X` as an encargo object, or `None` when it may
/// still close.
///
/// A mother never closes (requests launch with a child's id, so the motor
/// would remember and escalate forever); a ticket without a row cannot be
/// launched either (reuses [`falta_fila`]); a row in `dropped` or `closed`
/// will see no new request. `None` without any STATUS table: fixtures
/// without a gestion accept as before.
#[must_use]
pub fn rechazo_objeto(gestion: &Path, ticket: &str) -> Option<String> {
    if ticket.is_empty() || !has_status(gestion) {
        return None;
    }
    let hijos = hijos(gestion, ticket);
    if !hijos.is_empty() {
        return Some(format!(
            "--objeto ticket:{ticket}: {ticket} es madre de {}: usa --objeto ticket:<hijo>",
            hijos.join(", ")
        ));
    }
    if falta_fila(gestion, ticket).is_some() {
        return Some(format!(
            "--objeto ticket:{ticket}: sin fila en epic-*/STATUS.md; \
             agrega la fila antes de encargar"
        ));
    }
    let estados: Vec<String> = filas_status(gestion)
        .into_iter()
        .filter(|(_, id, _)| id == ticket)
        .filter_map(|(_, _, celdas)| estado_escrito(cell(&celdas, 3)))
        .collect();
    if !estados.is_empty() && estados.iter().all(|e| e == "dropped" || e == "closed") {
        return Some(format!(
            "--objeto ticket:{ticket}: la fila de {ticket} está en «{}»; ya no habrá pedido nuevo",
            estados[0]
        ));
    }
    None
}

/// Whether `ticket` exists in the gestion: a STATUS row or a ticket file
/// under `epic-*/tickets/` (COMPROMISO C4, for the `[bloqueo]` object rule).
#[must_use]
pub fn existe_ticket(gestion: &Path, ticket: &str) -> bool {
    if ticket.is_empty() {
        return false;
    }
    if filas_status(gestion).iter().any(|(_, id, _)| id == ticket) {
        return true;
    }
    glob_simple(&gestion.join("epic-*"))
        .unwrap_or_default()
        .iter()
        .any(|ruta| ruta.join("tickets").join(format!("{ticket}.md")).is_file())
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

/// Gate row inputs of the mechanical check, read inside the op from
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

/// `request.check_mecanico`: `{root, ticket, intento, proyecto}` →
/// `{"rechazo": str|null}`.
///
/// Reads the receipts, the gate rows and the `[retoque]` phases itself;
/// the Python caller is a 2-3 line bridge (Python is frozen).
pub fn op_check_mecanico(payload: &Value) -> Result<Value, String> {
    let texto = |k: &str| {
        payload
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let root = texto("root");
    let intento = texto("intento");
    let proyecto = texto("proyecto");
    if intento.is_empty() {
        return Ok(json!({ "rechazo": Value::Null }));
    }
    let (cabeza, entregado) = cabeza_y_entrega(&root, &intento, &proyecto);
    if cabeza.is_empty() {
        return Ok(json!({ "rechazo": Value::Null }));
    }
    let filas = filas_mecanicas(&root, &proyecto, &cabeza);
    let mecanicas = fases_retoque(&proyecto);
    Ok(json!({
        "rechazo": rechazo_mecanico(&root, &intento, &cabeza, entregado, &filas, &mecanicas),
    }))
}

/// Delivered head of the attempt and whether it was delivered: the receipt
/// carries both (`commit`, else `sha`; `status == delivered`). Without a
/// head in the receipt, the tip of the attempt's branch resolves it
/// (the old caller-side git fallback, now inside). Fail open on anything
/// unknown: an empty head refuses nothing.
fn cabeza_y_entrega(root: &str, intento: &str, proyecto: &str) -> (String, bool) {
    let raiz = Path::new(root);
    let recibo = relay_request::recibos::recibos_con_ruta(raiz)
        .into_iter()
        .find(|(id, _, _)| id == intento)
        .map(|(_, _, datos)| datos);
    let Some(datos) = recibo else {
        return (String::new(), false);
    };
    let campo = |k: &str| {
        datos
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let entregado = campo("status") == "delivered";
    let mut cabeza = campo("commit");
    if cabeza.is_empty() {
        cabeza = campo("sha");
    }
    if cabeza.is_empty() && !proyecto.is_empty() {
        let rama = {
            let directa = campo("branch");
            if !directa.is_empty() {
                directa
            } else {
                campo("rama")
            }
        };
        if !rama.is_empty() {
            let referencia = "refs/heads/".to_string() + &rama;
            let args = ["rev-parse", referencia.as_str()];
            cabeza = relay_git::arbol::GitCli
                .correr(Path::new(proyecto), &args)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
        }
    }
    (cabeza, entregado)
}

/// Mechanical `[retoque]` phases declared by the project; empty on a broken
/// or missing config (nothing is ever refused without declared phases).
fn fases_retoque(proyecto: &str) -> Vec<String> {
    relay_config::proyecto::leer(Path::new(proyecto))
        .ok()
        .and_then(|cfg| cfg.retoque)
        .map(|r| r.fases)
        .unwrap_or_default()
}

/// Gate rows of the head, read here from the project's `gates.jsonl`
/// (same reader as the delivery notice: skip broken lines).
fn filas_mecanicas(root: &str, proyecto: &str, cabeza: &str) -> Vec<FilaMecanica> {
    let _ = root;
    let ruta = relay_config::gestion_declarada(Path::new(proyecto))
        .join(".sesiones")
        .join("gates.jsonl");
    let nombre = Path::new(proyecto)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let texto = match std::fs::read_to_string(&ruta) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let todas: Vec<Value> = texto
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    todas
        .iter()
        .filter(|f| {
            f.get("proyecto").and_then(Value::as_str) == Some(nombre.as_str())
                && f.get("sha").and_then(Value::as_str) == Some(cabeza)
        })
        .map(|f| fila_mecanica(f, &todas))
        .collect()
}

/// One gate row as the check reads it.
fn fila_mecanica(fila: &Value, todas: &[Value]) -> FilaMecanica {
    let texto = |k: &str| {
        fila.get(k)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let sin: Vec<String> = fila
        .get("sin")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let fallos_vacios = fila
        .get("fallos")
        .is_none_or(|v| v.as_array().is_none_or(std::vec::Vec::is_empty));
    FilaMecanica {
        inicio: texto("inicio"),
        resultado: texto("resultado"),
        sha: texto("sha"),
        sin,
        modo: fila.get("modo").and_then(Value::as_str).map(str::to_string),
        tiene_tests: fila.get("tests").is_some(),
        tests_nulo: fila.get("tests").is_none_or(Value::is_null),
        cruza: cruza_completa(fila, todas),
        fallos_vacios,
        fase: fase_roja_de(fila),
    }
}

/// Inherited-red overlap (`_cruza_completa_pre_fix` in Python): a complete
/// row without `salida_por_hilo` whose interval overlaps another complete
/// row's. The row excludes itself by `sha` + `inicio`.
fn cruza_completa(fila: &Value, todas: &[Value]) -> bool {
    if fila
        .get("salida_por_hilo")
        .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
    {
        return false;
    }
    if fila.get("modo").and_then(Value::as_str) != Some("completa") {
        return false;
    }
    let Some((a, b)) = intervalo_gate(fila) else {
        return false;
    };
    let propia = (
        fila.get("sha").and_then(Value::as_str).unwrap_or(""),
        fila.get("inicio").and_then(Value::as_str).unwrap_or(""),
    );
    todas
        .iter()
        .filter(|o| o.get("modo").and_then(Value::as_str) == Some("completa"))
        .filter_map(|o| {
            intervalo_gate(o).map(|(ini, fin)| {
                (
                    (
                        o.get("sha").and_then(Value::as_str).unwrap_or(""),
                        o.get("inicio").and_then(Value::as_str).unwrap_or(""),
                    ),
                    ini,
                    fin,
                )
            })
        })
        .any(|(clave, ini, fin)| clave != propia && a <= fin && ini <= b)
}

/// `[inicio, inicio + duracion_s + espera_s]` of a row; `None` when the row
/// carries no usable start or durations (the old code summed `espera_s`
/// into the run: upper bound, fails closed).
fn intervalo_gate(fila: &Value) -> Option<(f64, f64)> {
    let a = epoch_segundos(fila.get("inicio")?.as_str()?)?;
    let dur = fila.get("duracion_s")?.as_f64()?;
    let espera = fila.get("espera_s").and_then(Value::as_f64).unwrap_or(0.0);
    Some((a, a + dur + espera))
}

/// Epoch seconds of an ISO-8601 start (`fromisoformat` output, `Z` or numeric
/// offset, optional fraction); `None` on anything else.
pub(crate) fn epoch_segundos(inicio: &str) -> Option<f64> {
    let (fecha, resto) = inicio.split_once('T')?;
    let mut f = fecha.split('-');
    let (anio, mes, dia): (i64, i64, i64) = (
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
        f.next()?.parse().ok()?,
    );
    let (hora, resto) = match resto.split_once(['+', '-', 'Z']) {
        Some((h, _)) => (h, &resto[h.len()..]),
        None => (resto, ""),
    };
    let mut t = hora.split(':');
    let (hh, mm): (i64, i64) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    let seg: f64 = t.next()?.parse().ok()?;
    let compensacion: f64 = if resto.is_empty() || resto == "Z" {
        0.0
    } else {
        let signo = if resto.starts_with('-') { -1.0 } else { 1.0 };
        let cuerpo = &resto[1..];
        let (oh, om) = match cuerpo.split_once(':') {
            Some((h, m)) => (h.parse::<f64>().ok()?, m.parse::<f64>().ok()?),
            None if cuerpo.len() == 4 => (
                cuerpo[..2].parse::<f64>().ok()?,
                cuerpo[2..].parse::<f64>().ok()?,
            ),
            None => (cuerpo.parse::<f64>().ok()?, 0.0),
        };
        signo * (oh * 3600.0 + om * 60.0)
    };
    let dias = relay_core::entorno::dias_desde_civil_checked(anio, mes, dia)?;
    Some(dias as f64 * 86400.0 + hh as f64 * 3600.0 + mm as f64 * 60.0 + seg - compensacion)
}

/// Days since 1970-01-01 (Hinnant's civil calendar); `None` on out-of-range input.
/// Red phase from the row's log (`[fase-roja]`), if any.
fn fase_roja_de(fila: &Value) -> Option<String> {
    let ruta = fila.get("log")?.as_str()?;
    if std::fs::metadata(ruta).ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let contenido = std::fs::read_to_string(ruta).ok()?;
    relay_gate::verdict::fase_roja(&contenido).map(str::to_string)
}
