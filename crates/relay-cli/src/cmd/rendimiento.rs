//! `relay rendimiento <gestion> [--dias N] [--json]`: foto de solo lectura
//! del consumo y los tiempos del flujo (RENDIMIENTO-CMD).
//!
//! Cinco secciones, cada una con la fuente que el flujo ya registra:
//!
//! 1. pasos por pedido (`inbox/.relay/eventos.db`, primer evento de cada tipo);
//! 2. cola del gate (`.sesiones/gate-cola.jsonl`, última fila por id);
//! 3. subcomandos (`~/.agent-relay/tiempos.jsonl`, dos primeros tokens de `cmd`);
//! 4. procesos (foto `ps`: RSS y %CPU agrupados por tipo);
//! 5. disco (rutas administradas + espacio libre).
//!
//! No escribe nada: `eventos.db` se abre `mode=ro` con `query_only`, y el
//! resto son lecturas de archivos, de la tabla de procesos y del volumen.
//! La ventana es `--dias N` (pasos 3 por defecto; gate y subcomandos 1) y el
//! reloj es el del sistema, solo al leer.

#![forbid(unsafe_code)]

use crate::args;
use relay_config::proyecto;
use relay_core::entorno::{agent_relay_dir, casa, epoch_now};
use relay_engine::firmante;
use relay_gate::cola::Entrada;
use relay_git::{Git, GitCli};
use relay_observe::metricas::fecha::Ts;
use relay_observe::metricas::presupuesto::percentil;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const USO: &str = "uso: relay rendimiento <gestion> [--dias N] [--json]\n\
     \x20 --dias N  ventana en días (pasos 3 por defecto; gate y subcomandos 1)\n\
     \x20 --json    el mismo informe como objeto, para la fila de seguimiento";

/// Tipos de evento que marcan los pasos, en el orden del flujo.
const TIPOS: [&str; 7] = [
    "Lanzado",
    "Arrancado",
    "Entregado",
    "PrAbierta",
    "Firmada",
    "EncoladaMerge",
    "Cerrado",
];

/// Los pasos del flujo: (id, nombre, desde, hasta). El total va aparte.
const PASOS: [(&str, &str, &str, &str); 6] = [
    ("P1", "Lanzar", "Lanzado", "Arrancado"),
    ("P2", "Implementar", "Arrancado", "Entregado"),
    ("P3", "Abrir PR", "Entregado", "PrAbierta"),
    ("P4", "Firmar", "PrAbierta", "Firmada"),
    ("P5", "Encolar", "Firmada", "EncoladaMerge"),
    ("P6", "Merge", "EncoladaMerge", "Cerrado"),
];

/// Tipos de proceso con nombre fijo; un harness conserva el nombre del adapter.
const MOTOR: &str = "motor";
const RELAY: &str = "relay (otros)";
const CARGO: &str = "cargo";
const RUSTC: &str = "rustc";
const NEXTEST: &str = "nextest";
const SCCACHE: &str = "sccache";

/// Una llamada de subcomando cuya mediana dura al menos esto es de larga
/// vida: un vigía o watcher vive mientras vive lo que acompaña, así que su
/// total es tiempo de pared de un proceso que sigue corriendo, no costo del
/// flujo. Se decide por la mediana (robusta a una llamada colgada) de las
/// duraciones ya registradas, no por una lista de nombres.
const LARGA_VIDA_MEDIANA_MIN: i64 = 10;

/// Un paso del flujo con sus duraciones ya resumidas.
#[derive(Debug, Clone)]
struct FilaPaso {
    paso: &'static str,
    nombre: &'static str,
    de: &'static str,
    a: &'static str,
    n: usize,
    mediana_s: Option<f64>,
    p90_s: Option<f64>,
}

/// Cola del gate por tipo, con la última fila de cada id.
#[derive(Debug, Clone)]
struct FilaGate {
    tipo: String,
    n: usize,
    abiertas: usize,
    no_ok: usize,
    espera_mediana_s: Option<f64>,
    espera_p90_s: Option<f64>,
    corrida_mediana_s: Option<f64>,
    corrida_p90_s: Option<f64>,
    corrida_max_s: Option<f64>,
}

/// Un subcomando (dos primeros tokens de `cmd`) con sus tiempos.
#[derive(Debug, Clone)]
struct FilaCmd {
    cmd: String,
    llamadas: usize,
    total_ms: i64,
    mediana_ms: Option<f64>,
    max_ms: Option<i64>,
}

