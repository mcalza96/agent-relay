//! Bounded filesystem scans: the nucleus rule every harness pre-tool hook
//! enforces before a recursive shell walk.
//!
//! A recursive walk (`find`, `grep -r`, `rg`, `du`, `ls -R`, `tree`, `fd`)
//! rooted outside the dev worktree (`/`, `~`, `$HOME`, the home dir) scans
//! the whole machine instead of the tree: the hook blocks it and names the
//! bounded root holding what the command is after (`~/.cargo/registry` for
//! crates, `<worktree>/node_modules` for npm packages, else the worktree).
//! Narrow roots (relative paths, absolute paths inside the worktree,
//! `~/.cargo/registry` itself) pass.
//!
//! The decision is pure: the caller (a harness hook via `relay scan
//! decidir`) supplies the command plus the worktree and home it resolved,
//! so the rule is identical on every harness and OS. All Windows spellings
//! (`%USERPROFILE%`, `C:\`) match through [`crate::fs`] helpers; this
//! module carries no `cfg`.

/// Rule id of a blocked unbounded scan, as logged in `.bloqueos.log`.
pub const RULE_UNBOUNDED_SCAN: &str = "unbounded-scan";

/// Bounded root holding the registry caches of Rust crates.
pub const BOUNDED_CARGO_REGISTRY: &str = "~/.cargo/registry";

/// Decide one shell command (pure: no IO, no clock).
///
/// Returns the `bloqueado:` reason when any segment of `command` is a
/// recursive walk rooted outside `worktree`, else `None`. `home` is the
/// resolved home directory (empty when unknown: home spellings still block
/// on their spelling alone, everything else fails open).
#[must_use]
pub fn scan_reason(command: &str, worktree: &str, home: &str) -> Option<String> {
    let base = normalize_opt(worktree);
    let mut cwd = base.clone();
    for segment in split_segments(command) {
        let tokens = tokenize(&segment);
        if tokens.is_empty() {
            continue;
        }
        if update_cd(&tokens, home, &mut cwd) {
            continue;
        }
        if let Some(reason) = scan_tokens(&tokens, &base, &cwd, home, command) {
            return Some(reason);
        }
    }
    None
}

/// One shell word plus how literally the shell takes it: anything built
/// inside quotes or escapes never expands `~` or `$HOME`.
struct Token {
    text: String,
    single: bool,
    quoted: bool,
    escaped: bool,
}

/// Splits `command` on unquoted `;`, `&`, `|`, and newlines. The text after
/// an unquoted `<<` is heredoc body, not a command, and is dropped.
fn split_segments(command: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && quote != Some('\'') {
            current.push(c);
            if let Some(next) = chars.next() {
                current.push(next);
            }
            continue;
        }
        if let Some(q) = quote {
            current.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            current.push(c);
            continue;
        }
        if c == '<' && chars.peek() == Some(&'<') {
            break;
        }
        if c == ';' || c == '&' || c == '|' || c == '\n' {
            segments.push(std::mem::take(&mut current));
            continue;
        }
        current.push(c);
    }
    segments.push(current);
    segments
}

/// Splits one segment on unquoted whitespace, stripping the quotes and
/// recording how literal each word is. A backslash outside single quotes
/// quotes the next character (no split, no expansion) but stays in the
/// word: preserving it keeps Windows separators (`C:\Users`) intact for
/// the classifier, which reads both spellings.
fn tokenize(segment: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut text = String::new();
    let mut single = false;
    let mut quoted = false;
    let mut escaped = false;
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = segment.chars();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        text.push('\\');
                        text.push(next);
                        escaped = true;
                    }
                    continue;
                }
                if q == '\'' {
                    single = true;
                }
                quoted = true;
                text.push(c);
            }
            started = true;
            continue;
        }
        if c == '\\' {
            if let Some(next) = chars.next() {
                text.push('\\');
                text.push(next);
                escaped = true;
                started = true;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            started = true;
            continue;
        }
        if c.is_whitespace() {
            if started {
                tokens.push(Token {
                    text: std::mem::take(&mut text),
                    single,
                    quoted,
                    escaped,
                });
                single = false;
                quoted = false;
                escaped = false;
                started = false;
            }
            continue;
        }
        started = true;
        text.push(c);
    }
    if started {
        tokens.push(Token {
            text,
            single,
            quoted,
            escaped,
        });
    }
    tokens
}

