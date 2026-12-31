//! `focus_escrituras`: the `relay focus claim|archivar|agregar` writes.

use std::path::{Path, PathBuf};

use super::focus::{
    aviso_lineas, dir_foco, epica_de, epica_nombrada, epicas, gestion_del_foco, leer,
};

pub(crate) fn cmd_claim(args: &[String]) -> i32 {
    if crate::args::flag_present(args, "--by") {
        return crate::salida::uso(
            "uso: relay focus claim PREFIX [--repo REPO] [--files GLOB] (--by was removed: the writer is the session)",
        );
    }
    let prefijo = crate::args::posicional(args, &["--by", "--repo", "--files"]);
    let repo = crate::args::tomar(args, "--repo").unwrap_or_else(|| {
        if crate::args::flag_present(args, "--repo") {
            String::new()
        } else {
            ".".to_string()
        }
    });
    let Some(p) = prefijo else {
        return crate::salida::uso("uso: relay focus claim PREFIX [--repo REPO] [--files GLOB]");
    };
    let foco = dir_foco(Path::new(&repo));
    if let Some(aviso) = aviso_lineas(&foco) {
        eprintln!("{aviso}");
    }
    // Collect existing numbers from the project and epic focus texts.
    let mut textos: Vec<String> = Vec::new();
    for ruta in [foco.join("PROJECT.md")]
        .into_iter()
        .chain(epicas(&gestion_del_foco(&foco)))
    {
        if let Some(t) = leer(&ruta) {
            textos.push(t);
        }
    }
    let refs: Vec<&str> = textos.iter().map(String::as_str).collect();
    let numeros = relay_board::foco_mantener::numeros_de(&refs, &p);
    let siguiente = relay_board::foco_mantener::siguiente_numero(&numeros);
    println!("{p}-{siguiente}");
    0
}

pub(crate) fn cmd_archivar(args: &[String]) -> i32 {
    let seco = args.iter().any(|a| a == "--dry-run");
    let revisado = args.iter().any(|a| a == "--revisado");
    let epica_arg = crate::args::tomar(args, "--epic");
    let Some(p) = crate::args::posicional(args, &["--epic"]) else {
        return crate::salida::uso(
            "uso: relay focus archivar PATH [--epic EPIC] [--dry-run] [--revisado]",
        );
    };
    let root = PathBuf::from(&p);
    let foco = if root.join("PROJECT.md").is_file() {
        root.clone()
    } else {
        dir_foco(&root)
    };
    if let Some(aviso) = aviso_lineas(&foco) {
        eprintln!("{aviso}");
    }
    let mut cambios = Vec::new();
    // Every focus file: move executed/superseded rows under ## Archived.
    let mut archivos = vec![foco.join("PROJECT.md")];
    match epica_arg {
        Some(nombre) => archivos.push(epica_nombrada(&gestion_del_foco(&foco), &nombre)),
        None => match epica_de(&root) {
            Some(epica) => archivos.push(epica),
            None => archivos.extend(epicas(&gestion_del_foco(&foco))),
        },
    }
    let proyecto_ruta = foco.join("PROJECT.md");
    for ruta in archivos {
        let Some(texto) = leer(&ruta) else { continue };
        let (mut nuevo, movidas) = relay_board::foco_mantener::archivar_texto(&texto, "");
        // `--revisado` stamps PROJECT.md in the same single write as the
        // row moves, even when nothing moved; `--dry-run` writes neither.
        let marca = revisado && ruta == proyecto_ruta;
        if marca {
            let hoy = crate::status::sellos().1;
            nuevo = relay_board::foco_mantener::marcar_revisado(&nuevo, &hoy);
        }
        if nuevo == texto {
            continue;
        }
        if !seco {
            let lineas: Vec<String> = nuevo.split('\n').map(str::to_string).collect();
            if let Err(e) = relay_board::escribir::escribir_atomico(&ruta, &texto, &lineas) {
                return crate::salida::falla(
                    "error",
                    &format!("no se pudo escribir {}: {e}", ruta.display()),
                );
            }
        }
        let rel = ruta
            .strip_prefix(&foco)
            .map(|q| q.display().to_string())
            .unwrap_or_else(|_| ruta.display().to_string());
        if movidas > 0 {
            cambios.push(format!("{rel}: {movidas} directivas a ## Archived"));
        }
        if marca {
            let hecho = if seco {
                "sin escribir (--dry-run)"
            } else {
                "escrita"
            };
            cambios.push(format!("{rel}: marca Reviewed {hecho}"));
        }
    }
    for c in cambios {
        println!("{c}");
    }
    0
}

const USO_AGREGAR: &str = "uso: relay focus agregar <gestion> (--proyecto | --epic <epica>) \
--palabras \"<texto>\" [--tipo constraint|nuance|decision] [--alcance \"<texto>\"] \
[--reemplaza \"D-1, D-2\"] [--cuando ticket]";

