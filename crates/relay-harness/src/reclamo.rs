//! Read-claim context of one opencode session (SESSION-REPLACED, native).
//!
//! Which mailbox a session claims, from what its own store shows: its title
//! and the raw rows of its mailbox reads and sends. Only primary-key lookups
//! and LIKE-prefiltered single-session scans run, so the transcript is never
//! folded. Mirrors `adapters/opencode/detalle_sesion.py::_contexto_reclamo`.
#![forbid(unsafe_code)]

use rusqlite::{Connection, OptionalExtension};

use crate::sesion::Opencode;

/// LIKE prefilter for mailbox reads; the caller applies its exact pattern.
const LECTURA_LIKES: [&str; 1] = ["%relay inbox read %"];

/// One assistant row of a session, normalized to the stored-message shape
/// (`{"content":[parte]}`) that the caller's command reader already parses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilaNormalizada {
    /// Owning session id.
    pub sesion: String,
    /// Session working directory, when the session row carries one.
    pub directorio: Option<String>,
    /// Row creation time (epoch ms), `0` when the store column is absent.
    pub creado: i64,
    /// Part ordinal inside its message, `0` for stored messages.
    pub ordinal: i64,
    /// Message `data`, or a tool part wrapped as `{"content":[parte]}`.
    pub data: String,
}

/// Wraps one tool part as a one-part stored message.
fn como_mensaje(data: &str) -> String {
    format!("{{\"content\":[{data}]}}")
}

/// Rows of `ids` whose `data` matches `like`, from both store shapes:
/// assistant `session_message` rows and `session_part` tool parts (current
/// stores), oldest first. Parts are delivered wrapped as one-part messages,
/// so no second extractor is needed downstream. Without the `session_part`
/// table (or its time columns) only the message rows come back, as before.
/// `tope_recientes` bounds each shape to its newest rows (the caller
/// re-orders newest first); `None` returns every matching row.
#[must_use]
pub fn filas_normalizadas(
    db: &Connection,
    ids: &[String],
    like: &str,
    tope_recientes: Option<usize>,
) -> Vec<FilaNormalizada> {
    if ids.is_empty() {
        return Vec::new();
    }
    let marcas = vec!["?"; ids.len()].join(",");
    let mut params: Vec<&dyn rusqlite::ToSql> = Vec::new();
    for id in ids {
        params.push(id);
    }
    params.push(&like);
    let mut out: Vec<FilaNormalizada> = Vec::new();
    let orden_mensajes = tope_recientes.map_or_else(String::new, |n| {
        format!(" order by m.time_created desc limit {n}")
    });
    let sql_mensajes = format!(
        "select m.session_id, s.directory, m.time_created, 0, m.data \
         from session_message m join session_v2 s on s.id = m.session_id \
         where m.type = 'assistant' and m.session_id in ({marcas}) and m.data like ?{orden_mensajes}"
    );
    if let Ok(mut st) = db.prepare(&sql_mensajes) {
        if let Ok(filas) = st.query_map(params.as_slice(), |f| {
            Ok(FilaNormalizada {
                sesion: f.get(0)?,
                directorio: f.get(1)?,
                creado: f.get::<_, Option<i64>>(2)?.unwrap_or_default(),
                ordinal: f.get(3)?,
                data: f.get(4)?,
            })
        }) {
            out.extend(filas.filter_map(Result::ok));
        }
    }
    // Current stores keep tool calls in `session_part`; older/minimal
    // schemas may lack the time or ordinal columns, tried in that order.
    for (creado, ordinal) in [
        ("p.time_created", "p.ordinal"),
        ("0", "p.ordinal"),
        ("0", "0"),
    ] {
        let orden_partes = tope_recientes.map_or_else(String::new, |n| {
            format!(" order by {creado} desc limit {n}")
        });
        let sql_partes = format!(
            "select p.session_id, s.directory, {creado}, {ordinal}, p.data \
             from session_part p join session_v2 s on s.id = p.session_id \
             where p.type = 'tool' and p.session_id in ({marcas}) and p.data like ?{orden_partes}"
        );
        let Ok(mut st) = db.prepare(&sql_partes) else {
            continue;
        };
        if let Ok(filas) = st.query_map(params.as_slice(), |f| {
            Ok(FilaNormalizada {
                sesion: f.get(0)?,
                directorio: f.get(1)?,
                creado: f.get::<_, Option<i64>>(2)?.unwrap_or_default(),
                ordinal: f.get::<_, Option<i64>>(3)?.unwrap_or_default(),
                data: como_mensaje(&f.get::<_, String>(4)?),
            })
        }) {
            out.extend(filas.filter_map(Result::ok));
        }
        break;
    }
    out.sort_by_key(|f| (f.creado, f.ordinal));
    out
}

