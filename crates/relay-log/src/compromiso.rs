//! Commitments (COMPROMISO C1, `epic-rust/design/COMPROMISO.md`): an
//! `[encargo]` is an open obligation until its outcome.
//!
//! The mailbox ack only says a message was read; it never closes an
//! `[encargo]` (owner 2026-12-08). A row opens when `relay inbox send`
//! delivers an `[encargo]` to a PM mailbox (or a system notice opens one
//! explicitly with `abrir`) and closes only on a recorded fact: a message
//! from that PM with `--re M-NNN`, or an outcome of the object the sender
//! declared (`pr:<repo>#<N>@<head>`, `ticket:ID`), read from `eventos` after
//! the watermark. A `ticket:` commitment is owed until the ticket is
//! integrated or dropped: a launch, a delivery, a discard or a dev that ended
//! without delivering is progress ([`Movimiento::Avance`]), which moves the
//! watermark and restarts the quiet clock, never an end (owner 2026-12-12:
//! «para que no se rindan»). One open `ticket:` commitment per holder: a
//! further `[encargo]` on the same object opens only its own object-less
//! message row, which `--re` closes (RE-ENCARGO-CON-OBJETO).
//! `relay avisos pasar` closes the done rows and reminds and escalates the
//! quiet ones (`relay_avisos::compromiso`). No message text is parsed beyond
//! the label the sender command already validates.

use rusqlite::{params, Connection, OptionalExtension};

use crate::Error;

/// One open `[encargo]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encargo {
    /// Mailbox that owes the answer (`PM-rust`).
    pub para: String,
    /// Message id in that mailbox (`M-1296`).
    pub id: String,
    /// Who sent it (`claude`).
    pub de: String,
    /// Opening instant, as the mailbox stamps it.
    pub abierta_ts: String,
    /// Declared object (`pr:<repo>#<N>@<head>`, `ticket:RUST-84B-FIRMAS`), if any.
    pub objeto: Option<String>,
    /// Last `eventos.id` seen on the object: only later events count.
    pub desde: i64,
    /// For `pr:N`, the head registered when it opened.
    pub head: Option<String>,
    /// Last progress on the object, if any since it opened.
    pub progreso_ts: Option<String>,
    /// Pushes the dev rung has sent in the current quiet stretch
    /// (COMPROMISO C3): zero since the last progress.
    pub empujes: i64,
    /// Producer facts as JSON (`relay_avisos::siguiente::Hechos`), merged by
    /// every producer that ensured this commitment (COMPROMISO C4).
    pub hechos: Option<String>,
    /// Fingerprint of the last counted push (object + action + state,
    /// COMPROMISO C4); `None` since the last progress.
    pub huella: Option<String>,
    /// Consecutive counted pushes with the same fingerprint and no progress.
    pub huella_n: i64,
    /// When the last fingerprint push was counted (`huella_ts` gate: one
    /// count per quiet term).
    pub huella_ts: Option<String>,
    /// Mandate that generated this commitment (`MD-N`, COMPROMISO-C2);
    /// `None` for rows no mandate opened or stamped.
    pub raiz: Option<String>,
}

impl Encargo {
    /// Instant the quiet clock runs from: the last progress, else the opening.
    #[must_use]
    pub fn quieto_desde(&self) -> &str {
        self.progreso_ts.as_deref().unwrap_or(&self.abierta_ts)
    }
}

/// What the object did since the watermark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Movimiento {
    /// The outcome happened: close with this note.
    Hecho(String),
    /// A step happened (event id, note): progress, the commitment stays.
    Avance(i64, String),
    /// Nothing new.
    Quieto,
}

/// Recibo statuses that end a PR's request.
const FINALES: &[&str] = &["closed", "discarded", "descartado"];

/// `pr:<digits>`, `pr:<digits>@<head>`, `pr:<repo>#<digits>@<head>`,
/// `ticket:<ID>` or `test:<proyecto>:<id>`; anything else is refused
/// before writing.
pub fn objeto_valido(objeto: &str) -> bool {
    if pr_de_objeto(objeto).is_some() {
        return true;
    }
    if test_de_objeto(objeto).is_some() {
        return true;
    }
    match objeto.split_once(':') {
        Some(("ticket", id)) => {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        }
        _ => false,
    }
}