/// Program name of a word: last path component, without a Windows
/// executable suffix, lowercased.
fn prog_name(word: &str) -> String {
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word);
    base.strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".EXE"))
        .unwrap_or(base)
        .to_lowercase()
}

/// `VAR=value` prefix words carry no program: the name is a valid shell
/// name before the first `=`.
fn is_env_assign(word: &str) -> bool {
    let Some(eq) = word.find('=') else {
        return false;
    };
    let (name, _) = word.split_at(eq);
    !name.is_empty()
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Wrappers that never change the walk itself.
fn is_harness_prefix(prog: &str) -> bool {
    matches!(prog, "sudo" | "env" | "command" | "exec" | "nohup" | "time")
}

/// `cd <dir>` moves the current directory later segments resolve against.
/// Returns true when the segment is a directory change (never a walk).
fn update_cd(tokens: &[Token], home: &str, cwd: &mut String) -> bool {
    let mut i = 0;
    while i < tokens.len() && is_env_assign(&tokens[i].text) {
        i += 1;
    }
    if i >= tokens.len() || prog_name(&tokens[i].text) != "cd" {
        return false;
    }
    let mut j = i + 1;
    while j < tokens.len() && tokens[j].text.starts_with('-') && tokens[j].text.len() > 1 {
        if tokens[j].text == "-" {
            break;
        }
        j += 1;
    }
    let Some(target) = tokens.get(j) else {
        if !home.trim().is_empty() {
            *cwd = normalize_path(home);
        }
        return true;
    };
    if target.text == "-" {
        return true;
    }
    if let Some(resolved) = resolve_cd_target(target, cwd, home) {
        *cwd = resolved;
    }
    true
}

/// Resolves one `cd` target against the current directory.
fn resolve_cd_target(target: &Token, cwd: &str, home: &str) -> Option<String> {
    let text = target.text.as_str();
    if let Some(expanded) =
        crate::fs::expand_home_ref(text, home, target.single, target.quoted, target.escaped)
    {
        return Some(normalize_path(&expanded));
    }
    if crate::fs::is_home_spelling(text, target.single, target.quoted, target.escaped) {
        return None;
    }
    if crate::fs::is_filesystem_root(text) || is_absolute(text) {
        return Some(normalize_path(text));
    }
    Some(normalize_path(&format!("{cwd}/{text}")))
}

/// Short flags taking a separate value, per tool family.
const FIND_VALUE_SHORTS: &str = "";
const GREP_VALUE_SHORTS: &str = "efmABCdD";
const RG_VALUE_SHORTS: &str = "efgtmABCjM";
const DU_VALUE_SHORTS: &str = "Bd";
const LS_VALUE_SHORTS: &str = "wI";
const TREE_VALUE_SHORTS: &str = "LPIoHT";
const FD_VALUE_SHORTS: &str = "eEtdjSoc";

/// Long flags taking a separate value, per tool family.
const FIND_VALUE_LONGS: &[&str] = &[
    "name",
    "iname",
    "path",
    "ipath",
    "regex",
    "iregex",
    "wholename",
    "iwholename",
    "lname",
    "ilname",
    "maxdepth",
    "mindepth",
    "type",
    "xtype",
    "user",
    "uid",
    "group",
    "gid",
    "size",
    "perm",
    "mode",
    "mtime",
    "atime",
    "ctime",
    "mmin",
    "amin",
    "cmin",
    "newer",
    "anewer",
    "cnewer",
    "mnewer",
    "used",
    "links",
    "inum",
    "samefile",
    "printf",
    "fprintf",
    "fprint",
    "fprint0",
    "D",
    "O",
];
const GREP_VALUE_LONGS: &[&str] = &[
    "include",
    "exclude",
    "exclude-dir",
    "regexp",
    "file",
    "max-count",
    "color",
    "label",
    "devices",
    "directories",
    "binary-files",
];
const RG_VALUE_LONGS: &[&str] = &[
    "regexp",
    "file",
    "glob",
    "iglob",
    "type",
    "type-add",
    "max-count",
    "after-context",
    "before-context",
    "context",
    "threads",
    "max-columns",
    "max-depth",
    "max-filesize",
    "field-context-separator",
];
const DU_VALUE_LONGS: &[&str] = &[
    "block-size",
    "exclude",
    "exclude-from",
    "files0-from",
    "max-depth",
    "time-style",
];
const LS_VALUE_LONGS: &[&str] = &[
    "block-size",
    "color",
    "format",
    "hide",
    "ignore",
    "sort",
    "time",
    "time-style",
    "quoting-style",
    "indicator-style",
    "width",
];
const TREE_VALUE_LONGS: &[&str] = &["filelimit", "charset", "sort"];
const FD_VALUE_LONGS: &[&str] = &[
    "extension",
    "exclude",
    "type",
    "max-depth",
    "threads",
    "size",
    "owner",
    "color",
    "changed-within",
    "changed-before",
    "format",
    "max-results",
    "base-directory",
];

/// Candidate roots of one segment: every word that is neither a flag nor
/// a flag value. `--` ends flag parsing; `stop_at` words end the walk
/// (`fd --exec` takes a command, not roots).
fn path_roots<'a>(
    tokens: &'a [Token],
    value_shorts: &str,
    value_longs: &[&str],
    stop_at: &[&str],
) -> Vec<&'a Token> {
    let mut roots = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let text = tokens[i].text.as_str();
        if stop_at.contains(&text) {
            break;
        }
        if text == "--" {
            roots.extend(&tokens[i + 1..]);
            break;
        }
        if let Some(flags) = text.strip_prefix("--") {
            let name = flags.split('=').next().unwrap_or("");
            if value_longs.contains(&name) && !text.contains('=') {
                i += 1;
            }
            i += 1;
            continue;
        }
        if text.starts_with('-') && text.len() > 1 {
            let bytes = text.as_bytes();
            let mut j = 1;
            while j < bytes.len() {
                let c = bytes[j] as char;
                if value_shorts.contains(c) {
                    if j + 1 == bytes.len() {
                        i += 1;
                    }
                    break;
                }
                j += 1;
            }
            i += 1;
            continue;
        }
        roots.push(&tokens[i]);
        i += 1;
    }
    roots
}

