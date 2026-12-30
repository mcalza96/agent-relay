//! `relay gate tests-avisar <gestion> [--dias N]`.
//!
//! Tells each project's PO which of its tests earn attention, with data:
//! one `[encargo]` with `--objeto` per flaky test, and one plain notice per
//! slow test, which opens no commitment (nothing is due, nothing escalates).
//! Thresholds come from the registered checkout's `[gate_tests]`
//! (`proyecto.toml`), defaults rule otherwise. The mailbox is the one that merges
//! (`relay_config::rutas::po_que_mergea`), never a flag. A test with an open
//! `[encargo]` never repeats; objects whose test stops showing up close in
//! the same pass.
//!
//! Nobody runs this by hand on a schedule: the close of every gate run
//! (`gate_cola ejecutar`, see `gate_ejecutar`) fires [`tras_cierre`], which
//! runs this same pass best-effort over the recorded rows.

use relay_avisos::envio::Envio;
use relay_core::entorno::{Reloj, Sistema};
use relay_engine::avisos_real::EntornoReal;
use relay_observe::metricas::fecha::Ts;
use relay_observe::metricas::gate_tests::{self, Thresholds};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const VALUE_FLAGS: &[&str] = &["--dias"];

const USO: &str = "usage: relay gate tests-avisar <gestion> [--dias N]";

/// Days of history the automatic pass after each gate run close covers.
const DIAS_AUTO: i64 = 7;

/// Checkout registered for `gestion` through the projects registry
/// (`casa/proyectos.toml`, via `relay_config::rutas::repo_de_registro`).
/// `casa` overrides the machine registry dir (tests); `None` resolves it
/// from the environment like every other caller.
fn repo_para_en(gestion: &Path, casa: Option<&Path>) -> Option<PathBuf> {
    let casa = match casa {
        Some(c) => c.to_path_buf(),
        None => relay_core::entorno::agent_relay_dir()?,
    };
    let repo = relay_config::rutas::repo_de_registro(gestion, &casa)?;
    let repo = PathBuf::from(&repo);
    repo.is_dir().then_some(repo)
}

/// Mailbox the notices go to: the one that merges, read from the registered
/// checkout's project config; the historic `PO` when no checkout is
/// registered for the gestion.
fn po_para_en(gestion: &Path, casa: Option<&Path>) -> (String, Option<PathBuf>) {
    match repo_para_en(gestion, casa) {
        Some(repo) => {
            let repo_s = repo.to_string_lossy().into_owned();
            (
                relay_config::rutas::po_que_mergea(&repo_s),
                Some(PathBuf::from(repo_s)),
            )
        }
        None => (relay_config::po_de_en(gestion), None),
    }
}

/// Thresholds of the registered checkout's `[gate_tests]`; defaults when
/// the checkout is missing or its config cannot be read. The note names the
/// fallback so the run log says so.
fn thresholds_de(repo: Option<&Path>) -> (Thresholds, Option<String>) {
    let Some(repo) = repo else {
        return (
            Thresholds::default(),
            Some("no registered checkout; defaults".to_string()),
        );
    };
    match relay_config::proyecto::leer(repo) {
        Ok(cfg) => match cfg.gate_tests {
            Some(section) => (Thresholds::from(&section), None),
            None => (Thresholds::default(), None),
        },
        Err(e) => (
            Thresholds::default(),
            Some(format!("cannot read {}: {e}; defaults", repo.display())),
        ),
    }
}

/// Test an open `gate-test:<project>:<test>` object stands for: the
/// evidence the aviso itself recorded first, then the object's own suffix
/// (legacy rows carry no evidence).
fn prueba_del_objeto(
    objeto: &str,
    filas: &[relay_log::compromiso::Encargo],
    evidencia: Option<&gate_tests::AvisoAbierto>,
) -> Option<String> {
    if let Some(prueba) = evidencia.and_then(|a| a.prueba.clone()) {
        return Some(prueba);
    }
    for fila in filas {
        let aviso = gate_tests::AvisoAbierto::de_hechos(objeto, fila.hechos.as_deref());
        if let Some(prueba) = aviso.prueba {
            return Some(prueba);
        }
    }
    let resto = objeto.strip_prefix(gate_tests::OBJECT_PREFIX)?;
    resto
        .split_once(':')
        .map(|(_, prueba)| prueba.to_string())
        .filter(|prueba| !prueba.is_empty())
}