/// (`proyecto`, test) of a `test:` object; `None` when it is not one.
///
/// The project never holds whitespace or `:`; the test is the per-test
/// timing id (`clase::nombre`), never empty and without control
/// characters. One test per object, so the engine closes it when the
/// full suite stops reporting that test (GATE-INFORME-TESTS).
pub fn test_de_objeto(objeto: &str) -> Option<(String, String)> {
    let resto = objeto.strip_prefix("test:")?;
    let (proyecto, test) = resto.split_once(':')?;
    if proyecto.is_empty()
        || proyecto.bytes().any(|b| b.is_ascii_whitespace())
        || proyecto.contains(':')
        || test.is_empty()
        || test.contains(char::is_control)
    {
        return None;
    }
    Some((proyecto.to_string(), test.to_string()))
}

/// (`repo`, number, `head`) of a `pr:` object; `None` when it is not one.
///
/// Accepted shapes: `pr:<digits>` (legacy), `pr:<digits>@<head>` and
/// `pr:<repo>#<digits>@<head>`. The repo never holds whitespace or
/// `:`, `#`, `@`; the head neither. `0` is no PR number.
pub fn pr_de_objeto(objeto: &str) -> Option<(Option<String>, u64, Option<String>)> {
    let resto = objeto.strip_prefix("pr:")?;
    if resto.is_empty() {
        return None;
    }
    let (repo, resto) = match resto.split_once('#') {
        Some((r, x)) => (Some(r), x),
        None => (None, resto),
    };
    if let Some(r) = repo {
        if r.is_empty() || r.bytes().any(|b| b.is_ascii_whitespace()) || r.contains([':', '#', '@'])
        {
            return None;
        }
    }
    let (num_txt, head) = match resto.split_once('@') {
        Some((n, h)) => (n, Some(h)),
        None => (resto, None),
    };
    if num_txt.is_empty() || !num_txt.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u64 = num_txt.parse().ok()?;
    if num == 0 {
        return None;
    }
    if let Some(h) = head {
        if h.is_empty() || h.bytes().any(|b| b.is_ascii_whitespace()) || h.contains([':', '#', '@'])
        {
            return None;
        }
        return Some((repo.map(str::to_string), num, Some(h.to_string())));
    }
    Some((repo.map(str::to_string), num, None))
}

/// Add the T1f columns to a table created by T1e (idempotent).
pub(crate) fn migrar(base: &Connection) -> Result<(), Error> {
    let mut stmt = base.prepare("SELECT name FROM pragma_table_info('compromiso')")?;
    let cols = stmt
        .query_map([], |f| f.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for (col, tipo) in [
        ("objeto", "TEXT"),
        ("desde", "INTEGER NOT NULL DEFAULT 0"),
        ("head", "TEXT"),
        ("origen", "TEXT"),
        ("progreso_ts", "TEXT"),
        ("empujes", "INTEGER NOT NULL DEFAULT 0"),
        ("hechos", "TEXT"),
        ("huella", "TEXT"),
        ("huella_n", "INTEGER NOT NULL DEFAULT 0"),
        ("huella_ts", "TEXT"),
        ("raiz", "TEXT"),
    ] {
        if !cols.iter().any(|c| c == col) {
            base.execute_batch(&format!("ALTER TABLE compromiso ADD COLUMN {col} {tipo}"))?;
        }
    }
    Ok(())
}

/// Whether `objeto` is owed by outcome: a `ticket:` (COMPROMISO C1) or a
/// per-test `test:` notice (GATE-INFORME-TESTS). A `ticket:` object asked
/// by anyone but a dev is a commitment: only the ticket's end closes it.
/// A dev's question about its own ticket (`dev-<TICKET>` implies the
/// object) stays a question: its answer, or the dev's end, closes it.
/// A `test:` notice is owed by outcome like a ticket: an answer is
/// progress, only the suite leaving the test behind closes it.
/// COMPROMISO C3: the dev as **holder** (`para` is the dev mailbox) is a
/// commitment like any other — launching a dev opens `ticket:ID` held by
/// the dev session and asked by its PM — while the dev as **requester**
/// (`de`) stays a question.
#[must_use]
pub fn por_resultado<'a>(para: &str, de: &str, objeto: Option<&'a str>) -> Option<&'a str> {
    if de.starts_with("dev-") && !para.starts_with("dev-") {
        return None;
    }
    let objeto = objeto?;
    if let Some(ticket) = objeto.strip_prefix("ticket:") {
        return Some(ticket);
    }
    objeto.strip_prefix("test:").map(|_| objeto)
}

