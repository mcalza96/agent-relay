//! Single primitives (CONS-PRIMITIVAS): one public definition per concept
//! in its lowest owner crate. This test scans every `crates/*/src` tree and
//! fails when a table primitive (`fn <name>` at a word boundary, the same
//! shape as the acceptance `rg`) is defined outside its owner file.
//! Semantic variants live in the owner under suffixed names
//! (`ancestro_verified`, `gestion_declarada`, `flag_present`, ...) and do
//! not match the boundary, by design.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

/// (primitive, owner path prefixes under `crates/`). `ahora` is owned by
/// the whole `relay-core` crate: the `Reloj` trait and its `Sistema`
/// implementation live in `entorno.rs`, and the shared test double in
/// `testkit.rs` implements that same owner trait.
/// Alias spellings of `dias_desde_civil` found as residual copies after the
/// first consolidation (reloj/mailbox/panel_live/pendientes): banned in
/// every `src` tree, owner included — the owner's name is the table one.
/// The middle group is the same residual sweep one layer down (2026-12-12
/// re-delivery): wall-clock fns under other names (`epoch_ahora`,
/// `ahora_epoch`, `ahora_ts`, `now_secs`), the word-char copy (`palabra`),
/// and the exact `fn civil` spellings of the inverse date copies. The
/// owners are `epoch_now*` in entorno, `civil_desde_dias` in tiempo (M-16922,
/// M-3594: main owns the inverse in `relay_core::tiempo`) and
/// `es_palabra` in texto.
const BANNED_ALIASES: &[&str] = &[
    "days_from_civil",
    "dias_desde_epoch",
    "civil_from_days",
    "civil",
    "epoch_ahora",
    "ahora_epoch",
    "ahora_ts",
    "now_secs",
    "palabra",
    // Gestion spellings deleted in the config sweep: both bodies were
    // exactly `relay_config::gestion_de` (strip the `inbox` suffix).
    "gestion_de_buzon",
    "gestion_de_raiz",
];

const TABLE: &[(&str, &[&str])] = &[
    ("ahora", &["relay-core/src/"]),
    ("dias_desde_civil", &["relay-core/src/entorno.rs"]),
    ("civil_desde_dias", &["relay-core/src/tiempo.rs"]),
    ("casa", &["relay-core/src/entorno.rs"]),
    ("exe_real", &["relay-core/src/entorno.rs"]),
    ("es_palabra", &["relay-core/src/texto.rs"]),
    ("ancestro", &["relay-git/src/ancestro.rs"]),
    ("en_main", &["relay-git/src/ancestro.rs"]),
    ("gestion_de", &["relay-config/src/rutas.rs"]),
    ("sesiones_de", &["relay-config/src/rutas.rs"]),
    ("po_de", &["relay-config/src/rutas.rs"]),
    ("repo_de", &["relay-config/src/rutas.rs"]),
    ("tomar", &["relay-cli/src/cmd/args.rs"]),
    ("flag", &["relay-cli/src/cmd/args.rs"]),
    ("relay_para_despertar", &["relay-cli/src/cmd/alarma.rs"]),
    // NR-NOMBRES-Y-ESTADO: one rule per name/state concept in
    // `relay-core/src/names.rs`. No `fn nombre_valido` may exist anywhere
    // (adapter names use `adapter_name_valid`, path segments use
    // `path_safe_name`); `fn estado_de` keeps only its other-domain owners
    // (deploy receipts, log objects, launch queue rows), never a board cell.
    ("nombre_valido", &[]),
    (
        "estado_de",
        &[
            "relay-engine/src/lanzador/encolar.rs",
            "relay-log/src/objeto.rs",
            "relay-request/src/deploy.rs",
        ],
    ),
];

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

