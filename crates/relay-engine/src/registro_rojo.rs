//! `boundary.ok_dueno`: a reason that cites the owner. The red-without-fix
//! check that lived here was retired (owner, 2026-12-08).

/// `\bOK\s+del\s+dueño\b` (case-insensitive) at char index `i` of `t`.
fn ok_en(t: &[char], i: usize) -> bool {
    if i > 0 && relay_core::texto::es_palabra(t[i - 1]) {
        return false;
    }
    let mut k = i;
    for (n, w) in ["ok", "del", "dueño"].iter().enumerate() {
        if n > 0 {
            let desde = k;
            while k < t.len() && t[k].is_whitespace() {
                k += 1;
            }
            if k == desde {
                return false;
            }
        }
        for wc in w.chars() {
            if t.get(k).is_none_or(|c| c.to_lowercase().next() != Some(wc)) {
                return false;
            }
            k += 1;
        }
    }
    t.get(k).is_none_or(|c| !relay_core::texto::es_palabra(*c))
}

/// `\bM-\d+\b` (case-insensitive) at char index `i` of `t`.
fn cita_en(t: &[char], i: usize) -> bool {
    if (i > 0 && relay_core::texto::es_palabra(t[i - 1]))
        || !matches!(t[i], 'm' | 'M')
        || t.get(i + 1) != Some(&'-')
    {
        return false;
    }
    let mut k = i + 2;
    while t.get(k).is_some_and(char::is_ascii_digit) {
        k += 1;
    }
    k > i + 2 && t.get(k).is_none_or(|c| !relay_core::texto::es_palabra(*c))
}

/// The reason cites the owner explicitly (`OK del dueño M-NNN`).
pub fn ok_dueno(motivo: &str) -> bool {
    let t: Vec<char> = motivo.chars().collect();
    (0..t.len()).any(|i| ok_en(&t, i)) && (0..t.len()).any(|i| cita_en(&t, i))
}