/// Open the obligation for a delivered `[encargo]`; a resend is a no-op.
/// A holder owes one `ticket:` commitment per object: when it already owes
/// the object, the new message still gets its own object-less row (its own
/// obligation), so `--re` can close that message without touching the
/// per-object commitment, which only the object's outcome closes.
pub fn abrir(
    base: &Connection,
    para: &str,
    id: &str,
    de: &str,
    ts: &str,
    objeto: Option<&str>,
) -> Result<(), Error> {
    let desde: i64 =
        base.query_row("SELECT COALESCE(MAX(id), 0) FROM eventos", [], |f| f.get(0))?;
    let head = match objeto.map(pr_de_objeto) {
        // The object already names the opening head: no lookup needed.
        Some(Some((_, _, Some(h)))) => Some(h),
        // Legacy `pr:N` without a head: keep the last registered one.
        Some(Some((_, n, None))) => lookup_head(base, &n.to_string())?,
        Some(None) | None => None,
    };
    let mut objeto_fila = objeto;
    if por_resultado(para, de, objeto).is_some() {
        let ya: bool = base.query_row(
            "SELECT EXISTS(SELECT 1 FROM compromiso
              WHERE para = ?1 AND objeto = ?2 AND cerrada_ts IS NULL)",
            params![para, objeto],
            |f| f.get(0),
        )?;
        if ya {
            objeto_fila = None;
        }
    }
    let head_fila = if objeto_fila.is_some() { head } else { None };
    base.execute(
        "INSERT OR IGNORE INTO compromiso(para, id, de, abierta_ts, objeto, desde, head)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![para, id, de, ts, objeto_fila, desde, head_fila],
    )?;
    Ok(())
}

/// Last `pr_head` registered for PR `n`, if any: the last head the typed
/// object feed names for it (CONS-MAQUINA R3; `recibo.escrito` is dead).
fn lookup_head(base: &Connection, n: &str) -> Result<Option<String>, Error> {
    crate::objeto::cabeza_pr(base, n)
}

/// Open objects owed by `para` under `prefijo` (GATE-INFORME-TESTS): the
/// `test:<proyecto>:` commitments the PO already owes, so the engine
/// never repeats a notice while its encargo is open.
pub fn objetos_abiertos_para(
    base: &Connection,
    para: &str,
    prefijo: &str,
) -> Result<std::collections::BTreeSet<String>, Error> {
    let mut consulta = base.prepare(
        "SELECT DISTINCT objeto FROM compromiso
          WHERE para = ?1 AND objeto LIKE ?2 || '%' AND cerrada_ts IS NULL",
    )?;
    let filas = consulta.query_map(params![para, prefijo], |fila| {
        fila.get::<_, Option<String>>(0)
    })?;
    let mut abiertos = std::collections::BTreeSet::new();
    for fila in filas {
        if let Some(objeto) = fila? {
            abiertos.insert(objeto);
        }
    }
    Ok(abiertos)
}

/// Whether `id` is an open `[encargo]` owed by `quien`.
pub fn abierto(base: &Connection, quien: &str, id: &str) -> Result<bool, Error> {
    Ok(obtener(base, quien, id)?.is_some())
}

/// Columns read into an [`Encargo`], in [`fila`]'s order.
const COLUMNAS: &str =
    "para, id, de, abierta_ts, objeto, desde, head, progreso_ts, empujes, hechos, huella, huella_n, huella_ts, raiz";