/// Runs the notice pass over `gestion`; returns the process exit code.
/// `casa` overrides the registry dir (tests). `callado` keeps the per-run
/// chatter down for the automatic pass after each gate close: notes and
/// errors still print, the per-notice lines and the empty summary do not.
/// `git` is the seam: production passes the CLI, tests a double that counts
/// or scripts every call.
pub(crate) fn pasar(
    gestion: &Path,
    dias: i64,
    casa: Option<&Path>,
    callado: bool,
    git: &dyn relay_git::Git,
) -> i32 {
    let (po, repo) = po_para_en(gestion, casa);
    let (thresholds, note) = thresholds_de(repo.as_deref());
    if let Some(note) = &note {
        println!("tests-avisar: {note}");
    }
    let ahora = Ts::parse(Sistema.ahora().as_str());
    let Some(ahora) = ahora else {
        eprintln!("tests-avisar: clock without a date");
        return 1;
    };
    let ventana = relay_observe::metricas::Ventana::nueva(dias, ahora);
    let gates: Vec<relay_observe::metricas::fuentes::Gate> = relay_log::gate::rows_for(gestion)
        .into_iter()
        .map(|dato| relay_observe::metricas::fuentes::Gate {
            ts: dato.get("inicio").and_then(Ts::de_valor),
            dato,
        })
        .collect();
    // The pass memory, in the event store that already exists: the touch
    // resolved per bare name with the tip that resolved it, ancestry answers
    // (immutable), and the last gate id folded in. Only rows after that id
    // are folded, and a name already resolved at this tip never runs git.
    let punta = repo
        .as_deref()
        .and_then(|r| git.correr(r, &["rev-parse", "HEAD"]).ok())
        .map_or_else(String::new, |s| s.trim().to_string());
    let mut memoria_toques = gate_tests::MemoriaToques::de_texto(
        &relay_log::estado::leer(gestion, gate_tests::CLAVE_MEMORIA).unwrap_or_default(),
    );
    memoria_toques.ubicar(&punta);
    if let Some(repo) = repo.as_deref() {
        let desde = relay_log::ts_utc(&ventana.inicio.iso());
        let nuevas =
            relay_log::gate::rows_resumen_tras(gestion, &desde, memoria_toques.ultimo_id());
        memoria_toques.adelantar(git, repo, &nuevas);
    }
    let reports =
        gate_tests::analyze_con(&gates, &ventana, git, repo.as_deref(), &mut memoria_toques);
    if memoria_toques.sucia() {
        let _ = relay_log::estado::guardar(
            gestion,
            gate_tests::CLAVE_MEMORIA,
            &memoria_toques.a_texto(),
        );
    }
    let mut thresholds_map: BTreeMap<String, Thresholds> = BTreeMap::new();
    for report in &reports {
        thresholds_map
            .entry(report.project.clone())
            .or_insert(thresholds);
    }
    let inbox = relay_core::inbox::resolve_inbox(gestion);
    let base = match relay_log::conectar(&relay_log::ruta_db(&inbox)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("tests-avisar: no notice database: {e}");
            return 1;
        }
    };
    let ts = ventana.fin.iso();
    // The rows still open on gate-test objects, grouped by object: the pass
    // keeps at most one per object.
    let mut abiertas: BTreeMap<String, Vec<relay_log::compromiso::Encargo>> = BTreeMap::new();
    for e in relay_log::compromiso::abiertos(&base).unwrap_or_default() {
        if let Some(objeto) = e
            .objeto
            .clone()
            .filter(|o| o.starts_with(gate_tests::OBJECT_PREFIX))
        {
            abiertas.entry(objeto).or_default().push(e);
        }
    }
    // Evidence already announced, from every row in the window (open or
    // closed): a green ends the aviso, but the runs it named were told, and
    // the next pass must not call them fresh again.
    let mut memoria: BTreeMap<String, gate_tests::AvisoAbierto> = BTreeMap::new();
    for e in relay_log::compromiso::filas_con_objeto(&base, gate_tests::OBJECT_PREFIX)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| Ts::parse(&e.abierta_ts).is_some_and(|t| t >= ventana.inicio))
    {
        let Some(objeto) = e.objeto.as_deref() else {
            continue;
        };
        let aviso = gate_tests::AvisoAbierto::de_hechos(objeto, e.hechos.as_deref());
        if aviso.prueba.is_none() && aviso.corridas.is_empty() {
            continue;
        }
        memoria
            .entry(objeto.to_string())
            .or_insert_with(|| gate_tests::AvisoAbierto::solo_objeto(objeto))
            .absorber(&aviso);
    }
    // Legacy rows carry no evidence: while one stays open, the object alone
    // suppresses the notice, like before.
    let mut abiertos = memoria.clone();
    for (objeto, filas) in &abiertas {
        if filas.iter().any(|e| {
            let aviso = gate_tests::AvisoAbierto::de_hechos(objeto, e.hechos.as_deref());
            aviso.prueba.is_none() && aviso.corridas.is_empty()
        }) {
            abiertos
                .entry(objeto.clone())
                .or_insert_with(|| gate_tests::AvisoAbierto::solo_objeto(objeto));
        }
    }
    // A green verdict after the aviso ends every row of its object (old
    // re-sends left several open); the evidence memory keeps the same runs
    // from re-opening it on the next pass.
    let mut verdes: BTreeSet<String> = BTreeSet::new();
    let mut closed = 0;
    for (objeto, filas) in &abiertas {
        let con_evidencia = filas.iter().any(|e| {
            gate_tests::AvisoAbierto::de_hechos(objeto, e.hechos.as_deref())
                .prueba
                .is_some()
        });
        if !con_evidencia {
            continue;
        }
        let verde = filas
            .iter()
            .find_map(|e| match relay_log::compromiso::movimiento(&base, e) {
                Ok(relay_log::compromiso::Movimiento::Hecho(cierre)) => Some(cierre),
                _ => None,
            });
        let Some(cierre) = verde else {
            continue;
        };
        for e in filas {
            if relay_log::compromiso::cerrar(&base, &e.para, &e.id, &cierre, &ts).unwrap_or(false) {
                closed += 1;
            }
        }
        verdes.insert(objeto.clone());
        if !callado {
            println!("closed {objeto}");
        }
    }
    // A test that no longer exists can never turn green, so the sweep
    // above never closes it: close its open rows here, on the same
    // criterion the analysis discounts it by (`ya_no_existe` — a git
    // error answers false and closes nothing). Runs before the sends and
    // the stale sweep below, which re-read the open rows and so find
    // these already closed, with this motive kept.
    let mut borrados: BTreeSet<String> = BTreeSet::new();
    if let Some(repo) = repo.as_deref() {
        // Objects this pass's reports still earn are not swept: a flaky
        // one was just counted under today's git answer (a definitively
        // deleted test's failures no longer count, so it cannot be
        // current), and asking after the rest would put slow-only tests —
        // which the analysis never resolves — on git every pass.
        let mut actuales: BTreeSet<String> = BTreeSet::new();
        for report in &reports {
            let thresholds = thresholds_map
                .get(&report.project)
                .copied()
                .unwrap_or_default();
            for notice in gate_tests::plan(report, &thresholds, &BTreeMap::new()) {
                actuales.insert(notice.object());
            }
        }
        for (objeto, filas) in &abiertas {
            if verdes.contains(objeto) || actuales.contains(objeto) {
                continue;
            }
            let Some(prueba) = prueba_del_objeto(objeto, filas, memoria.get(objeto)) else {
                continue;
            };
            if !memoria_toques.ya_no_existe(git, repo, &prueba) {
                continue;
            }
            for e in filas {
                if relay_log::compromiso::cerrar(&base, &e.para, &e.id, "test ya no existe", &ts)
                    .unwrap_or(false)
                {
                    closed += 1;
                }
            }
            borrados.insert(objeto.clone());
            if !callado {
                println!("closed {objeto}");
            }
        }
        if memoria_toques.sucia() {
            let _ = relay_log::estado::guardar(
                gestion,
                gate_tests::CLAVE_MEMORIA,
                &memoria_toques.a_texto(),
            );
        }
    }
    let open: BTreeSet<String> = abiertas.keys().cloned().collect();
    let entorno = EntornoReal {
        root: inbox.clone(),
        relay: crate::inbox::relay_para_despertar(),
    };
    let enviar = |notice: &gate_tests::Notice| {
        let envio = Envio {
            // An `[encargo]` to the PO asking for the fix: the decision
            // class is the one the PO mailbox admits.
            clase: "decision",
            remitente: "gate-cola",
            texto: &notice.message(),
            ticket: None,
            pr: None,
            pm: Some(&po),
            objeto: Some(&notice.object()),
            head: None,
            hecho: None,
        };
        relay_avisos::envio::enviar(&inbox, &envio, &entorno)
    };
    let mut sent = 0;
    let mut enviados: BTreeSet<String> = BTreeSet::new();
    for report in &reports {
        let thresholds = thresholds_map
            .get(&report.project)
            .copied()
            .unwrap_or_default();
        for notice in gate_tests::plan(report, &thresholds, &abiertos) {
            let objeto = notice.object();
            match enviar(&notice) {
                Ok(Some(mid)) => {
                    let _ = relay_log::compromiso::abrir(
                        &base,
                        &po,
                        &mid,
                        "gate-cola",
                        &ts,
                        Some(&objeto),
                        relay_log::compromiso::PLAZO_SECS,
                    );
                    // The evidence this notice went out for: the next pass
                    // re-sends only on new runs, never on the same set.
                    if let Some(encargo) =
                        relay_log::compromiso::obtener(&base, &po, &mid).unwrap_or(None)
                    {
                        if let Some(flaky) = report.flaky.iter().find(|f| f.name == notice.test) {
                            let abierto = gate_tests::AvisoAbierto {
                                objeto: notice.object(),
                                prueba: Some(notice.test.clone()),
                                corridas: flaky.trees.iter().cloned().collect(),
                            };
                            let _ = relay_log::compromiso::fijar_hechos(
                                &base,
                                &encargo,
                                &abierto.hechos(),
                            );
                        }
                    }
                    // One open per object: the new aviso replaces whatever
                    // was open on it (older re-sends).
                    let viejas: Vec<(String, String)> = abiertas
                        .get(&objeto)
                        .map(|filas| {
                            filas
                                .iter()
                                .map(|e| (e.para.clone(), e.id.clone()))
                                .collect()
                        })
                        .unwrap_or_default();
                    for (para, id) in viejas {
                        if para == po && id == mid {
                            continue;
                        }
                        if relay_log::compromiso::cerrar(
                            &base,
                            &para,
                            &id,
                            &format!("reemplazado por {mid}"),
                            &ts,
                        )
                        .unwrap_or(false)
                        {
                            closed += 1;
                        }
                    }
                    enviados.insert(objeto.clone());
                    if !callado {
                        println!("sent {mid} {objeto}");
                    }
                    sent += 1;
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("tests-avisar: could not notify {}: {e}", notice.object());
                    return 1;
                }
            }
        }
    }
    // Slow tests: told once, remembered in the pass memory and forgotten when
    // the window no longer shows them slow. No commitment is opened.
    let mut lentas: BTreeSet<String> = BTreeSet::new();
    for report in &reports {
        let thresholds = thresholds_map
            .get(&report.project)
            .copied()
            .unwrap_or_default();
        for objeto in gate_tests::slow_objects(report, &thresholds) {
            // A row an earlier version opened (no evidence on it) already
            // told this test; the stale sweep below closes it.
            let dicha = abiertas
                .get(&objeto)
                .is_some_and(|filas| filas.iter().any(|e| e.hechos.is_none()));
            if dicha {
                memoria_toques.tell_slow(objeto.clone());
            }
            lentas.insert(objeto);
        }
        for notice in gate_tests::plan_slow(report, &thresholds, memoria_toques.slow_told()) {
            match enviar(&notice) {
                Ok(Some(mid)) => {
                    memoria_toques.tell_slow(notice.object());
                    if !callado {
                        println!("sent {mid} {}", notice.object());
                    }
                    sent += 1;
                }
                Ok(None) => {}
                Err(e) => eprintln!("tests-avisar: could not notify {}: {e}", notice.object()),
            }
        }
    }
    memoria_toques.keep_slow(&lentas);
    if memoria_toques.sucia() {
        let _ = relay_log::estado::guardar(
            gestion,
            gate_tests::CLAVE_MEMORIA,
            &memoria_toques.a_texto(),
        );
    }
    // Objects left with several open rows and no new notice: keep the newest
    // row (with the merged evidence) and close the rest, so the state always
    // ends with one per object.
    for (objeto, filas) in &abiertas {
        if enviados.contains(objeto)
            || verdes.contains(objeto)
            || borrados.contains(objeto)
            || filas.len() < 2
        {
            continue;
        }
        let mut orden = filas.clone();
        orden.sort_by(|a, b| {
            (a.abierta_ts.as_str(), a.id.as_str()).cmp(&(b.abierta_ts.as_str(), b.id.as_str()))
        });
        let Some((keeper, resto)) = orden.split_last() else {
            continue;
        };
        for e in resto {
            if relay_log::compromiso::cerrar(
                &base,
                &e.para,
                &e.id,
                &format!("consolidado en {}", keeper.id),
                &ts,
            )
            .unwrap_or(false)
            {
                closed += 1;
            }
        }
        if let Some(aviso) = memoria.get(objeto) {
            if aviso.prueba.is_some() {
                let _ = relay_log::compromiso::fijar_hechos(&base, keeper, &aviso.hechos());
            }
        }
    }
    let stale = gate_tests::stale_objects(
        &reports,
        &|p| thresholds_map.get(p).copied().unwrap_or_default(),
        &open,
    );
    for objeto in &stale {
        let rows = relay_log::compromiso::abiertas_objeto(&base, objeto).unwrap_or_default();
        for e in rows {
            if relay_log::compromiso::cerrar(
                &base,
                &e.para,
                &e.id,
                "the gate test is not flaky in the window any more",
                &ts,
            )
            .unwrap_or(false)
            {
                if !callado {
                    println!("closed {objeto}");
                }
                closed += 1;
            }
        }
    }
    if !callado || sent + closed > 0 {
        println!("tests-avisar: {sent} sent, {closed} closed");
    }
    0
}

