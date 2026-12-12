//! Architecture ratchet (FUENTE-UNICA-R4, plan step 1): no receipt/queue
//! reader may (re)appear outside `relay-log`.
//!
//! What is scanned: every `crates/*/src/**/*.rs` outside `crates/relay-log/`,
//! production code only (line/block comments stripped, `#[cfg(test)]` items
//! skipped — test fixtures may stage legacy files freely). A file "hits"
//! when its production code mentions a receipt/queue suffix literal
//! (`.delivery`, `.json.claim`, `.json.blocked`, `.json.discarded`) or one
//! of the legacy reader symbols (`recibos_con_ruta`, `leer_cola`,
//! `recibo_escritor::leer_recibo`, `ruta_recibo`).
//!
//! The ticket's literal criterion is zero hits with ONE documented
//! exception (below). That zero is not reachable yet without deleting
//! surface the approved plan and R1/R2/R3/R5/R6 deliberately kept, so this
//! test is a ratchet instead: the hit set must equal the allowlist below
//! EXACTLY. A new hit (a reappearing reader) fails; a drained entry
//! (a hit that went away) also fails, so the list only shrinks. The
//! temporary-revert proof in the R4 report shows both directions bite.
//!
//! Allowlist groups (every entry is a known keep, not a new reader):
//!
//! 1. THE documented exception: `panel_live.rs` — the mtime watcher
//!    signature (a file *name* changing tells the panel to redraw; it
//!    never reads receipt state). `reglas.rs` sits in the same group: its
//!    `.delivery` path is read for mtime only (the clock preference),
//!    never for content.
//! 2. Delegating wrappers and their callers (`recibos_con_ruta`,
//!    `leer_cola`, `recibo_escritor::leer_recibo`): these call
//!    `relay_log::consultas` / `mostrar_*` / `show_queue` — the walk lives
//!    in relay-log; no traversal happens at the call site. Deleting the
//!    wrappers is later-step cleanup (paths still feed `_ruta` injection
//!    in the nota/reconcile readers).
//! 3. Suffix vocabulary and DB-suffix comparisons: `relay-core::legacy`
//!    is the single status/suffix translation table; engine launcher
//!    files compare the suffix *column* relay-log already resolved
//!    (`.json.claim` etc. as data values, not file walks).
//! 4. Writer path construction: `reserva`, `registrar`, `motor_real`,
//!    `avanzar`, `recibo_escritor::ruta_recibo` build the `_ruta` string
//!    the projector reads its suffix from. Since the R4 write cut no file
//!    lands there; the string only carries the stage.
//! 5. Legacy readers slated for later steps: `archivar_cola`'s
//!    `finales_lanzar` (terminal certificate for the launch-log archive,
//!    step 6) and `dev_worktree_migrar_descartes` (the one-shot legacy
//!    migration itself — it reads legacy files by definition). The R4
//!    ticket's own cuts (`poda_recibos`, `comparar` file votes) are gone
//!    from the list; `request.rs` remains only for the reconciler's
//!    `_sufijo` literal.
//! 6. Homonyms and labels, not readers: `turn_end::leer_cola` (the hook
//!    transcript queue, explicitly excluded by the plan), `gate_ejecutar`
//!    (`..delivery::` module paths match `.delivery`), `medidas`
//!    (descriptive source labels naming `.delivery` inputs).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const PATTERNS: [&str; 8] = [
    ".delivery",
    ".json.claim",
    ".json.blocked",
    ".json.discarded",
    "recibos_con_ruta",
    "leer_cola",
    "recibo_escritor::leer_recibo",
    "ruta_recibo",
];

/// Files with production-code hits today, grouped as in the module doc.
/// Equality is exact: add nothing here without shrinking it elsewhere.
const ALLOWLIST: &[&str] = &[
    // 1. mtime signatures (the documented panel_live exception first).
    "crates/relay-cli/src/cmd/panel_live.rs",
    "crates/relay-engine/src/reglas.rs",
    // 2. Delegating wrappers (`relay_log` enumerations) and their callers.
    "crates/relay-cli/src/cmd/dev_worktree_cerrar_pasos.rs",
    "crates/relay-cli/src/cmd/dev_worktree_descartar.rs",
    "crates/relay-cli/src/cmd/dev_worktree_descartar_linea.rs",
    "crates/relay-cli/src/cmd/dev_worktree_entregar_pasos.rs",
    "crates/relay-cli/src/cmd/dev_worktree_integrar.rs",
    "crates/relay-cli/src/cmd/dev_worktree_registrar.rs",
    "crates/relay-cli/src/cmd/dev_worktree_retirar_ticket.rs",
    "crates/relay-cli/src/cmd/dev_worktree_tras_merge.rs",
    "crates/relay-cli/src/cmd/recursos.rs",
    "crates/relay-engine/src/delivery.rs",
    "crates/relay-engine/src/empujon.rs",
    "crates/relay-engine/src/preview_espera.rs",
    "crates/relay-engine/src/proyeccion/armar.rs",
    "crates/relay-engine/src/proyeccion/recibos.rs",
    "crates/relay-engine/src/proyeccion.rs",
    "crates/relay-engine/src/receipt_base.rs",
    "crates/relay-request/src/lineas.rs",
    "crates/relay-request/src/lineas_cierre.rs",
    "crates/relay-request/src/lineas_descarte.rs",
    "crates/relay-request/src/recibos.rs",
    // 3. Suffix vocabulary and DB-suffix comparisons.
    "crates/relay-core/src/legacy.rs",
    "crates/relay-engine/src/efectos_motor.rs",
    "crates/relay-engine/src/lanzador/encolar.rs",
    "crates/relay-engine/src/lanzador/reconciliar.rs",
    "crates/relay-engine/src/lanzador/vivos.rs",
    "crates/relay-engine/src/proyeccion/cupo.rs",
    "crates/relay-engine/src/vida_lecturas.rs",
    // 4. Writer `_ruta` construction (suffix carrier, no file written).
    "crates/relay-cli/src/cmd/dev_worktree.rs",
    "crates/relay-engine/src/avanzar.rs",
    "crates/relay-engine/src/lanzador/registrar.rs",
    "crates/relay-engine/src/lanzador/reserva.rs",
    "crates/relay-engine/src/motor_real.rs",
    "crates/relay-request/src/recibo_escritor.rs",
    // 5. Legacy readers slated for later steps; request reconciler suffix.
    "crates/relay-cli/src/cmd/archivar_cola.rs",
    "crates/relay-cli/src/cmd/dev_worktree_migrar_descartes.rs",
    "crates/relay-cli/src/cmd/request.rs",
    // 6. Homonyms and descriptive labels.
    "crates/relay-cli/src/cmd/gate_ejecutar.rs",
    "crates/relay-cli/src/cmd/turn_end.rs",
    "crates/relay-observe/src/metricas/medidas.rs",
];

