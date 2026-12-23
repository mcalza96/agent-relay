//! Commitments (COMPROMISO C1, `epic-rust/design/COMPROMISO.md`): an
//! `[encargo]` is an open obligation until its outcome.
//!
//! The mailbox ack only says a message was read; it never closes an
//! `[encargo]` (owner 2026-12-08). A row opens when `relay inbox send`
//! delivers an `[encargo]` to a PM mailbox (or a system notice opens one
//! explicitly with `abrir`) and closes only on a recorded fact: a message
//! from that PM with `--re M-NNN`, or an outcome of the object the sender
//! declared (`pr:<repo>#<N>@<head>`, `ticket:ID`), read from `eventos` after
//! the watermark. A request's terminal event closes, in the transaction that
//! writes it, every row on its PR (`Mergeada`, `Cerrado`, `Descartado`) and,
//! when the ticket was integrated (`Mergeada`, `Cerrado`), on its ticket
//! ([`cerrar_en_terminal`]). A `ticket:` commitment is owed until the ticket
//! is integrated or dropped: a launch, a delivery, a discard or a dev that
//! ended without delivering is progress ([`Movimiento::Avance`]), which moves
//! the watermark and restarts the quiet clock, never an end (owner
//! 2026-12-12: «para que no se rindan»: a discarded ticket is relaunched). One open `ticket:` commitment per holder: a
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
    /// Terms the dev rung found its dev idle in the current quiet stretch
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
/// `ticket:<ID>` or `rojo:<project>@<test>` (an inherited red owed until a
/// later gate of the project runs without that test); anything else is
/// refused before writing.
pub fn objeto_valido(objeto: &str) -> bool {
    if pr_de_objeto(objeto).is_some() {
        return true;
    }
    if let Some(resto) = objeto.strip_prefix("rojo:") {
        // `rojo:<project>@<test>`: the project is one slug segment (never
        // whitespace or a separator); the test identity is the rest after
        // the first `@` (it may hold `:` from cargo paths, never space).
        return match resto.split_once('@') {
            Some((proyecto, test)) => {
                !proyecto.is_empty()
                    && proyecto
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    && !test.is_empty()
                    && !test
                        .bytes()
                        .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            }
            None => false,
        };
    }
    match objeto.split_once(':') {
        Some(("ticket", id)) | Some(("pedido", id)) => {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        }
        _ => false,
    }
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
        ("vence_ts", "INTEGER"),
    ] {
        if !cols.iter().any(|c| c == col) {
            base.execute_batch(&format!("ALTER TABLE compromiso ADD COLUMN {col} {tipo}"))?;
        }
    }
    // MOTOR-TIEMPO-DATOS: existing open rows get their due instant now.
    rellenar_vence(base)?;
    // DRENAR-MEMO-PASADA: the drain asks for the open rows of one object
    // once per commitment and pass; without these the table (every row
    // ever closed included) is swept each time. Partial: only open rows.
    // Created after the columns above exist, and only when missing, so an
    // up-to-date base opens without writing.
    for (nombre, ddl) in INDICES_ABIERTOS {
        let hay: bool = base.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
            params![nombre],
            |f| f.get(0),
        )?;
        if !hay {
            base.execute_batch(ddl)?;
        }
    }
    Ok(())
}

/// Default seconds a commitment may stay quiet before it is due. The one
/// definition: whoever writes `vence_ts` passes the effective term (the
/// configured one, or this when none is set) — see [`vence_de`].
pub const PLAZO_SECS: i64 = 30 * 60;

/// Due instant (epoch seconds) of a row whose quiet clock restarted at
/// `ts`, for the effective term `plazo` (seconds).
#[must_use]
pub fn vence_de(ts: &str, plazo: i64) -> Option<i64> {
    relay_core::epoch_of(ts).map(|t| t + plazo)
}

/// Set (or clear with `None`) the due instant of an open row. `None` means
/// nothing is due: the row waits on a condition that wakes it by writing
/// its due instant again.
pub fn fijar_vence(base: &Connection, e: &Encargo, vence: Option<i64>) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET vence_ts = ?3 WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, vence],
    )?;
    Ok(())
}