/// Best-effort notice pass after a gate run closes: the run's row is already
/// recorded, and the same open-encargo cap rules. Never fails the run.
pub(crate) fn tras_cierre(gestion: &Path) {
    tras_cierre_en(gestion, None);
}

/// [`tras_cierre`] with an explicit registry dir (tests).
pub(crate) fn tras_cierre_en(gestion: &Path, casa: Option<&Path>) {
    let _ = pasar(gestion, DIAS_AUTO, casa, true, &relay_git::arbol::GitCli);
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let crate::args::Parseados { pos, flags, .. } =
        crate::args::parsear(args, VALUE_FLAGS, &[], None, &[]);
    let Some(gestion) = pos.first() else {
        return crate::salida::uso(USO);
    };
    if gestion.starts_with('-') {
        return crate::salida::uso(USO);
    }
    let dias: i64 = match flags.get("--dias") {
        None => DIAS_AUTO,
        Some(raw) => match raw.parse() {
            Ok(n) if n > 0 => n,
            _ => return crate::salida::uso(USO),
        },
    };
    let gestion = PathBuf::from(gestion);
    let Some(gestion) = relay_core::fs::canonical(&gestion)
        .ok()
        .filter(|p| p.is_dir())
    else {
        eprintln!("tests-avisar: no such gestion {}", gestion.display());
        return 2;
    };
    pasar(&gestion, dias, None, false, &relay_git::arbol::GitCli)
}

