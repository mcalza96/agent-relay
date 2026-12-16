//! Single-writer mailboxes: every `<buzon>.md` is a generated view.
//!
//! Since FUENTE-UNICA-S3 the `mensaje.*` facts in `eventos.db` are the only
//! source: `send` records `mensaje.enviado`, `ack` records `mensaje.ack`,
//! annotations record `mensaje.anotado`, the archiver records
//! `mensaje.archivado`, and every mutation regenerates the view file. The
//! legacy files are imported once by [`crate::semilla`] and never parsed
//! anywhere else. The file lock covers ID reservation in the single
//! `eventos.db` outbox (FUENTE-UNICA-S7: the per-mailbox `<pm>.avisos.db`
//! files are retired), and the `(ticket, event, recipient)` key still makes
//! a resend idempotent.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use crate::format::{format_read, is_id, is_valid_name, normalize, render, Message};
use crate::{semilla, Error};

/// Parameters of `send`. `when` fixes the timestamp (clock injection in tests).
pub struct SendRequest<'a> {
    pub sender: &'a str,
    pub text: &'a str,
    pub when: &'a str,
    pub ticket: &'a str,
    pub event: Option<&'a str>,
}

/// Result of `send`: `M-NNN` ID and whether it was a resend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendResult {
    pub id: String,
    pub duplicated: bool,
}

/// Outcome of acking one id, in the words the CLI prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckEstado {
    /// A live unread row turned read.
    Ok,
    /// Known but already read: nothing changed.
    YaLeido,
    /// No live or archived row carries this id.
    NoExiste,
}

impl std::fmt::Display for AckEstado {
    /// The cell the CLI prints after `M-NNN:`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AckEstado::Ok => "ok",
            AckEstado::YaLeido => "ya leído",
            AckEstado::NoExiste => "no existe",
        })
    }
}

/// Dedup key: `(ticket, event, recipient)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub ticket: String,
    pub event: String,
    pub recipient: String,
}

impl Key {
    /// Canonical text, with a separator absent from ticket IDs.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}",
            self.ticket, self.event, self.recipient
        )
    }
}

/// A `root/<pm>.md` mailbox.
pub struct Mailbox {
    root: PathBuf,
    pm: String,
}

impl Mailbox {
    /// Build the mailbox; an invalid name fails before touching disk.
    pub fn new(root: &Path, pm: &str) -> Result<Self, Error> {
        if !is_valid_name(pm) {
            return Err(Error::InvalidMailbox(pm.to_string()));
        }
        Ok(Self {
            root: root.to_path_buf(),
            pm: pm.to_string(),
        })
    }

