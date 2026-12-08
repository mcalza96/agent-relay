//! Read-claim context of one opencode session (SESSION-REPLACED, native).
//!
//! Which mailbox a session claims, from what its own store shows: its title
//! and the raw rows of its mailbox reads and sends. Only primary-key lookups
//! and LIKE-prefiltered single-session scans run, so the transcript is never
//! folded. Mirrors `adapters/opencode/detalle_sesion.py::_contexto_reclamo`.
#![forbid(unsafe_code)]

use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::sesion::Opencode;

/// LIKE prefilter for mailbox reads; the caller applies its exact pattern.
const LECTURA_LIKES: [&str; 4] = [
    "%inbox.py read %",
    "%relay.py inbox read %",
    "%relay.pyz inbox read %",
    "%relay inbox read %",
];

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
        let db = Connection::open_with_flags(self.ruta(), OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        let _ = db.busy_timeout(std::time::Duration::from_secs(5));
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
        let varias = |sql: &str, extra: &[&str]| -> Vec<String> {
            let Ok(mut st) = db.prepare(sql) else {
                return Vec::new();
            };
            let mut params: Vec<&dyn rusqlite::ToSql> = vec![&sesion];
            for e in extra {
                params.push(e);
            }
            st.query_map(params.as_slice(), |f| f.get::<_, String>(0))
                .map(|filas| filas.filter_map(Result::ok).collect())
                .unwrap_or_default()
        };
        let firmantes = varias(
            "select data from session_message where session_id = ?1 \
             and type = 'assistant' and data like '%--from%' order by time_created",
            &[],
        );
        let lecturas = varias(
            "select data from session_message where session_id = ?1 \
             and type = 'assistant' and (data like ?2 or data like ?3 or data like ?4 \
             or data like ?5) order by time_created",
            &LECTURA_LIKES,
        );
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