fn fila(f: &rusqlite::Row<'_>) -> rusqlite::Result<Encargo> {
    Ok(Encargo {
        para: f.get(0)?,
        id: f.get(1)?,
        de: f.get(2)?,
        abierta_ts: f.get(3)?,
        objeto: f.get(4)?,
        desde: f.get(5)?,
        head: f.get(6)?,
        progreso_ts: f.get(7)?,
        empujes: f.get(8)?,
        hechos: f.get(9)?,
        huella: f.get(10)?,
        huella_n: f.get(11)?,
        huella_ts: f.get(12)?,
        raiz: f.get(13)?,
    })
}

/// The open `[encargo]` `id` owed by `quien`, if any.
pub fn obtener(base: &Connection, quien: &str, id: &str) -> Result<Option<Encargo>, Error> {
    base.query_row(
        &format!(
            "SELECT {COLUMNAS} FROM compromiso
              WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL"
        ),
        params![quien, id],
        fila,
    )
    .optional()
    .map_err(Error::from)
}

/// An answer to `id` owed by `quien` (`--re`): closes it, except a `ticket:`
/// commitment, which only its outcome closes — there the answer is progress.
/// A question from a sender that still owes the same object itself (a PM's
/// `[decisión]` to the PO on its own ticket) closes on the answer: the
/// ticket stays with the sender, one holder per object (12-12:
/// NR-ENGINE-TEXTO kept escalating on the PO after its answer).
/// Returns false when nothing open matched.
pub fn responder(
    base: &Connection,
    quien: &str,
    id: &str,
    cierre: &str,
    ts: &str,
) -> Result<bool, Error> {
    let Some(e) = obtener(base, quien, id)? else {
        return Ok(false);
    };
    let remitente_lo_debe = match e.objeto.as_deref() {
        Some(objeto) => base.query_row(
            "SELECT EXISTS(SELECT 1 FROM compromiso
              WHERE para = ?1 AND objeto = ?2 AND cerrada_ts IS NULL)",
            params![e.de, objeto],
            |f| f.get::<_, bool>(0),
        )?,
        None => false,
    };
    if !remitente_lo_debe && por_resultado(&e.para, &e.de, e.objeto.as_deref()).is_some() {
        base.execute(
            "UPDATE compromiso SET progreso_ts = ?3, empujes = 0, huella = NULL, huella_n = 0, huella_ts = NULL WHERE para = ?1 AND id = ?2",
            params![quien, id, ts],
        )?;
        return Ok(true);
    }
    cerrar(base, quien, id, cierre, ts)
}

/// Record progress on `e`'s object: the watermark moves to `evento` and the
/// quiet clock restarts at `ts`.
pub fn avanzar(base: &Connection, e: &Encargo, evento: i64, ts: &str) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET desde = ?3, progreso_ts = ?4, empujes = 0,
           huella = NULL, huella_n = 0, huella_ts = NULL
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, evento, ts],
    )?;
    Ok(())
}

/// Count one push of the dev rung (COMPROMISO C3) on `e` and restart its
/// quiet clock at `ts`: the next push is a whole term away, and the count
/// survives passes until progress resets it ([`avanzar`], [`responder`]).
pub fn empujar(base: &Connection, e: &Encargo, ts: &str) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET empujes = empujes + 1, progreso_ts = ?3,
           huella = NULL, huella_n = 0, huella_ts = NULL
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, ts],
    )?;
    Ok(())
}

/// Store the merged producer facts (JSON) on an open row (COMPROMISO C4).
pub fn fijar_hechos(base: &Connection, e: &Encargo, hechos: &str) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET hechos = ?3 WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, hechos],
    )?;
    Ok(())
}

/// Count one push with fingerprint `huella` on `e` (COMPROMISO C4): the
/// consecutive count restarts at 1 when the fingerprint changes and grows
/// by one when it repeats with no progress in between. Returns the count.
pub fn registrar_huella(
    base: &Connection,
    e: &Encargo,
    huella: &str,
    ts: &str,
) -> Result<i64, Error> {
    let n = if e.huella.as_deref() == Some(huella) {
        e.huella_n + 1
    } else {
        1
    };
    base.execute(
        "UPDATE compromiso SET huella = ?3, huella_n = ?4, huella_ts = ?5
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, huella, n, ts],
    )?;
    Ok(n)
}

