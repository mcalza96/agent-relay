//! Queue file I/O: the lock, the read and the atomic rewrite of
//! `.sesiones/gate-cola.jsonl`, and `enqueue` on top of `cola::encolar`.
//!
//! Ports `_bloqueo`, `_escribir`, `gate_leer` and the body of `encolar` from
//! `scripts/gate/queue.py`. The decision (dedup, replacement, seq) stays in
//! `cola`; here only the file, the lock and the displaced row.

use serde_json::Value;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use relay_git::arbol::Git as _;

use crate::cola::{self, Entrada, Nuevo};
use crate::Error;

/// Queue file name under `.sesiones/`.
pub const COLA: &str = "gate-cola.jsonl";
/// Lock file name under `.sesiones/` (mutations only; reads never lock).
pub const BLOQUEO: &str = "gate-cola.lock";

fn io(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Io {
        path: path.display().to_string(),
        reason: e.to_string(),
    }
}

/// `<gestion>/.sesiones`, created when missing (through
/// [`relay_config::rutas::sesiones_de`], so a flag-shaped gestion is refused).
pub fn sesiones(gestion: &Path) -> Result<PathBuf, Error> {
    relay_config::rutas::sesiones_de(gestion).map_err(|e| io(gestion, e))
}

/// Every row of the queue; a missing file is an empty queue, blank lines and
/// non-object lines are skipped (same as `gate_leer`).
pub fn leer(gestion: &Path) -> Result<Vec<Entrada>, Error> {
    let ruta = gestion.join(".sesiones").join(COLA);
    let texto = match fs::read_to_string(&ruta) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io(&ruta, e)),
    };
    let mut filas = Vec::new();
    for linea in texto.lines().filter(|l| !l.trim().is_empty()) {
        let valor: Value = serde_json::from_str(linea).map_err(|e| Error::Json {
            reason: format!("{}: {e}", ruta.display()),
        })?;
        if valor.is_object() {
            let mut fila: Entrada = serde_json::from_value(valor).map_err(|e| Error::Json {
                reason: format!("{}: {e}", ruta.display()),
            })?;
            raiz_absoluta(gestion, &mut fila);
            filas.push(fila);
        }
    }
    Ok(filas)
}

/// An old row with a relative `root` resolves against the gestion, as
/// `gate_leer` does with `config.buzon` (realpath, or the joined path).
fn raiz_absoluta(gestion: &Path, fila: &mut Entrada) {
    let Some(root) = fila.resto.get("root").and_then(Value::as_str) else {
        return;
    };
    if root.is_empty() || Path::new(root).is_absolute() {
        return;
    }
    let unida = gestion.join(root);
    let resuelta = relay_core::fs::canonical(&unida).unwrap_or(unida);
    fila.resto
        .insert("root".into(), Value::from(resuelta.display().to_string()));
}

/// Atomic rewrite (temp file, fsync, rename); the caller holds the lock.
pub fn escribir(gestion: &Path, filas: &[Entrada]) -> Result<(), Error> {
    let dir = sesiones(gestion)?;
    let ruta = dir.join(COLA);
    let tmp = dir.join(format!("{COLA}.tmp-{}", std::process::id()));
    let mut archivo = File::create(&tmp).map_err(|e| io(&tmp, e))?;
    for fila in filas {
        let linea = serde_json::to_string(fila).map_err(|e| Error::Json {
            reason: e.to_string(),
        })?;
        writeln!(archivo, "{linea}").map_err(|e| io(&tmp, e))?;
    }
    archivo.sync_all().map_err(|e| io(&tmp, e))?;
    fs::rename(&tmp, &ruta).map_err(|e| io(&ruta, e))
}

/// Runs `f` under the queue's exclusive file lock.
pub fn con_bloqueo<T>(gestion: &Path, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let ruta = sesiones(gestion)?.join(BLOQUEO);
    let candado = relay_core::fs::lock_path(&ruta).map_err(|e| io(&ruta, e))?;
    let salida = f();
    let _ = candado.unlock();
    salida
}

/// What `enqueue` leaves: the live row and the pid owning the displaced one.
#[derive(Debug, Clone, PartialEq)]
pub struct Encolada {
    /// The live row for this request (new or the existing duplicate).
    pub fila: Entrada,
    /// Owner pid of the displaced running delivery, to kill.
    pub dueno_reemplazado: Option<i64>,
}

/// The report of `ticket` (`<epic>/reports/<ticket>.md`), when the ticket
/// file itself is on disk under the gestion.
fn report_path_of(gestion: &Path, ticket: &str) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(gestion)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("tickets").join(format!("{ticket}.md")))
        .filter(|path| path.is_file())
        .collect();
    found.sort();
    let ticket_path = found.into_iter().next()?;
    Some(
        ticket_path
            .parent()?
            .parent()?
            .join("reports")
            .join(ticket_path.file_name()?),
    )
}