/// Raw rows the claim is rebuilt from (message `data` JSON, oldest first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contexto {
    /// Session title, `None` when archived or untitled.
    pub titulo: Option<String>,
    /// Session working directory.
    pub directorio: String,
    /// First user message.
    pub primera: Option<String>,
    /// Last user message.
    pub ultima: Option<String>,
    /// Assistant messages that mention `--from`.
    pub firmantes: Vec<String>,
    /// Assistant messages that look like mailbox reads.
    pub lecturas: Vec<String>,
}

impl Opencode {
    /// Claim context of `sesion`; `None` when the store or session is missing.
    #[must_use]
    pub fn contexto_reclamo(&self, sesion: &str) -> Option<Contexto> {
        let db = crate::sesion::abrir_lectura(self.ruta()).ok()?;
        let (titulo, directorio, archivada): (Option<String>, Option<String>, Option<i64>) = db
            .query_row(
                "select title, directory, time_archived from session_v2 where id = ?1",
                [sesion],
                |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)),
            )
            .optional()
            .ok()??;
        let una = |orden: &str| -> Option<String> {
            db.query_row(
                &format!(
                    "select data from session_message where session_id = ?1 \
                     and type = 'user' order by time_created {orden} limit 1"
                ),
                [sesion],
                |f| f.get(0),
            )
            .optional()
            .ok()
            .flatten()
        };
        let primera = una("asc");
        let ultima = una("desc");
        let con_like = |like: &str| -> Vec<String> {
            filas_normalizadas(&db, &[sesion.to_string()], like, None)
                .into_iter()
                .map(|f| f.data)
                .collect()
        };
        let firmantes = con_like("%--from%");
        let lecturas = con_like(LECTURA_LIKES[0]);
        Some(Contexto {
            titulo: if archivada.is_some() { None } else { titulo },
            directorio: directorio.unwrap_or_default(),
            primera,
            ultima,
            firmantes,
            lecturas,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{filas_normalizadas, Opencode};
    use rusqlite::Connection;

    fn tienda(con_partes: bool) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("opencode.db");
        let db = Connection::open(&path).expect("db");
        db.execute_batch(
            "create table session_v2 (id text primary key, parent_id text, title text, \
             directory text, time_archived integer); \
             create table session_message (id text primary key, session_id text, type text, \
             data text, time_created integer);",
        )
        .expect("tablas");
        if con_partes {
            db.execute_batch(
                "create table session_part (message_id text, session_id text, ordinal integer, \
                 type text, data text, time_created integer, time_updated integer);",
            )
            .expect("partes");
        }
        db.execute(
            "insert into session_v2 values ('ses-sintetica', null, 'titular', '/trabajo', null)",
            [],
        )
        .expect("sesion");
        let mensaje = |id: &str, creado: i64, data: String| {
            db.execute(
                "insert into session_message values (?1, 'ses-sintetica', 'assistant', ?2, ?3)",
                rusqlite::params![id, data, creado],
            )
            .expect("mensaje");
        };
        mensaje(
            "m-vieja",
            10,
            r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-vieja"}}}]}"#.to_string(),
        );
        mensaje(
            "m-firma",
            15,
            r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox send /g/inbox --from PM-viejafirma"}}}]}"#.to_string(),
        );
        if con_partes {
            for (ordinal, creado, data) in [
                (
                    0,
                    5,
                    r#"{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-primera"}}}"#,
                ),
                (
                    1,
                    25,
                    r#"{"type":"tool","state":{"input":{"command":"relay inbox send /g/inbox --from PM-firmante"}}}"#,
                ),
                (
                    2,
                    30,
                    r#"{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-nueva"}}}"#,
                ),
            ] {
                db.execute(
                    "insert into session_part values ('m-parte', 'ses-sintetica', ?1, 'tool', ?2, ?3, ?3)",
                    rusqlite::params![ordinal, data, creado],
                )
                .expect("parte");
            }
        }
        (dir, path)
    }

    #[test]
    fn contexto_reclamo_lee_session_part_en_orden_de_tiempo() {
        let (_dir, path) = tienda(true);
        let ctx = Opencode::en(path)
            .contexto_reclamo("ses-sintetica")
            .expect("contexto");
        assert_eq!(
            ctx.lecturas,
            vec![
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-primera"}}}]}"#.to_string(),
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-vieja"}}}]}"#.to_string(),
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-nueva"}}}]}"#.to_string(),
            ]
        );
        assert_eq!(
            ctx.firmantes,
            vec![
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox send /g/inbox --from PM-viejafirma"}}}]}"#.to_string(),
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox send /g/inbox --from PM-firmante"}}}]}"#.to_string(),
            ]
        );
    }

    #[test]
    fn sin_tabla_session_part_responde_como_hoy() {
        let (_dir, path) = tienda(false);
        let ctx = Opencode::en(path)
            .contexto_reclamo("ses-sintetica")
            .expect("contexto");
        assert_eq!(
            ctx.lecturas,
            vec![r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-vieja"}}}]}"#.to_string()]
        );
        assert_eq!(
            ctx.firmantes,
            vec![r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox send /g/inbox --from PM-viejafirma"}}}]}"#.to_string()]
        );
    }

    #[test]
    fn filas_normalizadas_entrega_las_partes_como_mensajes() {
        let (_dir, path) = tienda(true);
        let db = Connection::open(&path).expect("db");
        let filas = filas_normalizadas(
            &db,
            &["ses-sintetica".to_string()],
            "%relay inbox read %",
            None,
        );
        let datos: Vec<&str> = filas.iter().map(|f| f.data.as_str()).collect();
        assert_eq!(
            datos,
            vec![
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-primera"}}}]}"#,
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-vieja"}}}]}"#,
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-nueva"}}}]}"#,
            ]
        );
        assert!(filas.iter().all(|f| f.sesion == "ses-sintetica"));
    }

    #[test]
    fn filas_normalizadas_tolera_partes_sin_tiempo_ni_ordinal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("opencode.db");
        let db = Connection::open(&path).expect("db");
        db.execute_batch(
            "create table session_v2 (id text primary key, parent_id text, title text, \
             directory text, time_archived integer); \
             create table session_message (id text primary key, session_id text, type text, \
             data text, time_created integer); \
             create table session_part (message_id text, session_id text, type text, data text); \
             insert into session_v2 values ('ses-minima', null, '', '/trabajo', null);",
        )
        .expect("tablas");
        db.execute(
            "insert into session_part values ('m', 'ses-minima', 'tool', ?1)",
            [r#"{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-minima"}}}"#],
        )
        .expect("tool");
        db.execute(
            "insert into session_part values ('m', 'ses-minima', 'text', ?1)",
            [r#"{"type":"text","text":"relay inbox read '/g/inbox' PM-minima"}"#],
        )
        .expect("texto");
        let filas = filas_normalizadas(
            &db,
            &["ses-minima".to_string()],
            "%relay inbox read %",
            None,
        );
        assert_eq!(
            filas.iter().map(|f| f.data.as_str()).collect::<Vec<_>>(),
            vec![
                r#"{"content":[{"type":"tool","state":{"input":{"command":"relay inbox read '/g/inbox' PM-minima"}}}]}"#
            ]
        );
    }
}
