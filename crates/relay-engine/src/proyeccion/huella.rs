//! Input fingerprints of the gather (MOTOR-PASADA-COMPARTIDA).
//!
//! A pass remembers a gestion's gather and order map while the inputs they
//! read stay the same: file names, sizes and modification times of what
//! the gather reads from disk, plus the receipt rows' content hashes in the
//! event base. A write in between (a receipt moved by the rules, a STATUS
//! edit, a new ticket) changes the fingerprint and the next reader gathers
//! again; there is no time-based expiry.

#![forbid(unsafe_code)]

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

/// Name, size and modification time of `ruta`.
fn sellar(h: &mut DefaultHasher, ruta: &Path) {
    ruta.hash(h);
    if let Ok(m) = std::fs::metadata(ruta) {
        m.len().hash(h);
        m.modified().ok().hash(h);
    }
}

/// [`sellar`] over the direct entries of `dir` that `quiere` keeps, sorted.
fn sellar_dir(h: &mut DefaultHasher, dir: &Path, quiere: impl Fn(&str) -> bool) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut rutas: Vec<_> = rd
        .filter_map(Result::ok)
        .filter(|e| quiere(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    rutas.sort();
    for ruta in rutas {
        sellar(h, &ruta);
    }
}

/// [`sellar`] over every file and directory under `dir`.
fn sellar_arbol(h: &mut DefaultHasher, dir: &Path) {
    let mut pila = vec![dir.to_path_buf()];
    while let Some(d) = pila.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut rutas: Vec<_> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
        rutas.sort();
        for ruta in rutas {
            if ruta.is_dir() {
                pila.push(ruta.clone());
            }
            sellar(h, &ruta);
        }
    }
}

/// The resolved gestion: two spellings of one path (a symlinked temp
/// root, the registry's resolved form) fingerprint alike.
fn real(gestion: &Path) -> std::path::PathBuf {
    std::fs::canonicalize(gestion).unwrap_or_else(|_| gestion.to_path_buf())
}

fn es_md(nombre: &str) -> bool {
    nombre.ends_with(".md")
}

/// Ticket files of every epic: what the order map reads.
fn sellar_tickets(h: &mut DefaultHasher, gestion: &Path) {
    let epicas = super::rutas::glob_simple(&gestion.join("epic-*")).unwrap_or_default();
    for epica in epicas {
        sellar_dir(h, &epica.join("tickets"), es_md);
    }
}

/// Fingerprint of the order map's inputs: the ticket files.
#[must_use]
pub(crate) fn tickets(gestion: &Path) -> u64 {
    let gestion = real(gestion);
    let mut h = DefaultHasher::new();
    sellar_tickets(&mut h, &gestion);
    h.finish()
}

/// Fingerprint of the whole gather's inputs: ticket files, STATUS boards,
/// decisions, managed mailboxes, the launch directory and the receipt rows.
#[must_use]
pub(crate) fn entradas(gestion: &Path) -> u64 {
    let gestion = &real(gestion);
    let mut h = DefaultHasher::new();
    sellar_tickets(&mut h, gestion);
    for epica in super::rutas::glob_simple(&gestion.join("epic-*")).unwrap_or_default() {
        sellar_dir(&mut h, &epica, |n| n.starts_with("STATUS") && es_md(n));
    }
    for base in ["decisiones", "focus"] {
        sellar_arbol(&mut h, &gestion.join(base));
    }
    let inbox = gestion.join("inbox");
    // Mailbox names only: their text grows with every message and the
    // gather only asks which managed mailboxes exist.
    if let Ok(rd) = std::fs::read_dir(&inbox) {
        let mut nombres: Vec<String> = rd
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| es_md(n))
            .collect();
        nombres.sort();
        nombres.hash(&mut h);
    }
    sellar(&mut h, &inbox.join(".pm-sessions.json"));
    let lanzar = inbox.join(".lanzar");
    sellar_dir(&mut h, &lanzar, |n| {
        n == "log" || n.ends_with(".delivery") || n.contains(".json")
    });
    sellar_arbol(&mut h, &lanzar.join("archivo"));
    if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) {
        if let Ok(mut consulta) = base.prepare("SELECT id, huella FROM recibos ORDER BY id") {
            if let Ok(filas) =
                consulta.query_map([], |f| Ok((f.get::<_, String>(0)?, f.get::<_, String>(1)?)))
            {
                for fila in filas.flatten() {
                    fila.hash(&mut h);
                }
            }
        }
    }
    h.finish()
}
