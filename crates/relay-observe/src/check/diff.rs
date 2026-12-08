//! Unified diff with one context line, like `difflib.unified_diff(n=1)`.
#![forbid(unsafe_code)]

/// Maximal change runs between two line lists: `(tag, a0, a1, b0, b1)`.
fn opcodes(a: &[String], b: &[String]) -> Vec<(char, usize, usize, usize, usize)> {
    let (m, n) = (a.len(), b.len());
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut ops: Vec<(char, usize, usize, usize, usize)> = vec![];
    let push =
        |t: char, a0: usize, b0: usize, ops: &mut Vec<(char, usize, usize, usize, usize)>| {
            if let Some(l) = ops.last_mut() {
                if l.0 == t && l.2 == a0 && l.4 == b0 {
                    if t != 'i' {
                        l.2 += 1;
                    }
                    if t != 'd' {
                        l.4 += 1;
                    }
                    return;
                }
            }
            ops.push((
                t,
                a0,
                a0 + usize::from(t != 'i'),
                b0,
                b0 + usize::from(t != 'd'),
            ));
        };
    let (mut i, mut j) = (0, 0);
    while i < m || j < n {
        if i < m && j < n && a[i] == b[j] {
            push('e', i, j, &mut ops);
            i += 1;
            j += 1;
        } else if j < n && (i >= m || dp[i][j + 1] >= dp[i + 1][j]) {
            push('i', i, j, &mut ops);
            j += 1;
        } else {
            push('d', i, j, &mut ops);
            i += 1;
        }
    }
    let mut merged: Vec<(char, usize, usize, usize, usize)> = vec![];
    for o in ops {
        if o.0 == 'e' {
            merged.push(o);
        } else if let Some(l) = merged.last_mut() {
            if l.0 != 'e' {
                l.0 = 'r';
                l.2 = l.2.max(o.2);
                l.4 = l.4.max(o.4);
            } else {
                merged.push(o);
            }
        } else {
            merged.push(o);
        }
    }
    merged
        .into_iter()
        .map(|(t, a0, a1, b0, b1)| {
            let tag = if t == 'e' || (a0 < a1 && b0 < b1) {
                if t == 'e' {
                    'e'
                } else {
                    'r'
                }
            } else {
                t
            };
            (tag, a0, a1, b0, b1)
        })
        .collect()
}

fn range_text(start: usize, stop: usize) -> String {
    let len = stop - start;
    if len == 1 {
        format!("{}", start + 1)
    } else if len == 0 {
        format!("{start},0")
    } else {
        format!("{},{}", start + 1, len)
    }
}

fn emit(
    group: &[(char, usize, usize, usize, usize)],
    before: &[String],
    after: &[String],
    out: &mut Vec<String>,
) {
    if group.len() == 1 && group[0].0 == 'e' {
        return;
    }
    out.push(format!(
        "@@ -{} +{} @@",
        range_text(group[0].1, group[group.len() - 1].2),
        range_text(group[0].3, group[group.len() - 1].4)
    ));
    for (t, x0, x1, y0, y1) in group {
        if *t == 'e' {
            for l in &before[*x0..*x1] {
                out.push(format!(" {l}"));
            }
        } else {
            if *t != 'i' {
                for l in &before[*x0..*x1] {
                    out.push(format!("-{l}"));
                }
            }
            if *t != 'd' {
                for l in &after[*y0..*y1] {
                    out.push(format!("+{l}"));
                }
            }
        }
    }
}

/// Unified diff with one context line, like `difflib.unified_diff(n=1)`;
/// `None` when the normalized sides are equal.
pub fn unified_diff(before: &[String], after: &[String]) -> Option<String> {
    if before == after {
        return None;
    }
    let ops = opcodes(before, after);
    let mut out = vec!["--- report".to_string(), "+++ re-run".to_string()];
    let mut group: Vec<(char, usize, usize, usize, usize)> = vec![];
    for (t, a0, a1, b0, b1) in ops {
        if t == 'e' && a1 - a0 > 2 {
            group.push(('e', a0, a0 + 1.min(a1 - a0), b0, b0 + 1.min(b1 - b0)));
            emit(&group, before, after, &mut out);
            group = vec![('e', a1 - 1, a1, b1 - 1, b1)];
            continue;
        }
        group.push((t, a0, a1, b0, b1));
    }
    emit(&group, before, after, &mut out);
    Some(out.join("\n"))
}
