//! Event reading for the tool-error detector (RUST-84B).
//!
//! [`salida_de`] reads the event output, [`clave_cli`] reduces a shell
//! command to binary + subcommand (what the old `uso_cli` key was),
//! [`herramienta_evento`] names the tool behind an event and
//! [`tipo_herramienta`] classifies the failure. All mirror
//! `scripts/core/signatures.py` without regex or shlex crates.
#![forbid(unsafe_code)]

use serde_json::Value;

/// The event output: `salida`, else `observacion`; a list joins with spaces.
///
/// Mirrors `str(sal or "")`, including its falsy collapsing (`0`, `False`
/// and `None` render as `""`) and its `str(x)` items (`None` inside a list
/// renders as `"None"`).
pub fn salida_de(evento: &Value) -> String {
    let sal = match evento.get("salida") {
        Some(v) => v,
        None => evento.get("observacion").unwrap_or(&Value::Null),
    };
    match sal {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => String::new(),
        Value::Number(n) => {
            if n.as_i64() == Some(0) || n.as_f64() == Some(0.0) {
                String::new()
            } else {
                n.to_string()
            }
        }
        Value::Array(items) => items.iter().map(pieza).collect::<Vec<_>>().join(" "),
        Value::Object(_) => String::new(),
    }
}

/// One list item rendered like Python `str(x)`.
fn pieza(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(items) => items.iter().map(pieza).collect::<Vec<_>>().join(" "),
        Value::Object(_) => String::new(),
    }
}

/// POSIX-ish `shlex.split`: single/double quotes, backslash escapes.
/// Inside double quotes only `"` and `\` are escapable (the rest keeps the
/// backslash); inside single quotes the backslash is literal. Unterminated
/// quotes or a trailing lone backslash fail, like `shlex`, and the caller
/// falls back to plain whitespace splitting.
fn shlex_split(cmd: &str) -> Result<Vec<String>, ()> {
    let mut toks: Vec<String> = Vec::new();
    let mut actual = String::new();
    let mut citado = false;
    #[derive(PartialEq)]
    enum Estado {
        Normal,
        Simple,
        Doble,
        Escape { vuelta: char },
    }
    let mut estado = Estado::Normal;
    for c in cmd.chars() {
        match estado {
            Estado::Normal => {
                if c.is_whitespace() {
                    if citado || !actual.is_empty() {
                        toks.push(std::mem::take(&mut actual));
                        citado = false;
                    }
                } else if c == '\'' {
                    estado = Estado::Simple;
                    citado = true;
                } else if c == '"' {
                    estado = Estado::Doble;
                    citado = true;
                } else if c == '\\' {
                    estado = Estado::Escape { vuelta: ' ' };
                } else {
                    actual.push(c);
                }
            }
            Estado::Simple => {
                if c == '\'' {
                    estado = Estado::Normal;
                } else {
                    actual.push(c);
                }
            }
            Estado::Doble => {
                if c == '"' {
                    estado = Estado::Normal;
                } else if c == '\\' {
                    estado = Estado::Escape { vuelta: '"' };
                } else {
                    actual.push(c);
                }
            }
            Estado::Escape { vuelta } => {
                if vuelta == '"' && c != '"' && c != '\\' {
                    actual.push('\\');
                }
                actual.push(c);
                estado = if vuelta == '"' {
                    Estado::Doble
                } else {
                    Estado::Normal
                };
            }
        }
    }
    match estado {
        Estado::Normal => {
            if citado || !actual.is_empty() {
                toks.push(actual);
            }
            Ok(toks)
        }
        _ => Err(()),
    }
}

/// Basename after the last `/` (`os.path.basename` on POSIX).
fn base(ruta: &str) -> &str {
    ruta.rsplit('/').next().unwrap_or(ruta)
}

