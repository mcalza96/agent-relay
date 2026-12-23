//! Format of `inbox/*.md`: one row per message, final cell `unread` until `ack`.
//!
//! Mirror of `messaging/store.py` (HEADER/ROW/CELL/Message). JS plugins and
//! harnesses read it: any change here breaks that interface, so the format is
//! data, not scattered logic.

/// Header template; a new mailbox starts with it.
pub const HEADER: &str = "# Inbox of {pm}\n\nMessages to {pm}. Read the unread ones, act, then `relay inbox ack`. Never edit other rows.\n\n| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n";

/// Senders of the system, the one list: their messages get no reply, their
/// `[bloqueo]` opens no commitment and their wake rule is the class mode.
const SYSTEM_SENDERS: &[&str] = &[
    "check",
    "wake",
    "barrido",
    "lanzador",
    "registrar-pr",
    "vigilante",
    "vigia",
    "gate-cola",
    "mergear",
    "aprobar",
    "dev_worktree",
    "pr-watch",
    "motor",
    "main-rojo",
    "relay",
    "lanzables",
    "tablero",
    "detener",
];

/// Whether `sender` is a system sender (its messages are never answered).
#[must_use]
pub fn is_system_sender(sender: &str) -> bool {
    SYSTEM_SENDERS.contains(&sender)
}

/// Initial labels accepted by `store.py::send`.
const LABELS: &[&str] = &[
    "encargo",
    "decisión-dueño",
    "decisión",
    "decision",
    "al-dueño",
    "aviso",
    "bloqueo",
    "reporte",
    "listo",
    "técnica",
    "aceptación",
    "respuesta",
    "oportunidades",
];

/// One mailbox row. `ack_by` is the actor stamp; absent in older rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub sender: String,
    pub sent: String,
    pub text: String,
    pub read: String,
    pub ack_by: String,
}

impl Message {
    /// Read cell: `unread` or the timestamp of the ack.
    #[must_use]
    pub fn unread(&self) -> bool {
        self.read == "unread"
    }

    /// The exact row written by `store.py::Message.row()`.
    #[must_use]
    pub fn row(&self) -> String {
        let base = format!(
            "| {} | {} | {} | {} | {}",
            self.id, self.sender, self.sent, self.text, self.read
        );
        let with_stamp = if self.ack_by.is_empty() {
            base
        } else {
            format!("{base} | {}", self.ack_by)
        };
        format!("{with_stamp} |")
    }
}

/// Split on unescaped `|` (text may contain `\|`).
#[must_use]
pub fn cells(part: &str) -> Vec<String> {
    let mut output = Vec::new();
    let mut current = String::new();
    // The writer escapes `|` as `\|` and nothing else, so a pipe is a
    // separator unless the character right before it is a backslash
    // (`store.py::CELL`): `\\|` stays inside the cell too.
    let mut previous = None;
    for c in part.chars() {
        if c == '|' && previous != Some('\\') {
            output.push(current.trim().to_string());
            current = String::new();
        } else {
            current.push(c);
        }
        previous = Some(c);
    }
    output.push(current.trim().to_string());
    output
}

/// Parse a mailbox text; ignore anything that is not an `M-NNN` row.
#[must_use]
pub fn parse(text: &str) -> Vec<Message> {
    let mut found = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') || !trimmed.ends_with('|') {
            continue;
        }
        let parts = cells(trimmed);
        // `cells` returns a final empty cell for the closing `|`.
        if parts.len() < 6 || !is_id(&parts[1]) {
            continue;
        }
        let mut row_cells = parts[1..].to_vec();
        row_cells.pop();
        // 5 = historical row, 6 = row with the actor stamp (ack_by).
        if row_cells.len() != 5 && row_cells.len() != 6 {
            continue;
        }
        found.push(Message {
            id: row_cells[0].clone(),
            sender: row_cells[1].clone(),
            sent: row_cells[2].clone(),
            text: row_cells[3].clone(),
            read: row_cells[4].clone(),
            ack_by: row_cells.get(5).cloned().unwrap_or_default(),
        });
    }
    found
}

/// `M-` followed by at least one digit.
#[must_use]
pub fn is_id(text: &str) -> bool {
    text.starts_with("M-") && text.len() > 2 && text[2..].bytes().all(|b| b.is_ascii_digit())
}

/// Mailbox name: first char alphanumeric, then `[A-Za-z0-9._-]`.
#[must_use]
pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Normalize text like Python: collapse whitespace and escape unescaped `|`.
#[must_use]
pub fn normalize(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut output = String::with_capacity(compact.len());
    let mut chars = compact.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            // Python's send already escaped this pipe; do not escape it twice.
            output.push(c);
            if let Some(pipe) = chars.next() {
                output.push(pipe);
            }
        } else if c == '|' {
            output.push_str("\\|");
        } else {
            output.push(c);
        }
    }
    output
}

/// Initial label of the message, if present.
#[must_use]
pub fn label(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('[')?;
    let end = rest.find(']')?;
    let et = &rest[..end];
    let after = &rest[end + 1..];
    if after.is_empty() || after.starts_with(char::is_whitespace) {
        Some(et)
    } else {
        None
    }
}

/// `send` exige que el text arranque con una label permitida.
#[must_use]
pub fn is_valid_label(text: &str) -> bool {
    label(text).is_some_and(|et| LABELS.contains(&et))
}

/// Suffix for system senders, shared by `read` and the hook.
#[must_use]
pub fn system_notice(sender: &str) -> &'static str {
    if is_system_sender(sender) {
        " (sistema: no se responde; consultas a PO)"
    } else {
        ""
    }
}

/// Line printed by `read` and the hook: one shared format.
#[must_use]
pub fn message_line(message: &Message, _root: &str) -> String {
    let text = message.text.replace("\\|", "|");
    format!(
        "{} · from {} · {}\n  {}{}",
        message.id,
        message.sender,
        message.sent,
        text,
        system_notice(&message.sender)
    )
}

/// Renders the generated `<buzon>.md` view (FUENTE-UNICA-S3): the header plus
/// one row per message, in order. Byte-identical to what the incremental
/// `send`/`ack` writes produced before the cut.
#[must_use]
pub fn render(buzon: &str, mensajes: &[Message]) -> String {
    let mut out = HEADER.replace("{pm}", buzon);
    for m in mensajes {
        out.push_str(&m.row());
        out.push('\n');
    }
    out
}

/// Output of `relay inbox read`: one block per message and the `ack` line.
#[must_use]
pub fn format_read(messages: &[Message], root: &str, pm: &str, all: bool) -> String {
    let visible: Vec<&Message> = messages.iter().filter(|m| all || m.unread()).collect();
    if visible.is_empty() {
        return if all {
            format!("{pm}: no messages.")
        } else {
            format!("{pm}: no unread messages.")
        };
    }
    let lineas: Vec<String> = visible.iter().map(|m| message_line(m, root)).collect();
    let ids: Vec<&str> = visible.iter().map(|m| m.id.as_str()).collect();
    format!(
        "{}\nAfter acting on them: relay inbox ack {root} {pm} {}",
        lineas.join("\n"),
        ids.join(" ")
    )
}