/// MAQUINA-CONTRATO-C: an entrega row whose ticket is locatable in the
/// gestion must carry a report with a valid `## Transiciones` section —
/// but only when the row's project opted in (see
/// [`relay_config::project_requires_transitions`], the one opt-in reader
/// shared with `registrar-pr`). Merge rows are never re-checked
/// here: `registrar-pr` already covered them at registration time, so an
/// already-registered PR enqueues its merge row untouched. A ticket with
/// no file on disk (legacy/test rows) keeps the old behavior — the same
/// precedent as `delivery_check::report_of` in the engine.
fn require_transitions(gestion: &Path, nuevo: &Nuevo) -> Result<(), Error> {
    if nuevo.tipo != "entrega" {
        return Ok(());
    }
    if !relay_config::project_requires_transitions(Path::new(&nuevo.proyecto)) {
        return Ok(());
    }
    let Some(ticket) = nuevo.ticket.as_deref().filter(|t| !t.is_empty()) else {
        return Ok(());
    };
    let Some(report) = report_path_of(gestion, ticket) else {
        return Ok(());
    };
    let shown = report.display().to_string();
    let bytes = fs::read(&report).ok();
    let text = bytes
        .as_ref()
        .map(|raw| String::from_utf8_lossy(raw).into_owned());
    let corto: Option<String> = nuevo
        .sha
        .as_deref()
        .map(|sha| sha.chars().take(8).collect());
    let maquina = nuevo.sha.as_deref().and_then(|sha| {
        relay_git::arbol::maquina_del_commit(
            &relay_git::arbol::GitCli,
            Path::new(&nuevo.proyecto),
            sha,
        )
    });
    // REPORTE-SECCIONES-GENERADAS: the project opted in above, but
    // `## Transiciones` is only demanded when the delivered diff touches
    // the state-machine files — the same narrowing `entregar` applies, so
    // a report it accepted is not refused here. A diff that cannot be
    // read (no sha, broken repo) stays fail-closed: demanded, as before.
    let exige_transiciones = match nuevo.sha.as_deref().and_then(|sha| {
        relay_git::arbol::GitCli
            .correr(
                Path::new(&nuevo.proyecto),
                &["diff", "--name-only", &format!("origin/main...{sha}")],
            )
            .ok()
    }) {
        Some(salida) => {
            let archivos: Vec<String> = salida
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect();
            relay_core::maquina::toca_maquina(&archivos)
        }
        None => true,
    };
    let problems = cola::report_problems(
        text.as_deref(),
        &shown,
        corto.as_deref(),
        exige_transiciones,
        maquina.as_deref(),
    );
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Error::Payload(format!("gate: {}", problems.join("\n"))))
    }
}

/// Enqueues under the lock and rewrites the file. A delivery row `cola`
/// displaced gets `fin = ahora_iso`; its owner pid is returned so
/// the caller kills it after the lock is released.
pub fn enqueue(gestion: &Path, nuevo: Nuevo, ahora_iso: &str) -> Result<Encolada, Error> {
    require_transitions(gestion, &nuevo)?;
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let salida = cola::encolar(&mut filas, nuevo)?;
        let mut dueno_reemplazado = None;
        if let Some(reemplazo) = salida.reemplazo {
            dueno_reemplazado = reemplazo.resto.get("dueno").and_then(Value::as_i64);
            if let Some(fila) = filas.iter_mut().find(|p| p.id == reemplazo.id) {
                fila.resto.insert("fin".into(), Value::from(ahora_iso));
            }
        }
        escribir(gestion, &filas)?;
        Ok(Encolada {
            fila: filas[salida.indice].clone(),
            dueno_reemplazado,
        })
    })
}

/// What `withdraw` leaves: the withdrawn ids and the owners of the running
/// ones, which the caller kills after the lock is released.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Retiradas {
    /// Ids of the live rows taken out of the queue.
    pub ids: Vec<String>,
    /// Owner pids of the withdrawn rows that were running.
    pub duenos: Vec<i64>,
}

/// Takes a request's live rows out of the queue under the lock.
pub fn withdraw(gestion: &Path, root: Option<&str>, request_id: &str) -> Result<Retiradas, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let antes = filas.clone();
        let ids = crate::cola_estado::retirar(&mut filas, root, request_id);
        let duenos = antes
            .iter()
            .filter(|p| ids.contains(&p.id) && p.estado == "corriendo")
            .filter_map(|p| p.resto.get("dueno").and_then(Value::as_i64))
            .collect();
        escribir(gestion, &filas)?;
        Ok(Retiradas { ids, duenos })
    })
}

/// Puts a red merge on hold (ROJO-ATRIBUIDO) under the lock; `fin` is the
/// hold time. False when the id is not in the queue (nothing is written).
pub fn wait(
    gestion: &Path,
    id: &str,
    main_sha: &str,
    tests: Vec<String>,
    ahora_iso: &str,
) -> Result<bool, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let Some(i) = crate::cola_estado::esperar(&mut filas, id, main_sha, tests) else {
            return Ok(false);
        };
        filas[i].resto.insert("fin".into(), Value::from(ahora_iso));
        escribir(gestion, &filas)?;
        Ok(true)
    })
}

