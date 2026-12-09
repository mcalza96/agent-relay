//! Single-writer mailboxes: this module writes every `inbox/*.md`.
//!
//! The file lock covers both ID reservation in the outbox and row append, so
//! four processes cannot interleave out-of-order rows. The
//! `(ticket, event, recipient)` key makes a resend idempotent.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use crate::format::{format_read, is_id, is_valid_name, normalize, parse, HEADER};
use crate::outbox::{Key, Outbox};
use crate::Error;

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

    /// Path of the live file (`<root>/<pm>.md`).
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.root.join(format!("{}.md", self.pm))
    }

    /// Ruta del lock_path compartido con el puente Python.
    fn lock_path(&self) -> PathBuf {
        self.root.join(".relay").join(format!("{}.lock", self.pm))
    }

    /// Read the live rows; a missing mailbox is empty.
    pub fn messages(&self) -> Result<Vec<crate::format::Message>, Error> {
        match std::fs::read_to_string(self.path()) {
            Ok(text) => Ok(parse(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(Error::Io {
                path: self.path().display().to_string(),
                reason: e.to_string(),
            }),
        }
    }

    /// Highest ID already written: live rows, archived rows and Python's `.seq`.
    fn max_id(&self) -> Result<i64, Error> {
        let vivo = self
            .messages()?
            .iter()
            .filter_map(|m| m.id[2..].parse::<i64>().ok())
            .max()
            .unwrap_or(0);
        let archived = max_archived(&self.root, &self.pm);
        let seq = std::fs::read_to_string(format!("{}.seq", self.path().display()))
            .unwrap_or_default()
            .trim()
            .parse::<i64>()
            .unwrap_or(0);
        Ok(vivo.max(archived).max(seq))
    }

    /// Send a message. The ID comes from the outbox AUTOINCREMENT; a resend with
    /// the same key adds no row and returns the original ID.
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
        let outbox = Outbox::open(&self.root, &self.pm)?;
        outbox.ensure_min(self.max_id()?)?;
        let key = Key {
            ticket: request.ticket.to_string(),
            event: request.event.unwrap_or(text).to_string(),
            recipient: self.pm.clone(),
        };
        let reserva = outbox.reserve(&key)?;
        if !reserva.is_new {
            return Ok(SendResult {
                id: format!("M-{}", reserva.id),
                duplicated: true,
            });
        }
        let id = format!("M-{}", reserva.id);
        let message = crate::format::Message {
            id: id.clone(),
            sender: request.sender.to_string(),
            sent: request.when.to_string(),
            text: text.to_string(),
            read: "unread".to_string(),
            ack_by: String::new(),
        };
        let previous = std::fs::read_to_string(self.path()).unwrap_or_default();
        let base = if previous.is_empty() {
            HEADER.replace("{pm}", &self.pm)
        } else {
            previous
        };
        let new = format!("{}\n{}\n", base.trim_end_matches('\n'), message.row());
        std::fs::write(self.path(), new).map_err(|e| Error::Io {
            path: self.path().display().to_string(),
            reason: e.to_string(),
        })?;
        std::fs::write(
            format!("{}.seq", self.path().display()),
            reserva.id.to_string(),
        )
        .map_err(|e| Error::Io {
            path: self.path().display().to_string(),
            reason: e.to_string(),
        })?;
        Ok(SendResult {
            id,
            duplicated: false,
        })
    }

    /// `inbox.py read`: print only unread rows unless `all` is requested.
    pub fn read(&self, todos: bool) -> Result<String, Error> {
        let root = self.root.to_string_lossy();
        Ok(format_read(&self.messages()?, &root, &self.pm, todos))
    }

    /// `inbox.py ack`: mark IDs read; return the ones that did not exist.
    pub fn ack(&self, ids: &[String], when: &str, actor: &str) -> Result<Vec<String>, Error> {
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

    fn ack_locked(&self, ids: &[String], when: &str, actor: &str) -> Result<Vec<String>, Error> {
        let text = match std::fs::read_to_string(self.path()) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ids.to_vec());
            }
            Err(e) => {
                return Err(Error::Io {
                    path: self.path().display().to_string(),
                    reason: e.to_string(),
                })
            }
        };
        let archived = max_archived(&self.root, &self.pm);
        let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        let mut output = Vec::new();
        for line in text.lines() {
            let mut messages = parse(line);
            if let Some(mut m) = messages.pop() {
                if wanted.contains(m.id.as_str()) {
                    seen.insert(m.id.clone());
                    if m.unread() {
                        m.read = when.to_string();
                        m.ack_by = actor.to_string();
                    }
                    output.push(m.row());
                    continue;
                }
            }
            output.push(line.to_string());
        }
        std::fs::write(self.path(), format!("{}\n", output.join("\n"))).map_err(|e| Error::Io {
            path: self.path().display().to_string(),
            reason: e.to_string(),
        })?;
        let mut missing: Vec<String> = ids
            .iter()
            .filter(|id| !seen.contains(*id) && !is_archived(id, archived))
            .cloned()
            .collect();
        missing.sort();
        Ok(missing)
    }
}

