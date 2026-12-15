//! `relay fusionar-registro BASE OURS THEIRS [PATH]`: merge driver, natively.
//!
//! Ports `cmd_fusionar_registro` from the deleted `scripts/cli/relay.py`
//! (pure half `receipt_contract.fusionar_registro`): set-union of lines
//! `(A∩B) ∪ (A−base) ∪ (B−base)` in `ours` order, newcomers after their
//! surviving left neighbour. Undecided merges fall back to `git merge-file`
//! and exit 1, exactly like Python (git already knows the shape is a
//! conflict). `Ok` rewrites `ours` and exits 0; misuse exits 2.

use std::path::Path;

/// A text split into lines, or `None` when it does not decode as UTF-8.
fn lineas(bytes: &[u8]) -> Option<Vec<String>> {
    let texto = std::str::from_utf8(bytes).ok()?;
    Some(texto.lines().map(str::to_string).collect())
}

/// Header lines (blank or `#…`), like `_es_cabecera`.
fn es_cabecera(linea: &str) -> bool {
    let limpia = linea.trim();
    limpia.is_empty() || limpia.starts_with('#')
}

/// Entry key: the line before `#`, trimmed.
fn clave(linea: &str) -> String {
    linea.split('#').next().unwrap_or("").trim().to_string()
}

/// Splits lines into headers and entries, like the `partition` in Python.
fn parte(ls: &[String]) -> (Vec<&String>, Vec<&String>) {
    ls.iter().partition(|l| es_cabecera(l))
}

/// `(texto, ok)` for a one-entry-per-line registry merge.
fn fusionar(
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    lb: &[String],
    la: &[String],
    lc: &[String],
) -> (String, bool) {
    let (cab_b, ent_b) = parte(lb);
    let (cab_a, ent_a) = parte(la);
    let (cab_c, ent_c) = parte(lc);
    if cab_a != cab_b && cab_c != cab_b && cab_a != cab_c {
        return (String::new(), false);
    }
    let en = |v: &[&String]| v.iter().map(|s| (*s).clone()).collect::<Vec<String>>();
    let (sb, sa, sc) = (en(&ent_b), en(&ent_a), en(&ent_c));
    use std::collections::HashSet;
    let (set_b, set_a, set_c): (HashSet<&str>, HashSet<&str>, HashSet<&str>) = (
        sb.iter().map(String::as_str).collect(),
        sa.iter().map(String::as_str).collect(),
        sc.iter().map(String::as_str).collect(),
    );
    let mut resultado: HashSet<&str> = set_a.intersection(&set_c).copied().collect();
    resultado.extend(set_a.difference(&set_b).copied());
    resultado.extend(set_c.difference(&set_b).copied());
    let mut por_clave = std::collections::HashMap::new();
    for linea in &resultado {
        let c = clave(linea);
        if por_clave.get(&c).is_some_and(|prev| prev != linea) {
            return (String::new(), false);
        }
        por_clave.insert(c, *linea);
    }
    let mut salida: Vec<&str> = Vec::new();
    let mut vistos: HashSet<&str> = HashSet::new();
    for linea in &sa {
        let l = linea.as_str();
        if resultado.contains(l) && vistos.insert(l) {
            salida.push(l);
        }
    }
    for (i, linea) in sc.iter().enumerate() {
        let l = linea.as_str();
        if !resultado.contains(l) || vistos.contains(l) {
            continue;
        }
        let vecina = sc[..i]
            .iter()
            .rev()
            .find(|otra| vistos.contains(otra.as_str()))
            .map(String::as_str);
        match vecina.and_then(|v| salida.iter().position(|s| *s == v)) {
            Some(pos) => salida.insert(pos + 1, l),
            None => salida.push(l),
        }
        vistos.insert(l);
    }
    let cabecera: Vec<&str> = if cab_a != cab_b {
        cab_a.iter().map(|s| s.as_str()).collect()
    } else {
        cab_c.iter().map(|s| s.as_str()).collect()
    };
    let mut partes: Vec<&str> = cabecera;
    partes.extend(salida);
    let mut texto = partes.join("\n");
    if [base, ours, theirs].iter().any(|b| b.ends_with(b"\n")) {
        texto.push('\n');
    }
    (texto, true)
}