/// `find -exec … ;` runs a command, not a root: its words are never roots.
/// The `;`/`+` terminator runs the command once per file (or once overall).
fn find_roots(tokens: &[Token]) -> Vec<&Token> {
    let mut roots = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let text = tokens[i].text.as_str();
        if text == "--" {
            roots.extend(&tokens[i + 1..]);
            break;
        }
        if text == "-exec" || text == "-execdir" || text == "-ok" || text == "-okdir" {
            i += 1;
            while i < tokens.len() && tokens[i].text != ";" && tokens[i].text != "+" {
                i += 1;
            }
            i += 1;
            continue;
        }
        if let Some(flags) = text.strip_prefix("--") {
            let name = flags.split('=').next().unwrap_or("");
            if FIND_VALUE_LONGS.contains(&name) && !text.contains('=') {
                i += 1;
            }
            i += 1;
            continue;
        }
        if text.starts_with('-') && text.len() > 1 {
            let name = text.trim_start_matches('-');
            let bare = name.split('=').next().unwrap_or("");
            if FIND_VALUE_SHORTS.contains(bare)
                || FIND_VALUE_LONGS.contains(&bare) && !text.contains('=')
            {
                i += 1;
            }
            i += 1;
            continue;
        }
        roots.push(&tokens[i]);
        i += 1;
    }
    roots
}