/// Claims the next queued row under the lock and marks it `corriendo` with
/// the drainer's pid. The order is `cola::orden_por_defecto`; under high load
/// (`entregas_primero`) deliveries go before merges, the rest unchanged.
/// Rows still inside their retry wait (`no_antes_de` in the future,
/// GATE-FETCH-ESPERA) are skipped: they keep their turn, they are not claimed.
pub fn claim(
    gestion: &Path,
    concurrencia: usize,
    carril: usize,
    entregas_primero: bool,
    drenador: i64,
) -> Result<Option<Entrada>, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let ahora = relay_core::entorno::epoch_now();
        let mut orden = cola::orden_por_defecto(&filas);
        if entregas_primero {
            let es_merge = |id: &String| filas.iter().any(|p| &p.id == id && p.tipo == "merge");
            let (merges, entregas): (Vec<String>, Vec<String>) =
                orden.into_iter().partition(|id| es_merge(id));
            orden = entregas.into_iter().chain(merges).collect();
        }
        let Some(i) = cola::reclamar(&mut filas, &orden, concurrencia, carril, ahora) else {
            return Ok(None);
        };
        filas[i]
            .resto
            .insert("drenador".into(), Value::from(drenador));
        escribir(gestion, &filas)?;
        Ok(Some(filas[i].clone()))
    })
}

/// Starts the child of a running row and writes its pid as the owner, both
/// under one lock: the child claims its row under the same lock, so it never
/// reads the row before its own pid is there and leaves without running.
/// A child that cannot start, or a row no longer running, writes nothing.
pub fn lanzar_con_dueno(
    gestion: &Path,
    id: &str,
    lanzar: impl FnOnce() -> Result<u32, String>,
) -> Result<Result<u32, String>, Error> {
    con_bloqueo(gestion, || {
        let pid = match lanzar() {
            Ok(pid) => pid,
            Err(motivo) => return Ok(Err(motivo)),
        };
        let mut filas = leer(gestion)?;
        if let Some(fila) = filas
            .iter_mut()
            .find(|p| p.id == id && p.estado == "corriendo")
        {
            fila.resto.insert("dueno".into(), Value::from(pid));
            escribir(gestion, &filas)?;
        }
        Ok(Ok(pid))
    })
}

/// Whether a signature for `pr` over `head` is already recorded
/// (FIRMA-REENCOLA-MERGE): a signing role over the exact head.
/// FUENTE-UNICA-S6: the union of the
/// signature `Approved` events and the frozen file rows ([`relay_log::firmas_todas`]),
/// so a writer-created base missing the legacy rows still sees them.
#[must_use]
pub fn hay_firma(gestion: &Path, pr: u64, head: &str) -> bool {
    relay_log::firmas_todas(
        relay_log::connect_if_present(&relay_log::ruta_db(&gestion.join("inbox"))).as_ref(),
        gestion,
    )
    .iter()
    .any(|v| {
        v.get("pr")
            .and_then(|n| n.as_u64().or_else(|| n.as_i64().map(|i| i as u64)))
            == Some(pr)
            && v.get("sha").and_then(Value::as_str) == Some(head)
            && v.get("por")
                .and_then(Value::as_str)
                .is_some_and(|p| p == "po" || p == "tecnica")
    })
}

/// Harvest the registered book verdicts over `interrumpido` rows (GATE-COSECHA
/// over the book): a verdict row for the request's exact tree lifts the stale
/// `interrumpido`. Only rewrites when something was harvested.
pub fn cosechar(gestion: &Path) -> Result<Vec<(String, String)>, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        let libro = leer_libro(gestion)?;
        let hechos = crate::cola_estado::cosechar(&mut filas, &libro);
        if !hechos.is_empty() {
            escribir(gestion, &filas)?;
        }
        Ok(hechos)
    })
}

/// Every book row (the recorded gate events); an absent database is an
/// empty book.
fn leer_libro(gestion: &Path) -> Result<Vec<Value>, Error> {
    Ok(relay_log::gate::rows_for(gestion))
}

/// Leaves the run's verdict on its row (REGISTRO-MINIMO) under the lock.
/// False when the id is not in the queue (nothing is written).
pub fn record_verdict(
    gestion: &Path,
    id: &str,
    estado: &str,
    detalle: &str,
    ts: f64,
) -> Result<bool, Error> {
    con_bloqueo(gestion, || {
        let mut filas = leer(gestion)?;
        if cola::anotar_veredicto(&mut filas, id, estado, detalle, ts).is_none() {
            return Ok(false);
        }
        escribir(gestion, &filas)?;
        Ok(true)
    })
}
