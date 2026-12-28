//! The launch checks of `dev_worktree` `prepare`. The supervisor reads their
//! messages in the launch notice.

#![forbid(unsafe_code)]

use relay_core::status_table::board_rows;
use relay_engine_base::lanzables::deps::{deps_crudos, sin_lanzar};
use relay_engine_base::lanzables::espera::{espera, minutos_de_instante, Espera};
use relay_engine_base::lanzables::motivo::Motivo;
use relay_engine_base::proyeccion::rutas::glob_simple;
use relay_engine_base::proyeccion::status::estado_escrito;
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

/// Why a row holds its own launch: the «NO lanzar» mark or the first unmet
/// `espera:`. The one rule behind both `lanzables` and `relay inbox lanzar`.
#[must_use]
pub fn row_hold(cells: &str, waits: &[Espera]) -> Option<Motivo> {
    if sin_lanzar(cells) {
        return Some(Motivo::NoLanzar);
    }
    let detalle = espera(waits).0.into_iter().next()?;
    Some(Motivo::Espera { detalle })
}

/// The refusal of a new order for a `ticket` whose row holds its launch
/// ([`row_hold`]); `None` without a row, or when the row cites an owner
/// exception. Only a launch by hand reads the exception: a held row often
/// cites the very decision that holds it, so the motor never takes it. An
/// order already queued is never refused by a note added later.
#[must_use]
pub fn held_refusal(gestion: &Path, ticket: &str) -> Option<String> {
    let rows = board_rows(gestion);
    let mut own = rows.iter().filter(|(_, id, _)| id == ticket).peekable();
    own.peek()?;
    let view = crate::proyeccion::vista(gestion);
    let now = relay_core::entorno::Reloj::ahora(&relay_core::entorno::Sistema);
    let now = minutos_de_instante(now.as_str());
    let hold = own.find_map(|(_, _, cells)| {
        let text = cells.join(" ");
        if cites_exception(&text) {
            return None;
        }
        row_hold(&text, &view.resolve_waits(cell(cells, 2), now).0)
    })?;
    let remove = match hold {
        Motivo::NoLanzar => "la marca",
        _ => "la espera",
    };
    Some(format!(
        "{ticket} no se lanza: {}; quita {remove} de la fila, o cita en ella \
         [decisión-dueño] M-NNN o decisiones/<archivo>.md",
        hold.texto()
    ))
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

/// `(seeds, child place by ticket)` of [`mapa_orden`].
pub type MapaOrden = (BTreeSet<String>, BTreeMap<String, (usize, String)>);

/// `(seeds, child place by ticket)`: one scan of `epic-*/tickets/*.md`,
/// shared by the open [`crate::proyeccion::Pasada`] while no ticket file
/// changes.
///
/// Seeds declare `estado: semilla` in the header; a child place is the
/// 1-based position of the ticket among the ids sharing its `**Madre:**`.
#[must_use]
pub fn mapa_orden(gestion: &Path) -> MapaOrden {
    match crate::proyeccion::CacheDiffs::en_pasada(gestion) {
        Some(pasada) => {
            let huella = relay_engine_base::proyeccion::huella::tickets(gestion);
            (*pasada.orden(huella, || escanear_orden(gestion))).clone()
        }
        None => escanear_orden(gestion),
    }
}

/// The scan behind [`mapa_orden`].
fn escanear_orden(gestion: &Path) -> MapaOrden {
    relay_engine_base::proyeccion::conteo::anotar("mapa_orden", gestion);
    let mut semillas = BTreeSet::new();
    let mut madres: BTreeMap<String, (String, String)> = BTreeMap::new();
    let patron = gestion.join("epic-*");
    for epica in relay_engine_base::proyeccion::rutas::glob_simple(&patron).unwrap_or_default() {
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

/// Predecessors of `ticket` still open over the launch view: the STATUS
/// cell's dependencies and the ticket file's own declaration, filtered by
/// the very closed set `lanzables` reads ([`deps_fila`]). `conoce` is the
/// view's known set: a declared dependency that exists nowhere is a typo
/// ([`Rechazo::Inexistente`]), never a wait.
pub(crate) fn open_predecessors_in(
    cerradas: &BTreeSet<String>,
    conoce: &dyn Fn(&str) -> bool,
    gestion: &Path,
    ticket: &str,
    filas: &[(String, String, Vec<String>)],
) -> Vec<String> {
    let mut abiertos: BTreeSet<String> = BTreeSet::new();
    for (_, id, celdas) in filas {
        if id != ticket {
            continue;
        }
        abiertos.extend(
            relay_engine_base::lanzables::deps_fila(cell(celdas, 2), ticket, cerradas)
                .into_iter()
                .filter(|d| !is_reference(d)),
        );
    }
    abiertos.extend(
        crate::proyeccion::tickets::depende_declarada(gestion, ticket)
            .into_iter()
            .filter(|d| !cerradas.contains(d) && d != ticket && conoce(d)),
    );
    abiertos.into_iter().collect()
}

/// Why a launch is refused, as the one launch check reports it. The
/// launcher reads the same verdict to resolve a queued order's wait
/// (DEPENDIENTE-SE-LANZA-SOLO): [`Rechazo::Abiertos`] waits, anything else
/// is the usual block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rechazo {
    /// No STATUS row for the ticket.
    SinFila,
    /// More than one STATUS row: launching needs exactly one.
    VariasFilas(usize),
    /// Seed header or a non-first child with an empty `Depende`.
    Orden(String),
    /// A dependency id with no row, file or archive anywhere: a typo.
    Inexistente(String),
    /// Known predecessors still open, with the discarded subset of them
    /// resolved from the same launch view: the launcher's wait asks for
    /// both in the one verdict instead of rebuilding the view per order.
    Abiertos {
        abiertas: Vec<String>,
        descartadas: Vec<String>,
    },
    /// The written state is not launchable.
    Estado(String),
    /// The mockup the ticket declares is missing, unapproved or changed.
    Maqueta(String),
}

impl Rechazo {
    /// The exact message the launch prints for `ticket`.
    #[must_use]
    pub fn mensaje(&self, ticket: &str) -> String {
        match self {
            Self::SinFila => {
                format!("agrega la fila de {ticket} en epic-*/STATUS.md antes de lanzar")
            }
            Self::VariasFilas(n) => {
                format!("{ticket} tiene {n} filas en epic-*/STATUS.md; lanzar exige una sola")
            }
            Self::Orden(motivo) => motivo.clone(),
            Self::Inexistente(d) => format!("dependencia inexistente {d}: corrige la fila"),
            Self::Abiertos { abiertas, .. } => format!(
                "{ticket} no se lanza: predecesor abierto {}; cita [decisión-dueño] M-NNN o \
                 decisiones/<archivo>.md en la fila, o espera a que cierre",
                abiertas.join(", ")
            ),
            Self::Estado(e) => format!(
                "la fila de {ticket} está en «{e}»; no es lanzable \
                 (deferred/dropped son a mano, closed se deriva de main)"
            ),
            Self::Maqueta(motivo) => motivo.clone(),
        }
    }
}

/// The launch check of request `id` for `ticket`: the one verdict the tick
/// reads for its wait and its launch. A review request (`REV-…`) skips the
/// ordering rules of its ticket (seed, sibling order, predecessors) and needs
/// no board row: Depende orders the dev launch, and the delivery under review
/// already exists (REVISOR-SIN-DEPENDENCIA).
#[must_use]
pub fn rechazo_de_pedido(
    gestion: &Path,
    id: &str,
    ticket: Option<&str>,
    retry: bool,
) -> Option<Rechazo> {
    let ticket = ticket_of(id, ticket);
    if ticket.is_empty() {
        return None;
    }
    rechazo_de_con(
        gestion,
        &ticket,
        !crate::revisores::es_id_revision(id),
        retry,
    )
}

/// [`rechazo_de_pedido`] with the dependency ordering switchable: only a
/// review request turns it off, and it is the one place that reads it.
fn rechazo_de_con(gestion: &Path, ticket: &str, ordena: bool, retry: bool) -> Option<Rechazo> {
    let filas = board_rows(gestion);
    let mut by_ticket: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for (_, id, celdas) in &filas {
        by_ticket
            .entry(id.clone())
            .or_default()
            .push(celdas.clone());
    }
    let own = by_ticket.get(ticket).cloned().unwrap_or_default();
    if !has_status(gestion) {
        return None;
    }
    match own.len() {
        // The supervisor's own PR (`PO-<n>`) has no board row by design: its
        // reviews launch without one.
        0 if !ordena => return None,
        0 => return Some(Rechazo::SinFila),
        1 => {}
        n => return Some(Rechazo::VariasFilas(n)),
    }
    if ordena {
        // The approved-mockup gate goes with the ordering rules: a review
        // request (which skips them) never re-gates what the dev launch
        // already checked, and `retry` does not skip it either.
        if let Some(rechazo) = rechazo_maqueta(gestion, ticket) {
            return Some(rechazo);
        }
        // Seeds and out-of-order children refuse before the row state: the
        // written state below is the only rule `retry` skips.
        if let Some(motivo) = rechazo_orden(gestion, ticket, cell(&own[0], 2)) {
            return Some(Rechazo::Orden(motivo));
        }
        if !own.iter().any(|c| cites_exception(&c.join(" "))) {
            // The same dependency check `lanzables` words (DEPENDIENTE-SE-LANZA-SOLO):
            // the launch view's closed set, never a second copy of it.
            let vista = crate::proyeccion::vista(gestion);
            let deps: BTreeSet<String> = own
                .iter()
                .flat_map(|c| deps_crudos(cell(c, 2), ticket))
                .chain(crate::proyeccion::tickets::depende_declarada(
                    gestion, ticket,
                ))
                .filter(|d| !is_reference(d))
                .collect();
            if let Some(d) = deps.iter().find(|d| !vista.conoce(d)) {
                return Some(Rechazo::Inexistente(d.clone()));
            }
            let abiertos = open_predecessors_in(
                &vista.cerradas_para(),
                &|d| vista.conoce(d),
                gestion,
                ticket,
                &filas,
            );
            if !abiertos.is_empty() {
                let descartadas: Vec<String> = abiertos
                    .iter()
                    .filter(|d| vista.descartado(d))
                    .cloned()
                    .collect();
                return Some(Rechazo::Abiertos {
                    abiertas: abiertos,
                    descartadas,
                });
            }
        }
    }
    if retry {
        return None;
    }
    estado_escrito(cell(&own[0], 3))
        .filter(|e| NOT_LAUNCHABLE.contains(&e.as_str()))
        .map(Rechazo::Estado)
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

/// The `**Maqueta:**` header marker: the single reader lives in
/// [`maqueta_declarada_en_texto`].
const MAQUETA_MARCA: &str = "**Maqueta:**";

/// What a ticket's `**Maqueta:**` header declares: no marker at all, a
/// readable route, or a marker whose value is empty or illegible. The
/// gate must refuse the third case instead of treating it as absent.
enum MaquetaDeclarada {
    Ausente,
    Ruta(String),
    Ilegible,
}

/// Reads the `**Maqueta:**` value in `texto` (before the first `##`).
/// The value ends at the next field separator (`·` or the next
/// `**field**` marker); only backticks wrapping that value count, and
/// an unbalanced backtick inside it makes it illegible.
fn maqueta_declarada_en_texto(texto: &str) -> MaquetaDeclarada {
    for linea in texto.lines() {
        if linea.trim().starts_with("##") {
            break;
        }
        let Some(i) = linea.find(MAQUETA_MARCA) else {
            continue;
        };
        let resto = &linea[i + MAQUETA_MARCA.len()..];
        let mut fin = resto.len();
        if let Some(pos) = resto.find('·') {
            fin = fin.min(pos);
        }
        if let Some(pos) = resto.find("**") {
            fin = fin.min(pos);
        }
        let valor = resto[..fin].trim();
        if valor.is_empty() || valor.matches('`').count() % 2 == 1 {
            return MaquetaDeclarada::Ilegible;
        }
        if let Some(tras_apertura) = valor.strip_prefix('`') {
            let Some(cierre) = tras_apertura.find('`') else {
                return MaquetaDeclarada::Ilegible;
            };
            let despues = &tras_apertura[cierre + 1..];
            let ruta = tras_apertura[..cierre].trim();
            if ruta.is_empty() || (!despues.is_empty() && !despues.starts_with(char::is_whitespace))
            {
                return MaquetaDeclarada::Ilegible;
            }
            return MaquetaDeclarada::Ruta(ruta.to_string());
        }
        let ruta = valor.split_whitespace().next().unwrap_or("");
        if ruta.is_empty() || ruta.contains('`') {
            return MaquetaDeclarada::Ilegible;
        }
        return MaquetaDeclarada::Ruta(ruta.to_string());
    }
    MaquetaDeclarada::Ausente
}

/// The mockup route declared in a ticket text's `**Maqueta:**` header
/// line (before the first `##`), if readable: a route relative to the
/// gestion (`maquetas/<archivo>.html`). Single reader of `**Maqueta:**`
/// for the launch gate and the dev prompt; an empty or illegible value
/// reads as `None` here, but the gate refuses it through
/// [`maqueta_declarada_en_texto`].
#[must_use]
pub fn maqueta_en_texto(texto: &str) -> Option<String> {
    match maqueta_declarada_en_texto(texto) {
        MaquetaDeclarada::Ruta(ruta) => Some(ruta),
        MaquetaDeclarada::Ausente | MaquetaDeclarada::Ilegible => None,
    }
}

/// What `ticket` declares in its `**Maqueta:**` header: absent when the
/// ticket file cannot be read or carries no marker.
fn maqueta_declarada_de_ticket(gestion: &Path, ticket: &str) -> MaquetaDeclarada {
    let Some(ruta) = relay_config::ruta_ticket(gestion, ticket) else {
        return MaquetaDeclarada::Ausente;
    };
    let Ok(texto) = std::fs::read_to_string(&ruta) else {
        return MaquetaDeclarada::Ausente;
    };
    maqueta_declarada_en_texto(&texto)
}

/// The mockup route `ticket` declares in its header, if readable.
#[must_use]
pub fn maqueta_de_ticket(gestion: &Path, ticket: &str) -> Option<String> {
    match maqueta_declarada_de_ticket(gestion, ticket) {
        MaquetaDeclarada::Ruta(ruta) => Some(ruta),
        MaquetaDeclarada::Ausente | MaquetaDeclarada::Ilegible => None,
    }
}

/// The SHA-256 of the mockup file `ruta` under `gestion` as it is now,
/// or `None` when it cannot be read.
fn sha_actual(gestion: &Path, ruta: &str) -> Option<String> {
    let bytes = std::fs::read(gestion.join(ruta)).ok()?;
    Some(relay_log::maqueta::sha256_hex(&bytes))
}

/// The approved SHA-256 of `ruta` in the gestion's event store, or
/// `None` when it was never approved (or no store exists yet).
fn sha_aprobado(gestion: &Path, ruta: &str) -> Option<String> {
    relay_log::connection_for(gestion)
        .and_then(|base| relay_log::maqueta::sha_aprobado(&base, ruta))
}

/// The mockup route of `ticket` when it may guide the dev: declared in
/// its header, valid, present and unchanged since the owner's approval.
/// The dev prompt names it through this one verdict.
#[must_use]
pub fn maqueta_aprobada(gestion: &Path, ticket: &str) -> Option<String> {
    let ruta = match maqueta_declarada_de_ticket(gestion, ticket) {
        MaquetaDeclarada::Ruta(ruta) => ruta,
        MaquetaDeclarada::Ausente | MaquetaDeclarada::Ilegible => return None,
    };
    if !relay_log::maqueta::ruta_valida(&ruta) {
        return None;
    }
    let aprobado = sha_aprobado(gestion, &ruta)?;
    (sha_actual(gestion, &ruta).as_deref() == Some(aprobado.as_str())).then_some(ruta)
}

/// The epic results `ticket` declares in `**Aporta a:**`, as literal
/// `- <id>: <texto>` lines for the dev prompt, read right now from the
/// `## Resultados` of the ticket's own epic (`EPIC.md` beside its
/// `tickets/` dir, through [`relay_board::focus::resultados_de`]):
/// never a copy written in the ticket, never summarized. An id the
/// section does not carry is named «no encontrado» and stops nothing.
/// `None` — the prompt stays byte-identical — when the ticket declares
/// no id (or an explicit none), has no ticket file, or its epic has no
/// `## Resultados` section.
#[must_use]
pub fn resultados_para_prompt(gestion: &Path, ticket: &str) -> Option<String> {
    let ruta = relay_config::ruta_ticket(gestion, ticket)?;
    let texto_ticket = std::fs::read_to_string(&ruta).ok()?;
    let ids =
        relay_rules::ticket::aporta_a_declarados(&texto_ticket).filter(|ids| !ids.is_empty())?;
    let epica = ruta.parent()?.parent()?.join("EPIC.md");
    let texto_epica = std::fs::read_to_string(&epica).ok()?;
    let filas = relay_board::focus::resultados_de(&texto_epica)?;
    Some(relay_board::focus::lineas_resultado_encargo(&filas, &ids).join("\n"))
}

/// The mockup refusal of `ticket`, or `None` when it declares no mockup
/// (a ticket without the header launches as always) or the declared
/// file exists, is approved and is unchanged since the approval. Every
/// refusal names the exact `relay maqueta aprobar` command that fixes it.
fn rechazo_maqueta(gestion: &Path, ticket: &str) -> Option<Rechazo> {
    let ruta = match maqueta_declarada_de_ticket(gestion, ticket) {
        MaquetaDeclarada::Ausente => return None,
        MaquetaDeclarada::Ilegible => {
            return Some(Rechazo::Maqueta(format!(
                "{ticket} declara una maqueta ilegible o vacía; \
                 corrige la cabecera `**Maqueta:** maquetas/<archivo>.html`"
            )));
        }
        MaquetaDeclarada::Ruta(ruta) => ruta,
    };
    if !relay_log::maqueta::ruta_valida(&ruta) {
        return Some(Rechazo::Maqueta(format!(
            "{ticket} declara una maqueta fuera de maquetas/: {ruta}; \
             corrige la cabecera `**Maqueta:** maquetas/<archivo>.html`"
        )));
    }
    let comando = format!("relay maqueta aprobar {} {ruta}", gestion.display());
    if !gestion.join(&ruta).is_file() {
        return Some(Rechazo::Maqueta(format!(
            "{ticket} no se lanza: su maqueta {ruta} no existe; \
             créala y apruébala con `{comando}`"
        )));
    }
    let Some(aprobado) = sha_aprobado(gestion, &ruta) else {
        return Some(Rechazo::Maqueta(format!(
            "{ticket} no se lanza: su maqueta {ruta} no está aprobada; \
             apruébala con `{comando}`"
        )));
    };
    if sha_actual(gestion, &ruta).as_deref() != Some(aprobado.as_str()) {
        return Some(Rechazo::Maqueta(format!(
            "{ticket} no se lanza: su maqueta {ruta} cambió desde la aprobación; \
             apruébala de nuevo con `{comando}`"
        )));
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
    let estados: Vec<String> = board_rows(gestion)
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
    if board_rows(gestion).iter().any(|(_, id, _)| id == ticket) {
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
/// like `rechazo_de_pedido`).
#[must_use]
pub fn falta_fila(gestion: &Path, ticket: &str) -> Option<Value> {
    if !has_status(gestion) || ticket.is_empty() {
        return None;
    }
    if board_rows(gestion).iter().any(|(_, id, _)| id == ticket) {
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

/// `request.check_launch` as a direct call: the refusal, or `None` when
/// the request may launch (or its ticket cannot be read).
pub fn check_launch(gestion: &Path, id: &str, ticket: Option<&str>, retry: bool) -> Option<String> {
    rechazo_de_pedido(gestion, id, ticket, retry).map(|r| r.mensaje(&ticket_of(id, ticket)))
}
