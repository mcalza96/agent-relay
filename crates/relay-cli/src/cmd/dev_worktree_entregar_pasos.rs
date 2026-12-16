//! Phase 2 and the red-base lane of native `entregar` (RUST-ENTREGAR-NATIVO):
//! `completar` (receipt write, `[listo]` notice, supersede) and
//! `base_red.entregar_heredando` (receipt with `rojo_base` when the whole red
//! already fails on main). Same split as `relay_engine::cierre_pasos`.

#![forbid(unsafe_code)]

use relay_core::entorno::Reloj as _;
use relay_core::json::texto;
use relay_engine::consumidor::ahora_iso;
use relay_engine::delivery::{self};
use relay_engine::lanzamiento::entrada;
use relay_engine::merge_encolar::despertar_drenador;
use relay_engine::recursos::{on_delivered, on_superseded};
use relay_gate::{cola_io, delivery as puerta, evidencia};
use relay_git::arbol::{Git, GitCli};
use relay_request::lineas_descarte::candado_lanzar;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Suffix of every worktree delivery refusal (same literal as Python).
pub(crate) const SUFIJO: &str =
    "corrige en este worktree, haz commit y vuelve a entregar; no es una ronda nueva";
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

/// Class of the request (`focus.clase_ticket`): `bug` only with a validated
/// header, else `mejora` (same reader the merge queue uses).
pub(crate) fn clase_del_pedido(root: &Path, gestion: &Path, ticket: Option<&str>) -> String {
    let firmantes: Vec<String> = ["po", "tecnica"]
        .iter()
        .filter_map(|r| relay_engine::avisos_real::buzon_de_rol(root, r))
        .collect();
    let texto = ticket
        .and_then(|t| {
            std::fs::read_dir(gestion)
                .ok()?
                .flatten()
                .map(|e| e.path().join("tickets").join(format!("{t}.md")))
                .filter(|p| p.is_file())
                .min()
                .and_then(|p| std::fs::read_to_string(p).ok())
        })
        .unwrap_or_default();
    relay_board::focus::clase_ticket(&texto, &firmantes)
}

/// Ref the delivery lands on: the request's line branch, else main.
pub(crate) fn destino(root: &Path, entry: &Value) -> Result<String, String> {
    match texto(entry, "linea") {
        "" => Ok(MAIN.to_string()),
        linea => {
            let abs = if root.is_absolute() {
                root.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|c| c.join(root))
                    .map_err(|e| e.to_string())?
            };
            relay_request::lineas::leer(&abs, linea)
                .map(|fila| format!("refs/heads/{}", texto(&fila, "branch")))
        }
    }
}

/// The duplicate block of the report (MAPA-FIRMA-PO), as
/// [`relay_engine::mapa::bloque_del_reporte`] reads it: `entregar`
/// already ran the `[mapa] duplicados` command into the report
/// (`avisar_duplicados`), so this only copies that section — never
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
    relay_engine::mapa::bloque_del_reporte(texto_reporte.as_deref(), cfg.as_ref())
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
        relay: std::env::current_exe().ok(),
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
    let entry = relay_engine::lanzamiento::entrada(root, id, &GitCli)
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
        relay: std::env::current_exe().ok(),
    };
    if let Err(e) = relay_avisos::envio::enviar(root, &envio, &entorno) {
        eprintln!("entregar: PM notice for the refused delivery failed ({e}); the refusal stands");
    }
}

/// Interrupts the superseded dev's turn: the single `--detener` primitive
/// (`dev_worktree_descartar::detener`), shared, not duplicated.
pub(crate) fn detener(root: &Path, id: &str, git: &dyn Git) -> Result<(), String> {
    crate::dev_worktree_descartar::detener(root, id, git)
}

/// The base the red attributes to: what main had, not the previous attempt.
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
        .or_else(|| {
            git.correr(project, &["merge-base", MAIN, sha])
                .ok()
                .map(|s| s.trim().to_string())
        })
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
/// The receipt's own session tree (children included) never counts. Names
/// the foreign sessions and the files (`porcelain` plus `base..sha`), with
/// the delivery refusal suffix. Without an observable store there is nothing
/// to compare against: the dirty check in `validate` still guards.
fn rechazar_sesion_ajena(
    git: &dyn Git,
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
        let a = std::fs::canonicalize(otro).unwrap_or_else(|_| PathBuf::from(otro));
        let b = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        !otro.is_empty() && a == b
    };
    let ajenas: Vec<String> = relay_harness::tienda::vivas(&tienda)
        .into_iter()
        .filter(|v| !v.id.is_empty() && !propias.contains(&v.id))
        .filter(|v| mismo(&v.directorio))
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