struct AgregarArgs {
    gestion: String,
    proyecto: bool,
    epica: Option<String>,
    palabras: String,
    clase: String,
    alcance: Option<String>,
    reemplaza: Vec<String>,
    cuando_ticket: bool,
}

/// Parse `focus agregar` args; `Err` carries the `uso` exit code (2), the
/// same shape every other subcommand's usage errors take.
fn parsear_agregar(args: &[String]) -> Result<AgregarArgs, i32> {
    let mut gestion: Option<String> = None;
    let mut proyecto = false;
    let mut epica: Option<String> = None;
    let mut palabras: Option<String> = None;
    let mut clase: Option<String> = None;
    let mut alcance: Option<String> = None;
    let mut reemplaza = String::new();
    let mut cuando: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].clone();
        if a == "--proyecto" {
            proyecto = true;
            i += 1;
            continue;
        }
        if [
            "--epic",
            "--palabras",
            "--tipo",
            "--alcance",
            "--reemplaza",
            "--cuando",
        ]
        .contains(&a.as_str())
            && args.get(i + 1).is_none()
        {
            return Err(crate::salida::uso(&format!(
                "falta el valor de {a}\n{USO_AGREGAR}"
            )));
        }
        let con_valor = [
            "--epic",
            "--palabras",
            "--tipo",
            "--alcance",
            "--reemplaza",
            "--cuando",
        ]
        .iter()
        .find_map(|flag| {
            if a == *flag {
                args.get(i + 1).cloned().map(|v| (*flag, v))
            } else {
                a.strip_prefix(&format!("{flag}="))
                    .map(|v| (*flag, v.to_string()))
            }
        });
        if let Some((flag, valor)) = con_valor {
            match flag {
                "--epic" => epica = Some(valor),
                "--palabras" => palabras = Some(valor),
                "--tipo" => clase = Some(valor),
                "--alcance" => alcance = Some(valor),
                "--reemplaza" => reemplaza = valor,
                _ => cuando = Some(valor),
            }
            i += if a == flag { 2 } else { 1 };
            continue;
        }
        if a.starts_with('-') {
            return Err(crate::salida::uso(&format!(
                "opción desconocida: {a}\n{USO_AGREGAR}"
            )));
        }
        if gestion.is_none() {
            gestion = Some(a);
            i += 1;
            continue;
        }
        return Err(crate::salida::uso(USO_AGREGAR));
    }
    let Some(gestion) = gestion else {
        return Err(crate::salida::uso(USO_AGREGAR));
    };
    if epica.as_deref() == Some("") {
        return Err(crate::salida::uso(USO_AGREGAR));
    }
    match (proyecto, epica.is_some()) {
        (true, true) => {
            return Err(crate::salida::uso(&format!(
                "un solo destino: --proyecto o --epic, no los dos\n{USO_AGREGAR}"
            )));
        }
        (false, false) => {
            return Err(crate::salida::uso(&format!(
                "falta el destino: lo normal es la épica (--epic <epica>); \
                 el proyecto (--proyecto) solo cuando lo dice el dueño\n{USO_AGREGAR}"
            )));
        }
        _ => {}
    }
    let clase = clase.unwrap_or_else(|| "nuance".to_string());
    match clase.as_str() {
        "constraint" | "nuance" | "decision" => {}
        "objective" => {
            return Err(crate::salida::uso(&format!(
                "--tipo objective no vale en agregar: el objetivo solo lo cambia el dueño\n{USO_AGREGAR}"
            )));
        }
        otro => {
            return Err(crate::salida::uso(&format!(
                "--tipo {otro:?} no vale: expected constraint, nuance or decision\n{USO_AGREGAR}"
            )));
        }
    }
    let cuando_ticket = match cuando.as_deref() {
        None => false,
        Some(v) if v.eq_ignore_ascii_case("ticket") => true,
        Some(v) => {
            return Err(crate::salida::uso(&format!(
                "--cuando {v:?} no vale: expected ticket\n{USO_AGREGAR}"
            )));
        }
    };
    let Some(palabras) = palabras else {
        return Err(crate::salida::uso(USO_AGREGAR));
    };
    Ok(AgregarArgs {
        gestion,
        proyecto,
        epica,
        palabras,
        clase,
        alcance: alcance.filter(|a| !a.trim().is_empty()),
        reemplaza: reemplaza
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        cuando_ticket,
    })
}

