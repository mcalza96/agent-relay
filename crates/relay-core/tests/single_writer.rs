#![allow(clippy::expect_used)]
//! Single writer: only `relay-log` opens `eventos.db` for writing.
//!
//! The motor writes through `relay-log` (`registrar`, `proyectar_recibo`);
//! every other crate reads through `consultas` or the projections. This test
//! scans every `crates/*/src` tree except `relay-log` and fails on any raw
//! read-write open of the event store: `Connection::open(` on a path that
//! refers to the store, or `open_with_flags` without `SQLITE_OPEN_READ_ONLY`
//! on such a path. Sanctioned access (`relay_log::conectar`, read-only opens)
//! passes. Scope is shipped code under `src/`; tests use throwaway temp dirs.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use relay_core::maquina::{self, EVENT_STORE_FILE, SINGLE_WRITER_CRATE};
use relay_core::{Actor, ArbolId, Estado, Evento, Instante, IntentoId, NumeroPr, PedidoId, Sha};

/// Crates allowed to open the event store read-write.
const WRITER_CRATES: &[&str] = &["relay-log"];

/// Markers that an opened path is the event store, not some other sqlite file
/// (each PM's `<pm>.avisos.db`, harness session mirrors, ...).
const STORE_MARKERS: &[&str] = &["eventos.db", "NOMBRE_DB", "ruta_db"];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("read dir");
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// Code lines of a file: full-line `//` comments carry no opens.
fn code_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect()
}

fn targets_store(code: &[&str]) -> bool {
    code.iter()
        .any(|l| STORE_MARKERS.iter().any(|m| l.contains(m)))
}

/// (line number, line) of raw read-write opens. Read-only opens
/// (`open_with_flags` with `SQLITE_OPEN_READ_ONLY` on the same line) pass;
/// the rule is line-local by design, documented here.
fn write_opens(code: &[&str]) -> Vec<(usize, String)> {
    code.iter()
        .enumerate()
        .filter(|(_, l)| {
            l.contains("Connection::open(")
                || (l.contains("open_with_flags") && !l.contains("SQLITE_OPEN_READ_ONLY"))
        })
        .map(|(i, l)| (i + 1, (*l).trim().to_string()))
        .collect()
}

