//! `focus_resultados`: `relay focus resultados|resultado`, the
//! `## Resultados` table of each epic (`relay-board::focus::resultados_de`
//! and `markar_resultado` do the pure work; IO lives here).

use std::path::{Path, PathBuf};

use super::focus::{epica_nombrada, epicas, leer};

const USO_RESULTADOS: &str = "uso: relay focus resultados <gestion> [<epica>] [--json]";
const USO_RESULTADO: &str =
    "uso: relay focus resultado <EPIC.md> <Id> cumple|\"no cumple\"|retirado --evidencia \"<texto>\"";

struct VistaEpica {
    nombre: String,
    ruta: PathBuf,
    filas: Vec<relay_board::focus::ResultadoFila>,
}

impl VistaEpica {
    fn cumple(&self) -> usize {
        self.filas
            .iter()
            .filter(|f| relay_board::focus::estado_resultado_normalizado(&f.estado) == "cumple")
            .count()
    }

    fn faltan(&self) -> Vec<&relay_board::focus::ResultadoFila> {
        self.filas
            .iter()
            .filter(|f| {
                relay_board::focus::estado_resultado_normalizado(&f.estado) != "cumple"
                    && !relay_board::focus::fila_retirada(f)
            })
            .collect()
    }

    fn retirados(&self) -> Vec<&relay_board::focus::ResultadoFila> {
        self.filas
            .iter()
            .filter(|f| relay_board::focus::fila_retirada(f))
            .collect()
    }

    /// In-force rows: every row except the `retirado` ones.
    fn total(&self) -> usize {
        self.filas.len() - self.retirados().len()
    }
}

fn nombre_epica(ruta: &Path) -> String {
    ruta.parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| ruta.display().to_string())
}

/// EPIC.md files for `resultados`: the named epic, or every epic of the
/// gestion. A direct EPIC.md (or its `epic-*` dir) is a single epic.
fn archivos_resultados(gestion: &Path, epica: Option<&str>) -> Result<Vec<PathBuf>, String> {
    if gestion.is_file() {
        if epica.is_some() {
            return Err(USO_RESULTADOS.to_string());
        }
        return Ok(vec![gestion.to_path_buf()]);
    }
    if epica.is_none()
        && gestion
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("epic-"))
        && gestion.join("EPIC.md").is_file()
    {
        return Ok(vec![gestion.join("EPIC.md")]);
    }
    match epica {
        Some(nombre) => Ok(vec![epica_nombrada(gestion, nombre)]),
        None => Ok(epicas(gestion)),
    }
}

fn fila_json(f: &relay_board::focus::ResultadoFila) -> serde_json::Value {
    serde_json::json!({
        "id": f.id,
        "resultado": f.resultado,
        "estado": relay_board::focus::estado_resultado_normalizado(&f.estado),
        "evidencia": f.evidencia,
    })
}

