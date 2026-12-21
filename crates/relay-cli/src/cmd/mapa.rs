//! `relay mapa consulta|racha|preparar` (MAPA-EXPLORACION,
//! MAPA-PREPARAR): the exploration map
//! the shell guard asks for when a dev explores blind, and the
//! on-demand initialization of the project's map tools.
//!
//! * `consulta <worktree> --q "<texto>"` runs `[mapa] consulta` of that
//!   worktree's project config (placeholders `{q}`, `{worktree}`), cuts
//!   the output to `max_chars` and prints it.
//! * `uso <gestion> [--desde FECHA]` (MAPA-USO-MEDIDO): per role and
//!   day, injected maps with their omission rate (from the tick-log
//!   measurements) against own calls to map tools (`[mapa] herramientas`)
//!   and blind exploration (grep/glob/read). Tool calls are read,
//!   read-only, from the opencode store (`$OPENCODE_DB`, else
//!   `~/.local/share/opencode/opencode.db`): this edge is the adapter
//!   that delivers `(rol, herramienta, ts)` rows; the engine core only
//!   classifies them against the config pattern and names no tool.
//!   Roles resolve from the inbox session registry (PO and PM
//!   mailboxes) and from dev session titles (`dev …`); sessions with
//!   no known role are skipped. A shell call delivers its program name,
//!   so a CLI map invocation counts like an MCP one.
//! * `racha <sesion> --herramienta <read|grep|glob|shell-lectura|edit>
//!   --objetivo "<ruta o patrón>" [--simbolo <ident>]` keeps the per-session
//!   read streak in the core store: an edit resets it, and after
//!   `[mapa] racha` (default 6) reads without an edit each new objective
//!   prints the `consulta` for that one objective (never a joined list,
//!   and never the same objective twice in a streak). A
//!   `--simbolo` (a recursive search of one identifier) also prints the
//!   answer of the worktree's code index (CodeGraph definition + callers,
//!   else MCView orientation) right away, capped and fail-open: when the
//!   index cannot answer, the dev gets one line saying why and the motive
//!   is kept in the map event log.
//!
//! Fail-open by design: no config, a failing or missing command, a
//! timeout or bad usage all print nothing and exit 0, so the guard
//! never blocks or delays a read over a map. The streak store lives in
//! `AGENT_RELAY_MAPA_DIR` when set, else `~/.agent-relay/mapa-racha`.

use std::path::PathBuf;
use std::time::Instant;

use crate::args::tomar_o_igual as valor;

/// `relay mapa consulta|racha|preparar ...`: always 0 (fail-open, see above).
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("consulta") => consulta(&args[1..]),
        Some("racha") => racha(&args[1..]),
        Some("preparar") => preparar(&args[1..]),
        Some("uso") => uso(&args[1..]),
        _ => 0,
    }
}

/// Run `[mapa] preparar` for `proyecto` now (MAPA-PREPARAR), printing
/// one line per attempted entry. Shared by `relay mapa preparar`,
/// `relay generar` (at the end) — the motor tick uses the hourly
/// [`relay_engine_lanzador::mapa::preparar_si_toca`] directly. Always settles:
/// a missing program or a failed command only narrows the line to
/// its motive, never the exit code.
pub(crate) fn preparar_proyecto(proyecto: &std::path::Path) {
    let cfg = config_mapa(proyecto);
    let dir = dir_estado();
    for r in relay_engine_lanzador::mapa::preparar(cfg.as_ref(), proyecto, &dir) {
        match &r.motivo {
            None => println!(
                "mapa-preparar listo={} proveedor={} ms={}",
                r.listo, r.proveedor, r.ms
            ),
            Some(motivo) => println!(
                "Mapa: {} falta ({motivo}) proveedor={} ms={}",
                r.listo, r.proveedor, r.ms
            ),
        }
    }
}

fn preparar(args: &[String]) -> i32 {
    let proyecto = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map_or_else(|| std::path::PathBuf::from("."), std::path::PathBuf::from);
    preparar_proyecto(&proyecto);
    0
}

