//! Atomic row rewrites: state cells and single columns.
#![forbid(unsafe_code)]

use super::{celdas, Error};
use std::collections::BTreeMap;

/// Rewrite the state (and Updated) cell of the rows in `planes`.
///
/// One atomic pass over the file text: foreign rows are copied untouched and
/// any concurrent move surfaces as `Cambio`, so a retry starts from zero.
pub fn escribir_celdas(
    contenido: &str,
    planes: &BTreeMap<String, (String, String)>,
) -> Result<String, Error> {
    let mut lineas: Vec<String> = contenido.split('\n').map(str::to_string).collect();
    let mut indices: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, linea) in lineas.iter().enumerate() {
        let Some(cs) = celdas(linea) else { continue };
        if cs.len() < 4 {
            continue;
        }
        for ticket in planes.keys() {
            if (cs[0] == *ticket || cs[0].starts_with(&format!("{ticket} ")))
                && indices.insert(ticket.as_str(), i).is_some()
            {
                return Err(Error::Cambio); // duplicated row
            }
        }
    }
    if indices.len() != planes.len() {
        return Err(Error::Cambio);
    }
    for (ticket, (texto, actualizado)) in planes {
        let i = indices[ticket.as_str()];
        let Some(mut cs) = celdas(&lineas[i]) else {
            return Err(Error::Cambio);
        };
        cs[3] = texto.clone();
        if cs.len() > 6 {
            // STATUS-NO-PISA: without an Updated column no other cell moves.
            cs[6] = actualizado.clone();
        }
        lineas[i] = format!("| {} |", cs.join(" | "));
    }
    Ok(lineas.join("\n"))
}

/// Rewrite a single row's state cell.
pub fn escribir_celda(
    contenido: &str,
    ticket: &str,
    texto: &str,
    actualizado: &str,
) -> Result<String, Error> {
    escribir_celdas(
        contenido,
        &BTreeMap::from([(
            ticket.to_string(),
            (texto.to_string(), actualizado.to_string()),
        )]),
    )
}

/// Byte offsets of the unescaped pipes of a row (`CELDA.finditer`).
fn tubos(linea: &str) -> Vec<usize> {
    let mut salida = Vec::new();
    let mut anterior = '\0';
    for (i, c) in linea.char_indices() {
        if c == '|' && anterior != '\\' {
            salida.push(i);
        }
        anterior = c;
    }
    salida
}

/// Replace only cell `n` of a ticket's row, keeping the inner padding.
pub fn escribir_columna(
    contenido: &str,
    ticket: &str,
    n: usize,
    valor: &str,
) -> Result<String, Error> {
    let mut lineas: Vec<String> = contenido.split('\n').map(str::to_string).collect();
    let mut hallado: Option<usize> = None;
    for (i, linea) in lineas.iter().enumerate() {
        let Some(cs) = celdas(linea) else { continue };
        if cs.len() < 4 {
            continue;
        }
        if cs[0] == ticket || cs[0].starts_with(&format!("{ticket} ")) {
            if hallado.is_some() {
                return Err(Error::Cambio);
            }
            hallado = Some(i);
        }
    }
    let Some(i) = hallado else {
        return Err(Error::Cambio);
    };
    let marcas = tubos(&lineas[i]);
    if marcas.len() < n + 2 {
        return Err(Error::Cambio);
    }
    let (ini, fin) = (marcas[n] + 1, marcas[n + 1]);
    let fila = lineas[i].clone();
    let vieja = fila.get(ini..fin).ok_or(Error::Cambio)?;
    let izq = vieja.len() - vieja.trim_start().len();
    let der = vieja.len() - vieja.trim_end().len();
    let nueva = format!(
        "{}{}{}{}{}",
        &fila[..ini],
        &vieja[..izq],
        valor,
        &vieja[vieja.len() - der..],
        &fila[fin..]
    );
    lineas[i] = nueva;
    Ok(lineas.join("\n"))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod pruebas {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn rewrite_keeps_the_concurrent_neighbor_row() {
        // Python: test_edicion_concurrente_de_otra_fila_se_conserva (a rival
        // edit to OTRA survives: the rewrite touches only its own rows, so a
        // retry from the re-read file keeps both edits).
        let cabecera = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n";
        let antes = format!(
            "{cabecera}| T-3 work | LANE | — | pending | PM-a | - | 2026-11-24 |\n| OTRA edited | LANE | — | pending | PM-a | - | 2026-11-24 |"
        );
        let planes = BTreeMap::from([(
            "T-3".to_string(),
            (
                "closed (auto: entrega en origin/main) 2026-11-25".to_string(),
                "2026-11-25 12:00 +0000".to_string(),
            ),
        )]);
        let despues = escribir_celdas(&antes, &planes).expect("rewrite");
        let filas: Vec<&str> = despues.split('\n').collect();
        assert_eq!(filas.len(), 4, "no row added or lost: {despues:?}");
        assert!(filas[2].contains("closed (auto: entrega en origin/main)"));
        assert!(
            filas[3].contains("OTRA edited") && filas[3].contains("pending"),
            "neighbor row byte-identical: {:?}",
            filas[3]
        );
    }
}