/// Restart the fingerprint count after a climb (COMPROMISO C4): the next
/// climb needs another run of identical pushes.
pub fn reiniciar_huella(base: &Connection, e: &Encargo) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET huella = NULL, huella_n = 0, huella_ts = NULL
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id],
    )?;
    Ok(())
}

/// The open `[encargo]` `para` owes on `objeto`, if any.
pub fn abierta_en(base: &Connection, para: &str, objeto: &str) -> Result<Option<Encargo>, Error> {
    base.query_row(
        &format!(
            "SELECT {COLUMNAS} FROM compromiso
              WHERE para = ?1 AND objeto = ?2 AND cerrada_ts IS NULL"
        ),
        params![para, objeto],
        fila,
    )
    .optional()
    .map_err(Error::from)
}

/// Close `id` owed by `quien` with the answer `cierre` (e.g. `respuesta M-2720
/// en claude`). Returns false when nothing open matched.
pub fn cerrar(
    base: &Connection,
    quien: &str,
    id: &str,
    cierre: &str,
    ts: &str,
) -> Result<bool, Error> {
    let n = base.execute(
        "UPDATE compromiso SET cerrada_ts = ?3, cierre = ?4
         WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![quien, id, ts, cierre],
    )?;
    Ok(n > 0)
}

/// Withdraw what the sender opened by mistake: close every open `[encargo]`
/// with `id` sent by `de` (NO-ACK-NEEDED). Returns false when nothing open
/// matched: someone else's row is never touched.
pub fn retirar(
    base: &Connection,
    de: &str,
    id: &str,
    motivo: &str,
    ts: &str,
) -> Result<bool, Error> {
    let cierre = format!("retirado: {motivo}");
    let n = base.execute(
        "UPDATE compromiso SET cerrada_ts = ?4, cierre = ?3
          WHERE de = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![de, id, cierre, ts],
    )?;
    Ok(n > 0)
}

/// Ids of the messages delivered to `buzon` that closed an obligation of
/// its owner (`cierre` = `respuesta <id> en <buzon>`): they are recorded, not
/// woken on.
pub fn respuestas_que_cierran(base: &Connection, buzon: &str) -> Result<Vec<String>, Error> {
    let sufijo = format!(" en {buzon}");
    let mut st =
        base.prepare("SELECT cierre FROM compromiso WHERE cierre LIKE 'respuesta % en %'")?;
    let filas = st.query_map([], |f| f.get::<_, String>(0))?;
    let mut ids = Vec::new();
    for cierre in filas {
        let cierre = cierre?;
        if let Some(id) = cierre
            .strip_prefix("respuesta ")
            .and_then(|r| r.strip_suffix(sufijo.as_str()))
        {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

/// Every open `[encargo]`, oldest first.
pub fn abiertos(base: &Connection) -> Result<Vec<Encargo>, Error> {
    let mut stmt = base.prepare(&format!(
        "SELECT {COLUMNAS} FROM compromiso
         WHERE cerrada_ts IS NULL ORDER BY abierta_ts, para, id"
    ))?;
    let filas = stmt.query_map([], fila)?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}

/// The open commitments owed by `para`, oldest first.
pub fn abiertas_de(base: &Connection, para: &str) -> Result<Vec<Encargo>, Error> {
    let mut stmt = base.prepare(&format!(
        "SELECT {COLUMNAS} FROM compromiso
         WHERE para = ?1 AND cerrada_ts IS NULL ORDER BY abierta_ts, para, id"
    ))?;
    let filas = stmt.query_map(params![para], fila)?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}

/// Every open commitment on `objeto`, any holder, oldest first.
pub fn abiertas_objeto(base: &Connection, objeto: &str) -> Result<Vec<Encargo>, Error> {
    let mut stmt = base.prepare(&format!(
        "SELECT {COLUMNAS} FROM compromiso
         WHERE objeto = ?1 AND cerrada_ts IS NULL ORDER BY abierta_ts, para, id"
    ))?;
    let filas = stmt.query_map(params![objeto], fila)?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}

/// Stamp the generating mandate (`MD-N`) on an open row (COMPROMISO-C2).
pub fn fijar_raiz(base: &Connection, e: &Encargo, raiz: &str) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET raiz = ?3 WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, raiz],
    )?;
    Ok(())
}