fn misma_ruta(a: &Path, b: &Path) -> bool {
    match (relay_core::fs::canonical(a), relay_core::fs::canonical(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// The focus file (project or another epic) holding a row whose first
/// cell is `id`, for the `--reemplaza` error to name it.
fn buscar_id_en_otros(id: &str, gestion: &Path, foco: &Path, fuera: &Path) -> Option<PathBuf> {
    for ruta in [foco.join("PROJECT.md")].into_iter().chain(epicas(gestion)) {
        if misma_ruta(&ruta, fuera) {
            continue;
        }
        let Some(texto) = leer(&ruta) else { continue };
        if texto.lines().any(|linea| {
            relay_board::ancla_check::celdas(linea)
                .first()
                .is_some_and(|c| c.trim() == id)
        }) {
            return Some(ruta);
        }
    }
    None
}

fn agregar_bajo_lock(
    ruta: &Path,
    nivel: &str,
    gestion: &Path,
    foco: &Path,
    args: &AgregarArgs,
) -> i32 {
    let Some(texto) = leer(ruta) else {
        return crate::salida::falla("error", &format!("no existe {}", ruta.display()));
    };
    // The destination itself always counts toward the maximum, even when
    // its directory is not an `epic-*` the scan below would visit.
    let mut textos: Vec<String> = vec![texto.clone()];
    for r in [foco.join("PROJECT.md")].into_iter().chain(epicas(gestion)) {
        if misma_ruta(&r, ruta) {
            continue;
        }
        if let Some(t) = leer(&r) {
            textos.push(t);
        }
    }
    let refs: Vec<&str> = textos.iter().map(String::as_str).collect();
    let numero = relay_board::foco_mantener::siguiente_numero(
        &relay_board::foco_mantener::numeros_de(&refs, "D"),
    );
    let hoy = crate::status::sellos().1;
    let pedidos: Vec<&str> = args.reemplaza.iter().map(String::as_str).collect();
    let nueva = relay_board::foco_mantener::NuevaRegla {
        numero,
        clase: &args.clase,
        palabras: &args.palabras,
        fecha: &hoy,
        alcance: args.alcance.as_deref(),
        reemplaza: &pedidos,
        cuando_ticket: args.cuando_ticket,
        nivel,
    };
    match relay_board::foco_mantener::agregar_texto(&texto, &nueva) {
        Err(motivo) => {
            if motivo.contains("no está en este archivo") {
                for pedido in &args.reemplaza {
                    // The motivo names the missing id before the colon;
                    // compare it whole (`D-1` must not match `D-10`).
                    if motivo
                        .split(':')
                        .next()
                        .is_some_and(|c| c.trim() == pedido.as_str())
                    {
                        if let Some(otra) = buscar_id_en_otros(pedido, gestion, foco, ruta) {
                            return crate::salida::falla(
                                "error",
                                &format!(
                                    "{pedido} está en {}, no en {}; \
                                     --reemplaza solo acepta reglas de este archivo",
                                    otra.display(),
                                    ruta.display()
                                ),
                            );
                        }
                    }
                }
            }
            crate::salida::falla("error", &motivo)
        }
        Ok(agregada) => {
            let lineas: Vec<String> = agregada.texto.split('\n').map(str::to_string).collect();
            match relay_board::escribir::escribir_atomico(ruta, &texto, &lineas) {
                Ok(()) => {
                    println!("{}: {}", agregada.id, ruta.display());
                    if !agregada.archivados.is_empty() {
                        println!("archivadas: {}", agregada.archivados.join(", "));
                    }
                    0
                }
                Err(relay_board::escribir::EscribirError::Cambio(_)) => crate::salida::falla(
                    "error",
                    &format!(
                        "{} cambió mientras se escribía; repite el comando",
                        ruta.display()
                    ),
                ),
                Err(relay_board::escribir::EscribirError::Error(_)) => crate::salida::falla(
                    "error",
                    &format!("no se pudo escribir {}", ruta.display()),
                ),
            }
        }
    }
}

pub(crate) fn cmd_agregar(args: &[String]) -> i32 {
    let args = match parsear_agregar(args) {
        Ok(a) => a,
        Err(codigo) => return codigo,
    };
    let gestion_arg = PathBuf::from(&args.gestion);
    let foco = dir_foco(&gestion_arg);
    if let Some(aviso) = aviso_lineas(&foco) {
        eprintln!("{aviso}");
    }
    let gestion = gestion_del_foco(&foco);
    let (ruta, nivel) = if args.proyecto {
        (foco.join("PROJECT.md"), "project")
    } else {
        (
            epica_nombrada(&gestion, args.epica.as_deref().unwrap_or("")),
            "epic",
        )
    };
    if !ruta.is_file() {
        return crate::salida::falla("error", &format!("no existe {}", ruta.display()));
    }
    // The global number is computed and written under the same lock for
    // both destinations, so two additions never hand out the same number:
    // a dedicated lock file in the gestion root, distinct from the
    // directory lock `escribir_atomico` takes on the file's own directory,
    // so holding it never blocks the atomic write itself (not even when
    // the file lives in the gestion root, as in a bare focus dir).
    let candado = match relay_core::fs::lock_path(&gestion.join(".relay-focus-agregar.lock")) {
        Ok(c) => c,
        Err(_) => {
            return crate::salida::falla(
                "error",
                &format!("no se pudo bloquear {}", gestion.display()),
            );
        }
    };
    let codigo = agregar_bajo_lock(&ruta, nivel, &gestion, &foco, &args);
    let _ = relay_core::fs::release(&candado);
    codigo
}