/// `grep`/`rg` search a pattern first: the first root is the pattern,
/// unless `-e`/`-f` already supplies it.
fn drop_search_pattern<'a>(roots: Vec<&'a Token>, tokens: &[Token]) -> Vec<&'a Token> {
    if has_pattern_flag(tokens) || roots.is_empty() {
        return roots;
    }
    roots[1..].to_vec()
}

/// A `-e`/`--regexp`/`-f`/`--file` flag anywhere means every word is a root.
fn has_pattern_flag(tokens: &[Token]) -> bool {
    tokens.iter().any(|token| {
        let text = token.text.as_str();
        if let Some(flags) = text.strip_prefix("--") {
            let name = flags.split('=').next().unwrap_or("");
            return name == "regexp" || name == "file";
        }
        if text.starts_with('-') && text.len() > 1 && !text.starts_with("--") {
            return text[1..].chars().any(|c| c == 'e' || c == 'f');
        }
        false
    })
}

/// A short cluster (`-rn`) or long flag (`--recursive`) from the list.
fn has_recursive_flag(
    tokens: &[Token],
    letters: &[char],
    value_shorts: &str,
    value_longs: &[&str],
) -> bool {
    tokens.iter().any(|token| {
        let text = token.text.as_str();
        if let Some(flags) = text.strip_prefix("--") {
            let name = flags.split('=').next().unwrap_or("");
            return value_longs.contains(&name);
        }
        if text.starts_with('-') && text.len() > 1 {
            for c in text[1..].chars() {
                if value_shorts.contains(c) {
                    break;
                }
                if letters.contains(&c) {
                    return true;
                }
            }
        }
        false
    })
}

/// `fd [pattern] [root …]`: the first word is the pattern when roots
/// follow; a lone word is a root (a pattern spelling an outside absolute
/// path is nobody's search).
fn fd_roots(tokens: &[Token]) -> Vec<&Token> {
    let roots = path_roots(
        tokens,
        FD_VALUE_SHORTS,
        FD_VALUE_LONGS,
        &["-x", "--exec", "--exec-batch"],
    );
    if roots.len() >= 2 {
        return roots[1..].to_vec();
    }
    roots
}

/// Scans one token stream for an outside walk root.
fn scan_tokens(
    tokens: &[Token],
    base: &str,
    cwd: &str,
    home: &str,
    command: &str,
) -> Option<String> {
    let mut i = 0;
    loop {
        while i < tokens.len() && is_env_assign(&tokens[i].text) {
            i += 1;
        }
        if i < tokens.len() && is_harness_prefix(&prog_name(&tokens[i].text)) {
            i += 1;
            continue;
        }
        break;
    }
    if i >= tokens.len() {
        return None;
    }
    let prog = prog_name(&tokens[i].text);
    let args = &tokens[i + 1..];
    match prog.as_str() {
        "sh" | "bash" | "zsh" | "dash" => {
            let nested = nested_shell_command(args)?;
            scan_reason(&nested, cwd_or_base(cwd, base), home)
        }
        "eval" => {
            let nested = args
                .iter()
                .map(|t| t.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if nested.trim().is_empty() {
                return None;
            }
            scan_reason(&nested, cwd_or_base(cwd, base), home)
        }
        "find" => check_roots(&find_roots(args), "find", base, cwd, home, command),
        "grep" => {
            if !has_recursive_flag(args, &['r', 'R'], GREP_VALUE_SHORTS, &["recursive"]) {
                return None;
            }
            check_roots(
                &drop_search_pattern(
                    path_roots(args, GREP_VALUE_SHORTS, GREP_VALUE_LONGS, &[]),
                    args,
                ),
                "grep",
                base,
                cwd,
                home,
                command,
            )
        }
        "rg" => check_roots(
            &drop_search_pattern(path_roots(args, RG_VALUE_SHORTS, RG_VALUE_LONGS, &[]), args),
            "rg",
            base,
            cwd,
            home,
            command,
        ),
        "du" => check_roots(
            &path_roots(args, DU_VALUE_SHORTS, DU_VALUE_LONGS, &[]),
            "du",
            base,
            cwd,
            home,
            command,
        ),
        "ls" => {
            if !has_recursive_flag(args, &['R'], LS_VALUE_SHORTS, &["recursive"]) {
                return None;
            }
            check_roots(
                &path_roots(args, LS_VALUE_SHORTS, LS_VALUE_LONGS, &[]),
                "ls",
                base,
                cwd,
                home,
                command,
            )
        }
        "tree" => check_roots(
            &path_roots(args, TREE_VALUE_SHORTS, TREE_VALUE_LONGS, &[]),
            "tree",
            base,
            cwd,
            home,
            command,
        ),
        "fd" | "fdfind" => check_roots(&fd_roots(args), "fd", base, cwd, home, command),
        _ => None,
    }
}

/// The worktree for a nested shell: the current directory when the outer
/// command moved it, else the base.
fn cwd_or_base<'a>(cwd: &'a str, base: &'a str) -> &'a str {
    if cwd.is_empty() {
        base
    } else {
        cwd
    }
}

/// The command after `sh -c`/`bash -c` in the same words.
fn nested_shell_command(args: &[Token]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        let text = args[i].text.as_str();
        if text == "-c" {
            return args.get(i + 1).map(|t| t.text.clone());
        }
        if text.starts_with('-')
            && text.len() > 1
            && !text.starts_with("--")
            && text[1..].contains('c')
        {
            return args.get(i + 1).map(|t| t.text.clone());
        }
        if text == "--" {
            return args.get(i + 1).map(|t| t.text.clone());
        }
        if text.starts_with('-') {
            i += 1;
            continue;
        }
        i += 1;
    }
    None
}