/// What `e`'s object did after its watermark, read from the typed object
/// feed ([`crate::objeto::hechos`]): the events `registrar_recibo` wrote,
/// never the dead `recibo.escrito`.
///
/// - `pr:[<repo>#]<N>[@<head>]`: a delivery at a head other than the one at
///   opening, a `Mergeada` event (the PR merged, even before any `closed`
///   receipt lands), or an end (`closed`, `discarded`): done. When the
///   object names a repo, deliveries recorded under another repo do not
///   count.
/// - `ticket:ID`: a request of ID `closed` (integrated) is done. Any other
///   change of a request's status (launched, delivered, discarded, ended
///   without delivering) is progress: the last one is returned. Whether the
///   ticket was dropped or reached main without a closed receipt is the
///   caller's to add (the board lives outside this base).
///   A dev's question about its own ticket (`por_resultado` is `None`) is
///   done on that first change instead.
/// - `test:<proyecto>:<id>`: done when a later `completa` gate run of that
///   project carries JUnit data and the test shows up in neither its
///   `fallos` nor its `pruebas` (the suite left the test behind:
///   renamed, removed, or fast and green again). Rows without JUnit data
///   never count (missing data is never an outcome).
/// - no object: nothing (an answer with `--re` closes it).
///
/// Display name (`clase > nombre`) back to the timing id (`clase::nombre`).
fn display_a_timing(display: &str) -> String {
    match display.split_once(" > ") {
        Some((clase, nombre)) => format!("{clase}::{nombre}"),
        None => display.to_string(),
    }
}

/// Whether a gate row carries JUnit data (a parsed count summary or
/// per-test entries). Rows without it (`sin-resultados`, a declared but
/// missing JUnit) report `sin dato`, never an outcome.
fn fila_con_junit(fila: &serde_json::Value) -> bool {
    fila.get("pruebas")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|a| !a.is_empty())
        || fila.get("tests").is_some_and(|t| t.is_object())
}

/// Whether a gate row of `proyecto` mentions the test `test`: its timing
/// id in `pruebas[].nombre`, or its display name mapped back in `fallos`.
fn fila_menciona_test(fila: &serde_json::Value, test: &str) -> bool {
    if fila
        .get("pruebas")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|pruebas| {
            pruebas
                .iter()
                .filter_map(|p| p.get("nombre").and_then(serde_json::Value::as_str))
                .any(|nombre| nombre == test)
        })
    {
        return true;
    }
    fila.get("fallos")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|fallos| {
            fallos
                .iter()
                .filter_map(serde_json::Value::as_str)
                .any(|nombre| display_a_timing(nombre) == test)
        })
}

/// The outcome of a `test:<proyecto>:<id>` commitment over the gate rows
/// recorded after its watermark (`desde`): done when a later `completa`
/// run of the project carries JUnit data and none of those runs mentions
/// the test anymore. Anything else is quiet: without a later JUnit run
/// there is no datum, never an estimate.
fn movimiento_test(
    base: &Connection,
    desde: i64,
    proyecto: &str,
    test: &str,
) -> Result<Movimiento, Error> {
    let mut consulta =
        base.prepare("SELECT datos FROM eventos WHERE tipo = ?1 AND id > ?2 ORDER BY id")?;
    let filas = consulta.query_map(rusqlite::params![crate::gate::TIPO, desde], |fila| {
        fila.get::<_, String>(0)
    })?;
    let mut posteriores = 0usize;
    for fila in filas {
        let texto = fila?;
        let Ok(valor) = serde_json::from_str::<serde_json::Value>(&texto) else {
            continue;
        };
        if valor.get("proyecto").and_then(serde_json::Value::as_str) != Some(proyecto) {
            continue;
        }
        if valor.get("modo").and_then(serde_json::Value::as_str) != Some("completa") {
            continue;
        }
        if !fila_con_junit(&valor) {
            continue;
        }
        posteriores += 1;
        if fila_menciona_test(&valor, test) {
            return Ok(Movimiento::Quieto);
        }
    }
    if posteriores > 0 {
        Ok(Movimiento::Hecho(format!(
            "test {test} no longer reported by {proyecto} ({posteriores} completa runs)"
        )))
    } else {
        Ok(Movimiento::Quieto)
    }
}