/// `[mapa]` of the project at `raiz`; `None` (no config, broken config,
/// no table) is the fail-open path, never an error.
fn config_mapa(raiz: &std::path::Path) -> Option<relay_config::proyecto::MapaCfg> {
    relay_config::proyecto::leer(raiz).ok().and_then(|c| c.mapa)
}

fn consulta(args: &[String]) -> i32 {
    let Some(worktree) = args.iter().find(|a| !a.starts_with('-')).cloned() else {
        return 0;
    };
    let Some(q) = valor(args, "--q") else {
        return 0;
    };
    let cfg = config_mapa(std::path::Path::new(&worktree));
    if let Some(texto) = relay_engine_lanzador::mapa::consultar(cfg.as_ref(), &q, &worktree) {
        println!("{texto}");
    }
    0
}

/// State dir of a CLI feature: `env_var` wins (the tests pin it), else
/// `~/.agent-relay/<subdir>`, else the temp dir.
pub(crate) fn dir_estado_en(env_var: &str, subdir: &str) -> PathBuf {
    if let Ok(dir) = std::env::var(env_var) {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(home) = relay_core::entorno::casa() {
        return home.join(".agent-relay").join(subdir);
    }
    std::env::temp_dir().join(format!("agent-relay-{subdir}"))
}

/// State directory of the streaks: `AGENT_RELAY_MAPA_DIR` wins (the
/// tests pin it), else `~/.agent-relay/mapa-racha`, else the temp dir.
pub(crate) fn dir_estado() -> PathBuf {
    dir_estado_en("AGENT_RELAY_MAPA_DIR", "mapa-racha")
}

fn racha(args: &[String]) -> i32 {
    let Some(sesion) = args.iter().find(|a| !a.starts_with('-')).cloned() else {
        return 0;
    };
    let herramienta = valor(args, "--herramienta").unwrap_or_default();
    let objetivo = valor(args, "--objetivo").unwrap_or_default();
    let simbolo = valor(args, "--simbolo").unwrap_or_default();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cfg = config_mapa(&cwd);
    let dir = dir_estado();
    let estado = relay_engine_lanzador::mapa::leer_estado(&dir, &sesion);
    let (nuevo, dispara) = relay_engine_lanzador::mapa::siguiente(
        &estado,
        &herramienta,
        &objetivo,
        relay_engine_lanzador::mapa::umbral(cfg.as_ref()),
    );
    relay_engine_lanzador::mapa::guardar_estado(&dir, &sesion, &nuevo);
    let worktree = cwd.to_string_lossy().into_owned();
    // CODEGRAPH-AL-BUSCAR: a recursive search of one identifier asks the
    // index right away (definition and callers), without waiting for the
    // streak; the streak still counts the read and fires exactly as before.
    if !simbolo.trim().is_empty() {
        let inicio = Instant::now();
        let indice = relay_engine_lanzador::mapa::indice_en(std::path::Path::new(&worktree));
        match relay_engine_lanzador::mapa::buscar_en_indice(cfg.as_ref(), &simbolo, &worktree) {
            Ok(texto) => {
                if let Some(indice) = indice {
                    relay_engine_lanzador::mapa::registrar_busqueda(
                        &dir,
                        &sesion,
                        indice,
                        &simbolo,
                        texto.chars().count(),
                        inicio.elapsed().as_millis(),
                    );
                }
                println!("{texto}");
            }
            // Fail-open with a trace: the grep is untouched, but the dev
            // sees why no map came and the measurement keeps the motive.
            Err(motivo) => {
                relay_engine_lanzador::mapa::registrar_busqueda_omitida(
                    &dir,
                    &sesion,
                    indice,
                    &simbolo,
                    motivo,
                    inicio.elapsed().as_millis(),
                );
                if motivo.visible() {
                    println!("índice de código no disponible: {}", motivo.nombre());
                }
            }
        }
    }
    if dispara {
        let inicio = Instant::now();
        if let Some(q) = nuevo.ultimo.as_deref() {
            if let Some(texto) = relay_engine_lanzador::mapa::consultar(cfg.as_ref(), q, &worktree)
            {
                relay_engine_lanzador::mapa::registrar_evento(
                    &dir,
                    &sesion,
                    nuevo.lecturas,
                    texto.chars().count(),
                    inicio.elapsed().as_millis(),
                );
                println!("{texto}");
            }
        }
    }
    0
}

/// `relay mapa uso <gestion> [--desde FECHA]`: measured map use per
/// role and day (MAPA-USO-MEDIDO). Default window is today (local).
/// Read-only: a missing store or tick log only narrows the table.
fn uso(args: &[String]) -> i32 {
    let gestion = crate::args::posicional(args, &["--desde"]).unwrap_or_else(|| ".".to_string());
    let desde = valor(args, "--desde").unwrap_or_else(hoy);
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cfg = config_mapa(&cwd).or_else(|| config_mapa(std::path::Path::new(&gestion)));
    let resumenes = resumen_uso(std::path::Path::new(&gestion), cfg.as_ref(), &desde);
    println!("{}", relay_engine_lanzador::mapa::formatear_uso(&resumenes));
    0
}

/// `Mapa: <rol> exploró a ciegas N veces sin mapa hoy` lines for
/// `relay estado --rol tecnica` (MAPA-USO-MEDIDO): empty without
/// `[mapa] alerta_ciegas`. `gestion` is the management dir.
pub(crate) fn lineas_alerta_hoy(
    gestion: &std::path::Path,
    cfg: Option<&relay_config::proyecto::MapaCfg>,
) -> Vec<String> {
    if cfg.and_then(|c| c.alerta_ciegas).is_none() {
        return Vec::new();
    }
    let hoy = hoy();
    let resumenes = resumen_uso(gestion, cfg, &hoy);
    relay_engine_lanzador::mapa::lineas_alerta(cfg, &resumenes, &hoy)
}

/// Today as `YYYY-MM-DD` in local time.
fn hoy() -> String {
    relay_engine_base::consumidor::ahora_iso()[..10].to_string()
}

/// Epoch ms of local midnight of `dia` (`YYYY-MM-DD`); `0` on bad shape
/// (the adapter then reads every stored call and the core filters).
fn desde_ms(dia: &str) -> i64 {
    let mut partes = dia.split('-');
    let (Ok(y), Ok(m), Ok(d)) = (
        partes.next().unwrap_or("").parse::<i64>(),
        partes.next().unwrap_or("").parse::<i64>(),
        partes.next().unwrap_or("").parse::<i64>(),
    ) else {
        return 0;
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return 0;
    }
    let dias = relay_core::entorno::dias_desde_civil(y, m, d);
    (dias * 86_400 - desplazamiento_local_s()) * 1000
}

/// Local UTC offset in seconds, from the stamp `ahora_iso` prints
/// (`±HH:MM` suffix); `0` when it does not parse.
fn desplazamiento_local_s() -> i64 {
    let iso = relay_engine_base::consumidor::ahora_iso();
    let Some(zona) = iso.get(19..).filter(|z| z.len() >= 2) else {
        return 0;
    };
    let (signo, resto) = zona.split_at(1);
    let mut campos = resto.split(':');
    let (Ok(h), Ok(m)) = (
        campos.next().unwrap_or("").parse::<i64>(),
        campos.next().unwrap_or("").parse::<i64>(),
    ) else {
        return 0;
    };
    let signo = if signo == "-" { -1 } else { 1 };
    signo * (h * 3600 + m * 60)
}

/// Program name a shell call ran: first token of the command, without
/// its directory. `""` when the command is empty.
fn programa_de(cmd: &str) -> String {
    cmd.split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(['"', '\'', '`'])
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

/// Delivered tool name of one stored call: a shell call delivers its
/// program (a CLI map call counts as own), anything else its own name.
fn nombre_herramienta(datos: &serde_json::Value) -> String {
    let nombre = datos
        .get("tool")
        .or_else(|| datos.get("name"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if nombre == "bash" || nombre == "shell" {
        let cmd = datos
            .get("state")
            .and_then(|s| s.get("input"))
            .and_then(|i| i.get("command"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        return programa_de(cmd);
    }
    nombre.to_string()
}

/// Session → role for every session the adapter can attribute: the
/// inbox registry first (PO and PM mailboxes), then dev titles.
fn roles_sesion(
    raiz: &std::path::Path,
    db: &rusqlite::Connection,
) -> std::collections::BTreeMap<String, String> {
    let mut roles = std::collections::BTreeMap::new();
    if let Ok(registro) = relay_engine::destinatario::registro(raiz) {
        let po = relay_config::po_de_en(raiz);
        for (buzon, sid) in registro {
            let rol = if buzon == po {
                Some("PO")
            } else if buzon.starts_with("PM") {
                Some("PM")
            } else {
                None
            };
            if let Some(rol) = rol {
                roles.insert(sid, rol.to_string());
            }
        }
    }
    for tabla in ["session", "session_v2"] {
        let Ok(mut st) = db.prepare(&format!("select id, title from {tabla}")) else {
            continue;
        };
        let filas = st.query_map([], |f| {
            Ok((f.get::<_, String>(0)?, f.get::<_, Option<String>>(1)?))
        });
        let Ok(filas) = filas else { continue };
        for fila in filas.flatten() {
            let (sid, titulo) = fila;
            let titulo = titulo.unwrap_or_default();
            if titulo.starts_with("dev ") || titulo.starts_with("dev-") {
                roles.entry(sid).or_insert_with(|| "dev".to_string());
            }
        }
    }
    roles
}

/// Tool-call rows `(rol, herramienta, ts)` of attributed sessions
/// since `desde`, from both table families of the opencode store,
/// read-only. A missing or unreadable store delivers no rows.
fn llamadas_uso(
    db: &rusqlite::Connection,
    roles: &std::collections::BTreeMap<String, String>,
    desde: &str,
) -> Vec<relay_engine_lanzador::mapa::LlamadaUso> {
    use relay_engine_lanzador::mapa::LlamadaUso;
    let mut salida = Vec::new();
    let minimo = desde_ms(desde);
    // New tables: one `part` per tool call, with its own timestamp.
    if let Ok(mut st) = db.prepare(
        "select p.session_id, strftime('%Y-%m-%dT%H:%M:%S', p.time_created / 1000, \
         'unixepoch', 'localtime'), p.data from part p where p.time_created >= ?1",
    ) {
        let filas = st.query_map([minimo], |f| {
            Ok((
                f.get::<_, String>(0)?,
                f.get::<_, Option<String>>(1)?,
                f.get::<_, String>(2)?,
            ))
        });
        if let Ok(filas) = filas {
            for fila in filas.flatten() {
                let (sid, ts, data) = fila;
                let (Some(rol), Some(ts)) = (roles.get(&sid), ts) else {
                    continue;
                };
                let Ok(datos) = serde_json::from_str::<serde_json::Value>(&data) else {
                    continue;
                };
                if datos.get("type").and_then(serde_json::Value::as_str) != Some("tool") {
                    continue;
                }
                let nombre = nombre_herramienta(&datos);
                if !nombre.is_empty() {
                    salida.push(LlamadaUso {
                        rol: rol.clone(),
                        herramienta: nombre,
                        ts,
                    });
                }
            }
        }
    }
    // Current v2 plugin: tool calls in `session_part` (own timestamp).
    if let Ok(mut st) = db.prepare(
        "select p.session_id, strftime('%Y-%m-%dT%H:%M:%S', p.time_created / 1000, \
         'unixepoch', 'localtime'), p.data from session_part p \
         where p.time_created >= ?1 and p.type = 'tool'",
    ) {
        let filas = st.query_map([minimo], |f| {
            Ok((
                f.get::<_, String>(0)?,
                f.get::<_, Option<String>>(1)?,
                f.get::<_, String>(2)?,
            ))
        });
        if let Ok(filas) = filas {
            for fila in filas.flatten() {
                let (sid, ts, data) = fila;
                let (Some(rol), Some(ts)) = (roles.get(&sid), ts) else {
                    continue;
                };
                let Ok(datos) = serde_json::from_str::<serde_json::Value>(&data) else {
                    continue;
                };
                let nombre = nombre_herramienta(&datos);
                if !nombre.is_empty() {
                    salida.push(LlamadaUso {
                        rol: rol.clone(),
                        herramienta: nombre,
                        ts,
                    });
                }
            }
        }
    }
    // Old mirror: tool items inside assistant `session_message` rows,
    // stamped with the message time.
    if let Ok(mut st) = db.prepare(
        "select m.session_id, strftime('%Y-%m-%dT%H:%M:%S', m.time_created / 1000, \
         'unixepoch', 'localtime'), m.data from session_message m \
         where m.time_created >= ?1 and m.type = 'assistant'",
    ) {
        let filas = st.query_map([minimo], |f| {
            Ok((
                f.get::<_, String>(0)?,
                f.get::<_, Option<String>>(1)?,
                f.get::<_, String>(2)?,
            ))
        });
        if let Ok(filas) = filas {
            for fila in filas.flatten() {
                let (sid, ts, data) = fila;
                let (Some(rol), Some(ts)) = (roles.get(&sid), ts) else {
                    continue;
                };
                let Ok(datos) = serde_json::from_str::<serde_json::Value>(&data) else {
                    continue;
                };
                let Some(contenido) = datos.get("content").and_then(serde_json::Value::as_array)
                else {
                    continue;
                };
                for item in contenido {
                    if item.get("type").and_then(serde_json::Value::as_str) != Some("tool") {
                        continue;
                    }
                    let nombre = nombre_herramienta(item);
                    if !nombre.is_empty() {
                        salida.push(LlamadaUso {
                            rol: rol.clone(),
                            herramienta: nombre,
                            ts: ts.clone(),
                        });
                    }
                }
            }
        }
    }
    salida
}

/// Measured map use of the management dir `gestion` since `desde`:
/// adapter rows from the opencode store plus injections parsed from
/// the tick log, classified by the core.
pub(crate) fn resumen_uso(
    gestion: &std::path::Path,
    cfg: Option<&relay_config::proyecto::MapaCfg>,
    desde: &str,
) -> Vec<relay_engine_lanzador::mapa::ResumenUso> {
    let raiz = relay_config::raiz_inbox(gestion);
    let mut roles = std::collections::BTreeMap::new();
    let mut llamadas = Vec::new();
    if let Some(db_path) =
        relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema)
            .map(|o| o.ruta().to_path_buf())
            .filter(|p| p.is_file())
    {
        if let Ok(db) = relay_harness::sesion::abrir_lectura(&db_path) {
            roles = roles_sesion(&raiz, &db);
            llamadas = llamadas_uso(&db, &roles, desde);
        }
    }
    // Without a store the registry still attributes log sessions.
    if roles.is_empty() {
        if let Ok(registro) = relay_engine::destinatario::registro(&raiz) {
            let po = relay_config::po_de_en(&raiz);
            for (buzon, sid) in registro {
                if buzon == po {
                    roles.insert(sid, "PO".to_string());
                } else if buzon.starts_with("PM") {
                    roles.insert(sid, "PM".to_string());
                }
            }
        }
    }
    let texto_log =
        std::fs::read_to_string(raiz.join(".lanzar").join("tick.log")).unwrap_or_default();
    let inyecciones = relay_engine_lanzador::mapa::inyecciones_desde_log(&texto_log, &roles);
    relay_engine_lanzador::mapa::resumir(cfg, &llamadas, &inyecciones, desde)
}
