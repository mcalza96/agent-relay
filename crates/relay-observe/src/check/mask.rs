//! `--mask` pattern engine and output normalization.
#![forbid(unsafe_code)]

/// A `--mask` pattern: literals, `.`, `[...]` classes, `*+?`, `^$`,
/// `\d\w\s` escapes. Everything else is a literal character.
#[derive(Debug, Clone)]
pub struct Mask {
    pat: Vec<char>,
}

#[derive(Debug, Clone)]
enum Atom {
    Lit(char),
    Any,
    Cls { neg: bool, rs: Vec<(char, char)> },
}

impl Mask {
    /// Compiles a pattern; never fails (unsupported syntax is literal).
    pub fn compile(pattern: &str) -> Mask {
        Mask {
            pat: pattern.chars().collect(),
        }
    }

    /// Replaces every non-overlapping match with `<MASK>`, like `re.sub`.
    pub fn hide(&self, line: &str) -> String {
        let cs: Vec<char> = line.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i <= cs.len() {
            match ends(&self.pat, &cs, i) {
                Some(e) if e > i => {
                    out.push_str("<MASK>");
                    i = e;
                }
                Some(_) => {
                    // Empty match: replace, then copy one char like `re.sub`.
                    out.push_str("<MASK>");
                    if i == cs.len() {
                        break;
                    }
                    out.push(cs[i]);
                    i += 1;
                }
                None => {
                    if i == cs.len() {
                        break;
                    }
                    out.push(cs[i]);
                    i += 1;
                }
            }
        }
        out
    }
}

fn esc_ranges(e: char) -> &'static [(char, char)] {
    match e {
        'd' | 'D' => &[('0', '9')],
        'w' | 'W' => &[('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')],
        's' | 'S' => &[
            (' ', ' '),
            ('\x09', '\x09'),
            ('\x0a', '\x0a'),
            ('\x0d', '\x0d'),
        ],
        _ => &[],
    }
}

/// Reads one atom at `pi`; returns it with the index after it.
fn atom_at(p: &[char], pi: usize) -> (Atom, usize) {
    match p[pi] {
        '.' => (Atom::Any, pi + 1),
        '[' => match class_at(p, pi) {
            Some((a, ni)) => (a, ni),
            None => (Atom::Lit('['), pi + 1),
        },
        '\\' if pi + 1 < p.len() => {
            let e = p[pi + 1];
            if esc_ranges(e).is_empty() {
                (Atom::Lit(e), pi + 2)
            } else {
                (
                    Atom::Cls {
                        neg: matches!(e, 'D' | 'W' | 'S'),
                        rs: esc_ranges(e).to_vec(),
                    },
                    pi + 2,
                )
            }
        }
        c => (Atom::Lit(c), pi + 1),
    }
}

/// Reads `[...]` at `pi`; `None` when the class never closes.
fn class_at(p: &[char], pi: usize) -> Option<(Atom, usize)> {
    let mut i = pi + 1;
    let neg = p.get(i) == Some(&'^');
    i += usize::from(neg);
    let mut rs: Vec<(char, char)> = vec![];
    let mut first = true;
    while i < p.len() {
        let c = p[i];
        if c == ']' && !first {
            return Some((Atom::Cls { neg, rs }, i + 1));
        }
        first = false;
        if c == '\\' && i + 1 < p.len() {
            let e = p[i + 1];
            if esc_ranges(e).is_empty() {
                rs.push((e, e));
            } else {
                rs.extend(esc_ranges(e).iter().copied());
            }
            i += 2;
        } else if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            rs.push((c, p[i + 2]));
            i += 3;
        } else {
            rs.push((c, c));
            i += 1;
        }
    }
    None
}

fn hit(a: &Atom, c: char) -> bool {
    match a {
        Atom::Lit(l) => *l == c,
        Atom::Any => true,
        Atom::Cls { neg, rs } => rs.iter().any(|(a, b)| *a <= c && c <= *b) != *neg,
    }
}

/// Greedy leftmost end of the pattern at `si`, backtracking on `*+?`.
fn ends(p: &[char], cs: &[char], si: usize) -> Option<usize> {
    seq(p, 0, cs, si)
}

fn seq(p: &[char], pi: usize, cs: &[char], si: usize) -> Option<usize> {
    if pi >= p.len() {
        return Some(si);
    }
    match p[pi] {
        '^' => {
            if si == 0 {
                seq(p, pi + 1, cs, si)
            } else {
                None
            }
        }
        '$' => {
            if si == cs.len() {
                seq(p, pi + 1, cs, si)
            } else {
                None
            }
        }
        _ => {
            let (a, ni) = atom_at(p, pi);
            match p.get(ni) {
                Some('*') | Some('+') => {
                    let mut run = si;
                    let mut spots = vec![si];
                    while run < cs.len() && hit(&a, cs[run]) {
                        run += 1;
                        spots.push(run);
                    }
                    if p[ni] == '+' {
                        spots.remove(0);
                    }
                    spots.into_iter().rev().find_map(|s| seq(p, ni + 1, cs, s))
                }
                Some('?') => {
                    if si < cs.len() && hit(&a, cs[si]) {
                        if let Some(e) = seq(p, ni + 1, cs, si + 1) {
                            return Some(e);
                        }
                    }
                    seq(p, ni + 1, cs, si)
                }
                _ => {
                    if si < cs.len() && hit(&a, cs[si]) {
                        seq(p, ni, cs, si + 1)
                    } else {
                        None
                    }
                }
            }
        }
    }
}

/// Strips trailing whitespace, applies the masks and drops trailing blanks.
pub fn normalize(lines: &[String], masks: &[Mask]) -> Vec<String> {
    let mut out: Vec<String> = lines
        .iter()
        .map(|ln| {
            let mut s: String = ln.trim_end().to_string();
            for m in masks {
                s = m.hide(&s);
            }
            s
        })
        .collect();
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out
}