/// A `[listo]` whose sender is not the delivery path is rejected here, for
/// every transport: only `dev_worktree entregar` on accept emits it. The
/// delivery sender (`dev_worktree`) never matches the `dev-` prefix.
#[must_use]
fn is_manual_listo(text: &str, sender: &str) -> bool {
    sender.starts_with("dev-") && crate::format::label(text) == Some("listo")
}

/// `M-NNN` already archived: archiving only moves read rows.
fn is_archived(id: &str, archived: i64) -> bool {
    id.starts_with("M-") && id[2..].parse::<i64>().is_ok_and(|n| n <= archived)
}

/// Mirror of `store.py::ARCHIVED`: `<pm>-YYYY-MM.md` or
/// `<pm>-rescate-YYYY-MM-DD.md`. A greedy prefix would count `PM-ui-2` as
/// `PM-ui`, so only the declared suffix delimits the mailbox name.
fn archived_name(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".md")?;
    if let Some(i) = base.rfind("-rescate-") {
        let date = &base[i + "-rescate-".len()..];
        let digit_or_dash = |(pos, b): (usize, u8)| pos == 4 || pos == 7 || b.is_ascii_digit();
        return (date.len() == 10 && date.bytes().enumerate().all(digit_or_dash))
            .then_some(&base[..i]);
    }
    let start = base.len().checked_sub(8)?;
    let date = &base[start + 1..];
    let digit_or_dash = |(pos, b): (usize, u8)| pos == 4 || b.is_ascii_digit();
    let date_valid = date.len() == 7 && date.bytes().enumerate().all(digit_or_dash);
    (date_valid && base.as_bytes().get(start) == Some(&b'-')).then_some(&base[..start])
}

fn max_archived(root: &Path, pm: &str) -> i64 {
    let carpeta = root.join("archivo");
    let mut max = 0_i64;
    if let Ok(entries) = std::fs::read_dir(carpeta) {
        for entrada in entries.flatten() {
            let name = entrada.file_name().to_string_lossy().to_string();
            if archived_name(&name) != Some(pm) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(entrada.path()) {
                for m in parse(&text) {
                    if let Ok(n) = m.id[2..].parse::<i64>() {
                        max = max.max(n);
                    }
                }
            }
        }
    }
    max
}

/// Was `token` already delivered? To the `po` mailbox, live or archived
/// (`archivo/<po>-YYYY-MM.md`), or with `any_mailbox` to any live mailbox.
///
/// Port of `pr_watch._already_delivered` / `_aviso_pr_ya_emitido` (RUST-66
/// paso 2): registrar-pr, the reviewer and the PR watch ask it before a notice.
pub fn token_delivered(
    root: &Path,
    po: &str,
    token: &str,
    any_mailbox: bool,
) -> Result<bool, Error> {
    let contains = |text: &str| parse(text).iter().any(|m| m.text.contains(token));
    let live = if any_mailbox {
        mailboxes(root)?
    } else {
        vec![po.to_string()]
    };
    for pm in live {
        if std::fs::read_to_string(root.join(format!("{pm}.md"))).is_ok_and(|t| contains(&t)) {
            return Ok(true);
        }
    }
    let Ok(entries) = std::fs::read_dir(root.join("archivo")) else {
        return Ok(false);
    };
    Ok(entries.flatten().any(|e| {
        archived_name(&e.file_name().to_string_lossy()) == Some(po)
            && std::fs::read_to_string(e.path()).is_ok_and(|t| contains(&t))
    }))
}

/// Mailboxes present in `<root>/*.md`, ordered like Python's `mailboxes()`.
pub fn mailboxes(root: &Path) -> Result<Vec<String>, Error> {
    let mut names = Vec::new();
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(names),
        Err(e) => {
            return Err(Error::Io {
                path: root.display().to_string(),
                reason: e.to_string(),
            })
        }
    };
    for entrada in entries.flatten() {
        let name = entrada.file_name().to_string_lossy().to_string();
        if name.ends_with(".md") && entrada.path().is_file() {
            names.push(name.trim_end_matches(".md").to_string());
        }
    }
    names.sort();
    Ok(names)
}

/// `inbox.py check`: duplicates, unreadable dates, messages older than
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
    let dias = days_from_civil(year, month, day);
    Some(dias * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// Hinnant's algorithm, the same one used by `relay-core::entorno::Sistema`.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = i64::from(month) + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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