/// Fill `vence_ts` on open rows that lack it, from their quiet clock.
fn rellenar_vence(base: &Connection) -> Result<(), Error> {
    let mut stmt = base.prepare(
        "SELECT para, id, COALESCE(progreso_ts, abierta_ts) FROM compromiso
          WHERE cerrada_ts IS NULL AND vence_ts IS NULL",
    )?;
    let filas = stmt
        .query_map([], |f| {
            Ok((
                f.get::<_, String>(0)?,
                f.get::<_, String>(1)?,
                f.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (para, id, quieto) in filas {
        if let Some(v) = vence_de(&quieto, PLAZO_SECS) {
            base.execute(
                "UPDATE compromiso SET vence_ts = ?3 WHERE para = ?1 AND id = ?2",
                params![para, id, v],
            )?;
        }
    }
    Ok(())
}

/// A commitment whose quiet term ran out: the event the motor emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompromisoVencido {
    /// Who owes it.
    pub para: String,
    /// Its id.
    pub id: String,
}

/// Earliest open commitment due at `ahora` (epoch seconds): its due
/// instant (`vence_ts`) and its object (the `objeto` column, or the
/// commitment id when it carries none). Names what woke the motor
/// (PASADA-CUENTA-REAL), so the pass line can say which expired term
/// brought it; the instant lets the caller compare across databases.
pub fn vencido_objeto(base: &Connection, ahora: i64) -> Result<Option<(i64, String)>, Error> {
    Ok(base
        .query_row(
            "SELECT vence_ts, COALESCE(objeto, id) FROM compromiso
              WHERE cerrada_ts IS NULL AND vence_ts <= ?1
              ORDER BY vence_ts, para, id LIMIT 1",
            params![ahora],
            |f| Ok((f.get::<_, i64>(0)?, f.get::<_, String>(1)?)),
        )
        .optional()?)
}

/// Open commitments due at `ahora` (epoch seconds), oldest due first.
pub fn vencidos(base: &Connection, ahora: i64) -> Result<Vec<CompromisoVencido>, Error> {
    let mut stmt = base.prepare(
        "SELECT para, id FROM compromiso
          WHERE cerrada_ts IS NULL AND vence_ts <= ?1 ORDER BY vence_ts, para, id",
    )?;
    let v = stmt
        .query_map(params![ahora], |f| {
            Ok(CompromisoVencido {
                para: f.get(0)?,
                id: f.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// Partial indices over the open commitments (`cerrada_ts IS NULL`).
const INDICES_ABIERTOS: [(&str, &str); 3] = [
    (
        "idx_compromiso_abierto_vence",
        "CREATE INDEX IF NOT EXISTS idx_compromiso_abierto_vence
           ON compromiso(vence_ts) WHERE cerrada_ts IS NULL",
    ),
    (
        "idx_compromiso_abierto_objeto",
        "CREATE INDEX IF NOT EXISTS idx_compromiso_abierto_objeto
           ON compromiso(objeto) WHERE cerrada_ts IS NULL",
    ),
    (
        "idx_compromiso_abierto_orden",
        "CREATE INDEX IF NOT EXISTS idx_compromiso_abierto_orden
           ON compromiso(abierta_ts, para, id) WHERE cerrada_ts IS NULL",
    ),
];

/// Whether `objeto` names a ticket: owed until the ticket's outcome.
/// COMPROMISO C1: the ticket a row is owed on by outcome. A `ticket:` object
/// asked by anyone but a dev is a commitment: only the ticket's end closes
/// it. A dev's question about its own ticket (`dev-<TICKET>` implies the
/// object) stays a question: its answer, or the dev's end, closes it.
/// COMPROMISO C3: the dev as **holder** (`para` is the dev mailbox) is a
/// commitment like any other — launching a dev opens `ticket:ID` held by
/// the dev session and asked by its PM — while the dev as **requester**
/// (`de`) stays a question.
#[must_use]
pub fn por_resultado<'a>(para: &str, de: &str, objeto: Option<&'a str>) -> Option<&'a str> {
    if de.starts_with("dev-") && !para.starts_with("dev-") {
        return None;
    }
    objeto?.strip_prefix("ticket:")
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
    plazo: i64,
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
        "INSERT OR IGNORE INTO compromiso(para, id, de, abierta_ts, objeto, desde, head, vence_ts)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            para,
            id,
            de,
            ts,
            objeto_fila,
            desde,
            head_fila,
            vence_de(ts, plazo)
        ],
    )?;
    Ok(())
}

/// Last `pr_head` registered for PR `n`, if any: the last head the typed
/// object feed names for it (CONS-MAQUINA R3; `recibo.escrito` is dead).
fn lookup_head(base: &Connection, n: &str) -> Result<Option<String>, Error> {
    crate::objeto::cabeza_pr(base, n)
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
/// or `rojo:` commitment, which only its outcome closes — there the answer
/// is progress.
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
    plazo: i64,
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
    // An inherited-red (`rojo:`) row is never closed by a reply either: a
    // later gate of the project running without that test is the only fact
    // that ends it, so an ack or answer is progress at most.
    let solo_avance = e.objeto.as_deref().is_some_and(|o| o.starts_with("rojo:"));
    if solo_avance
        || (!remitente_lo_debe && por_resultado(&e.para, &e.de, e.objeto.as_deref()).is_some())
    {
        base.execute(
            "UPDATE compromiso SET progreso_ts = ?3, vence_ts = ?4, empujes = 0, huella = NULL, huella_n = 0, huella_ts = NULL WHERE para = ?1 AND id = ?2",
            params![quien, id, ts, vence_de(ts, plazo)],
        )?;
        return Ok(true);
    }
    cerrar(base, quien, id, cierre, ts)
}

/// Record progress on `e`'s object: the watermark moves to `evento` and the
/// quiet clock restarts at `ts`.
pub fn avanzar(
    base: &Connection,
    e: &Encargo,
    evento: i64,
    ts: &str,
    plazo: i64,
) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET desde = ?3, progreso_ts = ?4, vence_ts = ?5, empujes = 0,
           huella = NULL, huella_n = 0, huella_ts = NULL
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, evento, ts, vence_de(ts, plazo)],
    )?;
    Ok(())
}

/// Count one term that found the dev idle (COMPROMISO C3) on `e` and restart
/// its quiet clock at `ts`: the next one is a whole term away, and the count
/// survives passes until progress resets it ([`avanzar`], [`responder`]).
pub fn contar_plazo_ocioso(
    base: &Connection,
    e: &Encargo,
    ts: &str,
    plazo: i64,
) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET empujes = empujes + 1, progreso_ts = ?3, vence_ts = ?4,
           huella = NULL, huella_n = 0, huella_ts = NULL
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, ts, vence_de(ts, plazo)],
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