/// Un tipo de proceso con la suma de la foto.
#[derive(Debug, Clone)]
struct FilaProceso {
    tipo: String,
    n: usize,
    rss_mb: f64,
    cpu_pct: f64,
}

/// Una ruta administrada por el flujo y su tamaño.
#[derive(Debug, Clone)]
struct FilaDisco {
    nombre: String,
    ruta: Option<PathBuf>,
    bytes: Option<u64>,
}

/// El informe completo: cada sección ya calculada.
#[derive(Debug, Clone)]
struct Informe {
    ahora: String,
    dias_pasos: i64,
    dias_gate: i64,
    dias_sub: i64,
    pasos: Vec<FilaPaso>,
    gate: Vec<FilaGate>,
    subcomandos: Vec<FilaCmd>,
    subcomandos_largos: Vec<FilaCmd>,
    procesos: Option<Vec<FilaProceso>>,
    disco: Vec<FilaDisco>,
    libre_gb: f64,
}

/// Mediana con el criterio de siempre: el valor central, o el promedio de
/// los dos centrales cuando n es par.
fn mediana(valores: &[f64]) -> Option<f64> {
    if valores.is_empty() {
        return None;
    }
    let mut v = valores.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    })
}

/// p90 por rango más cercano sobre enteros ya acumulables (segundos o ms);
/// la regla vive en `presupuesto::percentil`, compartida con las métricas.
fn p90(valores: &[i64]) -> Option<f64> {
    if valores.is_empty() {
        return None;
    }
    let mut v = valores.to_vec();
    v.sort_unstable();
    percentil(&v, 0.9).map(|x| x as f64)
}

fn mediana_i(valores: &[i64]) -> Option<f64> {
    let f: Vec<f64> = valores.iter().map(|x| *x as f64).collect();
    mediana(&f)
}

// ── 1. Pasos ─────────────────────────────────────────────────────────────

