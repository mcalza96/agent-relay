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

/// [`tomar`] variant that rejects a following `-`-prefixed token: the
/// value must be present and not look like another flag.
pub fn tomar_validado(args: &[String], flag: &str) -> Result<Option<String>, String> {
    match args.iter().position(|a| a == flag) {
        None => Ok(None),
        Some(i) => args
            .get(i + 1)
            .filter(|v| !v.starts_with('-'))
            .cloned()
            .map(Some)
            .ok_or_else(|| format!("{flag} requiere un valor")),
    }
}
