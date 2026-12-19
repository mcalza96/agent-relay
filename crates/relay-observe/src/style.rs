//! Terminal style for the panel: color, bars and level marks (RUST-80).
//!
//! A port of `scripts/observe/style.py`. Every color escape of the panel
//! lives here: the render code never contains raw `\x1b[`. Width is always
//! measured on plain text: alignment joins already cut and padded cells,
//! and painting only wraps escapes around them.
#![forbid(unsafe_code)]

/// Reset sequence appended after every painted cell.
pub const RESET: &str = "\x1b[0m";
/// Accent color (cyan): panel headers and owned-project names.
pub const ACCENT: u8 = 36;
/// Green: good levels.
pub const GREEN: u8 = 32;
/// Yellow: regular levels.
pub const YELLOW: u8 = 33;
/// Red: bad levels.
pub const RED: u8 = 31;
/// Bold attribute.
pub const BOLD: u8 = 1;
/// Dim attribute.
pub const DIM: u8 = 2;

/// Eighth-block cells of a bar: 8 cells times 8 steps.
pub const EIGHTHS: [&str; 7] = ["▏", "▎", "▍", "▌", "▋", "▊", "▉"];

/// Level name to ANSI color, mirroring `COLOR_NIVEL`.
pub fn level_color(level: &str) -> Option<u8> {
    match level {
        "bueno" => Some(GREEN),
        "regular" => Some(YELLOW),
        "malo" => Some(RED),
        _ => None,
    }
}

/// Output mode, detected once at startup and never per cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    /// Whether escapes are emitted at all.
    pub color: bool,
    /// Whether marks and bar blocks use Unicode.
    pub unicode: bool,
}

impl Mode {
    /// ASCII fallback: no escapes, ASCII marks and bars.
    pub fn ascii() -> Mode {
        Mode {
            color: false,
            unicode: false,
        }
    }
}