/// La base de eventos en solo lectura (`mode=ro` + `query_only`: no crea,
/// no migra y no escribe ni con el WAL ajeno).
fn abrir_eventos(inbox: &Path) -> Option<Connection> {
    let ruta = relay_log::ruta_db(inbox);
    if !ruta.is_file() {
        return None;
    }
    let base = Connection::open_with_flags(&ruta, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    base.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=5000;")
        .ok()?;
    Some(base)
}

/// Primer evento de cada tipo por pedido, como epoch: el mínimo por
/// (pedido, tipo), no la primera fila del archivo (el orden textual de `ts`
/// no es el del tiempo entre husos).
fn primeros_eventos(inbox: &Path) -> Option<BTreeMap<String, BTreeMap<String, i64>>> {
    let base = abrir_eventos(inbox)?;
    let marcas = vec!["?"; TIPOS.len()].join(",");
    let sql = format!("SELECT pedido, tipo, ts FROM eventos WHERE tipo IN ({marcas})");
    let mut consulta = base.prepare(&sql).ok()?;
    let filas = consulta
        .query_map(rusqlite::params_from_iter(TIPOS.iter()), |fila| {
            Ok((
                fila.get::<_, String>(0)?,
                fila.get::<_, String>(1)?,
                fila.get::<_, String>(2)?,
            ))
        })
        .ok()?;
    let mut por_pedido: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for (pedido, tipo, ts) in filas.flatten() {
        let Some(t) = Ts::parse(&ts) else {
            continue;
        };
        let e = por_pedido
            .entry(pedido)
            .or_default()
            .entry(tipo)
            .or_insert(t.utc);
        *e = (*e).min(t.utc);
    }
    Some(por_pedido)
}

/// Un paso: duraciones de los pares consecutivos cuyo inicio cae en la
/// ventana, descartando los pares con fin anterior al inicio.
fn resumir_paso(
    paso: &'static str,
    nombre: &'static str,
    de: &'static str,
    a: &'static str,
    por_pedido: &BTreeMap<String, BTreeMap<String, i64>>,
    desde: i64,
    hasta: i64,
) -> FilaPaso {
    let mut dur: Vec<i64> = Vec::new();
    for tipos in por_pedido.values() {
        let (Some(&ini), Some(&fin)) = (tipos.get(de), tipos.get(a)) else {
            continue;
        };
        if fin < ini || ini < desde || ini > hasta {
            continue;
        }
        dur.push(fin - ini);
    }
    FilaPaso {
        paso,
        nombre,
        de,
        a,
        n: dur.len(),
        mediana_s: mediana_i(&dur),
        p90_s: p90(&dur),
    }
}

fn pasos(inbox: &Path, desde: i64, hasta: i64) -> Vec<FilaPaso> {
    let Some(por_pedido) = primeros_eventos(inbox) else {
        return Vec::new();
    };
    let mut filas: Vec<FilaPaso> = PASOS
        .iter()
        .map(|(id, nombre, de, a)| resumir_paso(id, nombre, de, a, &por_pedido, desde, hasta))
        .collect();
    filas.push(resumir_paso(
        "Total",
        "flujo",
        "Lanzado",
        "Cerrado",
        &por_pedido,
        desde,
        hasta,
    ));
    filas
}

// ── 2. Gate ─────────────────────────────────────────────────────────────

fn f64_de(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

/// Lo que se acumula por tipo de fila del gate.
#[derive(Debug, Default)]
struct AcumGate {
    espera_ms: Vec<i64>,
    corrida_ms: Vec<i64>,
    /// Filas con veredicto (terminadas).
    n: usize,
    /// Filas sin veredicto (encoladas o corriendo).
    abiertas: usize,
    /// Terminadas cuyo veredicto no es `ok`.
    no_ok: usize,
}

fn gate(gestion: &Path, desde: f64, hasta: f64) -> Vec<FilaGate> {
    let Ok(filas) = relay_gate::cola_io::leer(gestion) else {
        return Vec::new();
    };
    // Última fila por id: el archivo se reescribe en orden, así que la
    // posterior gana.
    let mut ultimas: BTreeMap<String, Entrada> = BTreeMap::new();
    for fila in filas {
        ultimas.insert(fila.id.clone(), fila);
    }
    let mut por_tipo: BTreeMap<String, AcumGate> = BTreeMap::new();
    for fila in ultimas.values() {
        if fila.encolado_ts < desde || fila.encolado_ts > hasta {
            continue;
        }
        let tipo = if fila.tipo.is_empty() {
            "otro".to_string()
        } else {
            fila.tipo.clone()
        };
        let e = por_tipo.entry(tipo).or_default();
        let Some(veredicto) = fila.veredicto.as_ref() else {
            e.abiertas += 1;
            continue;
        };
        e.n += 1;
        if veredicto.estado != "ok" {
            e.no_ok += 1;
        }
        let Some(inicio) = f64_de(fila.resto.get("inicio_ts")) else {
            continue;
        };
        let espera = inicio - fila.encolado_ts;
        if espera >= 0.0 {
            e.espera_ms.push((espera * 1000.0).round() as i64);
        }
        let corrida = veredicto.ts - inicio;
        if corrida >= 0.0 {
            e.corrida_ms.push((corrida * 1000.0).round() as i64);
        }
    }
    por_tipo
        .into_iter()
        .map(|(tipo, e)| FilaGate {
            tipo,
            n: e.n,
            abiertas: e.abiertas,
            no_ok: e.no_ok,
            espera_mediana_s: mediana_i(&e.espera_ms).map(|ms| ms / 1000.0),
            espera_p90_s: p90(&e.espera_ms).map(|ms| ms / 1000.0),
            corrida_mediana_s: mediana_i(&e.corrida_ms).map(|ms| ms / 1000.0),
            corrida_p90_s: p90(&e.corrida_ms).map(|ms| ms / 1000.0),
            corrida_max_s: e.corrida_ms.iter().max().map(|ms| *ms as f64 / 1000.0),
        })
        .collect()
}

// ── 3. Subcomandos ──────────────────────────────────────────────────────

/// Los dos primeros tokens de `cmd`; vacío cuenta como `(sin comando)`.
fn clave_cmd(cmd: &str) -> String {
    let clave = cmd.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    if clave.is_empty() {
        "(sin comando)".to_string()
    } else {
        clave
    }
}

/// Una fila es de larga vida cuando su llamada típica (la mediana) dura al
/// menos [`LARGA_VIDA_MEDIANA_MIN`] minutos: un proceso que acompaña a otro,
/// no un paso del flujo.
fn es_larga_vida(f: &FilaCmd) -> bool {
    f.mediana_ms
        .is_some_and(|ms| ms >= (LARGA_VIDA_MEDIANA_MIN * 60_000) as f64)
}

fn subcomandos(dir: Option<&Path>, desde: i64, hasta: i64) -> Vec<FilaCmd> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let Ok(texto) = std::fs::read_to_string(dir.join("tiempos.jsonl")) else {
        return Vec::new();
    };
    let mut por_cmd: BTreeMap<String, (Vec<i64>, i64)> = BTreeMap::new();
    for linea in texto.lines() {
        let Ok(v) = serde_json::from_str::<Value>(linea) else {
            continue;
        };
        let (Some(ts), Some(cmd), Some(ms)) = (
            v.get("ts").and_then(Value::as_i64),
            v.get("cmd").and_then(Value::as_str),
            v.get("ms").and_then(Value::as_i64),
        ) else {
            continue;
        };
        if ts < desde || ts > hasta {
            continue;
        }
        let e = por_cmd.entry(clave_cmd(cmd)).or_default();
        e.0.push(ms);
        e.1 += ms;
    }
    let mut filas: Vec<FilaCmd> = por_cmd
        .into_iter()
        .map(|(cmd, (mut ms, total))| {
            ms.sort_unstable();
            FilaCmd {
                cmd,
                llamadas: ms.len(),
                total_ms: total,
                mediana_ms: mediana_i(&ms),
                max_ms: ms.last().copied(),
            }
        })
        .collect();
    filas.sort_by(|a, b| b.total_ms.cmp(&a.total_ms).then_with(|| a.cmd.cmp(&b.cmd)));
    filas
}

// ── 4. Procesos ────────────────────────────────────────────────────────

/// Nombre del ejecutable de un token (`/usr/bin/opencode` → `opencode`).
fn nombre_de(token: &str) -> String {
    Path::new(token)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| token.to_string())
}

