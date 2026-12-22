//! Phase 2 and the red-base lane of native `entregar` (RUST-ENTREGAR-NATIVO):
//! `completar` (receipt write, `[listo]` notice, supersede) and
//! `base_red.entregar_heredando` (receipt with `rojo_base` when the whole red
//! already fails on main). Same split as `relay_engine_motor::cierre_pasos`.

#![forbid(unsafe_code)]

use relay_core::entorno::Reloj as _;
use relay_core::json::texto;
use relay_engine::delivery::{self};
use relay_engine::recursos::{on_delivered, on_superseded};
use relay_engine_base::lanzamiento::entrada;
use relay_engine_entrega::merge_encolar::{clase_del_pedido, encolar_entrega};
use relay_gate::{delivery as puerta, evidencia};
use relay_git::arbol::{Git, GitCli};
use relay_request::candado::candado_lanzar;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Suffix of every worktree delivery refusal (same literal as Python).
pub(crate) const SUFIJO: &str =
    "corrige en este worktree, haz commit y vuelve a entregar; no es una ronda nueva";

/// Refusal of a red quick phase, shared by `entregar` and `reubicar`: names
/// the phase and its output, then the next step (`siguiente`).
pub(crate) fn fase_rapida_roja(
    rapidas: &relay_engine::delivery_check::Quick,
    rechazo: &str,
    siguiente: &str,
) -> String {
    let detalle = rapidas.output.trim();
    let fase = rapidas.phase.as_deref().unwrap_or("?");
    if rapidas.timeout {
        return format!(
            "[regla:fase-rapida] {rechazo}: fase rápida excedió el tope ({fase}):\n{detalle}; achica la fase o repite con la máquina libre. {siguiente}"
        );
    }
    format!("[regla:fase-rapida] {rechazo}: fase rápida en rojo ({fase}):\n{detalle}. {siguiente}")
}
/// Receipt note when the dev session's harness record cannot be read: the
/// delivery proceeds (an unmeasurable session never fails closed) and the
/// PM sees it as `mapas: sin registro`.
pub(crate) const SIN_REGISTRO: &str = "sin registro";
/// Destination of a delivery without a line (same ref as the gate runner).
pub(crate) const MAIN: &str = "refs/remotes/origin/main";
/// Receipt states whose dev may still be running (`records.VIVOS`, strict).
const VIVOS: &[&str] = &["lanzado", "en_gate"];

/// Reads the project's book rows for `tree` with the single green judge.
/// (Lives here so `dev_worktree_entregar.rs` stays under the 400-line cap.)
pub(crate) fn filas_verdes(
    gestion: &Path,
    nombre: &str,
    tree: &str,
) -> Vec<relay_gate::evidencia::FilaJuez> {
    let filas: Vec<Value> = relay_log::gate::rows_for(gestion)
        .into_iter()
        .filter(|f| f.get("proyecto").and_then(Value::as_str) == Some(nombre))
        .filter(|f| f.get("tree").and_then(Value::as_str) == Some(tree))
        .collect();
    filas
        .into_iter()
        .map(|f| {
            let mut fila = relay_gate::evidencia::FilaJuez::desde_valor(&f);
            fila.verde = relay_gate::delivery::green(&f.as_object().cloned().unwrap_or_default());
            fila
        })
        .collect()
}

/// The duplicate block of the report (MAPA-FIRMA-PO), as
/// [`relay_engine_lanzador::mapa::bloque_del_reporte`] reads it: `entregar`
/// already ran the `[mapa] duplicados` command into the report
/// (`revisar_duplicados`), so this only copies that section — never
/// re-runs the command — and a missing section degrades to the single
/// `sin mapa de duplicados (motivo)` line.
fn bloque_mapa(entry: &Value, id: &str) -> String {
    let project = PathBuf::from(texto(entry, "project"));
    let cfg = relay_config::proyecto::leer(&project)
        .ok()
        .and_then(|c| c.mapa);
    let gestion_entry = texto(entry, "gestion");
    let gestion;
    let gestion_ref: &Path = if gestion_entry.is_empty() {
        gestion = relay_config::gestion_declarada(&project);
        gestion.as_path()
    } else {
        Path::new(gestion_entry)
    };
    let ticket = relay_engine::launch_check::ticket_of(id, Some(texto(entry, "ticket")));
    let texto_reporte = relay_engine::delivery_check::report_of(gestion_ref, &ticket)
        .and_then(|r| std::fs::read_to_string(r).ok());
    relay_engine_lanzador::mapa::bloque_del_reporte(texto_reporte.as_deref(), cfg.as_ref())
}

/// The notice `[listo]` to the owning PM; a failed send stays loud.
pub(crate) fn avisar_listo(
    root: &Path,
    entry: &Value,
    id: &str,
    sha: &str,
    puerta: &str,
) -> Result<(), String> {
    let ticket = texto(entry, "ticket");
    let ticket = if ticket.is_empty() { id } else { ticket };
    let mapa = bloque_mapa(entry, id);
    let envio = relay_avisos::envio::Envio {
        clase: "tecnico",
        remitente: "dev_worktree",
        texto: &format!("[listo] {ticket} {sha} {puerta}\n\n{mapa}"),
        ticket: Some(id),
        pr: None,
        pm: Some(texto(entry, "pm")).filter(|s| !s.is_empty()),
        objeto: Some(ticket),
        head: Some(sha),
        hecho: None,
    };
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: root.to_path_buf(),
        relay: relay_core::entorno::exe_actual(),
    };
    relay_avisos::envio::enviar(root, &envio, &entorno)
        .map(|_| ())
        .map_err(|e| format!("delivery without [listo] notice to the PM: {e}"))
}

