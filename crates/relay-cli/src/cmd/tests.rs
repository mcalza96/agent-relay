//! `relay tests resumen` (TESTS-EN-EL-HOOK): the line the shared dev hook
//! appends after a test run.
//!
//! The hook rewrites the command so the complete output lands in a file of
//! the worktree; this subcommand reads that file afterwards and prints:
//!
//! 1. the failure summary, with each panic message whole;
//! 2. what the gate's selection would run for the worktree diff against its
//!    base that this run did not cover (or `cubriste lo que el gate va a
//!    correr`), reusing [`relay_gate::seleccion`] and never a second one;
//! 3. for each red, whether it also fails on main (the gate book row of its
//!    tree) or is a known flaky (`fallos_conocidos`).
//!
//! Anything it cannot compute prints one line to the dev and is recorded in
//! the hook log (`--registro`, `--sesion`), like any hook notice. It always
//! exits 0: the test runner's exit code belongs to the wrapper.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relay_gate::atribucion::clave;
use relay_gate::seleccion::{alcance_de_trabajo, Alcance};
use relay_git::arbol::{Git, GitCli};

use crate::args::tomar_o_igual as valor;

const USO: &str = "usage: relay tests resumen --log FILE --codigo N --worktree DIR \
--comando CMD [--registro FILE --sesion SID]";

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("resumen") => resumen(&args[1..]),
        _ => 0,
    }
}