/// Every commitment row on an object starting with `prefijo`, open or
/// closed, oldest first. The notice pass reads back the evidence it already
/// announced from here: closing a row (a green verdict) must not make the
/// same runs fresh again.
pub fn filas_con_objeto(base: &Connection, prefijo: &str) -> Result<Vec<Encargo>, Error> {
    let mut stmt = base.prepare(&format!(
        "SELECT {COLUMNAS} FROM compromiso
          WHERE objeto IS NOT NULL AND substr(objeto, 1, length(?1)) = ?1
          ORDER BY abierta_ts, para, id"
    ))?;
    let filas = stmt.query_map(params![prefijo], fila)?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}

/// Every open commitment whose object starts with `prefijo`, oldest first.
pub fn abiertas_con_prefijo(base: &Connection, prefijo: &str) -> Result<Vec<Encargo>, Error> {
    let mut stmt = base.prepare(&format!(
        "SELECT {COLUMNAS} FROM compromiso
          WHERE cerrada_ts IS NULL AND objeto IS NOT NULL
            AND substr(objeto, 1, length(?1)) = ?1
          ORDER BY abierta_ts, para, id"
    ))?;
    let filas = stmt.query_map(params![prefijo], fila)?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
}

/// COMPROMISO-CIERRA-EN-TERMINAL: a request's terminal event (`Mergeada`,
/// `Cerrado`, `Descartado`) closes, inside the writer's transaction, every
/// open commitment on its PR — any head, the legacy `pr:N` shape included —
/// and, when `ticket` is given (the ticket was integrated), on its ticket.
/// A discard passes no ticket: it is progress on the ticket, which gets
/// relaunched (owner 2026-12-12). Nothing owed on an object that already
/// ended waits for its `vence_ts`. A row naming another repo stays owed;
/// one whose repo is unknown on either side is the PR's.
pub(crate) fn cerrar_en_terminal(
    base: &Connection,
    pr: Option<(u64, Option<&str>)>,
    ticket: Option<&str>,
    cierre: &str,
    ts: &str,
) -> Result<(), Error> {
    let mut filas = match ticket {
        Some(ticket) => abiertas_objeto(base, &format!("ticket:{ticket}"))?,
        None => Vec::new(),
    };
    if let Some((num, repo)) = pr {
        filas.extend(abiertas_de_pr(base, num, repo)?);
    }
    for e in filas {
        cerrar(base, &e.para, &e.id, cierre, ts)?;
    }
    Ok(())
}