/// Best-effort PM notice for a refused delivery (REWORK-BASE-MAIN): the
/// owning PM learns the rule, the pedido, the commit and the expected
/// base, so a refusal never ends in the old silent-Caido. A broken
/// notice only warns on stderr; the refusal stands as returned.
pub(crate) fn avisar_rechazo(root: &Path, id: &str, commit: &str, motivo: &str) {
    let entry = relay_engine_base::lanzamiento::entrada(root, id, &GitCli)
        .ok()
        .or_else(|| relay_log::queue_entry_at(root, id).map(|q| q.data));
    let campo = |k: &str| {
        entry
            .as_ref()
            .and_then(|e| e.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let ticket = campo("ticket");
    let ticket = if ticket.is_empty() { id } else { ticket };
    let pm = Some(campo("pm")).filter(|s| !s.is_empty());
    let base = campo("base");
    let base_corta: String = if base.is_empty() {
        "?".to_string()
    } else {
        base.chars().take(12).collect()
    };
    let corto: String = commit.chars().take(12).collect();
    let primera = motivo.lines().next().unwrap_or("").trim();
    let texto = format!(
        "[aviso] entrega rechazada: {ticket} pedido {id} commit {corto}: {primera} (base esperada {base_corta})"
    );
    let envio = relay_avisos::envio::Envio {
        clase: "tecnico",
        remitente: "dev_worktree",
        texto: &texto,
        ticket: Some(id),
        pr: None,
        pm,
        objeto: Some(ticket),
        head: Some(commit),
        hecho: Some("entrega-rechazada"),
    };
    let entorno = relay_engine::avisos_real::EntornoReal {
        root: root.to_path_buf(),
        relay: relay_core::entorno::exe_actual(),
    };
    if let Err(e) = relay_avisos::envio::enviar(root, &envio, &entorno) {
        eprintln!("entregar: PM notice for the refused delivery failed ({e}); the refusal stands");
    }
}

/// A tool call's text: delivered name plus every detail the reader kept
/// (file, shell command, bounded input JSON), so a configured pattern and a
/// changed file are matched over the same string.
fn texto_de_llamada(h: &relay_harness::detalle::Herramienta) -> String {
    let mut texto = h.herramienta.clone();
    for dato in [&h.detalle.archivo, &h.detalle.comando, &h.detalle.entrada]
        .into_iter()
        .flatten()
    {
        texto.push(' ');
        texto.push_str(dato);
    }
    texto
}

/// The dev session's own tool calls, or `None` when the harness record
/// cannot be read (no session, no store, unknown session): the caller notes
/// it and never fails closed on an unmeasurable session.
fn llamadas_de_la_sesion(entry: &Value) -> Option<Vec<String>> {
    let sesion = texto(entry, "session");
    if sesion.is_empty() {
        return None;
    }
    let tienda = relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema)?;
    let detalle = tienda.detalle(sesion).ok()?;
    Some(
        detalle
            .turnos
            .iter()
            .flat_map(|t| t.herramientas.iter())
            .map(texto_de_llamada)
            .collect(),
    )
}

/// Map-query verdict over already-read data (see [`verificar_mapas`]):
/// `Ok(None)` without a section or with nothing declared; `Ok(Some(nota))`
/// when the harness record cannot be read; `Err` with the query that is
/// missing and its file, which [`verificar_mapas`] turns into a note.
pub(crate) fn verificar_mapas_con(
    cfg: Option<&relay_config::proyecto::MapasCfg>,
    llamadas: Option<&[String]>,
    modificados: &[String],
    nuevos: &[String],
) -> Result<Option<String>, String> {
    let Some(cfg) = cfg.filter(|c| !c.orientar.is_empty() || !c.existe.is_empty()) else {
        return Ok(None);
    };
    let Some(llamadas) = llamadas else {
        return Ok(Some(SIN_REGISTRO.to_string()));
    };
    let patron = |lista: &[String], defecto: &str| {
        lista
            .first()
            .map_or_else(|| defecto.to_string(), Clone::clone)
    };
    if !cfg.orientar.is_empty() && !modificados.is_empty() {
        let orientado = modificados.iter().any(|f| {
            llamadas.iter().any(|l| {
                relay_engine_lanzador::mapa::es_propia(l, &cfg.orientar) && l.contains(f.as_str())
            })
        });
        if !orientado {
            let f = modificados.first().map_or("", String::as_str);
            return Err(format!(
                "[regla:mapas] aviso: la sesión no orientó ningún archivo del commit (`{} {f}`); la entrega sigue",
                patron(&cfg.orientar, "mcview --orient")
            ));
        }
    }
    if !cfg.existe.is_empty() && !nuevos.is_empty() {
        let mut pendientes: Vec<&str> = nuevos.iter().map(String::as_str).collect();
        let mut libres = 0usize;
        for llamada in llamadas {
            if !relay_engine_lanzador::mapa::es_propia(llamada, &cfg.existe) {
                continue;
            }
            match pendientes.iter().position(|f| llamada.contains(f)) {
                Some(i) => {
                    pendientes.remove(i);
                }
                None => libres += 1,
            }
        }
        if pendientes.len() > libres {
            let f = pendientes.first().copied().unwrap_or("");
            return Err(format!(
                "[regla:mapas] aviso: falta la consulta de existencia para {f} (`{} {f}`); la entrega sigue",
                patron(&cfg.existe, "mcview --exists")
            ));
        }
    }
    Ok(None)
}

/// ENTREGA-USO-MAPAS: checks the project's `[entrega.mapas]` against the dev
/// session's own tool calls (the existing harness detail reader, no new
/// one) and the files the commit changes. Without the section nothing is
/// checked; an unreadable harness record is a receipt note
/// (`mapas: sin registro`), never a refusal.
pub(crate) fn verificar_mapas(
    project: &Path,
    entry: &Value,
    sha: &str,
) -> Result<Option<String>, String> {
    let cfg = relay_config::proyecto::leer(project)
        .ok()
        .and_then(|c| c.entrega)
        .and_then(|e| e.mapas);
    let Some(cfg) = cfg else {
        return Ok(None);
    };
    if cfg.orientar.is_empty() && cfg.existe.is_empty() {
        return Ok(None);
    }
    let desde = base_de_entrega(&GitCli, project, entry, sha);
    let nombres = |filtro: &str| -> Result<Vec<String>, String> {
        relay_git::archivos_de_trabajo(&GitCli, project, &desde, sha, Some(filtro))
            .map_err(|e| format!("[regla:mapas] no se pudo leer el diff del commit ({e})"))
    };
    let modificados = nombres("--diff-filter=d")?;
    let mut nuevos = nombres("--diff-filter=A")?;
    if !cfg.codigo.is_empty() {
        nuevos.retain(|f| {
            Path::new(f)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| {
                    cfg.codigo
                        .iter()
                        .any(|c| c.trim_start_matches('.').eq_ignore_ascii_case(e))
                })
        });
    }
    let llamadas = llamadas_de_la_sesion(entry);
    // BUROCRACIA-DEV (dueño 2026-12-21): a missing map query is a receipt
    // note, never a refusal.
    match verificar_mapas_con(Some(&cfg), llamadas.as_deref(), &modificados, &nuevos) {
        Err(aviso) => Ok(Some(aviso)),
        otro => otro,
    }
}

