//! The durations archive leg: the durations JSONL is trimmed to the
//! window per test (discarded).

use std::path::Path;

use relay_board::archivar as a;

/// Trim the durations JSONL to the window per test.
pub fn duraciones(gestion: &Path, seco: bool) -> Vec<String> {
    let ruta = gestion.join(".sesiones").join("duraciones-tests.jsonl");
    let Ok(crudo) = std::fs::read_to_string(&ruta) else {
        return Vec::new();
    };
    let lineas: Vec<String> = crudo.lines().map(str::to_string).collect();
    let conservar = a::indices_ventana(&lineas, a::VENTANA_TEST);
    let quedan: Vec<&String> = lineas
        .iter()
        .enumerate()
        .filter(|(i, _)| conservar.contains(i))
        .map(|(_, l)| l)
        .collect();
    let recortadas = lineas.len() - quedan.len();
    if recortadas == 0 {
        return Vec::new();
    }
    if !seco {
        let mut salida = quedan
            .iter()
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !quedan.is_empty() {
            salida.push('\n');
        }
        let _ = std::fs::write(&ruta, salida);
    }
    vec![format!(
        "duraciones-tests.jsonl: {recortadas} líneas recortadas ({} → {}, ventana {})",
        lineas.len(),
        quedan.len(),
        a::VENTANA_TEST
    )]
}
