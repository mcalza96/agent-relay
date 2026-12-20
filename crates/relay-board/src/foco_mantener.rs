//! Keeping the focus anchor: archive moved directives, hand out numbers.
//!
//! Ports the pure half of `scripts/board/focus_mantener.py`: moving
//! `executed`/`superseded` rows under `## Archived` and the next free
//! `SIM-<n>`/`MIG-<n>` counters. IO stays in the CLI layer.
#![forbid(unsafe_code)]

/// Move executed/superseded directive rows to `## Archived`.
///
/// Returns `(nuevo_texto, movidas)`. Rows whose status starts with
/// `executed` or `superseded by` leave the anchor; the `## Archived`
/// section is created when missing.
pub fn archivar_texto(texto: &str, _hoy: &str) -> (String, usize) {
    let mut ancla: Vec<&str> = Vec::new();
    let mut movidas: Vec<&str> = Vec::new();
    let mut resto: Vec<&str> = Vec::new();
    let mut en_archivo = false;
    for linea in texto.lines() {
        if linea.trim().starts_with("##") {
            let titulo = linea.trim().trim_start_matches('#').trim().to_lowercase();
            en_archivo = titulo.starts_with("archived");
        }
        if en_archivo {
            resto.push(linea);
            continue;
        }
        let t = linea.trim();
        if t.starts_with('|') && !t.contains("---") {
            let celdas: Vec<&str> = t.split('|').collect();
            let ultima = celdas.iter().rev().find(|c| !c.trim().is_empty());
            let estado = ultima.map(|c| c.trim().to_lowercase()).unwrap_or_default();
            if estado.starts_with("executed") || estado.starts_with("superseded by") {
                movidas.push(linea);
                continue;
            }
        }
        ancla.push(linea);
    }
    if movidas.is_empty() {
        return (texto.to_string(), 0);
    }
    let mut salida = ancla.join("\n");
    if !salida.ends_with('\n') {
        salida.push('\n');
    }
    salida.push_str("\n## Archived\n\n");
    salida.push_str(&movidas.join("\n"));
    salida.push('\n');
    for linea in resto {
        if !salida.ends_with('\n') {
            salida.push('\n');
        }
        salida.push_str(linea);
        salida.push('\n');
    }
    (salida, movidas.len())
}

/// Next free `PREFIJO-<n>` over existing ids (`SIM-`, `MIG-` claims).
pub fn siguiente_numero(existentes: &[u32]) -> u32 {
    existentes.iter().max().map_or(1, |m| m + 1)
}

/// Numbers already taken for a prefix inside focus texts.
pub fn numeros_de(textos: &[&str], prefijo: &str) -> Vec<u32> {
    let mut nums = Vec::new();
    for texto in textos {
        let mut resto = *texto;
        while let Some(i) = resto.find(prefijo) {
            let despues = &resto[i + prefijo.len()..];
            // `D` claims `D-10` too: the id has a dash after the prefix.
            let despues = despues.strip_prefix('-').unwrap_or(despues);
            let fin = despues
                .char_indices()
                .take_while(|(_, c)| c.is_ascii_digit())
                .map(|(j, c)| j + c.len_utf8())
                .last()
                .unwrap_or(0);
            if fin > 0 {
                if let Ok(n) = despues[..fin].parse::<u32>() {
                    nums.push(n);
                }
                resto = &despues[fin..];
            } else {
                resto = despues;
            }
        }
    }
    nums.sort_unstable();
    nums.dedup();
    nums
}

#[cfg(test)]
mod pruebas {
    use super::numeros_de;

    #[test]
    fn numeros_de_ve_el_guion_del_id() {
        assert_eq!(
            numeros_de(&["| D-9 | in force |", "| D-12 | executed |"], "D"),
            vec![9, 12]
        );
    }
}