/// Every open commitment on PR `num` — any head, the legacy `pr:N` shape
/// included — oldest first. A row naming another repo than `repo` is not
/// the PR's; one whose repo is unknown on either side is.
fn abiertas_de_pr(base: &Connection, num: u64, repo: Option<&str>) -> Result<Vec<Encargo>, Error> {
    let prefijos = match repo {
        Some(repo) => vec![format!("pr:{num}"), format!("pr:{repo}#{num}")],
        None => vec!["pr:".to_string()],
    };
    let mut stmt = base.prepare(&format!(
        "SELECT {COLUMNAS} FROM compromiso
          WHERE cerrada_ts IS NULL AND objeto IS NOT NULL
            AND substr(objeto, 1, length(?1)) = ?1
          ORDER BY abierta_ts, para, id"
    ))?;
    let mut filas: Vec<Encargo> = Vec::new();
    for prefijo in prefijos {
        for e in stmt.query_map(params![prefijo], fila)? {
            let e = e?;
            let suya = e
                .objeto
                .as_deref()
                .and_then(pr_de_objeto)
                .is_some_and(|(suyo, n, _)| {
                    n == num
                        && match (suyo.as_deref(), repo) {
                            (Some(a), Some(b)) => a == b,
                            _ => true,
                        }
                });
            if suya && !filas.iter().any(|a| a.para == e.para && a.id == e.id) {
                filas.push(e);
            }
        }
    }
    filas.sort_by(|a, b| (&a.abierta_ts, &a.para, &a.id).cmp(&(&b.abierta_ts, &b.para, &b.id)));
    Ok(filas)
}

/// The head a `pr:` row was opened at: the object's own, else the one
/// registered when it opened.
fn head_de_apertura(e: &Encargo) -> Option<String> {
    e.objeto
        .as_deref()
        .and_then(pr_de_objeto)
        .and_then(|(_, _, h)| h)
        .or_else(|| e.head.clone())
}

/// COMPROMISO-UNO-POR-OBJETO: every head registered by the events after
/// `desde` (`Entregado`, `PrAbierta`, `Approved`, `GateTerminado` at a head)
/// ends, in the writer's transaction, what was owed on its PR at another
/// head: the new head is the answer (a red notice is fulfilled by the
/// retry, not by its signature). The PR comes from the same object feed
/// `movimiento` reads, so a retry delivering before `registrar-pr` names
/// the PR still counts (#1673). A row naming another repo stays owed.
pub(crate) fn cerrar_heads_viejos(base: &Connection, desde: i64, ts: &str) -> Result<(), Error> {
    for r in crate::objeto::hechos(base, desde)? {
        let (Some(pr), Some(head)) = (r.pr.as_deref(), r.head.as_deref()) else {
            continue;
        };
        let Ok(num) = pr.parse::<u64>() else {
            continue;
        };
        let repo = r.pr_repo.as_deref().filter(|v| !v.is_empty());
        let corto: String = head.chars().take(12).collect();
        let cierre = format!("pr {num} registrada en {corto}");
        for e in abiertas_de_pr(base, num, repo)? {
            if e.desde < r.evento && head_de_apertura(&e).as_deref() != Some(head) {
                cerrar(base, &e.para, &e.id, &cierre, ts)?;
            }
        }
    }
    Ok(())
}

/// COMPROMISO-UNO-POR-OBJETO: the open commitment on `objeto`'s identity,
/// whoever holds it — for a PR, at any head (the head is not part of the
/// identity) — oldest first. `None` when nothing is owed on it.
pub fn abierta_del_objeto(base: &Connection, objeto: &str) -> Result<Option<Encargo>, Error> {
    if let Some((repo, num, _)) = pr_de_objeto(objeto) {
        return Ok(abiertas_de_pr(base, num, repo.as_deref())?
            .into_iter()
            .next());
    }
    Ok(abiertas_objeto(base, objeto)?.into_iter().next())
}