/// Tipo de un proceso según su argv: motor u otro subcomando de relay, un
/// harness declarado, o una herramienta de build. Lo desconocido no cuenta.
fn clasificar(cmdline: &[String], exe: &Path, adapters: &[firmante::Adapter]) -> Option<String> {
    let primero = cmdline
        .first()
        .map(|t| nombre_de(t))
        .or_else(|| exe.file_name().map(|n| n.to_string_lossy().into_owned()))?;
    if primero == "relay" {
        return Some(
            if cmdline.get(1).is_some_and(|s| s.as_str() == "motor") {
                MOTOR
            } else {
                RELAY
            }
            .to_string(),
        );
    }
    for a in adapters {
        if a.ejecutables.iter().any(|e| e == &primero) {
            return Some(a.nombre.clone());
        }
    }
    let tokens: Vec<String> = cmdline.iter().map(|t| nombre_de(t)).collect();
    if tokens
        .iter()
        .any(|t| t == "nextest" || t == "cargo-nextest")
    {
        return Some(NEXTEST.to_string());
    }
    match primero.as_str() {
        "cargo" => Some(CARGO.to_string()),
        "rustc" => Some(RUSTC.to_string()),
        "sccache" => Some(SCCACHE.to_string()),
        _ => None,
    }
}

/// Orden de las filas: motor, relay, harnesses (por nombre), herramientas.
fn prioridad(tipo: &str) -> (u8, String) {
    let p = match tipo {
        MOTOR => 0,
        RELAY => 1,
        CARGO => 5,
        RUSTC => 6,
        NEXTEST => 7,
        SCCACHE => 8,
        _ => 2,
    };
    (p, tipo.to_string())
}

fn procesos(adapters: &[firmante::Adapter]) -> Option<Vec<FilaProceso>> {
    // Dos fotos separadas: el %CPU de sysinfo es el delta entre refrescos; la
    // primera llamada de `listar` ya trae una lectura real y la segunda, 300 ms
    // después, da la ventana más estable que resume el informe.
    let _primera = relay_core::proceso::listar()?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let lista = relay_core::proceso::listar()?;
    let mut por_tipo: BTreeMap<String, (usize, u64, f64)> = BTreeMap::new();
    for p in &lista {
        let Some(tipo) = clasificar(&p.cmdline, &p.exe, adapters) else {
            continue;
        };
        let e = por_tipo.entry(tipo).or_default();
        e.0 += 1;
        e.1 += p.rss_bytes;
        e.2 += f64::from(p.cpu_percent);
    }
    let mut filas: Vec<FilaProceso> = por_tipo
        .into_iter()
        .map(|(tipo, (n, rss, cpu))| FilaProceso {
            tipo,
            n,
            rss_mb: rss as f64 / 1_000_000.0,
            cpu_pct: cpu,
        })
        .collect();
    filas.sort_by_key(|f| prioridad(&f.tipo));
    Some(filas)
}