#[test]
fn only_single_writer_opens_event_store_for_writing() {
    let crates_dir = workspace_root().join("crates");
    let mut crates: Vec<_> = std::fs::read_dir(&crates_dir)
        .expect("crates dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .collect();
    crates.sort_by_key(|e| e.file_name());
    assert!(!crates.is_empty(), "no crates found under crates/");

    let mut scanned = 0;
    let mut violations: Vec<String> = vec![];
    for entry in crates {
        let name = entry.file_name().to_string_lossy().into_owned();
        if WRITER_CRATES.contains(&name.as_str()) {
            continue;
        }
        let src = entry.path().join("src");
        if !src.is_dir() {
            continue;
        }
        let mut files = vec![];
        collect_rs(&src, &mut files);
        for file in files {
            scanned += 1;
            let text = std::fs::read_to_string(&file).expect("read rs file");
            let code = code_lines(&text);
            if !targets_store(&code) {
                continue;
            }
            for (line, snippet) in write_opens(&code) {
                violations.push(format!(
                    "{}:{line}: {snippet}",
                    file.strip_prefix(workspace_root())
                        .unwrap_or(&file)
                        .display()
                ));
            }
        }
    }
    assert!(scanned > 0, "no source files scanned");
    assert!(
        violations.is_empty(),
        "event store ({EVENT_STORE_FILE}) opened for writing outside \
         {SINGLE_WRITER_CRATE} (the motor writes through {SINGLE_WRITER_CRATE} only):\n{}",
        violations.join("\n")
    );
}

fn pedido() -> PedidoId {
    PedidoId::nuevo("P-A").expect("fixed")
}
fn intento() -> IntentoId {
    IntentoId::nuevo("I-1").expect("fixed")
}
fn actor() -> Actor {
    Actor::nuevo("pm").expect("fixed")
}
fn at() -> Instante {
    Instante::nuevo("2026-12-02T12:00:00Z").expect("fixed")
}
fn sha() -> Sha {
    Sha::nuevo("ab12cd34").expect("fixed")
}

fn all_states() -> Vec<Estado> {
    vec![
        Estado::Alta,
        Estado::Encolado,
        Estado::Trabajando,
        Estado::Entregado,
        Estado::EnRevision,
        Estado::PrAbierta {
            pr: Some(NumeroPr::nuevo(7).expect("fixed")),
            head: Some(sha()),
        },
        Estado::Firmada { head: Some(sha()) },
        Estado::EnColaMerge,
        Estado::Mergeado,
        Estado::Cerrado,
        Estado::Detenido,
        Estado::Caido,
        Estado::Devuelto,
        Estado::Descartado,
    ]
}

fn all_events(verde: bool) -> Vec<Evento> {
    let (p, a, t) = (pedido(), actor(), at());
    vec![
        Evento::Lanzado {
            pedido: p.clone(),
            intento: intento(),
            base: sha(),
            rama: "dev/a".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Arrancado {
            pedido: p.clone(),
            intento: intento(),
            sesion: relay_core::SesionId::nuevo("ses_1").expect("fixed"),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Entregado {
            pedido: p.clone(),
            intento: intento(),
            head: sha(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::ARevision {
            pedido: p.clone(),
            arbol: ArbolId::nuevo("beef0102").expect("fixed"),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::PrAbierta {
            pedido: p.clone(),
            pr: NumeroPr::nuevo(7).expect("fixed"),
            head: sha(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Firmada {
            pedido: p.clone(),
            head: sha(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::EncoladaMerge {
            pedido: p.clone(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Mergeada {
            pedido: p.clone(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Cerrado {
            pedido: p.clone(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Detenido {
            pedido: p.clone(),
            motivo: "alto".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Caido {
            pedido: p.clone(),
            intento: intento(),
            motivo: "boom".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Devuelto {
            pedido: p.clone(),
            motivo: "revisa".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Descartado {
            pedido: p.clone(),
            motivo: "fuera".to_string(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::Reintentado {
            pedido: p.clone(),
            intento: intento(),
            base: sha(),
            actor: a.clone(),
            en: t.clone(),
        },
        Evento::GateTerminado {
            pedido: p.clone(),
            head: sha(),
            verde,
            actor: a.clone(),
            en: t.clone(),
        },
    ]
}

#[test]
fn contract_table_covers_all_states_and_events() {
    let states = all_states();
    let names: HashSet<&str> = states.iter().map(maquina::state_name).collect();
    assert_eq!(states.len(), 14, "one fixture per state");
    assert_eq!(names.len(), 14, "states share no name: {names:?}");

    for verde in [false, true] {
        let events = all_events(verde);
        let names: HashSet<&str> = events.iter().map(maquina::event_name).collect();
        assert_eq!(events.len(), 15, "one fixture per event");
        assert_eq!(names.len(), 15, "events share no name: {names:?}");
    }

    assert_eq!(
        maquina::writer_for(EVENT_STORE_FILE),
        Some(SINGLE_WRITER_CRATE)
    );
    assert_eq!(maquina::writer_for("other.db"), None);

    // Spot checks of the allowed table.
    let lanzado = &all_events(false)[0];
    let gate_rojo = &all_events(false)[14];
    let gate_verde = &all_events(true)[14];
    assert!(maquina::is_allowed(&Estado::Alta, lanzado));
    assert!(!maquina::is_allowed(&Estado::Trabajando, lanzado));
    assert!(maquina::is_allowed(
        &Estado::EnColaMerge,
        &all_events(false)[6]
    ));
    assert!(maquina::is_allowed(&Estado::Mergeado, gate_verde));
    assert!(!maquina::is_allowed(&Estado::Mergeado, gate_rojo));
    assert!(!maquina::is_allowed(
        &Estado::Cerrado,
        &all_events(false)[12]
    ));
    assert!(maquina::is_allowed(
        &Estado::Devuelto,
        &all_events(false)[13]
    ));
}