/// Strips `//` and `/* */` comments, string-aware (double-quoted only).
fn sin_comentarios(texto: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut en_bloque = false;
    for cruda in texto.lines() {
        let mut linea = String::new();
        let mut en_cadena = false;
        let mut escape = false;
        let bytes: Vec<char> = cruda.chars().collect();
        let mut i = 0;
        while i < bytes.len() {
            if en_bloque {
                if bytes[i] == '*' && bytes.get(i + 1) == Some(&'/') {
                    en_bloque = false;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if en_cadena {
                linea.push(bytes[i]);
                if escape {
                    escape = false;
                } else if bytes[i] == '\\' {
                    escape = true;
                } else if bytes[i] == '"' {
                    en_cadena = false;
                }
                i += 1;
                continue;
            }
            if bytes[i] == '/' && bytes.get(i + 1) == Some(&'*') {
                en_bloque = true;
                i += 2;
                continue;
            }
            if bytes[i] == '/' && bytes.get(i + 1) == Some(&'/') {
                break;
            }
            linea.push(bytes[i]);
            if bytes[i] == '"' {
                en_cadena = true;
            }
            i += 1;
        }
        out.push(linea);
    }
    out
}

fn delta_llaves(linea: &str) -> i32 {
    let mut delta = 0;
    let mut en_cadena = false;
    let mut escape = false;
    for c in linea.chars() {
        if en_cadena {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                en_cadena = false;
            }
            continue;
        }
        match c {
            '"' => en_cadena = true,
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// Production lines: comment-stripped, `#[cfg(test)]` items skipped by
/// brace balance (a `;`-terminated item without braces ends the skip).
fn lineas_produccion(texto: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut saltando = false;
    let mut profundidad = 0;
    let mut vio_apertura = false;
    for linea in sin_comentarios(texto) {
        if saltando {
            let d = delta_llaves(&linea);
            if d > 0 {
                vio_apertura = true;
            }
            profundidad += d;
            if vio_apertura && profundidad <= 0 {
                saltando = false;
                profundidad = 0;
                vio_apertura = false;
            } else if !vio_apertura && linea.trim().ends_with(';') {
                saltando = false;
            }
            continue;
        }
        if linea.contains("#[cfg(test)]") {
            saltando = true;
            profundidad = 0;
            vio_apertura = false;
            let d = delta_llaves(&linea);
            profundidad += d;
            if d > 0 {
                vio_apertura = true;
            }
            continue;
        }
        out.push(linea);
    }
    out
}

fn es_hit(ruta: &Path) -> bool {
    let Ok(texto) = std::fs::read_to_string(ruta) else {
        return false;
    };
    lineas_produccion(&texto)
        .iter()
        .any(|l| PATTERNS.iter().any(|p| l.contains(p)))
}

fn recolectar(dir: &Path, raiz: &Path, out: &mut BTreeSet<String>) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for entrada in entradas.flatten() {
        let ruta = entrada.path();
        if ruta.is_dir() {
            recolectar(&ruta, raiz, out);
        } else if ruta.extension().is_some_and(|x| x == "rs") && es_hit(&ruta) {
            out.insert(
                ruta.strip_prefix(raiz)
                    .unwrap_or(&ruta)
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

#[test]
fn no_new_receipt_io_outside_relay_log() {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root above crates/relay-log")
        .to_path_buf();
    let mut encontrados = BTreeSet::new();
    let crates_dir = raiz.join("crates");
    let Ok(crates) = std::fs::read_dir(&crates_dir) else {
        panic!("no crates dir at {}", crates_dir.display());
    };
    for crate_dir in crates.flatten() {
        let src = crate_dir.path().join("src");
        if crate_dir.file_name() == "relay-log" || !src.is_dir() {
            continue;
        }
        recolectar(&src, &raiz, &mut encontrados);
    }
    let permitidos: BTreeSet<String> = ALLOWLIST.iter().map(|s| (*s).to_string()).collect();
    if encontrados == permitidos {
        return;
    }
    let nuevos: Vec<&String> = encontrados.difference(&permitidos).collect();
    let drenados: Vec<&String> = permitidos.difference(&encontrados).collect();
    panic!(
        "receipt/queue hits outside relay-log changed (ratchet):\n\
         new hits (a reader reappeared — route it through relay_log::consultas \
         or mostrar_* instead of adding it here): {nuevos:?}\n\
         drained allowlist entries (remove them above): {drenados:?}"
    );
}
