//! EVENTOS-RETENCION: retirement of old mailbox messages and notice facts.
//!
//! Deleting writes no event: the table must shrink, not grow. Rows go in
//! batches of [`LOTE`]; each batch ends with `PRAGMA incremental_vacuum` so
//! the file returns its free pages. `buzon_claves` is never touched, so
//! `buzon::reservar` can not hand out a retired `M-NNN` again.
//!
//! One pass reads the facts and decides in memory, then the chosen row ids
//! are deleted by primary key: a per-row correlated query over the whole
//! mailbox would turn the slow pass quadratic, and this runs every pass of
//! the motor on a live database.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;

use crate::Error;

/// Mailbox rows (messages, with their sent/ack/note facts) deleted per
/// batch; the ticket's «lotes de hasta 500 filas».
pub const LOTE: usize = 500;

/// Age, in days, after which a read message or a notice fact is retired.
pub const DIAS: i64 = 7;

/// What one retirement pass removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Retiro {
    /// Messages whose rows (sent, ack, note) were deleted.
    pub mensajes: usize,
    /// `aviso:*` fact rows deleted.
    pub avisos: usize,
}

/// SQL expression: the epoch seconds of the `ts` column (`YYYY-MM-DD HH:MM
/// +ZZZZ`, any zone). NULL when the stamp is malformed, so such a row is
/// never retired.
fn epoca(col: &str) -> String {
    format!(
        "(CAST(strftime('%s', substr({col}, 1, 16)) AS INTEGER) \
         - (CASE substr({col}, 18, 1) WHEN '-' THEN -1 ELSE 1 END) \
         * (CAST(substr({col}, 19, 2) AS INTEGER) * 3600 \
            + CAST(substr({col}, 21, 2) AS INTEGER) * 60))"
    )
}

/// One `mensaje.enviado` fact: the generation it created.
struct Generacion {
    /// `sent` stamp: the ack key of this generation.
    sent: String,
    /// Epoch seconds of the fact, `None` when its stamp is malformed.
    ts: Option<i64>,
    /// Event row id, for the delete.
    rowid: i64,
}

/// Everything the facts say about one `(mailbox, M-NNN)`.
#[derive(Default)]
struct Grupo {
    generaciones: Vec<Generacion>,
    /// `(sent, rowid)` of each ack or legacy archive fact; `sent` is `None`
    /// for facts written before the generation key (they apply to all).
    marcas: Vec<(Option<String>, i64)>,
    /// Row ids of the remaining facts of the id (annotations).
    otros: Vec<i64>,
}

impl Grupo {
    /// Whether the generation is read, folding like [`crate::buzon`]: a
    /// matching `sent` marks only its generation, a legacy fact without
    /// `sent` marks every generation.
    fn leida(&self, generacion: &Generacion) -> bool {
        self.marcas.iter().any(|(sent, _)| {
            sent.as_deref()
                .is_none_or(|s| s == generacion.sent.as_str())
        })
    }
}

/// Numeric part of `M-NNN`, `None` for anything else.
fn numero(id: &str) -> Option<i64> {
    id.strip_prefix("M-")?.parse().ok()
}