/// Shell command reduced to binary + subcommand (the old `uso_cli` key).
pub fn clave_cli(cmd: &str) -> String {
    let mut toks: Vec<String> = match shlex_split(cmd) {
        Ok(t) => t,
        Err(()) => cmd.split_whitespace().map(str::to_string).collect(),
    };
    const INTERPRETES: &[&str] = &["python3", "python", "node", "deno", "bun", "bash", "sh"];
    while toks.first().is_some_and(|t| INTERPRETES.contains(&base(t))) {
        toks.remove(0);
    }
    for (i, t) in toks.iter().enumerate() {
        if base(t).ends_with(".py") || base(t).ends_with(".js") || base(t).ends_with(".sh") {
            let sub = toks.get(i + 1).filter(|s| !s.starts_with('-'));
            return match sub {
                Some(s) => format!("{} {s}", base(t)),
                None => base(t).to_string(),
            };
        }
    }
    if toks.is_empty() {
        return String::new();
    }
    let primero = base(&toks[0]).to_string();
    if toks.len() > 1 && !toks[1].starts_with('-') {
        return format!("{primero} {}", toks[1]);
    }
    primero
}

/// The tool behind an event for `error_herramienta`.
pub fn herramienta_evento(evento: &Value) -> String {
    let declarada = evento
        .get("herramienta")
        .and_then(Value::as_str)
        .unwrap_or("");
    if declarada.split(':').next().unwrap_or("") == "shell"
        || declarada.split(':').next().unwrap_or("") == "bash"
    {
        let cmd = evento
            .get("comando")
            .and_then(Value::as_str)
            .or_else(|| evento.get("accion").and_then(Value::as_str))
            .unwrap_or("");
        return clave_cli(cmd);
    }
    if !declarada.is_empty() {
        return declarada.to_string();
    }
    let cmd = evento
        .get("comando")
        .and_then(Value::as_str)
        .or_else(|| evento.get("accion").and_then(Value::as_str))
        .unwrap_or("");
    cmd.split_whitespace().next().unwrap_or("").to_string()
}

/// Normalized failure kind: what repeats across sessions.
pub fn tipo_herramienta(salida: &str, error: &str, exit: Option<i64>) -> String {
    let texto = format!("{error} {salida}");
    if texto.contains("Could not find oldString") {
        return "oldString".to_string();
    }
    if texto.contains("No changes to apply") {
        return "sin-cambios".to_string();
    }
    if texto.contains("matches for oldString") {
        return "oldstring-multiple".to_string();
    }
    if es_uso(&texto) {
        return "uso".to_string();
    }
    if let Some(regla) = bloqueo_en(&texto) {
        return format!("bloqueo-{regla}");
    }
    if exit.is_some_and(|n| n != 0) {
        if let Some(n) = exit {
            return format!("exit-{n}");
        }
    }
    "error".to_string()
}

/// Case-insensitive usage-output scan (the Python `_USO_CLI` pattern).
pub fn es_uso(texto: &str) -> bool {
    let minus = texto.to_lowercase();
    minus.contains("usage:")
        || minus.contains("unrecognized arguments")
        || minus.contains("unexpected argument")
        || minus.contains("unexpected positional argument")
        || minus.contains("invalid choice")
}

/// `bloqueado:\s*([A-Za-z0-9][A-Za-z0-9_-]*)` scan (case-sensitive, like
/// the Python pattern).
fn bloqueo_en(texto: &str) -> Option<String> {
    let mut resto = texto;
    while let Some(pos) = resto.find("bloqueado:") {
        let tras = &resto[pos + "bloqueado:".len()..];
        let recortado = tras.trim_start_matches(|c: char| c.is_whitespace());
        let mut regla = String::new();
        for (i, c) in recortado.char_indices() {
            let valido = c.is_ascii_alphanumeric() || ((c == '_' || c == '-') && !regla.is_empty());
            if !valido {
                if i == 0 {
                    break;
                }
                return Some(regla);
            }
            regla.push(c);
        }
        if !regla.is_empty() {
            return Some(regla);
        }
        resto = tras;
    }
    None
}