fn uso() -> i32 {
    eprintln!("uso: relay fusionar-registro BASE OURS THEIRS [PATH]");
    2
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return uso();
    }
    if args.len() < 3 {
        return uso();
    }
    let (base, ours, theirs) = (&args[0], &args[1], &args[2]);
    let leidos = (
        std::fs::read(base),
        std::fs::read(ours),
        std::fs::read(theirs),
    );
    let (Ok(b), Ok(a), Ok(c)) = leidos else {
        eprintln!("relay fusionar-registro: no se lee un lado de la fusión");
        let _ = relay_core::entorno::entorno_git()
            .args(["merge-file", ours, base, theirs])
            .output();
        return 1;
    };
    let Some((lb, la, lc)) = lineas(&b)
        .zip(lineas(&a))
        .zip(lineas(&c))
        .map(|((x, y), z)| (x, y, z))
    else {
        let _ = relay_core::entorno::entorno_git()
            .args(["merge-file", ours, base, theirs])
            .output();
        return 1;
    };
    let (texto, ok) = fusionar(&b, &a, &c, &lb, &la, &lc);
    if !ok {
        let _ = relay_core::entorno::entorno_git()
            .args(["merge-file", ours, base, theirs])
            .output();
        return 1;
    }
    if std::fs::write(Path::new(ours), texto).is_err() {
        eprintln!("relay fusionar-registro: no se escribe {ours}");
        return 1;
    }
    0
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn v(xs: &[&str]) -> (Vec<u8>, Vec<String>) {
        let texto = xs.join("\n");
        let lineas = texto.lines().map(str::to_string).collect();
        (texto.into_bytes(), lineas)
    }

    fn fun(base: &[&str], ours: &[&str], theirs: &[&str]) -> (String, bool) {
        let (bb, lb) = v(base);
        let (ba, la) = v(ours);
        let (bc, lc) = v(theirs);
        fusionar(&bb, &ba, &bc, &lb, &la, &lc)
    }

    #[test]
    fn union_sin_conflicto() {
        let (texto, ok) = fun(&["a # x"], &["a # x", "b"], &["a # x", "c"]);
        assert!(ok);
        // `c` (alta de theirs) va tras su vecina superviviente `a # x`,
        // antes que `b`: orden de ours con el injerto de theirs, como Python.
        assert_eq!(texto, "a # x\nc\nb");
    }

    #[test]
    fn misma_clave_otro_motivo_no_decide() {
        let (texto, ok) = fun(&["k # uno"], &["k # dos"], &["k # tres"]);
        assert!(!ok);
        assert!(texto.is_empty());
    }

    #[test]
    fn cabeceras_distintas_no_deciden() {
        let (texto, ok) = fun(&["# a"], &["# b"], &["# c"]);
        assert!(!ok);
        assert!(texto.is_empty());
    }

    #[test]
    fn borrados_de_ambos_lados_se_unen() {
        let (texto, ok) = fun(&["a", "b", "c"], &["a", "c"], &["a", "b"]);
        assert!(ok);
        assert_eq!(texto, "a");
    }

    #[test]
    fn conserva_la_cabecera_y_el_salto_final() {
        let (texto, ok) = fun(&["# cab", "a"], &["# cab", "a", "b"], &["# cab", "a"]);
        assert!(ok);
        assert_eq!(texto, "# cab\na\nb");
    }

    #[test]
    fn salto_final_si_alguna_entrada_lo_trae() {
        let b = b"# cab\na\n";
        let a = b"# cab\na\nb\n";
        let c = b"# cab\na\n";
        let split = |bs: &[u8]| {
            String::from_utf8_lossy(bs)
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let (texto, ok) = fusionar(b, a, c, &split(b), &split(a), &split(c));
        assert!(ok);
        assert_eq!(texto, "# cab\na\nb\n");
    }
}