/// Base of the dev's own work at delivery (BASE-DE-TRABAJO-UNICA): its merge
/// base with the current main, so a dev that synced with main is not
/// charged main's files. Without one, the launch base, else the commit's
/// parent. Every fallback is an ancestor of `sha`, so the
/// `archivos_de_trabajo` diff from it starts exactly there.
fn base_de_entrega(git: &dyn Git, project: &Path, entry: &Value, sha: &str) -> String {
    relay_git::base_de_trabajo(git, project, MAIN, sha)
        .or_else(|| Some(texto(entry, "base").to_string()).filter(|b| !b.is_empty()))
        .unwrap_or_else(|| format!("{sha}^"))
}

/// Interrupts the superseded dev's turn: the single `--detener` primitive
/// (`dev_worktree_descartar::detener`), shared, not duplicated.
pub(crate) fn detener(root: &Path, id: &str, git: &dyn Git) -> Result<(), String> {
    match crate::dev_worktree_descartar::detener(root, id, git) {
        relay_core::proceso::Detencion::Probada(_) => Ok(()),
        relay_core::proceso::Detencion::SinPrueba(razon) => {
            Err(format!("no se pudo detener el pedido {id}: {razon}"))
        }
    }
}

/// The base the red attributes to: what main had, not the previous attempt.
/// Not [`relay_git::base_de_trabajo`] alone: it prefers main itself when the
/// head merges onto it cleanly (the red is attributed to today's main), and
/// only falls back to the merge base.
fn base_de_main(git: &dyn Git, project: &Path, sha: &str, base: Option<&str>) -> Option<String> {
    let hallada = git
        .correr(
            project,
            &["merge-tree", "--write-tree", "--no-messages", MAIN, sha],
        )
        .ok()
        .and_then(|_| {
            git.correr(project, &["rev-parse", MAIN])
                .ok()
                .map(|s| s.trim().to_string())
        })
        .or_else(|| relay_git::base_de_trabajo(git, project, MAIN, sha))
        .filter(|s| s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()));
    hallada.or_else(|| base.map(str::to_string))
}

/// Tests of a red detail (`runner.tests_del_detalle`): at most three.
fn tests_del_detalle(detalle: &str) -> Vec<String> {
    detalle
        .split("tests fallidos:")
        .nth(1)
        .unwrap_or("")
        .split(',')
        .filter_map(|n| {
            let n = n.trim().replace(" > ", ".");
            (!n.is_empty()).then_some(n)
        })
        .take(3)
        .collect()
}

/// Receipt with `rojo_base` when the whole red already fails on main, else
/// `None` (`base_red.entregar_heredando`, native through `heredado`).
/// `registrar` records the delivery (worktree `completar` or the
/// queued-request registrar); the annotation on top is identical.
pub(crate) fn rojo_de_base(
    root: &Path,
    id: &str,
    entry: &Value,
    sha: &str,
    detalle: &str,
    fallos: &[String],
) -> Result<Option<Value>, String> {
    rojo_de_base_con(root, id, entry, sha, detalle, fallos, &|puerta| {
        completar(root, id, sha, puerta)
    })
}

/// `rojo_de_base` with a caller-provided delivery recorder (RETRY-CON-DEV-VIVO:
///
/// the queued-request lane records through its own registrar).
pub(crate) fn rojo_de_base_con(
    root: &Path,
    id: &str,
    entry: &Value,
    sha: &str,
    detalle: &str,
    fallos: &[String],
    registrar: &dyn Fn(&str) -> Result<Value, String>,
) -> Result<Option<Value>, String> {
    let project = PathBuf::from(texto(entry, "project"));
    let gestion = relay_config::gestion_declarada(&project);
    // ROJO-DEL-FLUJO, before the base run (a book read, no tests): a red
    // other tickets' dev runs share while main is green is not this dev's;
    // the delivery goes on and the merge gate's full suite judges it.
    if let Some(flujo) = relay_gate::evidencia::rojo_del_flujo(
        &relay_log::gate::rows_resumen_for(&gestion),
        texto(entry, "ticket"),
        fallos,
    ) {
        let puerta_txt = format!(
            "rojo del flujo (otros tickets fallan igual, main verde): {}",
            flujo.join(", ")
        );
        registrar(&puerta_txt)?;
        let mut datos = Map::new();
        datos.insert("rojo_flujo".into(), json!({"tests": flujo}));
        datos.insert("preexistente".into(), Value::String(puerta_txt));
        return Ok(Some(recibo_escritor::actualizar(
            root,
            id,
            &Cambio {
                a: None,
                datos,
                ..Cambio::default()
            },
            "relay-cli",
        )?));
    }
    let base = {
        let b = texto(entry, "base");
        (!b.is_empty()).then_some(b)
    };
    let mut pruebas: Vec<String> = fallos.to_vec();
    if pruebas.is_empty() {
        pruebas = tests_del_detalle(detalle);
    }
    if pruebas.is_empty() || base.is_none() {
        return Ok(None);
    }
    let tool = crate::raiz::raiz_repo().unwrap_or_else(|| project.clone());
    let pedido = match relay_gate::heredado::pedido(
        &project,
        &gestion,
        &tool,
        &base_de_main(&GitCli, &project, sha, base).unwrap_or_default(),
        &pruebas,
        relay_gate::tree::Disco::Maquina,
    ) {
        Ok(p) => p,
        Err(_) => return Ok(None),
    };
    if pedido.base.is_empty() {
        return Ok(None);
    }
    let en_base = relay_gate::heredado::fallan_en_base(&pedido, &GitCli);
    let heredados = relay_gate::heredado::heredados(&pruebas, en_base.as_ref());
    let Some(heredados) = heredados else {
        return Ok(None);
    };
    let puerta_txt = format!("gate rojo heredado de la base: {}", heredados.join(", "));
    registrar(&puerta_txt)?;
    let mut datos = Map::new();
    datos.insert(
        "rojo_base".into(),
        json!({"tests": heredados, "base": pedido.base}),
    );
    datos.insert(
        "preexistente".into(),
        Value::String(format!(
            "rojo heredado de la base: {}",
            heredados.join(", ")
        )),
    );
    Ok(Some(recibo_escritor::actualizar(
        root,
        id,
        &Cambio {
            a: None,
            datos,
            ..Cambio::default()
        },
        "relay-cli",
    )?))
}