/// Duplicate warning (MAPA-DUPLICADOS-ENTREGA): runs `[mapa] duplicados`
/// over the diff and appends the outcome to the delivery report. Never
/// refuses and never prints: a warning the gate does not judge, so the
/// short delivery summary (parsed as JSON by callers) stays intact. Every
/// failure mode is the engine's fail-open `sin-config`/`fallo`/`timeout`
/// line in the report plus the measurement event in the tick log.
pub(crate) fn avisar_duplicados(root: &Path, entry: &Value, gestion: &Path, id: &str) {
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
    let base = texto(entry, "base");
    let resultado = relay_engine::mapa::duplicados(cfg.as_ref(), &worktree, base);
    relay_engine::mapa::registrar(root, &resultado);
    let ticket = relay_engine::launch_check::ticket_of(id, Some(texto(entry, "ticket")));
    let gestion_entry = texto(entry, "gestion");
    let gestion_ref = if gestion_entry.is_empty() {
        gestion
    } else {
        Path::new(gestion_entry)
    };
    if let Some(reporte) = relay_engine::delivery_check::report_of(gestion_ref, &ticket) {
        if let Ok(texto_reporte) = std::fs::read_to_string(&reporte) {
            let _ = std::fs::write(
                &reporte,
                relay_engine::mapa::en_el_reporte(&texto_reporte, &resultado),
            );
        }
    }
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

/// Enqueues the delivery gate and wakes the drainer; answers the short row.
/// (Lives here so `dev_worktree_entregar.rs` stays under the 400-line cap.)
pub(crate) fn encolar(root: &Path, id: &str, entry: &Value, sha: &str) -> Result<Value, String> {
    let project = texto(entry, "project").to_string();
    let gestion = relay_config::gestion_declarada(Path::new(&project));
    let nombre = Path::new(&project)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ticket = texto(entry, "ticket");
    let ticket = if ticket.is_empty() {
        id.split("--").next().unwrap_or(id).to_string()
    } else {
        ticket.to_string()
    };
    let ahora_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let ahora_iso = ahora_iso();
    let abs: String = if Path::new(root).is_absolute() {
        root.to_string_lossy().into_owned()
    } else {
        std::env::current_dir()
            .map(|c| c.join(root).to_string_lossy().into_owned())
            .map_err(|e| e.to_string())?
    };
    let destino = destino(Path::new(&abs), entry)?;
    let mut extra = Map::new();
    extra.insert("encolado".into(), Value::String(ahora_iso.clone()));
    extra.insert("gate_base".into(), Value::String(destino.clone()));
    extra.insert("root".into(), Value::String(abs.clone()));
    extra.insert("request_id".into(), Value::String(id.to_string()));
    let hecho = cola_io::enqueue(
        &gestion,
        relay_gate::cola::Nuevo {
            proyecto: project.clone(),
            nombre,
            sha: Some(sha.to_string()),
            tipo: "entrega".into(),
            head: None,
            pr: None,
            ticket: Some(ticket.clone()),
            clase: Some(clase_del_pedido(Path::new(&abs), &gestion, Some(&ticket))),
            quien: Some(texto(entry, "pm"))
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            etapa: Some("entrega".into()),
            extra,
            ahora_ts,
            ahora_iso: ahora_iso.clone(),
        },
        &ahora_iso,
    )
    .map_err(|e| e.to_string())?;
    if let Some(dueno) = hecho.dueno_reemplazado {
        if let Ok(pid) = i32::try_from(dueno) {
            relay_core::proceso::terminar_arbol(pid);
        }
    }
    if let Ok(relay) = std::env::current_exe() {
        despertar_drenador(&gestion, &relay);
    }
    // Parity with `delivery.deliver`: the queued lane writes no receipt; the
    // gate worker projects `en_gate` on success.
    let fila = serde_json::to_value(&hecho.fila).map_err(|e| format!("gate row: {e}"))?;
    Ok(json!({"id": id, "status": "gate-encolado", "sha": sha,
              "gate_pedido": fila.get("id"), "siguiente": "avisa a tu PM y termina; el veredicto del gate le llega al PM"}))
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
    // MAPA-DUPLICADOS-ENTREGA: warning only, before enqueue/complete so
    // both lanes carry it; never in `--revisar` (handled above).
    avisar_duplicados(root, entry, &gestion, id);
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
            let destino = destino(root, entry)?;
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
                    ),
                    wait_s: 0.0,
                    stage: Some("entrega".into()),
                    reason: None,
                    regate: None,
                    sha_dev: None,
                    candados_ok: None,
                    seleccion_desde: None,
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
    rechazar_sesion_ajena(&git, &entry, &dir, &base, &sha)?;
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
    let git = GitCli;
    if let Some(previo) = delivery::prior(root, id, sha)? {
        return Ok(previo);
    }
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
    if let Some(linea) = entry.get("linea") {
        campos.insert("linea".into(), linea.clone());
    }
    campos.insert("commit".into(), Value::String(sha.to_string()));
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
            if relay_engine::proyeccion::recibos::leer_registro(root)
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
    let _ = on_delivered(
        root,
        id,
        &git,
        Some(&relay_engine::recursos::puerto_real(root)),
    );
    for prev in delivery::superseded(
        root,
        entry,
        id,
        &relay_engine::proyeccion::recibos::leer_registro(root),
    ) {
        let pid = texto(&prev, "id").to_string();
        let viva = relay_log::receipt_at(root, &pid)
            .and_then(|r| r.get("status").and_then(Value::as_str).map(str::to_string))
            .is_some_and(|s| VIVOS.contains(&s.as_str()));
        if viva {
            let _ = detener(root, &pid, &git);
        }
        if let Err(e) = marcar_superado_previo(root, &pid, id, &git) {
            eprintln!("entregar: el intento previo {pid} no queda superseded ({e})");
        }
    }
    Ok(vigente)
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