/// Retires what is older than `dias` days at `ahora` (epoch seconds):
/// read or archived messages (except those a compromiso still cites and the
/// newest of each mailbox) and notice facts. Idempotent.
pub fn retirar(base: &Connection, ahora: i64, dias: i64) -> Result<Retiro, Error> {
    let corte = ahora - dias * 86_400;
    let mut out = Retiro::default();

    // One pass over the message facts: group by (mailbox, id).
    let ts = epoca("ts");
    let mut grupos: HashMap<(String, String), Grupo> = HashMap::new();
    let mut tope: HashMap<String, i64> = HashMap::new();
    {
        let mut q = base.prepare(&format!(
            "SELECT id, pedido, tipo, datos, {ts} FROM eventos
             WHERE tipo LIKE 'mensaje.%' ORDER BY id"
        ))?;
        let mut filas = q.query([])?;
        while let Some(f) = filas.next()? {
            let rowid: i64 = f.get(0)?;
            let pedido: String = f.get(1)?;
            let tipo: String = f.get(2)?;
            let datos: String = f.get(3)?;
            let ts: Option<i64> = f.get(4)?;
            let datos: serde_json::Value =
                serde_json::from_str(&datos).unwrap_or(serde_json::Value::Null);
            let Some(id) = datos.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let grupo = grupos.entry((pedido.clone(), id.to_string())).or_default();
            if tipo == crate::buzon::SENT {
                let sent = datos
                    .get("sent")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                if let Some(n) = numero(id) {
                    let actual = tope.entry(pedido).or_insert(n);
                    *actual = (*actual).max(n);
                }
                grupo.generaciones.push(Generacion { sent, ts, rowid });
            } else if tipo == crate::buzon::ACK || tipo == "mensaje.archivado" {
                let sent = datos
                    .get("sent")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                grupo.marcas.push((sent, rowid));
            } else {
                grupo.otros.push(rowid);
            }
        }
    }

    // Open obligations still cite their message: it is not retired.
    let mut citados: HashSet<(String, String)> = HashSet::new();
    {
        let mut q = base.prepare(
            "SELECT para, id FROM compromiso WHERE cerrada_ts IS NULL AND id IS NOT NULL",
        )?;
        let filas = q.query_map([], |f| Ok((f.get::<_, String>(0)?, f.get::<_, String>(1)?)))?;
        for fila in filas {
            let (para, id) = fila?;
            citados.insert((crate::buzon::key(&para), id));
        }
    }

    let mut a_borrar: Vec<Vec<i64>> = Vec::new();
    for ((pedido, id), grupo) in &grupos {
        if grupo.generaciones.is_empty() {
            continue;
        }
        let Some(n) = numero(id) else {
            continue;
        };
        if n >= tope.get(pedido).copied().unwrap_or(0) {
            continue;
        }
        if citados.contains(&(pedido.clone(), id.clone())) {
            continue;
        }
        let viejas = grupo
            .generaciones
            .iter()
            .all(|g| g.ts.is_some_and(|t| t < corte));
        if !viejas || !grupo.generaciones.iter().all(|g| grupo.leida(g)) {
            continue;
        }
        let mut filas: Vec<i64> = grupo.generaciones.iter().map(|g| g.rowid).collect();
        filas.extend(grupo.marcas.iter().map(|(_, rowid)| *rowid));
        filas.extend(grupo.otros.iter().copied());
        a_borrar.push(filas);
    }
    for lote in a_borrar.chunks(LOTE) {
        let tx = base.unchecked_transaction()?;
        for filas in lote {
            for rowid in filas {
                tx.execute("DELETE FROM eventos WHERE id = ?1", [rowid])?;
            }
        }
        tx.commit()?;
        out.mensajes += lote.len();
        base.execute_batch("PRAGMA incremental_vacuum;")?;
    }

    // Notice facts, same rule: one pass, then batched deletes.
    let mut avisos: Vec<i64> = Vec::new();
    {
        let ts = epoca("ts");
        let mut q = base.prepare(&format!(
            "SELECT id, {ts} FROM eventos WHERE pedido LIKE 'aviso:%'"
        ))?;
        let mut filas = q.query([])?;
        while let Some(f) = filas.next()? {
            let rowid: i64 = f.get(0)?;
            let ts: Option<i64> = f.get(1)?;
            if ts.is_some_and(|t| t < corte) {
                avisos.push(rowid);
            }
        }
    }
    for lote in avisos.chunks(LOTE) {
        let tx = base.unchecked_transaction()?;
        for rowid in lote {
            tx.execute("DELETE FROM eventos WHERE id = ?1", [rowid])?;
        }
        tx.commit()?;
        out.avisos += lote.len();
        base.execute_batch("PRAGMA incremental_vacuum;")?;
    }
    Ok(out)
}