/// COMPROMISO-UNO-POR-OBJETO: hand the open row `e` to `para` under the
/// message id `id`, asked by `de`, on `objeto` (whose head may be newer):
/// the same row, never a second one. The new holder starts a fresh push
/// count. Returns false when `(para, id)` is already taken (the caller
/// picks another id) or the row is no longer open.
pub fn reasignar(
    base: &Connection,
    e: &Encargo,
    para: &str,
    id: &str,
    de: &str,
    objeto: &str,
) -> Result<bool, Error> {
    let head = pr_de_objeto(objeto)
        .and_then(|(_, _, h)| h)
        .or_else(|| e.head.clone());
    let libre = (para == e.para && id == e.id) || {
        let ocupada: bool = base.query_row(
            "SELECT EXISTS(SELECT 1 FROM compromiso WHERE para = ?1 AND id = ?2)",
            params![para, id],
            |f| f.get(0),
        )?;
        !ocupada
    };
    if !libre {
        return Ok(false);
    }
    let otro_titular = para != e.para;
    let n = base.execute(
        "UPDATE compromiso
            SET para = ?3, id = ?4, de = ?5, objeto = ?6, head = ?7,
                empujes = CASE WHEN ?8 THEN 0 ELSE empujes END,
                huella = CASE WHEN ?8 THEN NULL ELSE huella END,
                huella_n = CASE WHEN ?8 THEN 0 ELSE huella_n END,
                huella_ts = CASE WHEN ?8 THEN NULL ELSE huella_ts END
          WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, para, id, de, objeto, head, otro_titular],
    )?;
    Ok(n > 0)
}

/// Stamp the generating mandate (`MD-N`) on an open row (COMPROMISO-C2).
pub fn fijar_raiz(base: &Connection, e: &Encargo, raiz: &str) -> Result<(), Error> {
    base.execute(
        "UPDATE compromiso SET raiz = ?3 WHERE para = ?1 AND id = ?2 AND cerrada_ts IS NULL",
        params![e.para, e.id, raiz],
    )?;
    Ok(())
}

/// Canonical key of a test name in either recorded shape: `pruebas` ids
/// (`class::name`) and `fallos` display names (`class > name`). A bare name
/// without a class keys on itself. Mirrors the gate analysis vocabulary;
/// relay-log owns no gate reader, so the mapping lives here, next to its
/// only use.
fn clave_test(nombre: &str) -> String {
    if let Some((clase, test)) = nombre.split_once(" > ") {
        format!("{clase}::{test}")
    } else {
        nombre.to_string()
    }
}

/// Whether the gate row ran the whole suite: a `completa` run, or the
/// legacy merge stages. Mirrors the gate analysis rule.
fn es_suite_completa(fila: &serde_json::Value) -> bool {
    if fila.get("modo").and_then(serde_json::Value::as_str) == Some("completa") {
        return true;
    }
    matches!(
        fila.get("etapa").and_then(serde_json::Value::as_str),
        Some("mergear" | "mergear-total" | "main-post-merge")
    )
}

/// Whether the gate row is a green verdict: it passed what it covered.
/// Mirrors the gate analysis rule.
fn es_verde(fila: &serde_json::Value) -> bool {
    match fila.get("resultado").and_then(serde_json::Value::as_str) {
        // `verde` is the legacy value on historical rows; kept here only.
        Some(resultado) => {
            relay_core::resultado_gate::es_resultado_verde(resultado) || resultado == "verde"
        }
        None => false,
    }
}

/// The gated tree: the tree the run tested, else the commit.
fn arbol_de(fila: &serde_json::Value) -> String {
    for campo in ["tree", "sha"] {
        if let Some(texto) = fila.get(campo).and_then(serde_json::Value::as_str) {
            if !texto.is_empty() {
                let corto: String = texto.chars().take(12).collect();
                return corto;
            }
        }
    }
    String::new()
}