/// Plain text: what a reader without color sees.
pub fn strip_escapes(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            let mut j = i + 2;
            while j < bytes.len()
                && (bytes[j].is_ascii_digit() || bytes[j] == b';' || bytes[j] == b'?')
            {
                j += 1;
            }
            if j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                i = j + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or('\0');
        if ch == '\0' {
            break;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Width in columns, escapes excluded from the count.
pub fn visible_width(text: &str) -> usize {
    strip_escapes(text).chars().count()
}

/// Cuts to `width` visible columns; closes the style if cut while open.
pub fn cut(text: &str, width: usize, mode: Option<Mode>) -> String {
    if !text.contains('\x1b') {
        return text.chars().take(width).collect();
    }
    let mut out = String::new();
    let mut visible = 0usize;
    let mut chars = text.chars().peekable();
    while visible < width {
        let Some(ch) = chars.next() else { break };
        if ch == '\x1b' {
            let mut seq = String::from("\x1b");
            let mut closed = false;
            for esc in chars.by_ref() {
                seq.push(esc);
                if esc == 'm' {
                    closed = true;
                    break;
                }
            }
            if !closed {
                break;
            }
            out.push_str(&seq);
        } else {
            out.push(ch);
            visible += 1;
        }
    }
    if visible >= width && mode.is_some_and(|m| m.color) {
        out.push_str(RESET);
    }
    // A cut may land on cell padding: drop it before returning so plain
    // and colored text agree before being padded again to the same width.
    rstrip_visible(&out)
}

/// Drops trailing blanks without leaving escapes after the reset.
pub fn rstrip_visible(text: &str) -> String {
    if let Some(body) = text.strip_suffix(RESET) {
        return format!("{}{RESET}", body.trim_end());
    }
    text.trim_end().to_string()
}

/// Adds escapes only when the mode has color; plain text otherwise.
pub fn paint(text: &str, color: Option<u8>, bold: bool, dim: bool, mode: Option<Mode>) -> String {
    if text.is_empty() || mode.is_none_or(|m| !m.color) {
        return text.to_string();
    }
    let mut codes: Vec<String> = Vec::new();
    if bold {
        codes.push(BOLD.to_string());
    }
    if dim {
        codes.push(DIM.to_string());
    }
    if let Some(c) = color {
        codes.push(c.to_string());
    }
    if codes.is_empty() {
        return text.to_string();
    }
    format!("\x1b[{}m{text}{RESET}", codes.join(";"))
}

/// Regular/bad signal surviving without color; ASCII without Unicode.
pub fn mark(level: Option<&str>, mode: Option<Mode>) -> String {
    let ascii = mode.is_some_and(|m| !m.unicode);
    match level {
        Some("regular") => if ascii { "!" } else { "▲" }.to_string(),
        Some("malo") => if ascii { "X" } else { "✖" }.to_string(),
        _ => String::new(),
    }
}

/// A bar of `width` cells: Unicode eighths or ASCII `#....`.
pub fn bar(
    value: Option<f64>,
    total: Option<f64>,
    color: Option<u8>,
    mode: Option<Mode>,
    width: usize,
) -> String {
    let (value, total) = match (value, total) {
        (Some(v), Some(t)) if t > 0.0 => (v, t),
        _ => return String::new(),
    };
    let fraction = (value / total).clamp(0.0, 1.0);
    if mode.is_none_or(|m| m.unicode) {
        let steps = fraction * width as f64 * 8.0;
        let full = (steps / 8.0).floor() as usize;
        let eighth = (steps % 8.0).floor() as usize;
        let mut done = "█".repeat(full.min(width));
        if eighth > 0 && done.chars().count() < width {
            done.push_str(EIGHTHS[eighth - 1]);
        }
        let empty = "░".repeat(width.saturating_sub(done.chars().count()));
        return paint(&done, color, false, false, mode) + &paint(&empty, None, false, true, mode);
    }
    let full = (fraction * width as f64).round_ties_even() as usize;
    let full = full.min(width);
    paint(&"#".repeat(full), color, false, false, mode)
        + &paint(&".".repeat(width - full), None, false, true, mode)
}

/// One column: key, minimum width and alignment (`<` left, else right).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// Cell key in each row map.
    pub key: &'static str,
    /// Minimum width; a longer cell widens its column.
    pub width: usize,
    /// True for right alignment, false for left.
    pub right: bool,
}

/// Joins aligned cells on visible text; drops columns by priority.
///
/// Columns come in priority order: the first never drops, the last falls
/// first. No returned line passes `width` visible columns.
pub fn table(
    columns: &[Column],
    rows: &[Vec<(String, String)>],
    width: usize,
    separator: &str,
    mode: Option<Mode>,
) -> Vec<String> {
    fn widths_of(cols: &[Column], rows: &[Vec<(String, String)>]) -> Vec<usize> {
        cols.iter()
            .map(|col| {
                let mut wide = col.width;
                for row in rows {
                    for (key, value) in row {
                        if key == col.key {
                            for line in value.split('\n') {
                                wide = wide.max(visible_width(line));
                            }
                        }
                    }
                }
                wide
            })
            .collect()
    }

    let sep = visible_width(separator);
    let mut cols: Vec<Column> = columns.to_vec();
    while cols.len() > 1 {
        let widths = widths_of(&cols, rows);
        let total: usize = widths.iter().sum::<usize>() + sep * cols.len().saturating_sub(1);
        if total <= width {
            break;
        }
        cols.pop();
    }
    let mut widths = widths_of(&cols, rows);
    if widths.len() == 1 {
        widths[0] = widths[0].min(width);
    }
    let mut out = Vec::new();
    for row in rows {
        let mut cells: Vec<Vec<String>> = Vec::new();
        for col in &cols {
            let value = row
                .iter()
                .find(|(key, _)| key == col.key)
                .map(|(_, value)| value.as_str())
                .unwrap_or("");
            cells.push(value.split('\n').map(str::to_string).collect());
        }
        let height = cells.iter().map(Vec::len).max().unwrap_or(1).max(1);
        for i in 0..height {
            let mut line = String::new();
            for (n, (col, col_lines)) in cols.iter().zip(cells.iter()).enumerate() {
                let text = col_lines.get(i).map(String::as_str).unwrap_or("");
                let clipped = cut(text, widths[n], mode);
                let pad = widths[n].saturating_sub(visible_width(&clipped));
                if n > 0 {
                    line.push_str(separator);
                }
                if col.right {
                    line.push_str(&" ".repeat(pad));
                    line.push_str(&clipped);
                } else {
                    line.push_str(&clipped);
                    line.push_str(&" ".repeat(pad));
                }
            }
            out.push(rstrip_visible(&line));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paint_without_color_returns_plain_text() {
        assert_eq!(paint("12", Some(RED), false, false, None), "12");
        assert_eq!(
            paint(
                "12",
                Some(RED),
                false,
                false,
                Some(Mode {
                    color: false,
                    unicode: true
                })
            ),
            "12"
        );
    }

    #[test]
    fn paint_with_color_wraps_sgr_and_reset() {
        let mode = Mode {
            color: true,
            unicode: true,
        };
        let got = paint("12", Some(YELLOW), false, false, Some(mode));
        assert_eq!(got, format!("\x1b[{YELLOW}m12{RESET}"));
        assert_eq!(strip_escapes(&got), "12");
    }

    #[test]
    fn mark_survives_without_color_or_unicode() {
        assert_eq!(
            mark(
                Some("regular"),
                Some(Mode {
                    color: false,
                    unicode: true
                })
            ),
            "▲"
        );
        assert_eq!(mark(Some("regular"), Some(Mode::ascii())), "!");
        assert_eq!(mark(Some("malo"), Some(Mode::ascii())), "X");
        assert_eq!(
            mark(
                None,
                Some(Mode {
                    color: false,
                    unicode: true
                })
            ),
            ""
        );
    }

    #[test]
    fn bar_marks_eighths_and_ascii_fallback() {
        let full = bar(
            Some(8.0),
            Some(8.0),
            None,
            Some(Mode {
                color: false,
                unicode: true,
            }),
            8,
        );
        assert_eq!(full, "████████");
        let half = bar(
            Some(4.0),
            Some(8.0),
            None,
            Some(Mode {
                color: false,
                unicode: true,
            }),
            8,
        );
        assert_eq!(visible_width(&half), 8);
        assert_eq!(
            bar(Some(4.0), Some(8.0), None, Some(Mode::ascii()), 8),
            "####...."
        );
        assert_eq!(
            bar(
                None,
                Some(8.0),
                None,
                Some(Mode {
                    color: false,
                    unicode: true
                }),
                8
            ),
            ""
        );
        assert_eq!(
            bar(
                Some(1.0),
                Some(0.0),
                None,
                Some(Mode {
                    color: false,
                    unicode: true
                }),
                8
            ),
            ""
        );
    }
}