pub(crate) fn cmd_resultados(args: &[String]) -> i32 {
    let es_json = args.iter().any(|a| a == "--json");
    let mut pos: Vec<String> = Vec::new();
    for a in args {
        if a == "--json" {
            continue;
        }
        if a.starts_with('-') {
            return crate::salida::uso(USO_RESULTADOS);
        }
        pos.push(a.clone());
    }
    if pos.is_empty() || pos.len() > 2 {
        return crate::salida::uso(USO_RESULTADOS);
    }
    let gestion = PathBuf::from(&pos[0]);
    let nombrada = pos.len() == 2;
    let archivos = match archivos_resultados(&gestion, pos.get(1).map(String::as_str)) {
        Ok(a) => a,
        Err(uso) => return crate::salida::uso(&uso),
    };
    let mut vistas: Vec<VistaEpica> = Vec::new();
    for ruta in archivos {
        let Some(texto) = leer(&ruta) else {
            if nombrada || gestion.is_file() {
                return crate::salida::falla(
                    "error",
                    &format!("no se pudo leer {}", ruta.display()),
                );
            }
            continue;
        };
        // An epic without the section is omitted, without error.
        let Some(filas) = relay_board::focus::resultados_de(&texto) else {
            continue;
        };
        vistas.push(VistaEpica {
            nombre: nombre_epica(&ruta),
            ruta,
            filas,
        });
    }
    if es_json {
        let epicas_json: Vec<serde_json::Value> = vistas
            .iter()
            .map(|v| {
                serde_json::json!({
                    "epica": v.nombre,
                    "ruta": v.ruta.display().to_string(),
                    "cumple": v.cumple(),
                    "cumplen": v.cumple(),
                    "total": v.total(),
                    "faltan": v.faltan().iter().map(|f| fila_json(f)).collect::<Vec<_>>(),
                    "retirados": v.retirados().iter().map(|f| fila_json(f)).collect::<Vec<_>>(),
                    "resultados": v.filas.iter().map(fila_json).collect::<Vec<_>>(),
                })
            })
            .collect();
        println!("{}", serde_json::json!({ "epicas": epicas_json }));
        return 0;
    }
    for vista in &vistas {
        println!(
            "{}: {} de {} cumple ({}/{})",
            vista.nombre,
            vista.cumple(),
            vista.total(),
            vista.cumple(),
            vista.total()
        );
        let faltan = vista.faltan();
        if faltan.is_empty() {
            println!("  faltan: ninguno");
        } else {
            println!("  faltan:");
            for fila in faltan {
                println!(
                    "  - {}: {} ({})",
                    fila.id,
                    fila.resultado,
                    relay_board::focus::estado_resultado_normalizado(&fila.estado)
                );
            }
        }
        let retirados = vista.retirados();
        if !retirados.is_empty() {
            println!("  retirados:");
            for fila in retirados {
                println!(
                    "  - {}: {} (retirado: {})",
                    fila.id,
                    fila.resultado,
                    fila.evidencia.trim()
                );
            }
        }
    }
    0
}

pub(crate) fn cmd_resultado(args: &[String]) -> i32 {
    let mut evidencia: Option<String> = None;
    let mut pos: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--evidencia" {
            let Some(valor) = args.get(i + 1) else {
                return crate::salida::uso(USO_RESULTADO);
            };
            evidencia = Some(valor.clone());
            i += 2;
        } else if let Some(valor) = a.strip_prefix("--evidencia=") {
            evidencia = Some(valor.to_string());
            i += 1;
        } else if a == "--json" {
            i += 1;
        } else if a.starts_with('-') {
            return crate::salida::uso(USO_RESULTADO);
        } else {
            pos.push(a.clone());
            i += 1;
        }
    }
    if pos.len() < 3 {
        return crate::salida::uso(USO_RESULTADO);
    }
    let ruta = PathBuf::from(&pos[0]);
    let id = pos[1].clone();
    // `no cumple` may arrive as one word-pair argument or as two.
    let estado = relay_board::focus::estado_resultado_normalizado(&pos[2..].join(" "));
    if !relay_board::focus::ESTADOS_RESULTADO.contains(&estado.as_str()) {
        return crate::salida::uso(USO_RESULTADO);
    }
    let Some(evidencia) = evidencia else {
        return crate::salida::uso(USO_RESULTADO);
    };
    if relay_board::focus::evidencia_vacia(&evidencia) {
        eprintln!("error: {id}: sin evidencia: '{estado}' requires --evidencia \"<texto>\"");
        return 2;
    }
    let Some(texto) = leer(&ruta) else {
        return crate::salida::falla("error", &format!("no se pudo leer {}", ruta.display()));
    };
    match relay_board::focus::marcar_resultado(&texto, &id, &estado, &evidencia) {
        Ok(nuevo) => {
            let lineas: Vec<String> = nuevo.split('\n').map(str::to_string).collect();
            if let Err(e) = relay_board::escribir::escribir_atomico(&ruta, &texto, &lineas) {
                return crate::salida::falla(
                    "error",
                    &format!("no se pudo escribir {}: {e}", ruta.display()),
                );
            }
            println!("{id}: {estado} ({})", evidencia.trim());
            0
        }
        Err(motivo) => crate::salida::falla("error", &motivo),
    }
}