#[cfg(test)]
mod tests {
    //! The registry picks the checkout, its config picks the thresholds and
    //! the mailbox; without a registered checkout the pass defaults and says
    //! so. No clock, no network, no environment: the registry dir is explicit.
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use serde_json::{json, Value};

    fn gate_row(tree: &str, pruebas: Value) -> Value {
        json!({
            "inicio": "2026-12-14T10:00:00Z",
            "proyecto": "demo",
            "tree": tree,
            "sha": tree,
            "etapa": "mergear",
            "resultado": "ok",
            "espera_s": 1.0,
            "duracion_s": 102.0,
            "suite_s": 100.0,
            "preparacion_s": 2.0,
            "fases": {"suite": 100.0},
            "tests": {"corridos": 2, "fallidos": 0, "errores": 0, "saltados": 0},
            "fallos": [],
            "pruebas": pruebas,
        })
    }

    /// One passing run and one failing run over the same tree: the failure
    /// is flaky. The slow test owns 90 % of the suite.
    fn seed_flaky_and_slow(gestion: &Path) {
        let failing = json!([
            {"id": "m::hog", "seconds": 90.0, "status": "passed", "flaky": false},
            {"id": "m::wobbly", "seconds": 1.0, "status": "failed", "flaky": false},
        ]);
        let passing = json!([
            {"id": "m::hog", "seconds": 90.0, "status": "passed", "flaky": false},
            {"id": "m::wobbly", "seconds": 1.0, "status": "passed", "flaky": false},
        ]);
        relay_log::gate::record_at(gestion, &gate_row("tree-a", failing)).unwrap();
        relay_log::gate::record_at(gestion, &gate_row("tree-a", passing)).unwrap();
    }