/// Refuses a delivery when another live session works in this worktree: its
/// uncommitted writes, or commits it lands here, would reach the receipt.
/// Liveness is `reacciones::viveza_de`'s answer (via `sesion_viva_con`): a
/// running turn lives, and so does an idle session whose recorded dev
/// process still runs. A row that merely sits in the store does not count
/// (DEV-SIN-REVIVIR). The receipt's own session tree (children included)
/// never counts. Names the foreign sessions and the files (`porcelain` plus
/// `base..sha`), with the delivery refusal suffix. Without an observable
/// store there is nothing to compare against: the dirty check in `validate`
/// still guards.
fn rechazar_sesion_ajena(
    git: &dyn Git,
    root: &Path,
    entry: &Value,
    dir: &Path,
    base: &str,
    sha: &str,
) -> Result<(), String> {
    let sesion = texto(entry, "session").to_string();
    let Some(tienda) = relay_harness::sesion::Opencode::del_entorno(&relay_core::entorno::Sistema)
    else {
        return Ok(());
    };
    let propias: std::collections::HashSet<String> = if sesion.is_empty() {
        std::collections::HashSet::new()
    } else {
        relay_harness::sesion::arbol_sesiones(&tienda, &sesion)
            .into_iter()
            .collect()
    };
    let mismo = |otro: &str| {
        let a = relay_core::fs::canonical(std::path::Path::new(otro))
            .unwrap_or_else(|_| PathBuf::from(otro));
        let b = relay_core::fs::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
        !otro.is_empty() && a == b
    };
    // A session's launch record carries its registered dev process
    // (`dev: {pid, inicio}`): viveza_de needs it to keep an idle session
    // whose process still runs. A row with no record is asked as the
    // store's own session.
    let registros: std::collections::HashMap<String, Value> = relay_log::launches_at(root)
        .into_iter()
        .filter_map(|e| {
            let sid = e.get("session").and_then(Value::as_str)?.to_string();
            Some((sid, e))
        })
        .collect();
    let filas = relay_harness::tienda::no_archivadas(&tienda);
    let puerto = relay_engine::lanzador::encolar::PuertoHarness::new(root, Some(tienda));
    let ajenas: Vec<String> = filas
        .into_iter()
        .filter(|v| !v.id.is_empty() && !propias.contains(&v.id))
        .filter(|v| mismo(&v.directorio))
        .filter(|v| {
            let datos = registros.get(&v.id).cloned().unwrap_or_else(
                || json!({"session": v.id.as_str(), "harness": relay_harness::tienda::HARNESS}),
            );
            relay_engine::efectos_motor::sesion_viva_con(&puerto, &datos)
        })
        .map(|v| v.id)
        .collect();
    if ajenas.is_empty() {
        return Ok(());
    }
    let mut archivos: Vec<String> = git
        .correr(
            dir,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                ":!target/",
            ],
        )
        .map(|salida| {
            salida
                .lines()
                .filter_map(|l| l.trim_start().split_once(char::is_whitespace))
                .map(|(_, ruta)| ruta.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    if let Ok(salida) = git.correr(dir, &["diff", "--name-only", base, sha, "--"]) {
        archivos.extend(salida.lines().map(|l| l.trim().to_string()));
    }
    archivos.retain(|a| !a.is_empty());
    archivos.sort();
    archivos.dedup();
    Err(format!(
        "[regla:sesion-ajena] entrega rechazada: la sesión {} trabaja en este worktree; retira sus cambios o interrúmpela y repite. Archivos: {}. {SUFIJO}",
        ajenas.join(", "),
        archivos.join(", ")
    ))
}

/// Duplicate check (MAPA-DUPLICADOS-ENTREGA, GEMELOS-ANTES-DE-ENTREGAR):
/// runs `[mapa] duplicados` once over the diff, before the delivery is
/// recorded, and appends the outcome to the delivery report. Never prints,
/// so the short delivery summary (parsed as JSON by callers) stays intact.
/// `Err` names a new function with an existing twin, or a changed symbol
/// with callers, that the report does not answer; the caller prints it as a
/// warning (BUROCRACIA-DEV), the report already carries the outcome. Every failure mode is the engine's fail-open
/// `sin-config`/`fallo`/`timeout`/`vacio` line in the report plus the
/// measurement event in the tick log, never a refusal.
pub(crate) fn revisar_duplicados(
    root: &Path,
    entry: &Value,
    gestion: &Path,
    id: &str,
    sha: &str,
) -> Result<(), String> {
    let project = PathBuf::from(texto(entry, "project"));
    let cfg = relay_config::proyecto::leer(&project)
        .ok()
        .and_then(|c| c.mapa);
    let dir = texto(entry, "directory");
    let worktree = if dir.is_empty() {
        project.to_string_lossy().into_owned()
    } else {
        dir.to_string()
    };
    let base = base_de_entrega(&GitCli, &project, entry, sha);
    let resultado = relay_engine_lanzador::mapa::duplicados(cfg.as_ref(), &worktree, &base);
    relay_engine_lanzador::mapa::registrar(root, &resultado);
    // ALCANCE-SOMBRA (owner 2026-12-21): the delivery's scope from the
    // same diff, recorded only; the cap that blocks comes from these rows.
    if let Some(cambiados) = &resultado.cambiados {
        let globs = relay_engine::prefirma::globs_de(&project);
        let alcance =
            relay_engine::alcance::medir(cambiados, |r| relay_rules::red::es_test(r, &globs));
        relay_engine::alcance::registrar(root, id, sha, &alcance);
    }
    let ticket = relay_engine::launch_check::ticket_of(id, Some(texto(entry, "ticket")));
    let gestion_entry = texto(entry, "gestion");
    let gestion_ref = if gestion_entry.is_empty() {
        gestion
    } else {
        Path::new(gestion_entry)
    };
    let mut texto_reporte = String::new();
    if let Some(reporte) = relay_engine::delivery_check::report_of(gestion_ref, &ticket) {
        if let Ok(leido) = std::fs::read_to_string(&reporte) {
            let _ = std::fs::write(
                &reporte,
                relay_engine_lanzador::mapa::en_el_reporte(&leido, &resultado),
            );
            texto_reporte = leido;
        }
    }
    let pendientes =
        relay_engine_lanzador::mapa::gemelos_sin_porque(&texto_reporte, &resultado.gemelos);
    let comando = cfg
        .as_ref()
        .and_then(|c| c.duplicados.as_deref())
        .unwrap_or("");
    let mut motivos = Vec::new();
    if !pendientes.is_empty() {
        let pares: Vec<String> = pendientes.iter().map(|g| g.linea()).collect();
        motivos.push(format!(
            "`[mapa] duplicados` (`{comando}`) encontró {} función(es) nueva(s) con gemelo estructural: {}. \
             Reutiliza el gemelo, o agrega al reporte la sección `{}` con una línea por par (función nueva → gemelo: porqué)",
            pares.len(),
            pares.join("; "),
            relay_engine_lanzador::mapa::SECCION_GEMELOS
        ));
    }
    // LLAMADORES-AL-ENTREGAR: read from the same `[mapa] duplicados` output
    // as the twins (its `changed_symbols`), same report, one refusal for both.
    let sin = relay_engine::llamadores::sin_respuesta(&texto_reporte, &resultado.llamadores);
    motivos.extend(relay_engine::llamadores::rechazo(&sin));
    if motivos.is_empty() {
        return Ok(());
    }
    Err(format!(
        "[regla:mapas] aviso para la revisión: {}",
        motivos.join(". Además, ")
    ))
}

/// Delivery diff (MCVIEW-AUTOMATICO): runs the core's `mcview --diff` over
/// the delivered commit against its delivery base and leaves it in the
/// ticket report, where the PO reads it at signing. Fail-open: an absent,
/// slow or failing mcview only writes its motive and the delivery proceeds;
/// this step never refuses by itself.
pub(crate) fn revisar_diff(root: &Path, entry: &Value, gestion: &Path, id: &str, sha: &str) {
    let project = PathBuf::from(texto(entry, "project"));
    let base = base_de_entrega(&GitCli, &project, entry, sha);
    let dir = texto(entry, "directory");
    let resultado = match worktree_en_el_commit(&GitCli, dir, sha) {
        Some(worktree) => relay_engine_lanzador::mapa::diff_de_entrega(&worktree, &base),
        None if !Path::new(dir).is_dir() => {
            relay_engine_lanzador::mapa::ResultadoDiff::omitido("sin-worktree")
        }
        None => relay_engine_lanzador::mapa::ResultadoDiff::omitido("head-distinto"),
    };
    relay_engine_lanzador::mapa::registrar_diff(root, &resultado);
    let ticket = relay_engine::launch_check::ticket_of(id, Some(texto(entry, "ticket")));
    let gestion_entry = texto(entry, "gestion");
    let gestion_ref = if gestion_entry.is_empty() {
        gestion
    } else {
        Path::new(gestion_entry)
    };
    let Some(reporte) = relay_engine::delivery_check::report_of(gestion_ref, &ticket) else {
        return;
    };
    let Ok(leido) = std::fs::read_to_string(&reporte) else {
        return;
    };
    if let Err(e) = std::fs::write(
        &reporte,
        relay_engine_lanzador::mapa::diff_en_el_reporte(&leido, &resultado),
    ) {
        eprintln!(
            "entregar: el diff no queda en {} ({e}); la entrega sigue",
            reporte.display()
        );
    }
    // HECHOS-REGISTRO: primitive deviations new against the committed
    // baseline ride in the same map block the PO reads at signing.
    // Fail-open like the diff: only the motive line is written.
    let primitivas = match worktree_en_el_commit(&GitCli, dir, sha) {
        Some(worktree) => relay_engine_lanzador::mapa::primitivas_de_entrega(
            &worktree,
            relay_engine_lanzador::mapa::BASE_PRIMITIVAS,
        ),
        None if !Path::new(dir).is_dir() => {
            relay_engine_lanzador::mapa::ResultadoPrimitivas::omitido("mcview", "sin-worktree")
        }
        None => {
            relay_engine_lanzador::mapa::ResultadoPrimitivas::omitido("mcview", "head-distinto")
        }
    };
    relay_engine_lanzador::mapa::registrar_primitivas(root, &primitivas);
    let Ok(leido) = std::fs::read_to_string(&reporte) else {
        return;
    };
    if let Err(e) = std::fs::write(
        &reporte,
        relay_engine_lanzador::mapa::primitivas_en_el_reporte(&leido, &primitivas),
    ) {
        eprintln!(
            "entregar: los desvíos de primitiva no quedan en {} ({e}); la entrega sigue",
            reporte.display()
        );
    }
}

/// `dir` when it is the delivered commit's checkout (mcview reads the
/// working tree): the queued lane has no worktree, and a moved HEAD would
/// map another tree.
fn worktree_en_el_commit(git: &dyn Git, dir: &str, sha: &str) -> Option<String> {
    let dir = Path::new(dir);
    if !dir.is_dir() {
        return None;
    }
    let cabeza = git.correr(dir, &["rev-parse", "HEAD"]).ok()?;
    (cabeza.trim() == sha).then(|| dir.to_string_lossy().into_owned())
}

/// Marks a replaced attempt `superseded`: its `Devuelto` event fires through
/// the existing receipt primitive (`recibo_escritor`, never a bare table
/// write), naming the superseding order. The machine only walks to
/// `Devuelto` from a delivered-or-later state with a motive, so an attempt
/// still queued or working is left untouched (the error surfaces, nothing
/// is half-written: the primitive fails closed).
pub(crate) fn marcar_superado_previo(
    root: &Path,
    previo: &str,
    nuevo: &str,
    git: &dyn Git,
) -> Result<Value, String> {
    let mut datos = Map::new();
    datos.insert("superseded_by".into(), Value::String(nuevo.to_string()));
    datos.insert(
        "causa".into(),
        Value::String(format!(
            "reemplazado por el pedido {nuevo} (entrega más reciente)"
        )),
    );
    let escrito = recibo_escritor::actualizar(
        root,
        previo,
        &Cambio {
            a: Some("superseded".into()),
            datos,
            ..Cambio::default()
        },
        "relay-cli",
    )?;
    let _ = on_superseded(
        root,
        previo,
        git,
        Some(&relay_engine::recursos::puerto_real(root)),
    );
    Ok(escrito)
}

/// Enqueues the delivery gate (`merge_encolar::encolar_entrega`, the same
/// enqueue the motor runs); answers the short row.
pub(crate) fn encolar(root: &Path, id: &str, entry: &Value, sha: &str) -> Result<Value, String> {
    let gestion = relay_config::gestion_declarada(Path::new(texto(entry, "project")));
    let relay = relay_core::entorno::exe_actual().ok_or_else(|| "no current exe".to_string())?;
    let fila = encolar_entrega(root, &gestion, id, entry, sha, &relay)?;
    // Parity with `delivery.deliver`: the queued lane writes no receipt; the
    // gate worker projects `en_gate` on success.
    Ok(json!({"id": id, "status": "gate-encolado", "sha": sha,
              "gate_pedido": fila.id, "siguiente": "avisa a tu PM y termina; el veredicto del gate le llega al PM"}))
}

/// Shared tail of both delivery lanes (normal `entregar` and RETRY-CON-DEV-VIVO
/// `entregar --pedido <encolado> --commit <sha>`): idempotent SHA, duplicate
/// warning, cached-green/inline full gate or queued gate. `registrar`
/// records the delivery (worktree `completar` or the queued-request
/// registrar); the gate enqueue is identical for both.
/// (Lives here so `dev_worktree_entregar.rs` stays under the 400-line cap.)
pub(crate) fn remate_entrega(
    root: &Path,
    id: &str,
    entry: &Value,
    sha: &str,
    regate: Option<&str>,
    registrar: &dyn Fn(&str) -> Result<Value, String>,
) -> Result<Value, String> {
    let project = PathBuf::from(texto(entry, "project"));
    let gestion = relay_config::gestion_declarada(&project);
    let git = GitCli;
    if let Some(previo) = delivery::prior(root, id, sha)? {
        return Ok(previo);
    }
    // MAPA-DUPLICADOS-ENTREGA / GEMELOS-ANTES-DE-ENTREGAR: the single run,
    // before enqueue/complete so both lanes carry it; never in `--revisar`
    // (handled above).
    // BUROCRACIA-DEV (dueño 2026-12-21): twins and callers without an answer
    // warn; the report carries the section and the lenses judge it.
    if let Err(aviso) = revisar_duplicados(root, entry, &gestion, id, sha) {
        eprintln!("{aviso}");
    }
    // MCVIEW-AUTOMATICO: the diff against main lands in the report the PO
    // signs, fail-open (this step never refuses).
    revisar_diff(root, entry, &gestion, id, sha);
    let tree = git
        .correr(&project, &["rev-parse", &format!("{sha}^{{tree}}")])
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    let nombre = project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let vigente = if regate.is_none() {
        let filas = filas_verdes(&gestion, &nombre, &tree);
        evidencia::verde_vigente(&filas, &tree, "seleccion")
            .map(|f| serde_json::to_value(&f).unwrap_or(Value::Null))
    } else {
        None
    };
    let marca = regate.is_none() && puerta::already_green(&git, &project, &gestion, &tree);
    if vigente.is_some() || marca {
        if marca {
            let ticket = texto(entry, "ticket");
            let ticket = (!ticket.is_empty()).then(|| ticket.to_string());
            let destino = relay_git::MAIN_REF.to_string();
            let informe = puerta::full(
                &puerta::FullRequest {
                    project: project.clone(),
                    gestion: gestion.clone(),
                    head: sha.to_string(),
                    ticket,
                    pr: None,
                    gate_base: Some(destino),
                    class: clase_del_pedido(
                        root,
                        &gestion,
                        Some(texto(entry, "ticket")).filter(|s| !s.is_empty()),
                    )
                    .into(),
                    wait_s: 0.0,
                    stage: Some("entrega".into()),
                    reason: None,
                    regate: None,
                    sha_dev: None,
                    candados_ok: None,
                    seleccion_desde: None,
                    lote: None,
                    complete_suite: true,
                    disco: relay_gate::tree::Disco::Maquina,
                },
                &git,
                &crate::raiz::raiz_repo().unwrap_or_else(|| project.clone()),
            );
            match informe {
                Ok(rep) => {
                    print!("{}", rep.output);
                    match rep.outcome {
                        puerta::Outcome::Ok => {}
                        puerta::Outcome::Red { failures, detail } => {
                            if let Some(recibo) = rojo_de_base_con(
                                root, id, entry, sha, &detail, &failures, registrar,
                            )? {
                                return Ok(recibo);
                            }
                            return Err(format!(
                            "[regla:gate-entrega] entrega rechazada: gate en rojo sobre {}; no se escribe el recibo. \
                             Corrige y repite la entrega. {detail}",
                            &sha[..sha.len().min(12)]
                        ));
                        }
                        puerta::Outcome::Timeout { detail }
                        | puerta::Outcome::NoResults { detail } => {
                            if let Some(recibo) =
                                rojo_de_base_con(root, id, entry, sha, &detail, &[], registrar)?
                            {
                                return Ok(recibo);
                            }
                            return Err(format!(
                            "[regla:gate-entrega] entrega rechazada: gate en rojo sobre {}; no se escribe el recibo. \
                             Corrige y repite la entrega. {detail}",
                            &sha[..sha.len().min(12)]
                        ));
                        }
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        return registrar("gate verde");
    }
    encolar(root, id, entry, sha)
}

/// How a recorded delivery retires its origin (RETRY-CON-DEV-VIVO): the
/// worktree lane owns a launch record; the queued-request lane owns a
/// pending queue file that must leave the queue, so no dev launches for it.
pub(crate) enum Retiro {
    /// The launch record owns the request (normal `entregar`).
    Lanzado,
    /// `entregar --pedido <encolado> --commit <sha>`: `ruta_cola` is the
    /// pending queue file, removed after the delivered write, whose
    /// explicit `.delivery` route moves the row out of the queue. A launch
    /// record found at write time means a dev already claimed the order,
    /// and the delivery is refused.
    Encolado { ruta_cola: PathBuf },
}

/// Phase 2: revalidates the HEAD under the launch lock and writes the
/// receipt; idempotent per SHA. The inherited frontera violations always
/// travel empty (see the module docs): no AST runs in-process.
pub(crate) fn completar(
    root: &Path,
    id: &str,
    sha: &str,
    nombre_puerta: &str,
) -> Result<Value, String> {
    let git = GitCli;
    let entry = delivery::live_entry(entrada(root, id, &git)?)?;
    let project = PathBuf::from(texto(&entry, "project"));
    let dir = PathBuf::from(texto(&entry, "directory"));
    let base = texto(&entry, "base").to_string();
    let sha = delivery::resolve(&git, &project, sha)?;
    rechazar_sesion_ajena(&git, root, &entry, &dir, &base, &sha)?;
    {
        let _guardia = candado_lanzar(root)?;
        let cabeza = git
            .correr(&dir, &["rev-parse", "HEAD"])
            .map_err(|e| e.to_string())?;
        if cabeza.trim() != sha || sha == base {
            return Err("el HEAD cambió durante el gate; repite la entrega".to_string());
        }
        // Propagating form: rc 1 fails with the same text `correr` produced.
        // REWORK-BASE-MAIN: the same base a rebased head may deliver over
        // (a rebase onto main stays legitimate up to the write).
        match delivery::base_holds(&git, &project, &base, &sha) {
            true => {}
            false => {
                return Err(relay_git::Error::Git {
                    args: format!("merge-base --is-ancestor {base} {sha}"),
                    detalle: String::new(),
                }
                .to_string())
            }
        }
        if let Some(previo) = delivery::prior(root, id, &sha)? {
            return Ok(previo);
        }
    }
    registrar_entrega(root, id, &entry, &sha, nombre_puerta, Retiro::Lanzado)
}

/// Seeds the launch history of a queued request that never launched
/// (RETRY-CON-DEV-VIVO): the importer walks genesis to `Entregado`
/// (Lanzado + Arrancado + Entregado, fill-ins for the unknown
/// session/attempt) so the live delivered write below lands as the
/// payload restatement the machine demands (CONS-MAQUINA R2, the same
/// seed-then-stamp the launcher runs at launch). No-op when a projection
/// already exists (a dev claimed the order after the queue check, refused
/// by the caller).
fn sembrar_encolado(root: &Path, id: &str, entry: &Value, sha: &str) -> Result<(), String> {
    let pid = relay_core::ids::PedidoId::nuevo(id).map_err(|e| e.to_string())?;
    let mut base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    if relay_log::proyeccion::leer(&base, &pid)
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Ok(());
    }
    let mut doc = entry.as_object().cloned().unwrap_or_default();
    doc.insert("status".into(), Value::String("delivered".into()));
    doc.insert("commit".into(), Value::String(sha.to_string()));
    let ahora = relay_core::entorno::Sistema.ahora();
    let ahora_txt = ahora.as_str().to_string();
    relay_log::importar_recibo(
        &mut base,
        root,
        &pid,
        &Value::Object(doc),
        &ahora_txt,
        "relay-cli",
        &format!("entregar-encolado.siembra/{id}"),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Records a validated delivery: `[listo]` notice, `delivered` receipt,
/// resource release and supersede of previous attempts. Shared by the
/// worktree lane (`completar`, `Retiro::Lanzado`) and the queued-request
/// lane (`entregar --pedido <encolado> --commit <sha>`,
/// `Retiro::Encolado`), whose entry is the queue document plus its
/// resolved base.
pub(crate) fn registrar_entrega(
    root: &Path,
    id: &str,
    entry: &Value,
    sha: &str,
    nombre_puerta: &str,
    retiro: Retiro,
) -> Result<Value, String> {
    if let Some(previo) = delivery::prior(root, id, sha)? {
        return Ok(previo);
    }
    // ENTREGA-USO-MAPAS: the receipt is the last writer of a delivery, so the
    // check runs here too (the lanes run it earlier for `--revisar`); an
    // unreadable harness record travels as a note the PM can see.
    let project = PathBuf::from(texto(entry, "project"));
    let nota_mapas = if project.as_os_str().is_empty() {
        None
    } else {
        verificar_mapas(&project, entry, sha)?
    };
    let mut campos = Map::new();
    for k in [
        "project",
        "branch",
        "base",
        "gestion",
        "directory",
        "session",
    ] {
        if let Some(v) = entry.get(k) {
            campos.insert(k.into(), v.clone());
        }
    }
    campos.insert("commit".into(), Value::String(sha.to_string()));
    if nombre_puerta == "sin-diff" {
        // CAUSAS-Y-DESCARTE: an analysis-only delivery. The mark is how
        // the motor finds it later: its registrar rule skips marked
        // receipts (no PR ever opens) and its reconciler closes them
        // once the dev session has ended (`entregar` cannot close here:
        // it runs inside that live session).
        campos.insert("sin_diff".into(), Value::Bool(true));
    }
    if let Some(nota) = nota_mapas {
        campos.insert("mapas".into(), Value::String(nota));
    }
    let foto = relay_log::receipt_at(root, id);
    if let Err(e) = avisar_listo(root, entry, id, sha, nombre_puerta) {
        eprintln!("entregar: [listo] notice to the PM failed ({e}); delivery not recorded");
        return Err(e);
    }
    let vigente = match retiro {
        Retiro::Lanzado => recibo_escritor::actualizar(
            root,
            id,
            &Cambio {
                a: Some("delivered".into()),
                datos: campos,
                esperado: foto,
                ..Cambio::default()
            },
            "relay-cli",
        )?,
        Retiro::Encolado { ruta_cola } => {
            // A dev claimed the order after the queue check: deliver from
            // its worktree instead of recording over a live attempt.
            if relay_log::launches_at(root)
                .iter()
                .any(|e| texto(e, "id") == id)
            {
                return Err(format!(
                    "[regla:pedido-encolado] el pedido {id} ya salió de la cola hacia un dev; entrega desde su worktree con `entregar --pedido {id} --commit {sha}`"
                ));
            }
            let estado = foto
                .as_ref()
                .and_then(|d| d.get("status"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !matches!(
                relay_log::consultas::normalizar(estado),
                "encolado" | "pending"
            ) {
                return Err(format!(
                    "[regla:pedido-encolado] el pedido {id} cambió a «{estado}» mientras se validaba; repite `entregar --pedido {id} --commit {sha}`"
                ));
            }
            let ruta = relay_log::live_receipt_path(root, id);
            sembrar_encolado(root, id, entry, sha)?;
            let hecho = recibo_escritor::actualizar(
                root,
                id,
                &Cambio {
                    a: Some("delivered".into()),
                    datos: campos,
                    ruta: Some(ruta),
                    ..Cambio::default()
                },
                "relay-cli",
            )?;
            // The row already left the queue (explicit `.delivery` route);
            // retiring the pending file leaves no origin a dev could claim.
            std::fs::remove_file(&ruta_cola).map_err(|e| e.to_string())?;
            hecho
        }
    };
    tras_entregado(root, id, entry);
    Ok(vigente)
}

/// What follows every `delivered` write, whichever process wrote it (this
/// CLI, or the gate worker after a queued green): the idle dev's
/// processes and build dirs are released and earlier attempts of the
/// ticket are stopped and marked `superseded`.
pub(crate) fn tras_entregado(root: &Path, id: &str, entry: &Value) {
    let git = GitCli;
    let _ = on_delivered(
        root,
        id,
        &git,
        Some(&relay_engine::recursos::puerto_real(root)),
    );
    for prev in delivery::superseded(root, entry, id, &relay_log::launches_at(root)) {
        let pid = texto(&prev, "id").to_string();
        let viva = relay_log::receipt_at(root, &pid)
            .and_then(|r| r.get("status").and_then(Value::as_str).map(str::to_string))
            .is_some_and(|s| VIVOS.contains(&s.as_str()));
        if viva {
            if let Err(e) = detener(root, &pid, &git) {
                eprintln!("entregar: el intento previo {pid} no quedó detenido ({e})");
            }
        }
        if let Err(e) = marcar_superado_previo(root, &pid, id, &git) {
            eprintln!("entregar: el intento previo {pid} no queda superseded ({e})");
        }
    }
}

#[cfg(test)]
mod pruebas_marcar_superado {
    #![allow(clippy::expect_used)]
    use super::*;
    use relay_git::arbol::FalsoGit;
    use serde_json::json;

    const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn cambio(a: &str, sesion_o_nada: Option<&str>) -> Cambio {
        let mut datos = Map::new();
        datos.insert("intento".into(), Value::String("I-1".into()));
        datos.insert("base".into(), Value::String(BASE.into()));
        datos.insert("branch".into(), Value::String("dev/x".into()));
        datos.insert("ticket".into(), Value::String("T".into()));
        if let Some(s) = sesion_o_nada {
            datos.insert("session".into(), Value::String(s.into()));
        }
        Cambio {
            a: Some(a.to_string()),
            datos,
            ..Cambio::default()
        }
    }

    fn inbox() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join(".lanzar")).expect(".lanzar");
        (dir, root)
    }

    /// Walks `id` to `delivered` through the primitive (genesis `Lanzado`,
    /// then `Arrancado`, then `Entregado`): the shape a replaced attempt
    /// has when the retry delivers.
    fn sembrar_entregado(root: &Path, id: &str) {
        let mut d1 = Map::new();
        d1.insert("intento".into(), Value::String("I-1".into()));
        d1.insert("base".into(), Value::String(BASE.into()));
        d1.insert("branch".into(), Value::String("dev/x".into()));
        d1.insert("ticket".into(), Value::String("T".into()));
        let c1 = Cambio {
            a: Some("encolado".to_string()),
            datos: d1,
            ..Cambio::default()
        };
        recibo_escritor::actualizar(root, id, &c1, "test").expect("lanzado");
        let mut d2 = Map::new();
        d2.insert("session".into(), Value::String("s1".into()));
        let c2 = Cambio {
            a: Some("lanzado".to_string()),
            datos: d2,
            ..Cambio::default()
        };
        recibo_escritor::actualizar(root, id, &c2, "test").expect("arrancado");
        let mut d3 = Map::new();
        d3.insert("commit".into(), Value::String(HEAD.into()));
        let c3 = Cambio {
            a: Some("delivered".to_string()),
            datos: d3,
            ..Cambio::default()
        };
        recibo_escritor::actualizar(root, id, &c3, "test").expect("entregado");
    }

    fn estado_fila(root: &Path, id: &str) -> String {
        relay_log::receipt_at(root, id)
            .and_then(|r| r.get("status").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default()
    }

    fn eventos_devuelto(root: &Path, id: &str) -> i64 {
        let base = relay_log::conectar(&relay_log::ruta_db(root)).expect("db");
        base.query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND tipo = 'Devuelto'",
            [id],
            |f| f.get(0),
        )
        .unwrap_or(0)
    }

    #[test]
    fn el_previo_entregado_emite_devuelto_y_no_una_fila_suelta() {
        let (_tmp, root) = inbox();
        sembrar_entregado(&root, "P-1");
        let git = FalsoGit::default();
        let escrito = marcar_superado_previo(&root, "P-1", "P-2", &git).expect("supersede");
        assert_eq!(escrito["status"], json!("superseded"));
        assert_eq!(escrito["superseded_by"], json!("P-2"));
        assert_eq!(estado_fila(&root, "P-1"), "superseded");
        assert_eq!(eventos_devuelto(&root, "P-1"), 1);
    }

    #[test]
    fn el_previo_encolado_no_se_mueve_la_maquina_no_llega_a_devuelto() {
        let (_tmp, root) = inbox();
        let c = cambio("encolado", None);
        recibo_escritor::actualizar(&root, "P-1", &c, "test").expect("lanzado");
        let git = FalsoGit::default();
        let err = marcar_superado_previo(&root, "P-1", "P-2", &git).expect_err("sin Devuelto");
        assert!(err.contains("Devuelto"), "{err}");
        assert_eq!(estado_fila(&root, "P-1"), "encolado");
        assert_eq!(eventos_devuelto(&root, "P-1"), 0);
    }
}

#[cfg(test)]
mod pruebas_mapas {
    #![allow(clippy::expect_used)]
    use super::verificar_mapas_con;
    use relay_config::proyecto::MapasCfg;

    fn cfg() -> MapasCfg {
        MapasCfg {
            orientar: vec!["mcview --orient".into()],
            existe: vec!["mcview --exists".into()],
            ..MapasCfg::default()
        }
    }

    fn archivos(lista: &[&str]) -> Vec<String> {
        lista.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn sin_seccion_no_comprueba() {
        let mods = archivos(&["src/a.rs"]);
        assert_eq!(verificar_mapas_con(None, None, &mods, &mods), Ok(None));
        assert_eq!(
            verificar_mapas_con(Some(&MapasCfg::default()), Some(&[]), &mods, &mods),
            Ok(None),
            "una sección sin patrones no exige nada"
        );
    }

    #[test]
    fn con_seccion_y_sin_orientar_rechaza_nombrando_el_archivo() {
        let err = verificar_mapas_con(Some(&cfg()), Some(&[]), &archivos(&["src/a.rs"]), &[])
            .expect_err("sin orientar");
        assert!(err.contains("[regla:mapas]"), "{err}");
        assert!(err.contains("mcview --orient src/a.rs"), "{err}");
    }

    #[test]
    fn archivo_nuevo_sin_existe_rechaza() {
        let llamadas = archivos(&["bash mcview --orient src/a.rs"]);
        let err = verificar_mapas_con(
            Some(&cfg()),
            Some(&llamadas),
            &archivos(&["src/a.rs"]),
            &archivos(&["src/nuevo.rs"]),
        )
        .expect_err("sin existe");
        assert!(err.contains("[regla:mapas]"), "{err}");
        assert!(err.contains("mcview --exists src/nuevo.rs"), "{err}");
    }

    #[test]
    fn todo_presente_pasa_tambien_anidado_en_execute() {
        // The reader keeps the `execute` input, so a nested MCP call counts
        // like a top-level one.
        let llamadas = archivos(&[
            "execute {\"code\":\"await tools.mcview_orient({file: 'src/a.rs'})\"}",
            "bash mcview --exists src/nuevo.rs",
        ]);
        let mut c = cfg();
        c.orientar.push("mcview_orient".into());
        assert_eq!(
            verificar_mapas_con(
                Some(&c),
                Some(&llamadas),
                &archivos(&["src/a.rs"]),
                &archivos(&["src/nuevo.rs"]),
            ),
            Ok(None)
        );
    }

    #[test]
    fn registro_ilegible_pasa_con_nota() {
        let mods = archivos(&["src/a.rs"]);
        assert_eq!(
            verificar_mapas_con(Some(&cfg()), None, &mods, &mods),
            Ok(Some("sin registro".to_string()))
        );
    }
}