fn resumen(args: &[String]) -> i32 {
    let Some(log) = valor(args, "--log").filter(|l| !l.trim().is_empty()) else {
        eprintln!("{USO}");
        return 2;
    };
    let worktree = valor(args, "--worktree")
        .filter(|w| !w.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let comando = valor(args, "--comando").unwrap_or_default();
    let codigo = valor(args, "--codigo").and_then(|c| c.trim().parse::<i32>().ok());
    let registro = valor(args, "--registro")
        .filter(|r| !r.trim().is_empty())
        .map(PathBuf::from);
    let sesion = valor(args, "--sesion").unwrap_or_else(|| "unknown".to_string());
    let mut avisos: Vec<String> = Vec::new();
    let texto = match std::fs::read_to_string(&log) {
        Ok(texto) => texto,
        Err(e) => {
            avisos.push(format!("no pude leer la salida completa {log}: {e}"));
            anunciar_avisos(&avisos, registro.as_deref(), &sesion, &comando);
            return 0;
        }
    };
    let fallos = nombres_de_fallos(&texto);
    let panicos = panicos(&texto);
    let anotaciones = contexto_de_rojo(&worktree, &fallos, &mut avisos);
    imprimir_fallas(&fallos, &panicos, &anotaciones, &log, codigo);
    if let Some(linea) = linea_afectados(&worktree, &comando, &mut avisos) {
        println!("[tests] {linea}");
    }
    anunciar_avisos(&avisos, registro.as_deref(), &sesion, &comando);
    0
}

fn imprimir_fallas(
    fallos: &[String],
    panicos: &[String],
    anotaciones: &BTreeMap<String, Vec<&'static str>>,
    log: &str,
    codigo: Option<i32>,
) {
    let rojo = !fallos.is_empty() || !panicos.is_empty() || codigo.is_some_and(|c| c != 0);
    if !rojo {
        return;
    }
    if fallos.is_empty() && panicos.is_empty() {
        println!(
            "[tests] la corrida salió {} y el registro no nombra fallas · salida completa: {log}",
            codigo.unwrap_or_default()
        );
        return;
    }
    println!(
        "[tests] fallas ({}) · salida completa: {log}",
        fallos.len().max(panicos.len())
    );
    for fallo in fallos {
        let notas = anotaciones
            .get(fallo)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let sufijo = if notas.is_empty() {
            String::new()
        } else {
            format!(" ({})", notas.join(", "))
        };
        println!("  - {fallo}{sufijo}");
    }
    for panico in panicos {
        for linea in panico.lines() {
            println!("    {linea}");
        }
    }
}

/// Test names the log records as failed, deduplicated in order.
fn nombres_de_fallos(texto: &str) -> Vec<String> {
    let mut salida: Vec<String> = Vec::new();
    let mut push = |nombre: &str| {
        let nombre = nombre.trim();
        if !nombre.is_empty() && !salida.iter().any(|n| n == nombre) {
            salida.push(nombre.to_string());
        }
    };
    for linea in texto.lines() {
        let l = linea.trim_end();
        if let Some(resto) = l.strip_prefix("test ") {
            if let Some(nombre) = resto.strip_suffix(" ... FAILED") {
                push(nombre);
            }
        }
        if let Some(resto) = l.trim_start().strip_prefix("FAIL ") {
            if let Some((_, nombre)) = resto.split_once(']') {
                push(nombre);
            }
        }
        if let Some(resto) = l.strip_prefix("FAILED ") {
            push(resto.split(" - ").next().unwrap_or(resto));
        }
        if let Some(resto) = l.trim_start().strip_prefix("--- FAIL: ") {
            push(resto.split_whitespace().next().unwrap_or(resto));
        }
    }
    salida
}

/// Panic blocks, whole: a Rust `panicked at` line with its message, or a
/// Python traceback through its final exception line. Deduplicated.
fn panicos(texto: &str) -> Vec<String> {
    let mut salida: Vec<String> = Vec::new();
    let lineas: Vec<&str> = texto.lines().collect();
    let mut i = 0;
    while i < lineas.len() {
        let l = lineas[i];
        let rust = l.contains("panicked at");
        let python = l
            .trim_start()
            .starts_with("Traceback (most recent call last)");
        if !rust && !python {
            i += 1;
            continue;
        }
        let mut bloque = vec![l.trim_end().to_string()];
        i += 1;
        while i < lineas.len() {
            let s = lineas[i];
            let fin = if rust {
                s.trim().is_empty()
                    || s.starts_with("note:")
                    || s.starts_with("failures:")
                    || s.starts_with("test result:")
                    || s.starts_with("error")
            } else {
                // A traceback ends at its first non-indented, non-empty line
                // after the frames (the exception itself).
                !s.trim().is_empty()
                    && !s.starts_with(' ')
                    && !s.starts_with('\t')
                    && bloque.len() > 1
            };
            if fin {
                if python && !s.trim().is_empty() {
                    bloque.push(s.trim_end().to_string());
                    i += 1;
                }
                break;
            }
            bloque.push(s.trim_end().to_string());
            i += 1;
        }
        let bloque = bloque.join("\n");
        if !salida.iter().any(|b| b == &bloque) {
            salida.push(bloque);
        }
        if salida.len() >= 10 {
            break;
        }
    }
    salida
}

/// For each failure, the context that saves a wasted rerun: also red on main,
/// or a known flaky. Unreadable sources become a notice, never silence.
fn contexto_de_rojo(
    worktree: &Path,
    fallos: &[String],
    avisos: &mut Vec<String>,
) -> BTreeMap<String, Vec<&'static str>> {
    let mut anotaciones: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
    if fallos.is_empty() {
        return anotaciones;
    }
    let config = relay_config::proyecto::leer(worktree).ok();
    let conocidos = config
        .as_ref()
        .and_then(|c| c.fallos_conocidos.as_ref())
        .and_then(|f| std::fs::read_to_string(worktree.join(f)).ok())
        .map(|t| {
            t.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(clave)
                .collect::<std::collections::BTreeSet<_>>()
        })
        .unwrap_or_default();
    let git = GitCli;
    let gestion = gestion_del_worktree(worktree);
    let main = ["origin/main", "main"].into_iter().find(|r| {
        git.correr(worktree, &["rev-parse", "--verify", "--quiet", r])
            .is_ok()
    });
    let en_main = match main {
        None => {
            avisos.push("no pude comparar con main: no hay origin/main ni main".to_string());
            None
        }
        Some(r) => match git.correr(worktree, &["rev-parse", &format!("{r}^{{tree}}")]) {
            Ok(arbol) => match relay_gate::heredado::fallos_del_libro(&gestion, arbol.trim()) {
                Some(fallos) => Some(fallos),
                None => {
                    avisos.push(
                        "no pude comparar con main: el libro no tiene fila del gate para su árbol"
                            .to_string(),
                    );
                    None
                }
            },
            Err(e) => {
                avisos.push(format!("no pude comparar con main: {e}"));
                None
            }
        },
    };
    for fallo in fallos {
        let id = clave(fallo);
        let mut notas = Vec::new();
        if en_main.as_ref().is_some_and(|s| s.contains(&id)) {
            notas.push("también falla en main");
        }
        if conocidos.contains(&id) {
            notas.push("flaky conocido");
        }
        if !notas.is_empty() {
            anotaciones.insert(fallo.clone(), notas);
        }
    }
    anotaciones
}