    fn open_objects(gestion: &Path) -> Vec<String> {
        let inbox = relay_core::inbox::resolve_inbox(gestion);
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        relay_log::compromiso::abiertos(&base)
            .unwrap()
            .into_iter()
            .filter_map(|e| e.objeto)
            .collect()
    }

    fn mailbox_rows(gestion: &Path, buzon: &str) -> Vec<String> {
        let inbox = relay_core::inbox::resolve_inbox(gestion);
        let text = std::fs::read_to_string(inbox.join(format!("{buzon}.md"))).unwrap_or_default();
        text.lines()
            .filter(|l| l.trim_start().starts_with("| M-"))
            .map(str::to_string)
            .collect()
    }

    /// A registered checkout (`casa/proyectos.toml` → gestion) with a project
    /// config carrying roles and thresholds.
    fn registered(repo_toml: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        std::fs::create_dir_all(gestion.join("inbox")).unwrap();
        let repo = dir.path().join("checkout");
        std::fs::create_dir_all(repo.join(".agent-relay")).unwrap();
        std::fs::write(repo.join(".agent-relay").join("proyecto.toml"), repo_toml).unwrap();
        let casa = dir.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                repo.display(),
                gestion.display()
            ),
        )
        .unwrap();
        (dir, gestion, casa)
    }

    #[test]
    fn mailbox_comes_from_po_que_mergea() {
        let (_dir, gestion, casa) = registered(
            "[roles.po]\nbuzon = \"PO-demo\"\nacciones = [\"aprobar:po\"]\n\n\
             [roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"aprobar:tecnica\", \"mergear\"]\n",
        );
        seed_flaky_and_slow(&gestion);
        let code = pasar(
            &gestion,
            3650,
            Some(&casa),
            false,
            &relay_git::arbol::GitCli,
        );
        assert_eq!(code, 0);
        let rows = mailbox_rows(&gestion, "PO-merge");
        assert_eq!(rows.len(), 2, "flaky and slow go to the merge mailbox");
        assert!(rows.iter().all(|r| r.contains("[encargo]")));
        assert!(
            mailbox_rows(&gestion, "PO").is_empty() && mailbox_rows(&gestion, "PO-demo").is_empty(),
            "nothing goes to the historic or plain PO mailbox"
        );
        let open = open_objects(&gestion);
        assert!(open.contains(&"gate-test:demo:m::wobbly".to_string()));
        assert!(
            !open.contains(&"gate-test:demo:m::hog".to_string()),
            "a slow test is told, never owed"
        );
        // The next run closes with the test still slow: nothing repeats.
        seed_flaky_and_slow(&gestion);
        let code = pasar(
            &gestion,
            3650,
            Some(&casa),
            false,
            &relay_git::arbol::GitCli,
        );
        assert_eq!(code, 0);
        let hog = |r: &&String| r.contains("m::hog");
        assert_eq!(
            mailbox_rows(&gestion, "PO-merge")
                .iter()
                .filter(hog)
                .count(),
            1
        );
    }

    /// Rows of slow tests opened before they stopped being commitments.
    #[test]
    fn a_legacy_slow_commitment_closes_on_the_next_pass() {
        let (_dir, gestion, casa) =
            registered("[roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"mergear\"]\n");
        seed_flaky_and_slow(&gestion);
        abrir_sin_evidencia(&gestion, "M-900", "gate-test:demo:m::hog");
        let git = relay_git::arbol::GitCli;
        assert_eq!(pasar(&gestion, 3650, Some(&casa), true, &git), 0);
        assert_eq!(open_objects(&gestion), ["gate-test:demo:m::wobbly"]);
        let rows = mailbox_rows(&gestion, "PO-merge");
        assert!(
            rows.iter().all(|r| !r.contains("m::hog")),
            "the old row already told it: {rows:?}"
        );
    }

    #[test]
    fn thresholds_come_from_the_registered_checkout() {
        let (_dir, gestion, casa) = registered(
            "[roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"mergear\"]\n\n\
             [gate_tests]\nslow_share_percent = 95.0\nnotify_flaky = false\n",
        );
        seed_flaky_and_slow(&gestion);
        let code = pasar(
            &gestion,
            3650,
            Some(&casa),
            false,
            &relay_git::arbol::GitCli,
        );
        assert_eq!(code, 0);
        assert!(
            mailbox_rows(&gestion, "PO-merge").is_empty(),
            "the 90 % suite share stays under the registered 95 % and flaky is muted"
        );
        // Defaults would have fired both: the slow test owns 90 % of the
        // suite and the failure is flaky on the same tree.
        let (defaults, _) = thresholds_de(None);
        assert!(defaults.notify_flaky);
        assert!(90.0 >= defaults.slow_share_percent);
    }

    #[test]
    fn unregistered_gestion_defaults_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path().join("gestion");
        std::fs::create_dir_all(gestion.join("inbox")).unwrap();
        let casa = dir.path().join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        assert!(repo_para_en(&gestion, Some(&casa)).is_none());
        let (po, repo) = po_para_en(&gestion, Some(&casa));
        assert_eq!(po, "PO");
        assert!(repo.is_none());
        let (thresholds, note) = thresholds_de(None);
        assert_eq!(thresholds, Thresholds::default());
        assert!(
            note.is_some_and(|n| n.contains("defaults")),
            "the fallback says so"
        );
        // The pass still runs on defaults: the flaky test goes to PO.
        seed_flaky_and_slow(&gestion);
        let code = pasar(&gestion, 3650, Some(&casa), true, &relay_git::arbol::GitCli);
        assert_eq!(code, 0);
        let rows = mailbox_rows(&gestion, "PO");
        assert_eq!(rows.len(), 2, "defaults fire slow and flaky to PO");
    }

    #[test]
    fn memory_keeps_the_second_pass_off_git() {
        // Registered checkout and the usual flaky+slow book, with a git
        // double that counts: the first pass resolves the touch and the
        // ancestry answer; the second one at the same tip pays only the tip
        // lookup, and the notices it plans are the same.
        use std::cell::Cell;
        struct Contador {
            falso: relay_git::arbol::FalsoGit,
            llamadas: Cell<usize>,
        }
        impl relay_git::Git for Contador {
            fn correr(
                &self,
                repo: &std::path::Path,
                args: &[&str],
            ) -> Result<String, relay_git::Error> {
                self.llamadas.set(self.llamadas.get() + 1);
                self.falso.correr(repo, args)
            }
        }
        let (_dir, gestion, casa) =
            registered("[roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"mergear\"]\n");
        seed_flaky_and_slow(&gestion);
        let git = Contador {
            falso: relay_git::arbol::FalsoGit::default()
                .con("rev-parse HEAD", Ok("tip-1\n"))
                .con("grep -l -- wobbly", Ok("tests/test_wobbly.py\n"))
                .con(
                    "log --format=%H -n 1 -- tests/test_wobbly.py",
                    Ok("touch-commit\n"),
                )
                .con("merge-base --is-ancestor touch-commit tree-a", Ok("")),
            llamadas: Cell::new(0),
        };
        assert_eq!(pasar(&gestion, 3650, Some(&casa), true, &git), 0);
        let primera = git.llamadas.get();
        let filas = mailbox_rows(&gestion, "PO-merge");
        assert_eq!(filas.len(), 2, "flaky and slow, like without memory");
        assert_eq!(pasar(&gestion, 3650, Some(&casa), true, &git), 0);
        assert_eq!(
            mailbox_rows(&gestion, "PO-merge"),
            filas,
            "the same notices"
        );
        assert_eq!(
            git.llamadas.get() - primera,
            1,
            "only the tip lookup: touch and ancestry come from the memory"
        );
        println!(
            "git calls of the pass: first {}, second {}",
            primera,
            git.llamadas.get() - primera
        );
    }

    /// Open one legacy commitment (no recorded evidence) on `objeto`.
    fn abrir_sin_evidencia(gestion: &Path, id: &str, objeto: &str) {
        let inbox = relay_core::inbox::resolve_inbox(gestion);
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        relay_log::compromiso::abrir(
            &base,
            "PO-merge",
            id,
            "gate-cola",
            "2026-12-10T10:00:00Z",
            Some(objeto),
            relay_log::compromiso::PLAZO_SECS,
        )
        .unwrap();
    }

    #[test]
    fn deleted_test_compromiso_closes_vigente_stays_open() {
        // A deleted test can never pass a gate, so its open commitment
        // closes in this pass with its own motive; the vigente one's
        // (still flaky over the seeded runs) stays open.
        let (_dir, gestion, casa) =
            registered("[roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"mergear\"]\n");
        seed_flaky_and_slow(&gestion);
        abrir_sin_evidencia(&gestion, "M-fantasma", "gate-test:demo:m::fantasma");
        abrir_sin_evidencia(&gestion, "M-wobbly", "gate-test:demo:m::wobbly");
        // `git grep` exit 1, empty detail: the test is gone. The double
        // answers like real git.
        let git = relay_git::arbol::FalsoGit::default()
            .con("rev-parse HEAD", Ok("tip-1\n"))
            .con("grep -l -- fantasma", Err(""))
            .con("grep -l -- wobbly", Ok("tests/test_wobbly.py\n"))
            .con(
                "log --format=%H -n 1 -- tests/test_wobbly.py",
                Ok("touch-commit\n"),
            )
            .con("merge-base --is-ancestor touch-commit tree-a", Ok(""));
        assert_eq!(pasar(&gestion, 3650, Some(&casa), true, &git), 0);
        let open = open_objects(&gestion);
        assert!(
            !open.contains(&"gate-test:demo:m::fantasma".to_string()),
            "the deleted test's compromiso closed: {open:?}"
        );
        assert!(
            open.contains(&"gate-test:demo:m::wobbly".to_string()),
            "the vigente test's compromiso stays open: {open:?}"
        );
        let inbox = relay_core::inbox::resolve_inbox(&gestion);
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let cierre: String = base
            .query_row(
                "SELECT cierre FROM compromiso WHERE para = 'PO-merge' AND id = 'M-fantasma'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cierre, "test ya no existe");
    }

    #[test]
    fn git_error_closes_no_compromiso() {
        // Same shape, real git error: the failures still count (the test
        // is flaky-current) and nothing closes — a git doubt is not a
        // deletion.
        let (_dir, gestion, casa) =
            registered("[roles.tecnica]\nbuzon = \"PO-merge\"\nacciones = [\"mergear\"]\n");
        let failing =
            json!([{"id": "m::fantasma", "seconds": 1.0, "status": "failed", "flaky": false}]);
        let passing =
            json!([{"id": "m::fantasma", "seconds": 1.0, "status": "passed", "flaky": false}]);
        relay_log::gate::record_at(&gestion, &gate_row("tree-a", failing)).unwrap();
        relay_log::gate::record_at(&gestion, &gate_row("tree-a", passing)).unwrap();
        abrir_sin_evidencia(&gestion, "M-fantasma", "gate-test:demo:m::fantasma");
        let git = relay_git::arbol::FalsoGit::default()
            .con("rev-parse HEAD", Ok("tip-1\n"))
            .con("grep -l -- fantasma", Err("fatal: not a git repository"));
        assert_eq!(pasar(&gestion, 3650, Some(&casa), true, &git), 0);
        let open = open_objects(&gestion);
        assert!(
            open.contains(&"gate-test:demo:m::fantasma".to_string()),
            "a git error closes nothing: {open:?}"
        );
    }
}