    /// Path of the live view (`<root>/<pm>.md`).
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.root.join(format!("{}.md", self.pm))
    }

    /// Ruta del lock_path compartido con el puente Python.
    fn lock_path(&self) -> PathBuf {
        self.root.join(".relay").join(format!("{}.lock", self.pm))
    }

    /// Opens the event database of this inbox.
    fn events(&self) -> Result<rusqlite::Connection, Error> {
        Ok(relay_log::conectar(&relay_log::ruta_db(&self.root))?)
    }

    /// Opens it only when the file already exists; readers never create it.
    fn events_if_present(&self) -> Option<rusqlite::Connection> {
        relay_log::connect_if_present(&relay_log::ruta_db(&self.root))
    }

    /// Maps a folded row to the view row.
    fn view_row(row: &relay_log::buzon::Row) -> Message {
        Message {
            id: row.id.clone(),
            sender: row.sender.clone(),
            sent: row.sent.clone(),
            text: row.text.clone(),
            read: row
                .read
                .as_ref()
                .map(|m| m.when.clone())
                .unwrap_or_else(|| "unread".to_string()),
            ack_by: row.read.as_ref().map(|m| m.by.clone()).unwrap_or_default(),
        }
    }

    /// Live rows from the events (imports the legacy files once).
    fn live_rows(&self) -> Result<Vec<Message>, Error> {
        semilla::ensure(&self.root, &self.pm)?;
        let Some(base) = self.events_if_present() else {
            return Ok(Vec::new());
        };
        Ok(relay_log::buzon::live(&base, &self.pm)?
            .iter()
            .map(Self::view_row)
            .collect())
    }

    /// Live rows from the events without touching the legacy files: a pure
    /// read for paths that never write (the panel). Mailboxes whose legacy
    /// rows were never imported read empty here until a writer imports them.
    fn live_rows_frias(&self) -> Result<Vec<Message>, Error> {
        let Some(base) = self.events_if_present() else {
            return Ok(Vec::new());
        };
        Ok(relay_log::buzon::live(&base, &self.pm)?
            .iter()
            .map(Self::view_row)
            .collect())
    }

    /// Every row, live and archived (imports the legacy files once).
    fn every_row(&self) -> Result<Vec<Message>, Error> {
        semilla::ensure(&self.root, &self.pm)?;
        let Some(base) = self.events_if_present() else {
            return Ok(Vec::new());
        };
        Ok(relay_log::buzon::all(&base, &self.pm)?
            .iter()
            .map(Self::view_row)
            .collect())
    }

    /// Read the live rows; a missing mailbox is empty.
    pub fn messages(&self) -> Result<Vec<Message>, Error> {
        self.live_rows()
    }

    /// Read the live rows without importing the legacy files: a pure read
    /// for paths that never write (the panel). Mailboxes whose legacy rows
    /// were never imported read empty here until a writer imports them.
    pub fn messages_frias(&self) -> Result<Vec<Message>, Error> {
        self.live_rows_frias()
    }

    /// Archived rows; a missing mailbox is empty.
    pub fn archived(&self) -> Result<Vec<Message>, Error> {
        semilla::ensure(&self.root, &self.pm)?;
        let Some(base) = self.events_if_present() else {
            return Ok(Vec::new());
        };
        Ok(relay_log::buzon::archived(&base, &self.pm)?
            .iter()
            .map(Self::view_row)
            .collect())
    }

    /// Every row, live and archived; a missing mailbox is empty.
    pub fn all_messages(&self) -> Result<Vec<Message>, Error> {
        self.every_row()
    }

    /// Regenerates the live view from the events.
    fn render(&self, rows: &[Message]) -> Result<(), Error> {
        std::fs::write(self.path(), render(&self.pm, rows)).map_err(|e| Error::Io {
            path: self.path().display().to_string(),
            reason: e.to_string(),
        })
    }

    /// Appends one row to an existing view; `false` (nothing written) when
    /// there is no view yet or it does not end in a newline, so the caller
    /// regenerates it whole instead.
    fn append_row(&self, fila: &Message) -> bool {
        use std::io::{Read, Seek, SeekFrom, Write};
        let Ok(mut file) = OpenOptions::new().read(true).append(true).open(self.path()) else {
            return false;
        };
        let mut last = [0u8; 1];
        let termina_bien = file.seek(SeekFrom::End(-1)).is_ok()
            && file.read_exact(&mut last).is_ok()
            && last[0] == b'\n';
        termina_bien && writeln!(file, "{}", fila.row()).is_ok()
    }

    /// Send a message. The ID is reserved in the single `eventos.db`
    /// outbox; a resend with the same key adds no row and returns the
    /// original ID. The row enters as a `mensaje.enviado` fact and the view
    /// regenerates.
    pub fn send(&self, request: &SendRequest<'_>) -> Result<SendResult, Error> {
        if !is_valid_name(request.sender) {
            return Err(Error::Sender(request.sender.to_string()));
        }
        let text = normalize(request.text);
        if text.is_empty() {
            return Err(Error::Empty);
        }
        if !crate::format::is_valid_label(&text) {
            return Err(Error::Label);
        }
        if is_manual_listo(&text, request.sender) {
            return Err(Error::ManualListo);
        }
        std::fs::create_dir_all(self.root.join(".relay")).map_err(|e| Error::Io {
            path: self.root.display().to_string(),
            reason: e.to_string(),
        })?;
        let lock_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.lock_path())
            .map_err(|e| Error::Io {
                path: self.lock_path().display().to_string(),
                reason: e.to_string(),
            })?;
        lock_file.lock().map_err(|e| Error::Lock(e.to_string()))?;
        let result = self.send_locked(&text, request);
        lock_file.unlock().map_err(|e| Error::Lock(e.to_string()))?;
        result
    }

    fn send_locked(&self, text: &str, request: &SendRequest<'_>) -> Result<SendResult, Error> {
        let base = self.events()?;
        // One connection per send: a seeded mailbox (the common case) is a
        // single probe on it, with no second open and no walk over events.
        if !relay_log::buzon::seeded(&base, &self.pm)? {
            semilla::ensure(&self.root, &self.pm)?;
        }
        // FUENTE-UNICA-S7: the retired per-mailbox `<pm>.avisos.db` moves
        // its keys in once, then the single `eventos.db` outbox reserves.
        let _ = relay_log::buzon::importar_claves(&base, &self.root, &self.pm);
        let key = Key {
            ticket: request.ticket.to_string(),
            event: request.event.unwrap_or(text).to_string(),
            recipient: self.pm.clone(),
        };
        let (id, is_new) = relay_log::buzon::reservar(&base, &self.pm, &key.text())?;
        if !is_new {
            return Ok(SendResult {
                id,
                duplicated: true,
            });
        }
        let nueva = relay_log::buzon::record_sent(
            &base,
            &self.pm,
            &id,
            request.sender,
            text,
            request.when,
            0,
        )?;
        // A send only adds the newest row: append it to the view instead of
        // folding the whole history and rewriting the file, which made every
        // send O(mailbox) and N sends O(N^2) (BUZON-INCREMENTAL). Rows that
        // change (ack, rewrite, archive) still regenerate the view.
        let fila = Message {
            id: id.clone(),
            sender: request.sender.to_string(),
            sent: request.when.to_string(),
            text: text.to_string(),
            read: "unread".to_string(),
            ack_by: String::new(),
        };
        if !(nueva && self.append_row(&fila)) {
            let rendered = self.live_rows_from(&base)?;
            self.render(&rendered)?;
        }
        Ok(SendResult {
            id,
            duplicated: false,
        })
    }

    /// Live rows straight from an open event database (no re-seed: the
    /// caller seeded already).
    fn live_rows_from(&self, base: &rusqlite::Connection) -> Result<Vec<Message>, Error> {
        Ok(relay_log::buzon::live(base, &self.pm)?
            .iter()
            .map(Self::view_row)
            .collect())
    }

    /// `relay inbox read`: print only unread rows unless `all` is requested.
    pub fn read(&self, todos: bool) -> Result<String, Error> {
        let root = self.root.to_string_lossy();
        Ok(format_read(&self.messages()?, &root, &self.pm, todos))
    }

    /// `relay inbox ack`: mark IDs read, one by one. Every id gets its own
    /// outcome, in input order: a live unread row turns read (`Ok`), a
    /// known id with nothing unread is already read (`YaLeido`), and an
    /// unknown id does not exist (`NoExiste`). A bad id never aborts the
    /// rest. Archived IDs count as known (like the old file scan: only live
    /// rows change, and only the view regenerates).
    pub fn ack(
        &self,
        ids: &[String],
        when: &str,
        actor: &str,
    ) -> Result<Vec<(String, AckEstado)>, Error> {
        if !self.path().is_file() && !relay_log::ruta_db(&self.root).is_file() {
            return Ok(ids
                .iter()
                .map(|id| (id.clone(), AckEstado::NoExiste))
                .collect());
        }
        std::fs::create_dir_all(self.root.join(".relay")).map_err(|e| Error::Io {
            path: self.root.display().to_string(),
            reason: e.to_string(),
        })?;
        let lock_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.lock_path())
            .map_err(|e| Error::Io {
                path: self.lock_path().display().to_string(),
                reason: e.to_string(),
            })?;
        lock_file.lock().map_err(|e| Error::Lock(e.to_string()))?;
        let result = self.ack_locked(ids, when, actor);
        lock_file.unlock().map_err(|e| Error::Lock(e.to_string()))?;
        result
    }

    fn ack_locked(
        &self,
        ids: &[String],
        when: &str,
        actor: &str,
    ) -> Result<Vec<(String, AckEstado)>, Error> {
        semilla::ensure(&self.root, &self.pm)?;
        let base = self.events()?;
        let live_rows = relay_log::buzon::live(&base, &self.pm)?;
        let archived_rows = relay_log::buzon::archived(&base, &self.pm)?;
        let archived: HashSet<&str> = archived_rows.iter().map(|r| r.id.as_str()).collect();
        let mut hechos = Vec::with_capacity(ids.len());
        for id in ids {
            // Each unread generation carries its own ack key (`id` + `sent`
            // stamp): an old generation's ack never swallows the live row's.
            let pendientes: Vec<&str> = live_rows
                .iter()
                .filter(|r| r.id == *id && r.read.is_none())
                .map(|r| r.sent.as_str())
                .collect();
            if pendientes.is_empty() {
                let conocido =
                    live_rows.iter().any(|r| r.id == *id) || archived.contains(id.as_str());
                hechos.push((
                    id.clone(),
                    if conocido {
                        AckEstado::YaLeido
                    } else {
                        AckEstado::NoExiste
                    },
                ));
                continue;
            }
            for sent in pendientes {
                relay_log::buzon::record_ack(&base, &self.pm, id, sent, when, actor)?;
            }
            hechos.push((id.clone(), AckEstado::Ok));
        }
        let rendered = self.live_rows_from(&base)?;
        if !rendered.is_empty() || self.path().is_file() {
            self.render(&rendered)?;
        }
        Ok(hechos)
    }

    /// Rewrites one unread live row under one lock: `change` maps the current
    /// cell text to its replacement, and `read` optionally stamps it read
    /// first (the `reemplazar` note carries `Some`, the grouped-fact suffix
    /// `None`). Returns whether the row changed; the view regenerates only
    /// then. Archived rows and unknown ids never change, like the old file
    /// scan. The lock covers read-modify-write, so grouped sends cannot
    /// lose each other's suffix.
    pub fn rewrite_unread(
        &self,
        id: &str,
        read: Option<(&str, &str)>,
        change: impl FnOnce(&str) -> String,
    ) -> Result<bool, Error> {
        std::fs::create_dir_all(self.root.join(".relay")).map_err(|e| Error::Io {
            path: self.root.display().to_string(),
            reason: e.to_string(),
        })?;
        let lock_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.lock_path())
            .map_err(|e| Error::Io {
                path: self.lock_path().display().to_string(),
                reason: e.to_string(),
            })?;
        lock_file.lock().map_err(|e| Error::Lock(e.to_string()))?;
        let result = self.rewrite_unread_locked(id, read, change);
        lock_file.unlock().map_err(|e| Error::Lock(e.to_string()))?;
        result
    }

    fn rewrite_unread_locked(
        &self,
        id: &str,
        read: Option<(&str, &str)>,
        change: impl FnOnce(&str) -> String,
    ) -> Result<bool, Error> {
        semilla::ensure(&self.root, &self.pm)?;
        let Some(base) = self.events_if_present() else {
            return Ok(false);
        };
        let Some(row) = relay_log::buzon::live(&base, &self.pm)?
            .into_iter()
            .find(|r| r.id == id && r.read.is_none())
        else {
            return Ok(false);
        };
        let text = change(&row.text);
        if let Some((cuando, actor)) = read {
            relay_log::buzon::record_ack(&base, &self.pm, id, &row.sent, cuando, actor)?;
        }
        relay_log::buzon::record_noted(
            &base,
            &self.pm,
            id,
            &text,
            "sistema",
            read.map(|(c, _)| c).unwrap_or(row.sent.as_str()),
        )?;
        self.render(&self.live_rows_from(&base)?)?;
        Ok(true)
    }

    /// Archives `(id, month)` rows under one lock: records the facts,
    /// regenerates the live view and appends the rows to the monthly
    /// archive views (same bytes as the old file move, deduplicated by the
    /// facts: an already-archived id never appends twice).
    pub fn archive(&self, retiradas: &[(String, String)]) -> Result<(), Error> {
        if retiradas.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(self.root.join(".relay")).map_err(|e| Error::Io {
            path: self.root.display().to_string(),
            reason: e.to_string(),
        })?;
        let lock_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.lock_path())
            .map_err(|e| Error::Io {
                path: self.lock_path().display().to_string(),
                reason: e.to_string(),
            })?;
        lock_file.lock().map_err(|e| Error::Lock(e.to_string()))?;
        let result = self.archive_locked(retiradas);
        lock_file.unlock().map_err(|e| Error::Lock(e.to_string()))?;
        result
    }

    fn archive_locked(&self, retiradas: &[(String, String)]) -> Result<(), Error> {
        semilla::ensure(&self.root, &self.pm)?;
        let base = self.events()?;
        let mut rows: HashMap<String, Vec<Message>> = HashMap::new();
        for m in self.live_rows_from(&base)? {
            rows.entry(m.id.clone()).or_default().push(m);
        }
        let done: HashSet<(String, String)> = relay_log::buzon::archived(&base, &self.pm)?
            .into_iter()
            .map(|r| (r.id, r.sent))
            .collect();
        let mut por_mes: BTreeMap<String, Vec<Message>> = BTreeMap::new();
        for (id, mes) in retiradas {
            // Each archived generation carries its own fact (`id` + `sent`):
            // a live row sharing its id with an old archived generation is
            // still archivable; an already-archived generation is skipped.
            let Some(filas) = rows.remove(id) else {
                continue;
            };
            for fila in filas {
                if done.contains(&(fila.id.clone(), fila.sent.clone())) {
                    continue;
                }
                relay_log::buzon::record_archived(
                    &base, &self.pm, &fila.id, &fila.sent, mes, "sistema", &fila.sent,
                )?;
                por_mes.entry(mes.clone()).or_default().push(fila);
            }
        }
        let live = self.live_rows_from(&base)?;
        self.render(&live)?;
        for (mes, filas) in &por_mes {
            self.append_archive(mes, filas)?;
        }
        Ok(())
    }

    /// Appends rows to the monthly archive view, creating it with the
    /// legacy header when new (same bytes the old file move wrote).
    fn append_archive(&self, mes: &str, filas: &[Message]) -> Result<(), Error> {
        let destino = self
            .root
            .join("archivo")
            .join(format!("{}-{mes}.md", self.pm));
        if let Some(padre) = destino.parent() {
            std::fs::create_dir_all(padre).map_err(|e| Error::Io {
                path: padre.display().to_string(),
                reason: e.to_string(),
            })?;
        }
        let mut salida = String::new();
        if !destino.is_file() {
            salida.push_str(&format!(
                "# Buzon {} (archivo {mes})\n\n| Id | De | Fecha | Texto | Leido |\n|---|---|---|---|---|\n",
                self.pm
            ));
        } else {
            salida.push_str(&std::fs::read_to_string(&destino).map_err(|e| Error::Io {
                path: destino.display().to_string(),
                reason: e.to_string(),
            })?);
            if !salida.ends_with('\n') {
                salida.push('\n');
            }
        }
        for f in filas {
            salida.push_str(&f.row());
            salida.push('\n');
        }
        std::fs::write(&destino, salida).map_err(|e| Error::Io {
            path: destino.display().to_string(),
            reason: e.to_string(),
        })
    }
}

