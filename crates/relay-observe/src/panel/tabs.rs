//! Tab strip and tab state machine for the multi-project panel.
//!
//! Ports `PanelPestanas.cambiar()`, `_barra_pestanas()` and `dibujar()` from
//! `scripts/observe/panel.py`. Key handling is pure state: no terminal,
//! no background thread (those stay in Python until the interactive loop
//! is ported). Photos enter as JSON, like everywhere else in this crate.
#![forbid(unsafe_code)]

use serde_json::Value;

use super::frame::render;
use super::views::render_global;
use crate::style::{self, Mode};

/// Quit keys, mirroring `cambiar()`: `q`, `Q` and Ctrl-C.
pub const QUIT_KEYS: [&str; 3] = ["q", "Q", "\u{3}"];
/// Expand/collapse keys, mirroring `observe.keys.ENTER`.
pub const ENTER_KEYS: [&str; 2] = ["\n", "\r"];

/// Tab state: which photo is shown, which role row is picked and open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabState {
    /// Tab names (`Global` first, then one per project).
    pub names: Vec<String>,
    /// Active tab index.
    pub active: usize,
    /// Picked role row (a single cursor over projects and role groups).
    pub row: usize,
    /// Expanded role row, if any.
    pub open: Option<usize>,
}

impl TabState {
    /// Fresh state over tab names; `gestion` preselects its project tab.
    pub fn new(names: Vec<String>, active: usize) -> TabState {
        let active = active.min(names.len().saturating_sub(1));
        TabState {
            names,
            active,
            row: 0,
            open: None,
        }
    }

    /// Total pickable rows: projects plus three role groups each.
    pub fn total_rows(photo: &Value) -> usize {
        let projects = photo
            .get("proyectos")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let roles = photo
            .get("roles")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        projects + 3 * roles
    }

    /// Applies one key without reading anything. Returns `true` on quit.
    pub fn press(&mut self, key: &str, photo: &Value) -> bool {
        if QUIT_KEYS.contains(&key) {
            return true;
        }
        if key == "↑" || key == "↓" {
            let total = Self::total_rows(photo);
            let step = if key == "↑" { -1 } else { 1 };
            self.row = (self.row as i64 + step).clamp(0, total.saturating_sub(1) as i64) as usize;
        } else if ENTER_KEYS.contains(&key) {
            self.open = if self.open == Some(self.row) {
                None
            } else {
                Some(self.row)
            };
        }
        let n = self.names.len();
        if key == "→" || key == "\t" {
            self.active = (self.active + 1) % n.max(1);
        } else if key == "←" {
            self.active = (self.active + n.max(1) - 1) % n.max(1);
        } else if key.len() == 1 && key.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            let index = key.parse::<usize>().unwrap_or(0).saturating_sub(1);
            if index < n {
                self.active = index;
            }
        }
        false
    }
}

/// `1 Global  2 proy-a`: the active tab is bracketed or cornered.
pub fn tab_bar(names: &[String], active: usize, width: usize, mode: Option<Mode>) -> String {
    let mut parts = Vec::new();
    for (i, nombre) in names.iter().enumerate() {
        let etiqueta = if i < 9 {
            format!("{} {nombre}", i + 1)
        } else {
            format!("   {nombre}")
        };
        if i == active {
            let framed = if mode.is_some_and(|m| !m.unicode) {
                format!("[{etiqueta}]")
            } else {
                format!("▌{etiqueta}▐")
            };
            parts.push(style::paint(
                &framed,
                Some(style::ACCENT),
                true,
                false,
                mode,
            ));
        } else {
            parts.push(style::paint(&etiqueta, None, false, true, mode));
        }
    }
    style::cut(&parts.join("  "), width, mode)
}

/// Full tabbed text: strip plus the active photo.
pub fn draw(
    state: &TabState,
    photos: &[Value],
    width: usize,
    cada: f64,
    hora: &str,
    mode: Option<Mode>,
) -> String {
    let barra = tab_bar(&state.names, state.active, width, mode);
    if photos.is_empty() {
        return barra;
    }
    let cuerpo = if state.active == 0 {
        render_global(
            &photos[0],
            width,
            mode,
            state.row,
            state.open,
            &photos[0]["gates"],
        )
    } else {
        render(
            photos.get(state.active).unwrap_or(&photos[0]),
            width,
            state
                .names
                .get(state.active)
                .map(String::as_str)
                .unwrap_or(""),
            cada,
            hora,
            mode,
        )
    };
    format!("{barra}\n{cuerpo}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quit_keys_exit_and_arrows_clamp() {
        let mut state = TabState::new(vec!["Global".to_string(), "a".to_string()], 0);
        assert!(state.press("q", &Value::Null));
        assert!(!state.press("→", &Value::Null));
        assert_eq!(state.active, 1);
        assert!(!state.press("→", &Value::Null));
        assert_eq!(state.active, 0);
        assert!(!state.press("←", &Value::Null));
        assert_eq!(state.active, 1);
    }

    #[test]
    fn digits_jump_and_enter_toggles() {
        let mut state = TabState::new(vec!["Global".to_string(), "a".to_string()], 0);
        assert!(!state.press("2", &Value::Null));
        assert_eq!(state.active, 1);
        assert!(!state.press("9", &Value::Null));
        assert_eq!(state.active, 1);
        let foto = json!({"proyectos": [{}], "roles": [{}]});
        assert!(!state.press("↓", &foto));
        assert_eq!(state.row, 1);
        assert!(!state.press("\n", &foto));
        assert_eq!(state.open, Some(1));
        assert!(!state.press("\n", &foto));
        assert_eq!(state.open, None);
    }
}