/// The worktree's management root: the launch marker's `gestion`, else the
/// declared one.
fn gestion_del_worktree(worktree: &Path) -> PathBuf {
    relay_request::worktree_marca::metadata(worktree)
        .ok()
        .flatten()
        .and_then(|m| m.get("gestion").and_then(|g| g.as_str()).map(PathBuf::from))
        .unwrap_or_else(|| relay_config::gestion_declarada(worktree))
}

/// One line about the gate's selection for the worktree diff against its base
/// that this run did not cover. `None` when it cannot be measured: the motive
/// is already in `avisos`.
fn linea_afectados(worktree: &Path, comando: &str, avisos: &mut Vec<String>) -> Option<String> {
    let config = match relay_config::proyecto::leer(worktree) {
        Ok(c) => c,
        Err(e) => {
            avisos.push(format!(
                "no pude calcular los tests afectados: proyecto.toml: {e}"
            ));
            return None;
        }
    };
    let Some(sel) = config.seleccion.as_ref() else {
        avisos.push(
            "no pude calcular los tests afectados: el proyecto no declara [seleccion]".to_string(),
        );
        return None;
    };
    let git = GitCli;
    let head = match git.correr(worktree, &["rev-parse", "HEAD"]) {
        Ok(h) => h.trim().to_string(),
        Err(e) => {
            avisos.push(format!("no pude calcular los tests afectados: {e}"));
            return None;
        }
    };
    let base = ["origin/main", "main"]
        .into_iter()
        .find_map(|r| relay_git::base_de_trabajo(&git, worktree, r, &head));
    let Some(base) = base else {
        avisos.push("no pude calcular los tests afectados: sin base común con main".to_string());
        return None;
    };
    let normal = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let corrida = normal(comando);
    let cubre = |unidad: &str| {
        let cmd = normal(&sel.por_unidad.replace("{unidad}", unidad));
        !cmd.is_empty() && corrida.contains(&cmd)
    };
    match alcance_de_trabajo(sel, &git, worktree, &base) {
        Alcance::Todas => {
            let todas = normal(&sel.todas);
            if !todas.is_empty() && corrida.contains(&todas) {
                Some("cubriste lo que el gate va a correr".to_string())
            } else {
                Some("el gate correría la suite completa; esta corrida no la cubrió".to_string())
            }
        }
        Alcance::Unidades(unidades) => {
            if !sel.por_unidad.contains("{unidad}") {
                avisos.push(
                    "no pude calcular los tests afectados: [seleccion] por_unidad no nombra {unidad}"
                        .to_string(),
                );
                return None;
            }
            let faltan: Vec<String> = unidades
                .iter()
                .filter(|u| !cubre(u))
                .map(|u| sel.por_unidad.replace("{unidad}", u))
                .collect();
            if faltan.is_empty() {
                Some("cubriste lo que el gate va a correr".to_string())
            } else {
                Some(format!(
                    "el gate correría además: {}  (esta corrida no lo cubrió)",
                    faltan.join(" ")
                ))
            }
        }
    }
}

/// One line per notice to the dev, and the same motive in the hook log.
fn anunciar_avisos(avisos: &[String], registro: Option<&Path>, sesion: &str, comando: &str) {
    for aviso in avisos {
        println!("[tests] {aviso}");
        if let Some(ruta) = registro {
            registrar(ruta, sesion, comando, aviso);
        }
    }
}

/// Appends `fecha sesion "cmd" tests-contexto motivo`, the same line shape
/// `logBloqueo` writes in the adapters.
fn registrar(ruta: &Path, sesion: &str, comando: &str, motivo: &str) {
    use std::io::Write;
    let fecha = relay_core::fmt_cuando(relay_core::entorno::epoch_now() as i64);
    let cmd: String = comando
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect::<String>()
        .replace('"', "'");
    let linea = format!("{fecha} {sesion} \"{cmd}\" tests-contexto {motivo}\n");
    if let Some(dir) = ruta.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut archivo) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ruta)
    {
        let _ = archivo.write_all(linea.as_bytes());
    }
}