/// Whether `line` defines `fn <name>` at a word boundary.
fn defines(line: &str, name: &str) -> bool {
    let needle = format!("fn {name}");
    let mut start = 0;
    while let Some(pos) = line[start..].find(&needle) {
        let after = start + pos + needle.len();
        let boundary = line[after..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if boundary {
            return true;
        }
        start = after;
    }
    false
}

/// Whether `line` defines `const <name>` at a word boundary.
fn defines_const(line: &str, name: &str) -> bool {
    let needle = format!("const {name}");
    let mut start = 0;
    while let Some(pos) = line[start..].find(&needle) {
        let after = start + pos + needle.len();
        let boundary = line[after..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if boundary {
            return true;
        }
        start = after;
    }
    false
}

/// NR-NOMBRES-Y-ESTADO: one board-state table per codebase
/// (`relay-core/src/names.rs::BOARD_STATES`). A reintroduced
/// `const CONOCIDOS` fails, wherever it appears.
const CONST_TABLE: &[(&str, &[&str])] = &[("CONOCIDOS", &[])];

#[test]
fn each_shared_const_lives_only_in_its_owner() {
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for (name, owners) in CONST_TABLE {
                if defines_const(line, name) && !owners.iter().any(|o| rel.starts_with(o)) {
                    violations.push(format!("{rel}:{}: const {name} outside its owner", i + 1));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "duplicate const definitions:\n{}",
        violations.join("\n")
    );
}

#[test]
fn each_primitive_is_defined_only_by_its_owner() {
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    let mut owner_hits: Vec<&str> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for name in BANNED_ALIASES {
                if defines(line, name) {
                    violations.push(format!(
                        "{rel}:{}: fn {name} is a banned alias (use dias_desde_civil)",
                        i + 1
                    ));
                }
            }
            for (name, owners) in TABLE {
                if defines(line, name) {
                    if owners.iter().any(|o| rel.starts_with(o)) {
                        if !owner_hits.contains(name) {
                            owner_hits.push(name);
                        }
                    } else {
                        violations.push(format!("{rel}:{}: fn {name} outside its owner", i + 1));
                    }
                }
            }
        }
    }
    for (name, owners) in TABLE {
        if owners.is_empty() {
            continue;
        }
        assert!(
            owner_hits.contains(name),
            "owner of {name} defines no `fn {name}` (stale table?)"
        );
    }
    assert!(
        violations.is_empty(),
        "duplicate primitive definitions:\n{}",
        violations.join("\n")
    );
}

/// EXE-REAL: `current_exe()` followed (same line or within three more —
/// the chained-call shape every offender used) by `.parent()` or
/// `.ancestors()` is rejected outside the primitive's owner file
/// (`relay-core/src/entorno.rs`): a symlinked binary must resolve through
/// `exe_real()` before any ancestor walk. Re-executing the binary with a
/// bare `current_exe()` stays allowed. Production lines only, like the
/// `create_dir_all` lock below.
#[test]
fn current_exe_never_walks_ancestors_outside_exe_real() {
    const OWNER: &str = "relay-core/src/entorno.rs";
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") || rel == OWNER {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            let Some(pos) = line.find("current_exe()") else {
                continue;
            };
            let window_end = (i + 3).min(lines.len().saturating_sub(1));
            let walks = (i..=window_end).any(|j| {
                let ahead = lines[j];
                let haystack = if j == i { &ahead[pos..] } else { ahead };
                haystack.contains(".parent()") || haystack.contains(".ancestors()")
            });
            if walks {
                violations.push(format!(
                    "{rel}:{}: current_exe() walks ancestors outside exe_real (use relay_core::entorno::exe_real)",
                    i + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "resolve the executable through exe_real before walking it:\n{}",
        violations.join("\n")
    );
}

/// GESTION-SIN-FLAG: no production `create_dir_all` over `.sesiones` outside
/// the primitive (`relay-config/src/rutas.rs`), which is the single place
/// allowed to create that directory — and only inside an existing gestion.
/// Production lines only: test modules (`#[cfg(test)]` to end of file) and
/// `*_pruebas.rs` files are out of scope.
#[test]
fn no_create_dir_all_sobre_sesiones_fuera_de_la_primitiva() {
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") {
            continue;
        }
        if rel == "relay-config/src/rutas.rs" || rel.contains("_pruebas.rs") {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            if line.contains("create_dir_all") && line.contains(".sesiones") {
                violations.push(format!(
                    "{rel}:{}: create_dir_all sobre .sesiones fuera de sesiones_de",
                    i + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "create `.sesiones` only through sesiones_de:\n{}",
        violations.join("\n")
    );
}

/// WIN-PROCESOS-P1: every OS process primitive lives in the single owner
/// (`relay-core/src/proceso.rs`). A production line outside it containing
/// `nix::`, `libc::kill`, `std::os::unix::process`, `setsid`,
/// `process_group` or `pre_exec` fails, unless the file is in the P2
/// migration list below. The list only shrinks: the tail assertion fails
/// while a listed file no longer matches, so a migrated file must be
/// removed; entries are never added. Production lines only: `#[cfg(test)]`
/// to end of file is out of scope, like the locks above.
#[test]
fn no_os_process_api_outside_proceso() {
    const OWNER: &str = "relay-core/src/proceso.rs";
    /// (file, why P2 still owns it).
    const EXCEPTIONS: &[(&str, &str)] = &[
        // Detached spawns: move to `proceso::detach`/`soltar` in P2.
        (
            "relay-cli/src/cmd/gate_paso.rs",
            "RUTA-NO-ES-BUZON in flight, untouchable in P1; spawn moves to detach in P2",
        ),
        (
            "relay-cli/src/cmd/inbox.rs",
            "RUTA-NO-ES-BUZON in flight, untouchable in P1; spawn moves to detach in P2",
        ),
        (
            "relay-cli/src/cmd/motor.rs",
            "RUTA-NO-ES-BUZON in flight, untouchable in P1; spawn moves to detach in P2",
        ),
        (
            "relay-engine/src/avisos_real.rs",
            "process_group spawn; moves to detach/soltar in P2",
        ),
        (
            "relay-engine/src/consumidor.rs",
            "process_group spawn; moves to detach/soltar in P2",
        ),
        (
            "relay-engine/src/lanzador/real.rs",
            "process_group spawn; moves to detach/soltar in P2",
        ),
        (
            "relay-engine/src/merge_encolar.rs",
            "process_group spawn plus killpg/SIGKILL; moves to detach/soltar/terminar_arbol in P2",
        ),
        (
            "relay-gate/src/runner.rs",
            "setsid/pre_exec spawn plus SIGKILL; moves to detach/soltar/terminar_arbol in P2",
        ),
        (
            "relay-harness/src/arrancar.rs",
            "process_group spawn; moves to detach/soltar in P2",
        ),
        // Raw signals and liveness probes: move to the owner in P2.
        (
            "relay-avisos/src/limpieza.rs",
            "raw SIGTERM kill; moves to senal_suave/terminar_arbol in P2",
        ),
        (
            "relay-engine/src/daemon.rs",
            "raw signal kill; moves to the owner in P2",
        ),
        (
            "relay-engine/src/lanzador/consumo.rs",
            "raw SIGTERM kill; moves to senal_suave in P2",
        ),
        (
            "relay-engine/src/lanzador/cupo_maquina.rs",
            "kill(pid, None) liveness probe; moves to viva in P2",
        ),
        (
            "relay-engine/src/recursos.rs",
            "kill(pid, None) liveness probe; moves to viva in P2",
        ),
        (
            "relay-engine/src/supervisor.rs",
            "raw killpg; moves to terminar_arbol in P2",
        ),
        (
            "relay-gate/src/cola_io.rs",
            "raw SIGTERM kill; moves to senal_suave in P2",
        ),
        // Non-signal `nix::` (`nix` stays proceso-only): P2 moves these off `nix`.
        (
            "relay-avisos/src/disco.rs",
            "statvfs via nix; P2 moves it to a portable owner",
        ),
        // `parent_id`/`getrusage` under the frozen cmd tree: P2, after RUTA-NO-ES-BUZON lands.
        (
            "relay-cli/src/cmd/costo_fondo.rs",
            "RUTA-NO-ES-BUZON in flight, untouchable in P1; parent_id moves to the owner in P2",
        ),
        (
            "relay-cli/src/cmd/panel_live.rs",
            "RUTA-NO-ES-BUZON in flight, untouchable in P1; getrusage moves off nix in P2",
        ),
        (
            "relay-cli/src/cmd/skill_al_dia/sincronizar.rs",
            "RUTA-NO-ES-BUZON in flight, untouchable in P1; parent_id/getrusage move out in P2",
        ),
        // `std::os::unix::fs` only (permissions/symlinks): match the naive
        // `nix::` grep in the ticket's acceptance check, so the exception
        // list stays exactly that grep; the real move is WIN-ARCHIVOS.
        (
            "relay-board/src/escribir.rs",
            "unix::fs PermissionsExt only; moves in WIN-ARCHIVOS",
        ),
        (
            "relay-config/src/pesado.rs",
            "unix::fs PermissionsExt only; moves in WIN-ARCHIVOS",
        ),
        (
            "relay-config/src/proyecto.rs",
            "unix::fs PermissionsExt only; moves in WIN-ARCHIVOS",
        ),
        (
            "relay-dist/src/build.rs",
            "unix::fs PermissionsExt only; moves in WIN-ARCHIVOS",
        ),
        (
            "relay-dist/src/firma.rs",
            "unix::fs PermissionsExt only; moves in WIN-ARCHIVOS",
        ),
        (
            "relay-dist/src/forge_cli.rs",
            "unix::fs PermissionsExt only; moves in WIN-ARCHIVOS",
        ),
        (
            "relay-dist/src/update.rs",
            "unix::fs PermissionsExt only; moves in WIN-ARCHIVOS",
        ),
        (
            "relay-gate/src/drenar.rs",
            "unix::fs MetadataExt only; moves in WIN-ARCHIVOS",
        ),
    ];
    const PATTERNS: &[&str] = &[
        "nix::",
        "libc::kill",
        "std::os::unix::process",
        "setsid",
        "process_group",
        "pre_exec",
    ];
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let is_excepted = |rel: &str| EXCEPTIONS.iter().any(|(f, _)| *f == rel);
    let mut violations: Vec<String> = vec![];
    let mut stale: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") || rel == OWNER {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        let mut whole_hits = 0;
        for line in text.lines() {
            if !line.trim_start().starts_with("//") && PATTERNS.iter().any(|p| line.contains(p)) {
                whole_hits += 1;
            }
        }
        if is_excepted(&rel) {
            if whole_hits == 0 {
                stale.push(format!(
                    "{rel}: exception no longer matches, remove it (the list only shrinks)"
                ));
            }
            continue;
        }
        for (i, line) in text.lines().enumerate() {
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            if let Some(hit) = PATTERNS.iter().find(|p| line.contains(*p)) {
                violations.push(format!(
                    "{rel}:{}: `{hit}` outside proceso (use relay_core::proceso)",
                    i + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "OS process API outside relay-core/src/proceso.rs:\n{}",
        violations.join("\n")
    );
    assert!(
        stale.is_empty(),
        "shrink the exception list:\n{}",
        stale.join("\n")
    );
}

/// ENTORNO-GIT-UNICO: production `git` spawns only through
/// `relay_core::entorno::entorno_git` (owner: `relay-core/src/entorno.rs`),
/// which pins the hermetic git env vars. A raw git constructor
/// outside the owner re-diverges the environment (the drift this ticket
/// removes). Production lines only: `#[cfg(test)]` to end of file is out
/// of scope, like the locks above.
#[test]
fn no_raw_git_command_outside_entorno_git() {
    const OWNER: &str = "relay-core/src/entorno.rs";
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") || rel == OWNER {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            if line.contains("Command::new(\"git\")") {
                violations.push(format!(
                    "{rel}:{}: raw git spawn outside entorno_git (use relay_core::entorno::entorno_git)",
                    i + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "spawn git only through entorno_git:\n{}",
        violations.join("\n")
    );
}

/// CONS-PRIMITIVAS (re-delivery): raw `std::env` HOME reads live only in
/// `relay-core::entorno` (`casa()`); every other crate resolves the home
/// through the owner (or the injected `Entorno` seam, whose `Sistema`
/// implementation already delegates `HOME` to `casa()`).
#[test]
fn no_raw_home_env_outside_entorno() {
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") {
            continue;
        }
        if rel == "relay-core/src/entorno.rs" {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            if line.contains("env::var") && line.contains("\"HOME\"") {
                violations.push(format!(
                    "{rel}:{}: raw env HOME read outside entorno::casa",
                    i + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "resolve HOME only through relay_core::entorno::casa:\n{}",
        violations.join("\n")
    );
}

/// WIN-ARCHIVOS: raw inter-process file locks live only in
/// `relay-core::fs` (`acquire`/`try_acquire`/`release` over portable std
/// locks). Production lines only (`#[cfg(test)]` to end of file): blocking
/// `.lock()` is untestable here (Mutex shares the name) and stays a
/// follow-up; `flock`/`fcntl` match no code anymore and guard against
/// regressions. The exception list only shrinks: each entry names why the
/// file is not migrated yet.
#[test]
fn no_raw_file_lock_outside_fs() {
    const OWNER: &str = "relay-core/src/fs.rs";
    const PATTERNS: &[&str] = &[".try_lock(", ".unlock(", "fs4", "FileExt", "flock", "fcntl"];
    const EXCEPTIONS: &[(&str, &str)] = &[
        (
            "relay-cli/src/cmd/despertar.rs",
            "en vuelo por RUTA-NO-ES-BUZON y ENTORNO-GIT-UNICO; reclamar al entrar a main",
        ),
        (
            "relay-cli/src/cmd/despertar_tokens.rs",
            "en vuelo por RUTA-NO-ES-BUZON y ENTORNO-GIT-UNICO; reclamar al entrar a main",
        ),
        (
            "relay-cli/src/cmd/skill_al_dia/origen.rs",
            "en vuelo por RUTA-NO-ES-BUZON y ENTORNO-GIT-UNICO; reclamar al entrar a main",
        ),
        (
            "relay-cli/src/cmd/skill_al_dia/sincronizar.rs",
            "en vuelo por RUTA-NO-ES-BUZON y ENTORNO-GIT-UNICO; reclamar al entrar a main",
        ),
        (
            "relay-dist/src/snapshot.rs",
            "en vuelo por ENTORNO-GIT-UNICO (relay-dist prohibido); reclamar al entrar a main",
        ),
        (
            "relay-engine/src/despertar.rs",
            "usa fs4 portable; fuera del alcance de los 8 archivos del ticket",
        ),
        (
            "relay-engine/src/firmante.rs",
            "en vuelo por NR-NOMBRES-Y-ESTADO; reclamar al entrar a main",
        ),
        (
            "relay-engine/src/merge_cadena.rs",
            "fuera del alcance de los 8 archivos del ticket",
        ),
        (
            "relay-gate/src/candados.rs",
            "fuera del alcance de los 8 archivos del ticket",
        ),
        (
            "relay-gate/src/cola_io.rs",
            "fuera del alcance de los 8 archivos del ticket",
        ),
        (
            "relay-gate/src/ranuras.rs",
            "fuera del alcance de los 8 archivos del ticket",
        ),
        (
            "relay-gate/src/tree.rs",
            "fuera del alcance de los 8 archivos del ticket",
        ),
        (
            "relay-notify/src/mailbox.rs",
            "fuera del alcance de los 8 archivos del ticket",
        ),
    ];
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") || rel == OWNER {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            for pattern in PATTERNS {
                if line.contains(pattern) {
                    match EXCEPTIONS.iter().find(|(f, _)| *f == rel) {
                        Some(_) => {}
                        None => violations.push(format!(
                            "{rel}:{}: raw file lock `{pattern}` outside relay_core::fs",
                            i + 1
                        )),
                    }
                    break;
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "take file locks only through relay_core::fs:\n{}",
        violations.join("\n")
    );
}

/// WIN-ARCHIVOS: symlink creation, the executable bit and `/tmp` literals
/// live only in `relay-core::fs` (`enlazar`, `make_executable`,
/// `is_executable`, `temp_roots`, `short_temp_dir`, `resolve_alias`).
/// Portable reads (`symlink_metadata`, `is_symlink`, `read_link`) stay where
/// they are. Production lines only; the exception list only shrinks.
#[test]
fn no_raw_os_files_outside_fs() {
    const OWNER: &str = "relay-core/src/fs.rs";
    const PATTERNS: &[&str] = &[
        "unix::fs::symlink",
        "os::windows",
        "PermissionsExt",
        "from_mode",
        ".mode()",
        "\"/tmp",
    ];
    const EXCEPTIONS: &[(&str, &str)] = &[
        (
            "relay-cli/src/cmd/skill_al_dia/sincronizar.rs",
            "en vuelo por RUTA-NO-ES-BUZON y ENTORNO-GIT-UNICO; reclamar al entrar a main",
        ),
        (
            "relay-dist/src/build.rs",
            "en vuelo por ENTORNO-GIT-UNICO (relay-dist prohibido, ya bajo cfg(unix)); reclamar al entrar a main",
        ),
        (
            "relay-dist/src/firma.rs",
            "en vuelo por ENTORNO-GIT-UNICO (relay-dist prohibido, ya bajo cfg(unix)); reclamar al entrar a main",
        ),
        (
            "relay-dist/src/forge_cli.rs",
            "en vuelo por ENTORNO-GIT-UNICO (relay-dist prohibido, ya bajo cfg(unix)); reclamar al entrar a main",
        ),
        (
            "relay-dist/src/update.rs",
            "en vuelo por ENTORNO-GIT-UNICO (relay-dist prohibido, ya bajo cfg(unix)); reclamar al entrar a main",
        ),
        (
            "relay-engine/src/recursos.rs",
            "en vuelo por ENTORNO-GIT-UNICO; reclamar al entrar a main",
        ),
    ];
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if !rel.starts_with("relay-") || !rel.contains("/src/") || rel == OWNER {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            for pattern in PATTERNS {
                if line.contains(pattern) {
                    match EXCEPTIONS.iter().find(|(f, _)| *f == rel) {
                        Some(_) => {}
                        None => violations.push(format!(
                            "{rel}:{}: raw OS file surface `{pattern}` outside relay_core::fs",
                            i + 1
                        )),
                    }
                    break;
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "route symlinks, exec bit and /tmp through relay_core::fs:\n{}",
        violations.join("\n")
    );
}