/// The gate verdict of one row of `proyecto` on `test`: `Some(true)` when
/// the row shows the test passing (named in `pruebas` without failing, or
/// a full-suite green run implying it), `Some(false)` when it shows the
/// test failing (a failed or runner-flagged case, or a named failure),
/// `None` when the row says nothing about the test. A runner-flagged
/// flaky pass still counts as failing: the test is not fixed yet.
fn veredicto_sobre(fila: &serde_json::Value, proyecto: &str, test: &str) -> Option<(bool, String)> {
    if fila.get("proyecto").and_then(serde_json::Value::as_str) != Some(proyecto) {
        return None;
    }
    let arbol = arbol_de(fila);
    let casos = crate::gate::pruebas_de(fila);
    for caso in &casos {
        if caso.get("id").and_then(serde_json::Value::as_str) != Some(test) {
            continue;
        }
        let estado = caso
            .get("status")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let mal = matches!(estado, "failed" | "error")
            || caso
                .get("flaky")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
        return Some((!mal, arbol));
    }
    let fallos = fila
        .get("fallos")
        .and_then(serde_json::Value::as_array)
        .map(|fallos| {
            fallos
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(clave_test)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if fallos.iter().any(|f| f == test) {
        return Some((false, arbol));
    }
    if es_suite_completa(fila) && es_verde(fila) && fallos.is_empty() {
        return Some((true, arbol));
    }
    None
}

/// What a `gate-test:<project>:<test>` row saw after `desde`: the latest
/// gate verdict on the test. Green ends the commitment; a later failure
/// keeps it open; no word on the test is quiet. Fail-open (`Quieto`): an
/// unreadable gate book never drops an obligation.
fn cierre_gate_test(base: &Connection, desde: i64, resto: &str) -> Result<Movimiento, Error> {
    let Some((proyecto, test)) = resto.split_once(':') else {
        return Ok(Movimiento::Quieto);
    };
    if proyecto.is_empty() || test.is_empty() {
        return Ok(Movimiento::Quieto);
    }
    let mut consulta =
        base.prepare("SELECT id, datos FROM eventos WHERE tipo = ?2 AND id > ?1 ORDER BY id")?;
    let filas = consulta.query_map(params![desde, crate::gate::TIPO], |f| {
        Ok((f.get::<_, i64>(0)?, f.get::<_, String>(1)?))
    })?;
    let mut veredicto: Option<(bool, String)> = None;
    for fila in filas {
        let Ok((_, datos)) = fila else {
            continue;
        };
        let Ok(valor) = serde_json::from_str::<serde_json::Value>(&datos) else {
            continue;
        };
        if let Some(v) = veredicto_sobre(&valor, proyecto, test) {
            veredicto = Some(v);
        }
    }
    match veredicto {
        Some((true, arbol)) => Ok(Movimiento::Hecho(format!(
            "test {test} verde en el gate ({arbol})"
        ))),
        _ => Ok(Movimiento::Quieto),
    }
}

/// What `e`'s object did after its watermark, read from the typed object
/// feed ([`crate::objeto::hechos`]): the events `registrar_recibo` wrote,
/// never the dead `recibo.escrito`.
///
/// A request's terminal event (`Mergeada`, `Cerrado`, `Descartado`) is not
/// read here for `pr:`: writing it already closed every row on its PR, and
/// on its ticket when integrated ([`cerrar_en_terminal`],
/// COMPROMISO-CIERRA-EN-TERMINAL).
///
/// - `pr:[<repo>#]<N>[@<head>]`: a new head is not read here either: the
///   writer that registers it closed the rows at other heads
///   ([`cerrar_heads_viejos`], COMPROMISO-UNO-POR-OBJETO). Done is a PR
///   whose requests all ended before the row opened, or whose live request
///   already carries another head (read from the projection: a row opened
///   late at a stale head). When the object names a repo, requests
///   recorded under another repo do not count.
///   Not done, a status change of a request of the PR's ticket (the
///   tickets whose events name the PR) is progress, as on `ticket:`: a
///   relaunch carries no PR until it registers one.
/// - `gate-test:<project>:<test>` (a system notice like the flaky-test
///   one): done when the gate's latest verdict on the test after the
///   watermark is green — a run of the project naming the test passed,
///   or a full-suite green run implying it. A later failure keeps it
///   open; a reply never closes it.
/// - `ticket:ID`: a ticket already integrated in the projection is done.
///   Any other change of a request's status (launched, delivered,
///   discarded, ended without delivering) is progress: the last one is
///   returned. Whether the
///   ticket was dropped or reached main without a closed receipt is the
///   caller's to add (the board lives outside this base).
///   A dev's question about its own ticket (`por_resultado` is `None`) is
///   done on that first change instead.
/// - no object: nothing (an answer with `--re` closes it).
pub fn movimiento(base: &Connection, e: &Encargo) -> Result<Movimiento, Error> {
    if let Some((repo, num, apertura)) = e.objeto.as_deref().and_then(pr_de_objeto) {
        let apertura = apertura.or(e.head.clone());
        if let Some(cierre) = vigente_pr(base, num, repo.as_deref(), apertura.as_deref())? {
            return Ok(Movimiento::Hecho(cierre));
        }
        // Not done: a status change of the PR's ticket (a relaunch names no
        // PR yet) is progress, read exactly as on a `ticket:` object.
        let mut avance = Movimiento::Quieto;
        for ticket in tickets_de_pr(base, num, repo.as_deref())? {
            if let mov @ Movimiento::Avance(evento, _) =
                avance_de_ticket(base, &ticket, e.desde, repo.as_deref())?
            {
                if !matches!(avance, Movimiento::Avance(previo, _) if previo >= evento) {
                    avance = mov;
                }
            }
        }
        return Ok(avance);
    }
    let Some(ticket) = e.objeto.as_deref().and_then(|o| o.strip_prefix("ticket:")) else {
        // A system gate notice (`gate-test:<project>:<test>`): the green
        // gate verdict after the watermark ends it, never a reply.
        if let Some(resto) = e
            .objeto
            .as_deref()
            .and_then(|o| o.strip_prefix("gate-test:"))
        {
            return cierre_gate_test(base, e.desde, resto);
        }
        return Ok(Movimiento::Quieto);
    };
    if let Some(pedido) = ticket_integrado(base, ticket)? {
        return Ok(Movimiento::Hecho(format!(
            "ticket {ticket} integrado ({pedido})"
        )));
    }
    let avance = avance_de_ticket(base, ticket, e.desde, None)?;
    // A dev's question about its ticket is moot once the ticket moves.
    if por_resultado(&e.para, &e.de, e.objeto.as_deref()).is_none() {
        if let Movimiento::Avance(_, nota) = avance {
            return Ok(Movimiento::Hecho(nota));
        }
    }
    Ok(avance)
}

/// The last change of status of a request of `ticket` after `desde`
/// (launched, delivered, discarded, ended without delivering), or `Quieto`.
/// A payload-only rewrite of the same status is not a change. When `repo`
/// is named, a request recorded under another repo does not count.
fn avance_de_ticket(
    base: &Connection,
    ticket: &str,
    desde: i64,
    repo: Option<&str>,
) -> Result<Movimiento, Error> {
    let prefijo = format!("{ticket}--");
    let mut ultimo = std::collections::HashMap::new();
    let mut avance = Movimiento::Quieto;
    for r in crate::objeto::hechos(base, desde)? {
        if !r.pedido.starts_with(&prefijo) || otro_repo(r.pr_repo.as_deref(), repo) {
            continue;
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
    Ok(avance)
}

/// Whether a request recorded under `registrado` belongs to another repo
/// than the object's `repo` (an unnamed side never excludes).
fn otro_repo(registrado: Option<&str>, repo: Option<&str>) -> bool {
    matches!((registrado, repo), (Some(v), Some(repo)) if !v.is_empty() && v != repo)
}

/// The tickets whose request events name PR `num` (the generated
/// `eventos.pr`; a gate run row naming the PR is no request).
/// When `repo` is named, a request recorded under another repo does not count.
fn tickets_de_pr(base: &Connection, num: u64, repo: Option<&str>) -> Result<Vec<String>, Error> {
    let mut consulta = base.prepare(
        "SELECT DISTINCT e.ticket FROM eventos e LEFT JOIN recibos r ON r.id = e.pedido
          WHERE e.pr = ?1 AND instr(e.pedido, '--') > 0 AND e.ticket IS NOT NULL AND e.ticket != ''
            AND (?2 IS NULL OR COALESCE(json_extract(r.datos, '$.pr_repo'), '') IN ('', ?2))
          ORDER BY e.ticket",
    )?;
    let num = i64::try_from(num).unwrap_or(i64::MAX);
    let filas = consulta.query_map(params![num, repo], |f| f.get::<_, String>(0))?;
    Ok(filas.collect::<Result<Vec<_>, _>>()?)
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