/// Blocks on the first root outside the worktree, naming the bounded hint.
fn check_roots(
    roots: &[&Token],
    prog: &str,
    base: &str,
    cwd: &str,
    home: &str,
    command: &str,
) -> Option<String> {
    for root in roots {
        if is_outside_root(root, base, cwd, home) {
            let bounded = bounded_hint(command, base);
            return Some(format!(
                "bloqueado: {RULE_UNBOUNDED_SCAN} ({} {} scans outside the worktree; use {bounded}).",
                prog,
                root.text.trim()
            ));
        }
    }
    None
}

/// True when the root escapes the worktree. Home spellings and filesystem
/// roots always escape; absolute paths escape unless inside the worktree
/// (or the cargo registry); relative paths resolve against the current
/// directory and escape when they leave the worktree.
fn is_outside_root(token: &Token, base: &str, cwd: &str, home: &str) -> bool {
    let text = token.text.trim();
    if text.is_empty() {
        return false;
    }
    // An escaped leading backslash quotes the next character (`\~` is a
    // literal dir name, not home): probe past it for shape, while the
    // escaped flag still stops every expansion below.
    let probe = if token.escaped && text.starts_with('\\') && !text.starts_with("\\\\") {
        &text[1..]
    } else {
        text
    };
    let home_norm = normalize_opt(home);
    if let Some(expanded) =
        crate::fs::expand_home_ref(probe, home, token.single, token.quoted, token.escaped)
    {
        return !is_cargo_registry(&normalize_path(&expanded), &home_norm);
    }
    if crate::fs::is_home_spelling(probe, token.single, token.quoted, token.escaped) {
        return true;
    }
    if crate::fs::is_filesystem_root(probe) {
        return true;
    }
    if is_absolute(probe) {
        let norm = normalize_path(probe);
        if !base.is_empty() && is_inside(&norm, base) {
            return false;
        }
        if !home_norm.is_empty() && (norm == home_norm || is_inside(&norm, &home_norm)) {
            return !is_cargo_registry(&norm, &home_norm);
        }
        return !base.is_empty();
    }
    let joined = if cwd.is_empty() {
        probe.to_string()
    } else {
        format!("{cwd}/{probe}")
    };
    let norm = normalize_path(&joined);
    if !base.is_empty() && is_inside(&norm, base) {
        return false;
    }
    if !home_norm.is_empty() && is_cargo_registry(&norm, &home_norm) {
        return false;
    }
    !base.is_empty()
}