// ── 5. Disco ───────────────────────────────────────────────────────────

/// Tamaño de una ruta sin seguir enlaces (archivo o suma recursiva de un
/// directorio); `None` cuando no existe o no se puede leer.
fn tamano(ruta: &Path) -> Option<u64> {
    let meta = std::fs::symlink_metadata(ruta).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    if meta.is_file() {
        return Some(meta.len());
    }
    let mut total = 0u64;
    let mut pila = vec![ruta.to_path_buf()];
    while let Some(dir) = pila.pop() {
        let Ok(entradas) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entradas.flatten() {
            let Ok(tipo) = e.file_type() else {
                continue;
            };
            if tipo.is_symlink() {
                continue;
            }
            if tipo.is_dir() {
                pila.push(e.path());
            } else if let Ok(m) = e.metadata() {
                total += m.len();
            }
        }
    }
    Some(total)
}

/// Raíz del árbol actual (checkout o worktree): de ahí salen `adapters/` y
/// `proyecto.toml`.
fn repo_actual() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    let out = GitCli
        .correr(&cwd, &["rev-parse", "--show-toplevel"])
        .ok()?;
    Some(PathBuf::from(out))
}

/// Raíz de worktrees del proyecto (`<padre del checkout>/.scrum-worktrees/<repo>`);
/// sin repo legible, la raíz de la máquina (`~/.scrum-worktrees`).
fn raiz_worktrees() -> PathBuf {
    let maquina = || {
        casa()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".scrum-worktrees")
    };
    let Some(cwd) = std::env::current_dir().ok() else {
        return maquina();
    };
    let Ok(comun) = GitCli.correr(&cwd, &["rev-parse", "--git-common-dir"]) else {
        return maquina();
    };
    let comun = PathBuf::from(comun);
    let comun = if comun.is_absolute() {
        comun
    } else {
        cwd.join(comun)
    };
    let Ok(comun) = std::fs::canonicalize(&comun) else {
        return maquina();
    };
    let Some(main) = comun.parent() else {
        return maquina();
    };
    let Some(nombre) = main.file_name() else {
        return maquina();
    };
    main.parent()
        .unwrap_or(main)
        .join(".scrum-worktrees")
        .join(nombre)
}