pub fn movimiento(base: &Connection, e: &Encargo) -> Result<Movimiento, Error> {
    if let Some((repo, num, apertura)) = e.objeto.as_deref().and_then(pr_de_objeto) {
        let valor = num.to_string();
        let apertura = apertura.or(e.head.clone());
        // A final receipt state wins over an earlier step; the first logged
        // `Mergeada` or new-head registration is kept aside for when no
        // final event follows. `Mergeada` alone fulfils (ALARMA-ROJO-
        // CIERRA): a PR merged on the forge may never land a `closed`
        // receipt, and `mergeado` is not a final receipt state.
        let mut candidata: Option<String> = None;
        for r in crate::objeto::hechos(base, e.desde)? {
            if r.pr.as_deref() != Some(valor.as_str()) {
                continue;
            }
            if let Some(repo) = repo.as_deref() {
                if r.pr_repo
                    .as_deref()
                    .is_some_and(|v| !v.is_empty() && v != repo)
                {
                    continue;
                }
            }
            if FINALES.contains(&crate::consultas::normalizar(r.status.as_str())) {
                return Ok(Movimiento::Hecho(format!(
                    "pr {num} {} ({})",
                    r.status, r.pedido
                )));
            }
            if candidata.is_none() {
                if crate::consultas::normalizar(r.status.as_str()) == "mergeado" {
                    candidata = Some(format!("pr {num} mergeado ({})", r.pedido));
                } else if let Some(head) = r.head.as_deref() {
                    // Any event that registers a head (`Entregado`,
                    // `PrAbierta`, `Firmada`, `GateTerminado`) at one other
                    // than the opening head fulfils: registering the new
                    // head, not only delivering it, closes the red notice.
                    if apertura.as_deref() != Some(head) {
                        let corto: String = head.chars().take(12).collect();
                        candidata = Some(format!("pr {num} registrada en {corto}"));
                    }
                }
            }
        }
        if let Some(cierre) = candidata {
            return Ok(Movimiento::Hecho(cierre));
        }
        return Ok(vigente_pr(base, num, repo.as_deref(), apertura.as_deref())?
            .map_or(Movimiento::Quieto, Movimiento::Hecho));
    }
    let Some(ticket) = e.objeto.as_deref().and_then(|o| o.strip_prefix("ticket:")) else {
        if let Some((proyecto, test)) = e.objeto.as_deref().and_then(test_de_objeto) {
            return movimiento_test(base, e.desde, &proyecto, &test);
        }
        return Ok(Movimiento::Quieto);
    };
    let mut ultimo = std::collections::HashMap::new();
    let mut avance = Movimiento::Quieto;
    if let Some(pedido) = ticket_integrado(base, ticket)? {
        return Ok(Movimiento::Hecho(format!(
            "ticket {ticket} integrado ({pedido})"
        )));
    }
    for r in crate::objeto::hechos(base, e.desde)? {
        if !r.pedido.starts_with(&format!("{ticket}--")) {
            continue;
        }
        if crate::consultas::normalizar(r.status.as_str()) == "closed" {
            return Ok(Movimiento::Hecho(format!(
                "ticket {ticket} integrado ({})",
                r.pedido
            )));
        }
        let previo = ultimo
            .entry(r.pedido.clone())
            .or_insert_with(|| r.previo.clone());
        if previo.as_deref() != Some(r.status.as_str()) {
            avance = Movimiento::Avance(
                r.evento,
                format!("ticket {ticket} {} ({})", r.status, r.pedido),
            );
            *previo = Some(r.status.clone());
        }
    }
    // A dev's question about its ticket is moot once the ticket moves.
    if por_resultado(&e.para, &e.de, e.objeto.as_deref()).is_none() {
        if let Movimiento::Avance(_, nota) = avance {
            return Ok(Movimiento::Hecho(nota));
        }
    }
    Ok(avance)
}