/// The cargo registry and everything under it is a bounded root.
fn is_cargo_registry(norm: &str, home_norm: &str) -> bool {
    if home_norm.is_empty() {
        return false;
    }
    match norm.strip_prefix(home_norm) {
        Some(rest) => rest == "/.cargo/registry" || rest.starts_with("/.cargo/registry/"),
        None => false,
    }
}

/// Drive prefixes (`C:`, `C:\x`) and both separators count as absolute.
fn is_absolute(text: &str) -> bool {
    if text.starts_with('/') || text.starts_with('\\') {
        return true;
    }
    let bytes = text.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// `path` is `base` itself or lives under it (both normalized).
fn is_inside(path: &str, base: &str) -> bool {
    path == base || path.starts_with(&format!("{base}/"))
}

/// Lexical normalization without IO: separators to slashes, `.` dropped,
/// `..` resolved, drive letter uppercased. Empty stays empty (unknown
/// base fails open downstream).
fn normalize_path(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let slashed = crate::fs::slash_path(path);
    let bytes = slashed.as_bytes();
    let (mut prefix, mut rest) = (String::new(), slashed.as_str());
    let mut rooted = false;
    if let Some(stripped) = slashed.strip_prefix('/') {
        rooted = true;
        rest = stripped;
    } else if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        prefix = format!("{}:", bytes[0].to_ascii_uppercase() as char);
        rooted = true;
        rest = rest[2..].strip_prefix('/').unwrap_or(&rest[2..]);
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() && !rooted {
                    parts.push("..");
                }
            }
            _ => parts.push(part),
        }
    }
    let mut out = prefix;
    if rooted {
        out.push('/');
    }
    out.push_str(&parts.join("/"));
    out
}

/// Normalized directory, or empty when unknown (fail-open downstream).
fn normalize_opt(dir: &str) -> String {
    if dir.trim().is_empty() {
        String::new()
    } else {
        normalize_path(dir)
    }
}