/// `CARGO_TARGET_DIR` efectivo: el del usuario manda, luego `[entorno_dev]`
/// de `proyecto.toml` (con `~` expandido); sin declaración, cada árbol usa
/// su `target/` y no hay una sola ruta que medir.
fn target_efectivo(repo: Option<&Path>) -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    let config = proyecto::leer(repo?).ok()?;
    proyecto::dev_env(&config)
        .get("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// `~` al inicio expandido a la casa, la misma regla que aplica el lector de
/// `[entorno_dev]` y `[resources.cache]`.
fn expandir_casa(valor: &str) -> PathBuf {
    let resto = if valor == "~" {
        Some("")
    } else {
        valor.strip_prefix("~/")
    };
    match (resto, casa()) {
        (Some(resto), Some(casa)) => casa.join(resto),
        _ => PathBuf::from(valor),
    }
}

/// El `dir` de `[resources.cache]`, con `~` expandido; `None` cuando el
/// proyecto no lo declara.
fn cache_de_recursos(repo: Option<&Path>) -> Option<PathBuf> {
    let config = proyecto::leer(repo?).ok()?;
    let dir = config.resources?.cache?.dir;
    Some(expandir_casa(&dir))
}

/// El `target/` de cada árbol temporal del gate vivo, con el nombre que lo
/// identifica: los worktrees registrados de este repo que viven bajo el temp
/// de la máquina (`g-<pid>-*/wt`). El gate los registra con `git worktree
/// add` y poda los muertos, así que la lista de git es la de los vivos. Los
/// slots tibios viven bajo la raíz de worktrees y ya cuentan en esa fila.
/// `target_para` decide la ruta igual que el gate; con `CARGO_TARGET_DIR`
/// declarado todos comparten esa ruta y ya la mide su fila.
fn targets_del_gate(repo: Option<&Path>) -> Vec<(String, PathBuf)> {
    let Some(repo) = repo else {
        return Vec::new();
    };
    if target_efectivo(Some(repo)).is_some() {
        return Vec::new();
    }
    let Ok(lista) = GitCli.correr(repo, &["worktree", "list", "--porcelain"]) else {
        return Vec::new();
    };
    let temporales = relay_core::fs::temp_roots();
    let mut out = Vec::new();
    for arbol in lista
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(PathBuf::from)
    {
        let real = std::fs::canonicalize(&arbol).unwrap_or_else(|_| arbol.clone());
        if !temporales.iter().any(|r| real.starts_with(r)) {
            continue;
        }
        // El temporal cuelga de <temp>/g-<pid>-*/wt: la base lleva el pid.
        let base = arbol
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.push((
            format!("target (gate tmp {base})"),
            PathBuf::from(relay_gate::tree::target_para(None, None, None, &arbol)),
        ));
    }
    out
}

fn disco(gestion: &Path, repo: Option<&Path>) -> (Vec<FilaDisco>, f64) {
    let entrada = |nombre: &str, ruta: Option<PathBuf>| {
        let bytes = ruta.as_deref().and_then(tamano);
        FilaDisco {
            nombre: nombre.to_string(),
            ruta,
            bytes,
        }
    };
    let mut rutas = vec![
        entrada("worktrees", Some(raiz_worktrees())),
        entrada("target (CARGO_TARGET_DIR)", target_efectivo(repo)),
    ];
    rutas.extend(
        targets_del_gate(repo)
            .into_iter()
            .map(|(nombre, ruta)| entrada(&nombre, Some(ruta))),
    );
    rutas.push(entrada(
        "cache ([resources.cache])",
        cache_de_recursos(repo),
    ));
    rutas.extend([
        entrada("sesiones", relay_config::rutas::sesiones_de(gestion).ok()),
        entrada("inbox/.relay", Some(gestion.join("inbox").join(".relay"))),
        entrada("~/.agent-relay", agent_relay_dir()),
    ]);
    (rutas, relay_avisos::disco::libre_gb(gestion))
}

// ── Informe ────────────────────────────────────────────────────────────

fn iso(epoch: i64) -> String {
    Ts { utc: epoch, off: 0 }.iso()
}

fn informe(gestion: &Path, dias: Option<i64>) -> Informe {
    let ahora = epoch_now() as i64;
    let dias_pasos = dias.unwrap_or(3);
    let dias_gate = dias.unwrap_or(1);
    let dias_sub = dias.unwrap_or(1);
    let repo = repo_actual();
    let adapters = firmante::adapters(&firmante::dir_adapters(
        repo.as_deref().unwrap_or_else(|| Path::new(".")),
    ));
    let (disco, libre_gb) = disco(gestion, repo.as_deref());
    let (subcomandos, subcomandos_largos) = subcomandos(
        agent_relay_dir().as_deref(),
        ahora - dias_sub * 86_400,
        ahora,
    )
    .into_iter()
    .partition(|f| !es_larga_vida(f));
    Informe {
        ahora: iso(ahora),
        dias_pasos,
        dias_gate,
        dias_sub,
        pasos: pasos(&gestion.join("inbox"), ahora - dias_pasos * 86_400, ahora),
        gate: gate(gestion, (ahora - dias_gate * 86_400) as f64, ahora as f64),
        subcomandos,
        subcomandos_largos,
        procesos: procesos(&adapters),
        disco,
        libre_gb,
    }
}

fn opcion_json<T: serde::Serialize>(v: Option<T>) -> Value {
    v.map_or(Value::Null, |x| json!(x))
}

impl Informe {
    fn json(&self) -> Value {
        json!({
            "ahora": self.ahora,
            "ventana": {
                "pasos_dias": self.dias_pasos,
                "gate_dias": self.dias_gate,
                "subcomandos_dias": self.dias_sub,
            },
            "pasos": self.pasos.iter().map(|f| json!({
                "paso": f.paso,
                "nombre": f.nombre,
                "de": f.de,
                "a": f.a,
                "n": f.n,
                "mediana_s": opcion_json(f.mediana_s),
                "p90_s": opcion_json(f.p90_s),
            })).collect::<Vec<_>>(),
            "gate": self.gate.iter().map(|f| json!({
                "tipo": f.tipo,
                "n": f.n,
                "abiertas": f.abiertas,
                "no_ok": f.no_ok,
                "espera_mediana_s": opcion_json(f.espera_mediana_s),
                "espera_p90_s": opcion_json(f.espera_p90_s),
                "corrida_mediana_s": opcion_json(f.corrida_mediana_s),
                "corrida_p90_s": opcion_json(f.corrida_p90_s),
                "corrida_max_s": opcion_json(f.corrida_max_s),
            })).collect::<Vec<_>>(),
            "subcomandos": self.subcomandos.iter().map(|f| json!({
                "cmd": f.cmd,
                "llamadas": f.llamadas,
                "total_ms": f.total_ms,
                "mediana_ms": opcion_json(f.mediana_ms),
                "max_ms": opcion_json(f.max_ms),
            })).collect::<Vec<_>>(),
            "subcomandos_largos": self.subcomandos_largos.iter().map(|f| json!({
                "cmd": f.cmd,
                "llamadas": f.llamadas,
                "total_ms": f.total_ms,
                "mediana_ms": opcion_json(f.mediana_ms),
                "max_ms": opcion_json(f.max_ms),
            })).collect::<Vec<_>>(),
            "procesos": self.procesos.as_ref().map(|filas| filas.iter().map(|f| json!({
                "tipo": f.tipo,
                "n": f.n,
                "rss_mb": (f.rss_mb * 10.0).round() / 10.0,
                "cpu_pct": (f.cpu_pct * 10.0).round() / 10.0,
            })).collect::<Vec<_>>()),
            "disco": {
                "rutas": self.disco.iter().map(|f| json!({
                    "nombre": f.nombre,
                    "ruta": f.ruta.as_ref().map(|r| r.display().to_string()),
                    "bytes": opcion_json(f.bytes),
                })).collect::<Vec<_>>(),
                "libre_gb": (self.libre_gb * 10.0).round() / 10.0,
            },
        })
    }

    fn render(&self) -> String {
        let mut out = String::new();
        let sin = "sin dato";
        let minutos = |s: Option<f64>| match s {
            Some(s) => format!("{:.1} min", s / 60.0),
            None => sin.to_string(),
        };
        let dur = |ms: f64| {
            if ms >= 3_600_000.0 {
                format!("{:.1} h", ms / 3_600_000.0)
            } else if ms >= 60_000.0 {
                format!("{:.1} min", ms / 60_000.0)
            } else if ms >= 1_000.0 {
                format!("{:.1} s", ms / 1_000.0)
            } else {
                format!("{ms:.0} ms")
            }
        };
        let bytes = |b: Option<u64>| match b {
            Some(b) => {
                let b = b as f64;
                if b >= 1_000_000_000.0 {
                    format!("{:.1} GB", b / 1_000_000_000.0)
                } else if b >= 1_000_000.0 {
                    format!("{:.1} MB", b / 1_000_000.0)
                } else if b >= 1_000.0 {
                    format!("{:.1} KB", b / 1_000.0)
                } else {
                    format!("{b:.0} B")
                }
            }
            None => sin.to_string(),
        };

        out.push_str(&format!("Rendimiento · ahora {}\n\n", self.ahora));

        out.push_str(&format!(
            "## Pasos del flujo (eventos.db; primer evento de cada tipo por pedido; ventana {} d)\n",
            self.dias_pasos
        ));
        if self.pasos.iter().all(|f| f.n == 0) {
            out.push_str(&format!("{sin}: sin eventos en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<6} {:<12} {:<24} {:>5} {:>10} {:>10}\n",
                "paso", "nombre", "de → a", "n", "mediana", "p90"
            ));
            for f in &self.pasos {
                out.push_str(&format!(
                    "{:<6} {:<12} {:<24} {:>5} {:>10} {:>10}\n",
                    f.paso,
                    f.nombre,
                    format!("{} → {}", f.de, f.a),
                    f.n,
                    minutos(f.mediana_s),
                    minutos(f.p90_s)
                ));
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Gate (gate-cola.jsonl; última fila por id; ventana {} d)\n",
            self.dias_gate
        ));
        if self.gate.is_empty() {
            out.push_str(&format!("{sin}: sin filas en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<8} {:>5} {:>6} {:>7} {:>18} {:>26}\n",
                "tipo", "n", "no-ok", "abiertas", "espera med/p90", "corrida med/p90/máx"
            ));
            for f in &self.gate {
                out.push_str(&format!(
                    "{:<8} {:>5} {:>6} {:>7} {:>18} {:>26}\n",
                    f.tipo,
                    f.n,
                    f.no_ok,
                    f.abiertas,
                    format!(
                        "{} / {}",
                        minutos(f.espera_mediana_s),
                        minutos(f.espera_p90_s)
                    ),
                    format!(
                        "{} / {} / {}",
                        minutos(f.corrida_mediana_s),
                        minutos(f.corrida_p90_s),
                        minutos(f.corrida_max_s)
                    )
                ));
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Subcomandos (tiempos.jsonl; ventana {} d; top 10 por total)\n",
            self.dias_sub
        ));
        if self.subcomandos.is_empty() {
            out.push_str(&format!("{sin}: sin líneas en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<44} {:>8} {:>12} {:>12} {:>12}\n",
                "subcomando", "llamadas", "total", "mediana", "máx"
            ));
            for f in self.subcomandos.iter().take(10) {
                out.push_str(&format!(
                    "{:<44} {:>8} {:>12} {:>12} {:>12}\n",
                    f.cmd,
                    f.llamadas,
                    dur(f.total_ms as f64),
                    dur(f.mediana_ms.unwrap_or(0.0)),
                    dur(f.max_ms.unwrap_or(0) as f64)
                ));
            }
        }
        out.push('\n');

        out.push_str(&format!(
            "## Subcomandos de larga vida (mediana ≥ {} min por llamada)\n",
            LARGA_VIDA_MEDIANA_MIN
        ));
        if self.subcomandos_largos.is_empty() {
            out.push_str(&format!("{sin}: ninguno en la ventana\n"));
        } else {
            out.push_str(&format!(
                "{:<44} {:>8} {:>12} {:>12}\n",
                "subcomando", "llamadas", "total", "máx"
            ));
            for f in &self.subcomandos_largos {
                out.push_str(&format!(
                    "{:<44} {:>8} {:>12} {:>12}\n",
                    f.cmd,
                    f.llamadas,
                    dur(f.total_ms as f64),
                    dur(f.max_ms.unwrap_or(0) as f64)
                ));
            }
        }
        out.push('\n');

        out.push_str("## Procesos (foto ps: RSS y %CPU por tipo)\n");
        match &self.procesos {
            None => out.push_str(&format!("{sin}: no se pudo leer la tabla de procesos\n")),
            Some(filas) if filas.is_empty() => {
                out.push_str(&format!("{sin}: sin procesos del flujo\n"));
            }
            Some(filas) => {
                out.push_str(&format!(
                    "{:<20} {:>5} {:>10} {:>9}\n",
                    "tipo", "n", "RSS MB", "%CPU"
                ));
                for f in filas {
                    out.push_str(&format!(
                        "{:<20} {:>5} {:>10.1} {:>9.1}\n",
                        f.tipo, f.n, f.rss_mb, f.cpu_pct
                    ));
                }
            }
        }
        out.push('\n');

        out.push_str("## Disco (rutas administradas por el flujo)\n");
        for f in &self.disco {
            out.push_str(&format!(
                "{:<26} {:<52} {:>10}\n",
                f.nombre,
                f.ruta
                    .as_ref()
                    .map_or_else(|| "(sin declarar)".to_string(), |r| r.display().to_string()),
                bytes(f.bytes)
            ));
        }
        out.push_str(&format!(
            "{:<26} {:<52} {:>10}\n",
            "libre del volumen",
            "",
            format!("{:.1} GB", self.libre_gb)
        ));
        out
    }
}

/// `0` con el informe; `2` en mal uso; `1` si la gestión no existe.
pub fn run(args: &[String]) -> i32 {
    let pide_dias = args
        .iter()
        .any(|a| a == "--dias" || a.starts_with("--dias="));
    let dias = match args::tomar_o_igual(args, "--dias") {
        Some(texto) => match texto.parse::<i64>() {
            Ok(n) if n >= 1 => Some(n),
            _ => return crate::salida::uso(USO),
        },
        None if pide_dias => return crate::salida::uso(USO),
        None => None,
    };
    let Some(gestion) = args::posicional(args, &["--dias"]) else {
        return crate::salida::uso(USO);
    };
    imprimir(&gestion, dias, args.iter().any(|a| a == "--json"))
}

fn imprimir(gestion: &str, dias: Option<i64>, json: bool) -> i32 {
    let Some(gestion) = Path::new(gestion)
        .canonicalize()
        .ok()
        .filter(|p| p.is_dir())
    else {
        return crate::salida::falla("rendimiento", "no existe la gestión");
    };
    let informe = informe(&gestion, dias);
    if json {
        println!("{:#}", informe.json());
    } else {
        print!("{}", informe.render());
    }
    0
}