/// A `[listo]` whose sender is not the delivery path is rejected here, for
/// every transport: only `dev_worktree entregar` on accept emits it. The
/// delivery sender (`dev_worktree`) never matches the `dev-` prefix.
#[must_use]
fn is_manual_listo(text: &str, sender: &str) -> bool {
    sender.starts_with("dev-") && crate::format::label(text) == Some("listo")
}

/// Was `token` already delivered? To the `po` mailbox, live or archived,
/// or with `any_mailbox` to any live mailbox.
///
/// Port of `pr_watch._already_delivered` / `_aviso_pr_ya_emitido` (RUST-66
/// paso 2): registrar-pr, the reviewer and the PR watch ask it before a
/// notice. Since FUENTE-UNICA-S3 it folds the `mensaje.*` facts: archived
/// rows count through the events, and no archive file is opened.
pub fn token_delivered(
    root: &Path,
    po: &str,
    token: &str,
    any_mailbox: bool,
) -> Result<bool, Error> {
    let live = if any_mailbox {
        mailboxes(root)?
    } else {
        vec![po.to_string()]
    };
    for pm in live {
        let mailbox = Mailbox::new(root, &pm)?;
        if mailbox.every_row()?.iter().any(|m| m.text.contains(token)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Mailboxes present in `<root>`: every legacy view file plus every mailbox
/// with `mensaje.*` facts, ordered like Python's `mailboxes()`. Listing a
/// directory is not reading a mailbox: the rows still come from the events.
/// A pure read: legacy rows are imported by whoever writes (or touches) the
/// mailbox, never by the listing, so the panel lists without writing.
pub fn mailboxes(root: &Path) -> Result<Vec<String>, Error> {
    let mut names = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entrada in entries.flatten() {
            let name = entrada.file_name().to_string_lossy().to_string();
            if name.ends_with(".md") && entrada.path().is_file() {
                names.insert(name.trim_end_matches(".md").to_string());
            }
        }
    }
    for buzon in semilla::nombres_legado(root) {
        names.insert(buzon);
    }
    if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(root)) {
        for buzon in relay_log::buzon::mailboxes(&base)? {
            names.insert(buzon);
        }
    }
    let mut out: Vec<String> = names.into_iter().collect();
    out.sort();
    Ok(out)
}

/// `relay inbox check`: duplicates, unreadable dates, messages older than
/// the threshold, and unregistered gestiones with old unread mail.
///
/// `now` is injected (`relay-core::entorno::Sistema` in the CLI, a fixed double
/// in tests). It triggers no sweep and no wake: those live in the engine.
/// `casa` is the registry home (`AGENT_RELAY_DIR` or `~/.agent-relay`); with
/// `None` the registry section is skipped, like a missing `proyectos.toml`.
pub fn check(
    root: &Path,
    max_hours: f64,
    now: &str,
    casa: Option<&Path>,
) -> Result<Vec<String>, Error> {
    let ahora_seg = match seconds(now) {
        Some(s) => s,
        None => return Err(Error::Date(now.to_string())),
    };
    let mut flags = Vec::new();
    for pm in mailboxes(root)? {
        let buz = Mailbox::new(root, &pm)?;
        let mut seen = HashSet::new();
        for m in buz.messages()? {
            if !seen.insert(m.id.clone()) {
                flags.push(format!("{pm}: {} repeats", m.id));
            }
            if !m.unread() {
                continue;
            }
            match seconds(&m.sent) {
                None => flags.push(format!(
                    "{pm}: {} has an unreadable date '{}'",
                    m.id, m.sent
                )),
                Some(sent) => {
                    let hours = (ahora_seg - sent) as f64 / 3600.0;
                    if hours > max_hours {
                        flags.push(format!(
                            "{pm}: {} from {} unread for {:.0} h",
                            m.id, m.sender, hours
                        ));
                    }
                }
            }
        }
    }
    // Unregistered gestiones: the registry section never fails the check,
    // like Python's tolerant registry read (missing file means no exclusions).
    // `raiz` is two levels above the inbox, like `unregistered.sin_registro`.
    if let Some(casa) = casa {
        if let Ok(registro) = relay_config::registro::leer_registro(&casa.join("proyectos.toml")) {
            if let Some(raiz) = root.ancestors().nth(2) {
                flags.extend(crate::sin_registro::sin_registro(
                    ahora_seg as f64,
                    raiz,
                    &registro,
                ));
            }
        }
    }
    Ok(flags)
}

/// Seconds since the epoch for Python's `FMT` and Rust RFC 3339.
pub fn seconds(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() < 16 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let year = text.get(0..4)?.parse::<i64>().ok()?;
    let month = text.get(5..7)?.parse::<u32>().ok()?;
    let day = text.get(8..10)?.parse::<u32>().ok()?;
    if !matches!(b.get(10), Some(b' ') | Some(b'T')) {
        return None;
    }
    let hour = text.get(11..13)?.parse::<i64>().ok()?;
    let minute = text.get(14..16)?.parse::<i64>().ok()?;
    let tail = text.get(16..).unwrap_or("").trim();
    let (second, zone) = if tail.starts_with(':') {
        (tail.get(1..3)?.parse::<i64>().ok()?, tail.get(3..)?.trim())
    } else {
        (0_i64, tail)
    };
    let offset = if zone.is_empty() || zone == "Z" {
        0_i64
    } else {
        let (signo, rest) = match zone.as_bytes().first() {
            Some(b'+') => (1_i64, &zone[1..]),
            Some(b'-') => (-1_i64, &zone[1..]),
            _ => return None,
        };
        let clean = rest.replace(':', "");
        let hh = clean.get(0..2)?.parse::<i64>().ok()?;
        let mm = clean.get(2..4)?.parse::<i64>().ok()?;
        signo * (hh * 3600 + mm * 60)
    };
    let dias = relay_core::entorno::dias_desde_civil(year, i64::from(month), i64::from(day));
    Some(dias * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// An `M-NNN` ID and its number, for boundary tests.
#[must_use]
pub fn number(id: &str) -> Option<i64> {
    if is_id(id) {
        id[2..].parse().ok()
    } else {
        None
    }
}
