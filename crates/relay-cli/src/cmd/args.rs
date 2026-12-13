//! Shared argument parsing (CONS-PRIMITIVAS): the single `tomar`/`flag`
//! definitions every `cmd` module used to copy, plus the two variants
//! whose semantics actually differed (presence-only and value-required).

#![forbid(unsafe_code)]

/// Value after the first `flag` in `args`, owned; `None` when the flag is
/// absent or is the last argument.
#[must_use]
pub fn tomar(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

/// Value after the first `name` in `args`, borrowed; `None` when absent
/// or last.
#[must_use]
pub fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}

/// Value of `flag` in `--flag=value` or `--flag value` form (the
/// `metricas::valor` variant): first match wins; a trailing bare flag with
/// no following argument does not match.
#[must_use]
pub fn tomar_o_igual(args: &[String], flag: &str) -> Option<String> {
    args.iter().enumerate().find_map(|(i, a)| {
        a.strip_prefix(&format!("{flag}="))
            .map(str::to_string)
            .or_else(|| (a == flag).then(|| args.get(i + 1).cloned()).flatten())
    })
}

/// Whether `name` appears anywhere in `args` (presence only, no value).
#[must_use]
pub fn flag_present(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// First bare word in `args` that is not the value of one of
/// `valor_flags` (the positional `<gestion>` extraction of `medir` and
/// `metricas`).
#[must_use]
pub fn posicional(args: &[String], valor_flags: &[&str]) -> Option<String> {
    args.iter().enumerate().find_map(|(i, a)| {
        let es_valor = i > 0 && valor_flags.contains(&args[i - 1].as_str());
        (!a.starts_with('-') && !es_valor).then(|| a.clone())
    })
}

/// Shared core of the validated primitives: absent is `Ok(None)`, present
/// with a usable value is `Ok(Some(_))`, and present without one is
/// `Err("<flag> requiere un valor")`. "Without one" means the flag is the
/// last argument, its next token is empty, or its next token starts with
/// `-` (the shape of another flag, short or long): accepting that token
/// as the value would silently swallow the flag the caller meant to
/// pass instead. A value that itself starts with `-` therefore cannot be
/// passed through these primitives; callers that need one (the
/// `--payload-json -` stdin sentinel) stay on [`tomar`]/[`flag`].
fn valor_validado<'a>(args: &'a [String], name: &str) -> Result<Option<&'a str>, String> {
    match args.iter().position(|a| a == name) {
        None => Ok(None),
        Some(i) => args
            .get(i + 1)
            .filter(|v| !v.is_empty() && !v.starts_with('-'))
            .map(|v| Some(v.as_str()))
            .ok_or_else(|| format!("{name} requiere un valor")),
    }
}

/// [`tomar`] variant that rejects a present-but-valueless flag: see
/// `valor_validado` for what counts as valueless.
pub fn tomar_validado(args: &[String], flag: &str) -> Result<Option<String>, String> {
    valor_validado(args, flag).map(|v| v.map(str::to_string))
}

/// [`flag`] variant that rejects a present-but-valueless flag: see
/// `valor_validado` for what counts as valueless.
pub fn flag_validado<'a>(args: &'a [String], name: &str) -> Result<Option<&'a str>, String> {
    valor_validado(args, name)
}

/// Every value after `flag` in `args`, in order (the repeated
/// `--ticket`/`--grant` shape of `mandate`).
#[must_use]
pub fn tomar_todos(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .collect()
}

/// One pass over `args` splitting positionals, value flags, boolean flags
/// and one repeated multi-value flag: the single `parse_args` every
/// subcommand used to copy. A value flag (or the multi flag) consumes the
/// next token only when one exists; a trailing bare flag lands in
/// `pos`, exactly as the copied loops left it. An optional-value flag
/// (`opcionales_flags`, the `--retry [SHA]` shape) consumes the next
/// token only when it exists and does not start with `--`; the key lands
/// in `opcionales` either way, with `None` when it took no value.
#[derive(Default)]
pub struct Parseados {
    pub pos: Vec<String>,
    pub flags: std::collections::HashMap<String, String>,
    pub booleans: std::collections::HashSet<String>,
    /// Values of the multi flag, in order.
    pub multiples: Vec<String>,
    /// Optional-value flags present, with their value when they took one.
    pub opcionales: std::collections::HashMap<String, Option<String>>,
}

#[must_use]
pub fn parsear(
    args: &[String],
    valor_flags: &[&str],
    bool_flags: &[&str],
    multi: Option<&str>,
    opcionales_flags: &[&str],
) -> Parseados {
    let mut out = Parseados::default();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if multi == Some(a.as_str()) && i + 1 < args.len() {
            out.multiples.push(args[i + 1].clone());
            i += 2;
        } else if valor_flags.contains(&a.as_str()) && i + 1 < args.len() {
            out.flags.insert(a.clone(), args[i + 1].clone());
            i += 2;
        } else if opcionales_flags.contains(&a.as_str()) {
            let valor = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
            i += usize::from(valor.is_some()) + 1;
            out.opcionales.insert(a.clone(), valor);
        } else if bool_flags.contains(&a.as_str()) {
            out.booleans.insert(a.clone());
            i += 1;
        } else {
            out.pos.push(a.clone());
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{flag_validado, tomar_validado};

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn absent_flag_is_ok_none() {
        assert_eq!(tomar_validado(&v(&["--otra", "x"]), "--pr"), Ok(None));
        assert_eq!(flag_validado(&v(&["--otra", "x"]), "--pr"), Ok(None));
    }

    #[test]
    fn present_flag_with_value_is_ok_some() {
        assert_eq!(
            tomar_validado(&v(&["--pr", "7"]), "--pr"),
            Ok(Some("7".to_string()))
        );
        assert_eq!(flag_validado(&v(&["--pr", "7"]), "--pr"), Ok(Some("7")));
    }

    #[test]
    fn present_flag_as_last_argument_is_an_error() {
        assert_eq!(
            tomar_validado(&v(&["--pr"]), "--pr"),
            Err("--pr requiere un valor".to_string())
        );
        assert_eq!(
            flag_validado(&v(&["--pr"]), "--pr"),
            Err("--pr requiere un valor".to_string())
        );
    }

    #[test]
    fn present_flag_followed_by_another_flag_is_an_error() {
        let long = v(&["--candados-ok", "--sin-preview"]);
        assert_eq!(
            tomar_validado(&long, "--candados-ok"),
            Err("--candados-ok requiere un valor".to_string())
        );
        let err = Err("--candados-ok requiere un valor".to_string());
        assert_eq!(flag_validado(&long, "--candados-ok"), err);
        let short = v(&["--candados-ok", "-h"]);
        assert_eq!(flag_validado(&short, "--candados-ok"), err);
    }

    #[test]
    fn present_flag_followed_by_an_empty_token_is_an_error() {
        let err = Err("--nota requiere un valor".to_string());
        assert_eq!(flag_validado(&v(&["--nota", ""]), "--nota"), err);
    }
}