/// Whether the relaunch chain of the superseded request `id` ended: its last
/// `superseded_by` link is a request in a final state. A broken or cyclic
/// chain counts as alive (fail-closed: the PR stays owed).
fn cadena_termino(base: &Connection, id: &str) -> Result<bool, Error> {
    let mut actual = id.to_string();
    for _ in 0..32 {
        let fila: Option<(String, Option<String>)> = base
            .query_row(
                "SELECT COALESCE(json_extract(datos, '$.status'), ''),
                        json_extract(datos, '$.superseded_by')
                 FROM recibos WHERE id = ?1",
                params![actual],
                |f| Ok((f.get(0)?, f.get(1)?)),
            )
            .optional()?;
        let Some((status, siguiente)) = fila else {
            return Ok(false);
        };
        match siguiente.filter(|n| !n.is_empty()) {
            Some(n) if crate::consultas::normalizar(&status) == "superseded" => actual = n,
            _ => {
                return Ok(FINALES.contains(&crate::consultas::normalizar(&status))
                    || crate::consultas::normalizar(&status) == "mergeado")
            }
        }
    }
    Ok(false)
}

/// The PR's outcome read from the current `recibos` projection, not from
/// events after the watermark: a PR whose requests all ended before the
/// commitment opened (merged, then a stale red row reopened it), or whose
/// live request already carries another head, owes nothing. `None` when
/// the projection holds no request of the PR or one is still live at the
/// opening head.
fn vigente_pr(
    base: &Connection,
    num: u64,
    repo: Option<&str>,
    apertura: Option<&str>,
) -> Result<Option<String>, Error> {
    let mut stmt = base.prepare(
        "SELECT id, COALESCE(json_extract(datos, '$.status'), ''),
                json_extract(datos, '$.pr_head'), json_extract(datos, '$.pr_repo')
         FROM recibos WHERE CAST(json_extract(datos, '$.pr') AS TEXT) = ?1",
    )?;
    let filas = stmt
        .query_map(params![num.to_string()], |f| {
            Ok((
                f.get::<_, String>(0)?,
                f.get::<_, String>(1)?,
                f.get::<_, Option<String>>(2)?,
                f.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let propias: Vec<_> = filas
        .into_iter()
        .filter(|(_, _, _, r)| match (repo, r.as_deref()) {
            (Some(repo), Some(v)) if !v.is_empty() => v == repo,
            _ => true,
        })
        .collect();
    if propias.is_empty() {
        return Ok(None);
    }
    // Same ends as the event path: a superseded request (relaunch in flight)
    // still owes its PR, until the relaunch chain itself ends (12-12: #1618
    // replaced by #1642, merged, kept escalating to the owner).
    let fin = |s: &str| {
        FINALES.contains(&crate::consultas::normalizar(s))
            || crate::consultas::normalizar(s) == "mergeado"
    };
    let mut vivas = Vec::new();
    for fila in &propias {
        let (id, s, _, _) = fila;
        if !fin(s)
            && !(crate::consultas::normalizar(s) == "superseded" && cadena_termino(base, id)?)
        {
            vivas.push(fila);
        }
    }
    if vivas.is_empty() {
        let (pedido, status, _, _) = &propias[0];
        return Ok(Some(format!(
            "pr {num} sin pedido vivo ({status}: {pedido})"
        )));
    }
    let Some(apertura) = apertura else {
        return Ok(None);
    };
    Ok(vivas
        .iter()
        .find_map(|(_, _, h, _)| h.as_deref().filter(|h| !h.is_empty() && *h != apertura))
        .map(|h| {
            let corto: String = h.chars().take(12).collect();
            format!("pr {num} registrada en {corto}")
        }))
}

/// The request that integrated `ticket` (a `closed` receipt in the
/// projection), if any: the derived state the board pass trusts over a
/// stale written STATUS cell.
///
/// # Errors
/// A failed projection query.
pub fn ticket_integrado(base: &Connection, ticket: &str) -> Result<Option<String>, Error> {
    let mut stmt = base.prepare(
        "SELECT id FROM recibos
         WHERE substr(id, 1, length(?1) + 2) = ?1 || '--'
           AND json_extract(datos, '$.status') IN ('closed', 'cerrado')
         LIMIT 1",
    )?;
    let mut filas = stmt.query_map(params![ticket], |f| f.get::<_, String>(0))?;
    Ok(filas.next().transpose()?)
}