/// The bounded root the reason names: the cargo registry for crate
/// searches, the project's `node_modules` for npm searches, else the
/// worktree itself.
fn bounded_hint(command: &str, base: &str) -> String {
    let lower = command.to_lowercase();
    if ["crate", "cargo", "rustc"]
        .iter()
        .any(|signal| lower.contains(signal))
    {
        return BOUNDED_CARGO_REGISTRY.to_string();
    }
    if [
        "node_modules",
        "npm",
        "package.json",
        "yarn",
        "pnpm",
        ".tgz",
    ]
    .iter()
    .any(|signal| lower.contains(signal))
    {
        if base.is_empty() {
            return "node_modules".to_string();
        }
        return format!("{base}/node_modules");
    }
    if base.is_empty() {
        ".".to_string()
    } else {
        base.to_string()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const WORKTREE: &str = "/repo/wt";
    const HOME: &str = "/home/dev";

    fn blocked(command: &str) -> Option<String> {
        scan_reason(command, WORKTREE, HOME)
    }

    fn passes(command: &str) {
        assert_eq!(scan_reason(command, WORKTREE, HOME), None, "{command}");
    }

    #[test]
    fn blocks_walks_rooted_at_the_filesystem_root() {
        for command in [
            "find / -name x",
            "grep -r x /",
            "rg x /",
            "du -sh /",
            "ls -R /",
            "tree /",
            "fd foo /",
        ] {
            assert!(blocked(command).is_some(), "{command}");
        }
    }

    #[test]
    fn blocks_walks_rooted_at_home() {
        for command in [
            "find ~ -name x",
            "find ~/ -name x",
            "find \"$HOME\" -name x",
            "find $HOME -name x",
            "find ${HOME}/ -name x",
            "grep -r x ~",
            "rg x $HOME",
            "du -sh ~",
            "ls -R $HOME",
            "tree ~",
            "fd foo ~",
        ] {
            assert!(blocked(command).is_some(), "{command}");
        }
    }

    #[test]
    fn blocks_absolute_home_paths_and_bare_home_names() {
        for command in [
            "find /home/dev -name x",
            "grep -r x /home/dev/",
            "du -sh /home/dev",
        ] {
            assert!(blocked(command).is_some(), "{command}");
        }
    }

    #[test]
    fn blocks_home_spellings_without_a_known_home() {
        assert!(scan_reason("find ~ -name x", WORKTREE, "").is_some());
        assert!(scan_reason("find $HOME -name x", WORKTREE, "").is_some());
        assert!(scan_reason("find / -name x", WORKTREE, "").is_some());
    }

    #[test]
    fn windows_spellings_block_without_cfg() {
        let worktree = "C:\\Users\\dev\\wt";
        let home = "C:\\Users\\dev";
        for command in [
            "find %USERPROFILE% -name x",
            "find C:\\ -name x",
            "find C:/ -name x",
            "find C:/Users/dev -name x",
            "grep -r x %USERPROFILE%",
            "du -sh C:\\",
        ] {
            assert!(scan_reason(command, worktree, home).is_some(), "{command}");
        }
        assert_eq!(
            scan_reason("find C:\\Users\\dev\\wt\\src -name x", worktree, home),
            None
        );
        assert_eq!(
            scan_reason("find . -name x", worktree, home),
            None,
            "relative roots stay inside"
        );
    }

    #[test]
    fn names_the_cargo_registry_for_crate_searches() {
        let reason = blocked("find / -name *.crate -path *go*").expect("blocks");
        assert!(reason.contains(BOUNDED_CARGO_REGISTRY), "{reason}");
        assert!(reason.starts_with("bloqueado: unbounded-scan"), "{reason}");
    }

    #[test]
    fn names_node_modules_for_npm_searches() {
        let reason = blocked("find / -name package.json").expect("blocks");
        assert!(reason.contains("/repo/wt/node_modules"), "{reason}");
    }

    #[test]
    fn names_the_worktree_otherwise() {
        let reason = blocked("find / -name x").expect("blocks");
        assert!(reason.contains(WORKTREE), "{reason}");
    }

    #[test]
    fn narrow_roots_pass() {
        for command in [
            "find . -name x",
            "find crates -name x",
            "find src/main.rs",
            "find /repo/wt/src -name x",
            "grep -r x src",
            "grep -R x /repo/wt/src",
            "rg pattern src",
            "rg pattern",
            "du -sh .",
            "du -sh /repo/wt",
            "ls -R src",
            "tree src",
            "tree /repo/wt",
            "fd foo",
            "fd foo src",
            "find ~/.cargo/registry -name '*.crate'",
            "find /home/dev/.cargo/registry -name '*.crate'",
        ] {
            passes(command);
        }
    }

    #[test]
    fn non_recursive_commands_pass() {
        passes("grep pattern /");
        passes("ls /");
        passes("cat /etc/hostname");
        passes("cargo test");
    }

    #[test]
    fn quoted_tilde_is_a_literal_dir_name() {
        passes("find '~' -name x");
        passes("find '$HOME' -name x");
        passes("find \\~ -name x");
    }

    #[test]
    fn wrappers_and_segments_still_block() {
        assert!(blocked("sudo find / -name x").is_some());
        assert!(blocked("VAR=1 find / -name x").is_some());
        assert!(blocked("find / -name x | head").is_some());
        assert!(blocked("grep -r x src && find / -name y").is_some());
        assert!(blocked("sh -c 'find / -name x'").is_some());
        assert!(blocked("cd ~ && find . -name x").is_some());
        passes("cd /repo/wt && find . -name x");
    }

    #[test]
    fn find_expression_values_are_not_roots() {
        passes("find /repo/wt -name / -print");
    }

    #[test]
    fn relative_escapes_block() {
        assert!(scan_reason("find .. -name x", "/repo/wt/sub", HOME).is_some());
        assert_eq!(
            scan_reason("find ../sub -name x", "/repo/wt/sub", HOME),
            None
        );
    }
}
