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
    ("exe_actual", &["relay-core/src/entorno.rs"]),
    ("es_palabra", &["relay-core/src/texto.rs"]),
    ("ancestro", &["relay-git/src/ancestro.rs"]),
    ("en_main", &["relay-git/src/ancestro.rs"]),
    ("gestion_de", &["relay-config/src/rutas.rs"]),
    ("sesiones_de", &["relay-config/src/rutas.rs"]),
    ("po_de", &["relay-config/src/rutas.rs"]),
    ("repo_de", &["relay-config/src/rutas.rs"]),
    ("tomar", &["relay-cli/src/cmd/args.rs"]),
    ("flag", &["relay-cli/src/cmd/args.rs"]),
    ("relay_para_despertar", &["relay-cli/src/cmd/inbox.rs"]),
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
/// `process_group`, `pre_exec` or a raw shell spawn (`Command::new("sh"`,
/// `Command::new("bash"`, `Command::new("/bin/sh"` — the shell comes from
/// `relay_core::proceso::shell`, WIN-SHELL) fails, unless the file is in
/// the P2 migration list below. The list only shrinks: the tail assertion fails
/// while a listed file no longer matches, so a migrated file must be
/// removed; entries are never added. Production lines only: `#[cfg(test)]`
/// to end of file is out of scope, like the locks above.
#[test]
fn no_os_process_api_outside_proceso() {
    const OWNER: &str = "relay-core/src/proceso.rs";
    /// (file, why P2 still owns it). Empty since P2 migrated every file: the
    /// list only shrinks, never grows back.
    const EXCEPTIONS: &[(&str, &str)] = &[];
    const PATTERNS: &[&str] = &[
        "nix::",
        "libc::kill",
        "std::os::unix::process",
        "setsid",
        "process_group",
        "pre_exec",
        "Command::new(\"sh\"",
        "Command::new(\"bash\"",
        "Command::new(\"/bin/sh\"",
    ];
    /// Whether `line` uses `pat`. `nix::` needs a non-identifier char
    /// before it, so `std::os::unix::fs` (which contains the letters
    /// `nix::`) does not count: that is plain `std`, owned by
    /// WIN-ARCHIVOS, not the `nix` crate.
    fn hits(line: &str, pat: &str) -> bool {
        if pat != "nix::" {
            return line.contains(pat);
        }
        let mut start = 0;
        while let Some(pos) = line[start..].find("nix::") {
            let abs = start + pos;
            let boundary = line[..abs]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_');
            if boundary {
                return true;
            }
            start = abs + 1;
        }
        false
    }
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
            if !line.trim_start().starts_with("//") && PATTERNS.iter().any(|p| hits(line, p)) {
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
            if let Some(hit) = PATTERNS.iter().find(|p| hits(line, p)) {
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
        // TESTS-HOME-AISLADO-UNICO: la primitiva de test que aísla HOME
        // captura y restaura el valor crudo; es el único escritor de HOME
        // sancionado en código de test (este candado cubre solo `src/`).
        if rel == "relay-core/src/testkit/home.rs" {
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

/// TESTS-HOME-AISLADO-UNICO: ningún test cambia `HOME` con `set_var` fuera
/// de la primitiva `relay_core::testkit::IsolatedHome` (dueño:
/// `relay-core/src/testkit/home.rs`), la única que además fija
/// `RUSTUP_HOME`/`CARGO_HOME` a los reales mientras el `HOME` falso está
/// instalado. Sin el candado, un `cargo` hijo de otro hilo hereda el
/// `HOME` falso y rustup instala ahí un toolchain completo. Cubre
/// `crates/*/tests/**` completos y, en `src`, desde `#[cfg(test)]` (los
/// `*_pruebas.rs` son test enteros), como el candado de repos. Sin
/// trinquete: la primitiva no tiene violadores al nacer.
#[test]
fn ningun_test_cambia_home_con_set_var_fuera_de_la_primitiva() {
    const OWNER: &str = "relay-core/src/testkit/home.rs";
    const LOCK_FILE: &str = "relay-core/tests/it/primitivas_unicas.rs";

    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut actuales: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == OWNER || rel == LOCK_FILE {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        let Some(segmento) = lineas_de_test(&rel, &text) else {
            continue;
        };
        if cambia_home(&segmento) {
            actuales.push(rel);
        }
    }

    let problemas = veredicto_home(&actuales, &[]);
    assert!(problemas.is_empty(), "{}", problemas.join("\n"));
}

/// Si el segmento de test cambia `HOME` con `set_var` (líneas de comentario
/// fuera).
fn cambia_home(lineas: &[&str]) -> bool {
    lineas
        .iter()
        .filter(|l| !l.trim_start().starts_with("//"))
        .any(|l| l.contains("set_var") && l.contains("\"HOME\""))
}

/// Veredicto del candado de HOME: una violación nueva por archivo y una
/// entrada estancada por cada archivo permitido que ya no viola.
fn veredicto_home(actuales: &[String], permitidos: &[&str]) -> Vec<String> {
    let mut problemas = Vec::new();
    for archivo in actuales {
        if !permitidos.contains(&archivo.as_str()) {
            problemas.push(format!(
                "{archivo}: cambia HOME con set_var fuera de la primitiva (usa relay_core::testkit::IsolatedHome)"
            ));
        }
    }
    for archivo in permitidos {
        if !actuales.iter().any(|a| a == archivo) {
            problemas.push(format!(
                "{archivo}: ya no cambia HOME; sácalo del trinquete (la lista solo se achica)"
            ));
        }
    }
    problemas
}

/// El candado falla con un archivo nuevo que cambia HOME, y falla si el
/// trinquete trae un archivo que ya no viola la regla.
#[test]
fn el_candado_de_home_falla_con_un_archivo_nuevo_y_con_uno_migrado() {
    assert!(cambia_home(&[
        "    std::env::set_var(\"HOME\", casa.path());"
    ]));
    assert!(!cambia_home(&["    let _guardia = IsolatedHome::new();"]));
    assert!(!cambia_home(&["    // std::env::set_var(\"HOME\", x);"]));
    let nuevo = vec!["relay-x/tests/it/nuevo.rs".to_string()];
    let problemas = veredicto_home(&nuevo, &[]);
    assert!(
        problemas
            .iter()
            .any(|l| l.contains("nuevo.rs") && l.contains("IsolatedHome")),
        "{problemas:?}"
    );
    let estancado = veredicto_home(&[], &["relay-x/tests/it/viejo.rs"]);
    assert!(
        estancado
            .iter()
            .any(|l| l.contains("viejo.rs") && l.contains("solo se achica")),
        "{estancado:?}"
    );
    assert!(veredicto_home(&nuevo, &["relay-x/tests/it/nuevo.rs"]).is_empty());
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
            "relay-engine-servicio/src/despertar.rs",
            "usa fs4 portable; fuera del alcance de los 8 archivos del ticket",
        ),
        (
            "relay-engine-base/src/firmante.rs",
            "en vuelo por NR-NOMBRES-Y-ESTADO; reclamar al entrar a main",
        ),
        (
            "relay-engine-merge/src/merge_cadena.rs",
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

/// WIN-SERVICIO: process inspection goes through the owner
/// (`relay_core::proceso::listar` over `sysinfo`), and service
/// installation through `instalacion::install_service`. Production lines
/// naming the inspection binaries `"ps"`/`"lsof"`/`"pgrep"` fail
/// everywhere — the owner included, it reads `sysinfo` now — and
/// `"launchctl"` lives only in the unix implementation inside
/// `relay-engine-base/src/instalacion.rs`. No exceptions: the list starts
/// empty and only shrinks (it cannot grow back). Production lines only:
/// `#[cfg(test)]` to end of file is out of scope, like the locks above.
#[test]
fn no_ps_lsof_pgrep_anywhere_and_launchctl_only_in_instalacion_unix() {
    const SERVICE_OWNER: &str = "relay-engine-base/src/instalacion.rs";
    const BANNED: &[&str] = &["\"ps\"", "\"lsof\"", "\"pgrep\""];
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    let mut owner_hits = 0usize;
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
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            for pattern in BANNED {
                if line.contains(pattern) {
                    violations.push(format!(
                        "{rel}:{}: `{pattern}` outside proceso (use relay_core::proceso::listar)",
                        i + 1
                    ));
                }
            }
            if line.contains("\"launchctl\"") {
                if rel == SERVICE_OWNER {
                    owner_hits += 1;
                } else {
                    violations.push(format!(
                        "{rel}:{}: `\"launchctl\"` outside instalacion::install_service (unix)",
                        i + 1
                    ));
                }
            }
        }
    }
    assert!(
        owner_hits > 0,
        "instalacion unix impl names no launchctl (stale?)"
    );
    assert!(
        violations.is_empty(),
        "inspect processes only through relay_core::proceso::listar:\n{}",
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
        // File surface only: `os::windows::process` (detach) and
        // `os::windows::io` (job handles) belong to the process owner
        // (`relay-core/src/proceso.rs`, WIN-PROCESOS), not to `fs`.
        "os::windows::fs",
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

/// WIN-CANONICAL-UNICO: canonicalization lives only in
/// `relay_core::fs::canonical` (`relay-core/src/fs.rs`), the owner that
/// preserves the caller's spelling on Windows. A raw
/// `std::fs::canonicalize` (qualified or as a `Path::canonicalize()`
/// method call) anywhere else in production code reintroduces the
/// verbatim-prefix spelling that no other comparison can match.
/// Production lines only (`#[cfg(test)]` to end of file is out of scope,
/// like the locks above); the owner must still call it.
/// No exceptions: the list starts empty and only shrinks.
#[test]
fn no_raw_canonicalize_outside_relay_core_fs() {
    const OWNER: &str = "relay-core/src/fs.rs";
    const PATTERNS: &[&str] = &["::canonicalize", ".canonicalize("];
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    let mut owner_hits = 0usize;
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
            if line.contains("#[cfg(test)]") {
                break;
            }
            if line.trim_start().starts_with("//") {
                continue;
            }
            for pattern in PATTERNS {
                if line.contains(pattern) {
                    if rel == OWNER {
                        owner_hits += 1;
                    } else {
                        violations.push(format!(
                            "{rel}:{}: raw canonicalize `{pattern}` outside relay_core::fs::canonical",
                            i + 1
                        ));
                    }
                    break;
                }
            }
        }
    }
    assert!(
        owner_hits > 0,
        "relay-core/src/fs.rs canonicalizes nothing (stale lock?)"
    );
    assert!(
        violations.is_empty(),
        "canonicalize paths only through relay_core::fs::canonical:\n{}",
        violations.join("\n")
    );
}

/// TESTKIT-REPO: ningún test crea su propio repo git (`git init`) fuera de
/// `relay-core/src/testkit/repo.rs`, la primitiva que arma la plantilla una
/// vez por binario y entrega una copia propia por test. Cubre
/// `crates/*/tests/**` completos y, en `src`, desde `#[cfg(test)]` (los
/// `*_pruebas.rs` son test enteros).
///
/// Trinquete: `VIOLADORES` lista los archivos que todavía crean su repo y
/// solo puede achicarse a partir de `LINEA_BASE`, la foto congelada del día
/// que se agregó la regla. Un archivo nuevo violando la regla, uno que ya
/// migró y sigue listado, o una entrada que no esté en la línea base, fallan.
#[test]
fn no_test_creates_a_git_repo_outside_testkit_repo() {
    const OWNER: &str = "relay-core/src/testkit/repo.rs";

    const LINEA_BASE: &[&str] = &[
        "relay-cli/src/cmd/away_pruebas.rs",
        "relay-cli/src/cmd/gate_ejecutar.rs",
        "relay-cli/src/cmd/skill_al_dia/origen.rs",
        "relay-cli/src/cmd/skill_al_dia/sincronizar.rs",
        "relay-cli/tests/it/away.rs",
        "relay-cli/tests/it/cerrar_cli.rs",
        "relay-cli/tests/it/cerrar_mergeada_rebasada.rs",
        "relay-cli/tests/it/control.rs",
        "relay-cli/tests/it/descartar_mundo/mod.rs",
        "relay-cli/tests/it/detener_servicio_cli.rs",
        "relay-cli/tests/it/dist_cli.rs",
        "relay-cli/tests/it/entregar_cli.rs",
        "relay-cli/tests/it/entregar_duplicados.rs",
        "relay-cli/tests/it/entregar_encolado.rs",
        "relay-cli/tests/it/estado_rapido.rs",
        "relay-cli/tests/it/gate_rojo_recibo.rs",
        "relay-cli/tests/it/instalacion_limpia.rs",
        "relay-cli/tests/it/linea_cerrar_cli.rs",
        "relay-cli/tests/it/linea_descartar_cli.rs",
        "relay-cli/tests/it/mapa_compactacion_cli.rs",
        "relay-cli/tests/it/rendimiento_cli.rs",
        "relay-cli/tests/it/request_transition_cli.rs",
        "relay-cli/tests/it/skill_al_dia_plugin.rs",
        "relay-cli/tests/it/skill_tras_merge_cli.rs",
        "relay-cli/tests/it/tablero_al_dia_cli.rs",
        "relay-cli/tests/it/turn_end_progreso.rs",
        "relay-dist/src/snapshot.rs",
        "relay-dist/tests/it/dist_build.rs",
        "relay-dist/tests/it/dist_publish.rs",
        "relay-dist/tests/it/firma.rs",
        "relay-engine/tests/it/alarma_merge.rs",
        "relay-engine/tests/it/auto_prompt.rs",
        "relay-engine/tests/it/aviso_pr.rs",
        "relay-engine/tests/it/aviso_pr_cubre.rs",
        "relay-engine/tests/it/aviso_pr_mapa.rs",
        "relay-engine/tests/it/candados_ok_cola.rs",
        "relay-engine/tests/it/checks_registro.rs",
        "relay-engine/tests/it/cierre_git.rs",
        "relay-engine/tests/it/delivery.rs",
        "relay-engine/tests/it/delivery_check.rs",
        "relay-engine/tests/it/delivery_retoque.rs",
        "relay-engine/tests/it/fuente_unica_r6.rs",
        "relay-engine/tests/it/kernel_memory_budget.rs",
        "relay-engine/tests/it/lanzador_encolar.rs",
        "relay-engine/tests/it/mantencion.rs",
        "relay-engine/tests/it/mapa_compactacion.rs",
        "relay-engine/tests/it/mecanico.rs",
        "relay-engine/tests/it/merge_auto.rs",
        "relay-engine/tests/it/merge_cli.rs",
        "relay-engine/tests/it/merge_encolar.rs",
        "relay-engine/tests/it/merge_previo.rs",
        "relay-engine/tests/it/merge_veto.rs",
        "relay-engine/tests/it/motor_eficiente.rs",
        "relay-engine/tests/it/motor_pasada_barata.rs",
        "relay-engine/tests/it/pedido_propio.rs",
        "relay-engine/tests/it/poda_pareja.rs",
        "relay-engine/tests/it/prefirma.rs",
        "relay-engine/tests/it/prefirma_aplicar.rs",
        "relay-engine/tests/it/prefirma_reglas.rs",
        "relay-engine/tests/it/preview_espera.rs",
        "relay-engine/tests/it/reconciliar.rs",
        "relay-engine/tests/it/recursos.rs",
        "relay-engine/tests/it/recursos_build_dirs.rs",
        "relay-engine/tests/it/reencolar.rs",
        "relay-engine/tests/it/registro_completar.rs",
        "relay-engine/tests/it/registro_git.rs",
        "relay-engine/tests/it/registro_pr.rs",
        "relay-engine/tests/it/registro_preview.rs",
        "relay-engine/tests/it/registro_reemplazo.rs",
        "relay-engine/tests/it/registro_rework_hereda.rs",
        "relay-engine/tests/it/request_states_clean.rs",
        "relay-engine/tests/it/resuelto_paridad.rs",
        "relay-engine/tests/it/retry_desde_trabajando.rs",
        "relay-engine/tests/it/revisar_aplicar.rs",
        "relay-gate/tests/it/arbol_generado_gate.rs",
        "relay-gate/tests/it/arbol_huerfano.rs",
        "relay-gate/tests/it/atribucion.rs",
        "relay-gate/tests/it/borrados.rs",
        "relay-gate/tests/it/config_del_arbol.rs",
        "relay-gate/tests/it/delivery_repo.rs",
        "relay-gate/tests/it/disco.rs",
        "relay-gate/tests/it/environment.rs",
        "relay-gate/tests/it/firma_combina.rs",
        "relay-gate/tests/it/full_repo.rs",
        "relay-gate/tests/it/recursos_cache.rs",
        "relay-gate/tests/it/recursos_pesados.rs",
        "relay-gate/tests/it/recycled_target.rs",
        "relay-gate/tests/it/seleccion_repo.rs",
        "relay-git/tests/it/no_editor.rs",
        "relay-request/src/lineas.rs",
        "relay-request/tests/it/lineas_abrir.rs",
        "relay-request/tests/it/lineas_cierre.rs",
        "relay-request/tests/it/lineas_descarte.rs",
        "relay-request/tests/it/lineas_integra.rs",
        "relay-request/tests/it/lineas_limpia.rs",
        "relay-request/tests/it/lineas_remotas.rs",
        "relay-request/tests/it/lineas_sync.rs",
    ];

    const VIOLADORES: &[&str] = &[
        "relay-cli/src/cmd/gate_ejecutar.rs",
        "relay-cli/src/cmd/skill_al_dia/origen.rs",
        "relay-cli/src/cmd/skill_al_dia/sincronizar.rs",
        "relay-cli/tests/it/entregar_duplicados.rs",
        "relay-cli/tests/it/entregar_encolado.rs",
        "relay-cli/tests/it/estado_rapido.rs",
        "relay-cli/tests/it/gate_rojo_recibo.rs",
        "relay-cli/tests/it/instalacion_limpia.rs",
        "relay-cli/tests/it/mapa_compactacion_cli.rs",
        "relay-cli/tests/it/rendimiento_cli.rs",
        "relay-cli/tests/it/request_transition_cli.rs",
        "relay-cli/tests/it/skill_al_dia_plugin.rs",
        "relay-cli/tests/it/skill_tras_merge_cli.rs",
        "relay-engine/tests/it/auto_prompt.rs",
        "relay-engine/tests/it/aviso_pr_cubre.rs",
        "relay-engine/tests/it/aviso_pr_mapa.rs",
        "relay-engine/tests/it/kernel_memory_budget.rs",
        "relay-engine/tests/it/registro_completar.rs",
        "relay-engine/tests/it/retry_desde_trabajando.rs",
        "relay-gate/tests/it/arbol_generado_gate.rs",
        "relay-gate/tests/it/arbol_huerfano.rs",
        "relay-gate/tests/it/atribucion.rs",
        "relay-gate/tests/it/borrados.rs",
        "relay-gate/tests/it/config_del_arbol.rs",
        "relay-gate/tests/it/delivery_repo.rs",
        "relay-gate/tests/it/disco.rs",
        "relay-gate/tests/it/recursos_cache.rs",
        "relay-gate/tests/it/recycled_target.rs",
        "relay-git/tests/it/no_editor.rs",
    ];

    // El trinquete solo se achica: cada entrada activa viene de la base.
    let mut base = LINEA_BASE.iter();
    for archivo in VIOLADORES {
        assert!(
            base.any(|b| b == archivo),
            "{archivo} no está en la línea base: el trinquete solo se achica"
        );
    }

    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut actuales: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == OWNER {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        let Some(segmento) = lineas_de_test(&rel, &text) else {
            continue;
        };
        if crea_repo_git(&segmento) {
            actuales.push(rel);
        }
    }

    let problemas = veredicto_repos(&actuales, VIOLADORES);
    assert!(problemas.is_empty(), "{}", problemas.join("\n"));
}

/// Veredicto del candado de repos: una violación nueva por archivo y una
/// entrada estancada por cada archivo del trinquete que ya no viola.
fn veredicto_repos(actuales: &[String], permitidos: &[&str]) -> Vec<String> {
    let mut problemas = Vec::new();
    for archivo in actuales {
        if !permitidos.contains(&archivo.as_str()) {
            problemas.push(format!(
                "{archivo}: crea un repo git en código de test (usa relay_core::testkit::repo)"
            ));
        }
    }
    for archivo in permitidos {
        if !actuales.iter().any(|a| a == archivo) {
            problemas.push(format!(
                "{archivo}: ya no crea un repo git; sácalo del trinquete (la lista solo se achica)"
            ));
        }
    }
    problemas
}

/// Líneas de test de `rel`: el archivo entero si vive bajo `tests/` o es un
/// `*_pruebas.rs`; si no, desde `#[cfg(test)]` (módulos de test de `src`).
fn lineas_de_test<'a>(rel: &str, texto: &'a str) -> Option<Vec<&'a str>> {
    let lineas: Vec<&str> = texto.lines().collect();
    if rel.contains("/tests/") || rel.ends_with("_pruebas.rs") {
        return Some(lineas);
    }
    let inicio = lineas.iter().position(|l| l.contains("#[cfg(test)]"))?;
    Some(lineas[inicio..].to_vec())
}

/// Si el segmento de test crea un repo git: hay un token `"init"` y un
/// proceso git en el mismo archivo (`"git"` en el argv o una llamada a un
/// helper `git(...)`/`git_en(...)`).
fn crea_repo_git(lineas: &[&str]) -> bool {
    let codigo = || {
        lineas
            .iter()
            .copied()
            .filter(|l| !l.trim_start().starts_with("//"))
    };
    let init = codigo().any(|l| l.contains("\"init\""));
    let git =
        codigo().any(|l| l.contains("\"git\"") || l.contains("git(") || l.contains("git_en("));
    init && git
}

/// El candado falla con un archivo nuevo que corre `git init`, y falla si el
/// trinquete trae un archivo que ya no viola la regla.
#[test]
fn el_candado_de_repos_falla_con_un_archivo_nuevo_y_con_uno_migrado() {
    let nuevo = vec!["relay-x/tests/it/nuevo.rs".to_string()];
    let problemas = veredicto_repos(&nuevo, &["relay-x/tests/it/viejo.rs"]);
    assert!(
        problemas
            .iter()
            .any(|l| l.contains("nuevo.rs") && l.contains("relay_core::testkit::repo")),
        "{problemas:?}"
    );
    assert!(
        problemas
            .iter()
            .any(|l| l.contains("viejo.rs") && l.contains("solo se achica")),
        "{problemas:?}"
    );
    assert!(veredicto_repos(&nuevo, &["relay-x/tests/it/nuevo.rs"]).is_empty());
}

/// TESTS-DIR-AISLADO: ningún test pide el binario de relay
/// (`CARGO_BIN_EXE_relay`) fuera de `relay-core/src/testkit/bin.rs`, el
/// constructor que siempre fija `AGENT_RELAY_DIR` en un temporal del test.
/// Cubre `crates/*/tests/**` completos y, en `src`, desde `#[cfg(test)]`
/// (los `*_pruebas.rs` son test enteros), como el candado de repos.
///
/// Trinquete: `VIOLADORES` lista los archivos que todavía piden el binario
/// crudo y solo puede achicarse a partir de `LINEA_BASE`, la foto congelada
/// del día que se agregó la regla. Un archivo nuevo violando la regla, uno
/// que ya migró y sigue listado, o una entrada que no esté en la línea base,
/// fallan.
#[test]
fn no_test_launches_relay_outside_testkit_bin() {
    const OWNER: &str = "relay-core/src/testkit/bin.rs";

    const LINEA_BASE: &[&str] = &[
        "relay-cli/tests/it/ancla.rs",
        "relay-cli/tests/it/away.rs",
        "relay-cli/tests/it/baseline.rs",
        "relay-cli/tests/it/bases_sueltas_cli.rs",
        "relay-cli/tests/it/buzon_unico.rs",
        "relay-cli/tests/it/cerrar_cli.rs",
        "relay-cli/tests/it/cerrar_mergeada_rebasada.rs",
        "relay-cli/tests/it/cerrar_tras_merge_cli.rs",
        "relay-cli/tests/it/compromiso_cli.rs",
        "relay-cli/tests/it/control.rs",
        "relay-cli/tests/it/descartar_mundo/mod.rs",
        "relay-cli/tests/it/despertar_grok.rs",
        "relay-cli/tests/it/detener_servicio_cli.rs",
        "relay-cli/tests/it/dev_worktree_cli.rs",
        "relay-cli/tests/it/dev_worktree_raiz_buzon_cli.rs",
        "relay-cli/tests/it/dev_worktree.rs",
        "relay-cli/tests/it/dist_cli.rs",
        "relay-cli/tests/it/encargo_obligacion.rs",
        "relay-cli/tests/it/entregar_cli.rs",
        "relay-cli/tests/it/entregar_duplicados.rs",
        "relay-cli/tests/it/entregar_encolado.rs",
        "relay-cli/tests/it/estado_cli.rs",
        "relay-cli/tests/it/estado_rapido.rs",
        "relay-cli/tests/it/flag_sin_valor.rs",
        "relay-cli/tests/it/gate_rojo_recibo.rs",
        "relay-cli/tests/it/gate_tests_avisar.rs",
        "relay-cli/tests/it/generar_estricto.rs",
        "relay-cli/tests/it/inbox_ack.rs",
        "relay-cli/tests/it/inbox_avisar.rs",
        "relay-cli/tests/it/inbox_ayuda.rs",
        "relay-cli/tests/it/inbox_listo_cli.rs",
        "relay-cli/tests/it/inbox_messages.rs",
        "relay-cli/tests/it/inbox_pide.rs",
        "relay-cli/tests/it/inbox_po_alias.rs",
        "relay-cli/tests/it/inbox_re_objeto.rs",
        "relay-cli/tests/it/inbox_re_sin_sesion.rs",
        "relay-cli/tests/it/inbox_sondeo_cli.rs",
        "relay-cli/tests/it/instalacion_limpia.rs",
        "relay-cli/tests/it/lanzables_cli.rs",
        "relay-cli/tests/it/lanzar_retry_cli.rs",
        "relay-cli/tests/it/lectura_cli.rs",
        "relay-cli/tests/it/linea_metricas_cli.rs",
        "relay-cli/tests/it/log_consultas.rs",
        "relay-cli/tests/it/mapa_compactacion_cli.rs",
        "relay-cli/tests/it/mapa_preparar.rs",
        "relay-cli/tests/it/mapa_racha.rs",
        "relay-cli/tests/it/mapa_uso.rs",
        "relay-cli/tests/it/motor_unico.rs",
        "relay-cli/tests/it/orca_vistas_cli.rs",
        "relay-cli/tests/it/pulso_cli.rs",
        "relay-cli/tests/it/raiz_symlink.rs",
        "relay-cli/tests/it/recordatorio_po.rs",
        "relay-cli/tests/it/recursos_ranuras.rs",
        "relay-cli/tests/it/registrar_preview_cli.rs",
        "relay-cli/tests/it/rendimiento_cli.rs",
        "relay-cli/tests/it/request_reconcile_cli.rs",
        "relay-cli/tests/it/request_transition_cli.rs",
        "relay-cli/tests/it/ruta_no_es_buzon.rs",
        "relay-cli/tests/it/scan_cli.rs",
        "relay-cli/tests/it/skill_al_dia_plugin.rs",
        "relay-cli/tests/it/skill_tras_merge_cli.rs",
        "relay-cli/tests/it/status_alta_depende_cli.rs",
        "relay-cli/tests/it/status_alta_deps.rs",
        "relay-cli/tests/it/status_alta_mapa.rs",
        "relay-cli/tests/it/status_decision_cli.rs",
        "relay-cli/tests/it/status_marcar_cli.rs",
        "relay-cli/tests/it/status_reactivar.rs",
        "relay-cli/tests/it/tablero_al_dia_cli.rs",
        "relay-cli/tests/it/tiempos_isolated.rs",
        "relay-cli/tests/it/turn_end_compromiso.rs",
        "relay-cli/tests/it/turn_end_encargo.rs",
        "relay-cli/tests/it/turn_end_progreso.rs",
        "relay-cli/tests/it/wake_cli.rs",
    ];

    const VIOLADORES: &[&str] = &[
        "relay-cli/tests/it/buzon_unico.rs",
        "relay-cli/tests/it/cerrar_cli.rs",
        "relay-cli/tests/it/cerrar_mergeada_rebasada.rs",
        "relay-cli/tests/it/cerrar_tras_merge_cli.rs",
        "relay-cli/tests/it/descartar_mundo/mod.rs",
        "relay-cli/tests/it/despertar_grok.rs",
        "relay-cli/tests/it/detener_servicio_cli.rs",
        "relay-cli/tests/it/entregar_cli.rs",
        "relay-cli/tests/it/entregar_duplicados.rs",
        "relay-cli/tests/it/entregar_encolado.rs",
        "relay-cli/tests/it/estado_rapido.rs",
        "relay-cli/tests/it/gate_rojo_recibo.rs",
        "relay-cli/tests/it/gate_tests_avisar.rs",
        "relay-cli/tests/it/inbox_ack.rs",
        "relay-cli/tests/it/inbox_sondeo_cli.rs",
        "relay-cli/tests/it/instalacion_limpia.rs",
        "relay-cli/tests/it/lectura_cli.rs",
        "relay-cli/tests/it/linea_metricas_cli.rs",
        "relay-cli/tests/it/mapa_compactacion_cli.rs",
        "relay-cli/tests/it/mapa_preparar.rs",
        "relay-cli/tests/it/mapa_uso.rs",
        "relay-cli/tests/it/orca_vistas_cli.rs",
        "relay-cli/tests/it/pulso_cli.rs",
        "relay-cli/tests/it/raiz_symlink.rs",
        "relay-cli/tests/it/recursos_ranuras.rs",
        "relay-cli/tests/it/rendimiento_cli.rs",
        "relay-cli/tests/it/ruta_no_es_buzon.rs",
        "relay-cli/tests/it/scan_cli.rs",
        "relay-cli/tests/it/status_decision_cli.rs",
        "relay-cli/tests/it/status_marcar_cli.rs",
        "relay-cli/tests/it/status_reactivar.rs",
        "relay-cli/tests/it/tiempos_isolated.rs",
    ];

    // El trinquete solo se achica: cada entrada activa viene de la base.
    let mut base = LINEA_BASE.iter();
    for archivo in VIOLADORES {
        assert!(
            base.any(|b| b == archivo),
            "{archivo} no está en la línea base: el trinquete solo se achica"
        );
    }

    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut actuales: Vec<String> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == OWNER {
            continue;
        }
        let text = std::fs::read_to_string(file).expect("read rs file");
        let Some(segmento) = lineas_de_test(&rel, &text) else {
            continue;
        };
        if pide_el_binario(&segmento) {
            actuales.push(rel);
        }
    }

    let problemas = veredicto_binario(&actuales, VIOLADORES);
    assert!(problemas.is_empty(), "{}", problemas.join("\n"));
}

/// Veredicto del candado del binario: una violación nueva por archivo y una
/// entrada estancada por cada archivo del trinquete que ya no viola.
fn veredicto_binario(actuales: &[String], permitidos: &[&str]) -> Vec<String> {
    let mut problemas = Vec::new();
    for archivo in actuales {
        if !permitidos.contains(&archivo.as_str()) {
            problemas.push(format!(
                "{archivo}: pide el binario relay fuera de testkit::bin \
                 (usa relay_core::testkit::bin::relay!)"
            ));
        }
    }
    for archivo in permitidos {
        if !actuales.iter().any(|a| a == archivo) {
            problemas.push(format!(
                "{archivo}: ya no pide el binario relay; sácalo del trinquete (la lista solo se achica)"
            ));
        }
    }
    problemas
}

/// Si el segmento de test pide el binario: nombra `CARGO_BIN_EXE_relay` en
/// una línea de código (los comentarios no cuentan).
fn pide_el_binario(lineas: &[&str]) -> bool {
    // Partido para que este archivo no se nombre a sí mismo como violador.
    const NEEDLE: &str = concat!("CARGO_BIN_EXE", "_relay");
    lineas
        .iter()
        .filter(|l| !l.trim_start().starts_with("//"))
        .any(|l| l.contains(NEEDLE))
}

/// Names in a TOML `setup` value: nextest accepts one name or a list.
fn nombres_de_setup(v: &toml::Value) -> Vec<&str> {
    match v {
        toml::Value::String(s) => vec![s.as_str()],
        toml::Value::Array(a) => a.iter().filter_map(toml::Value::as_str).collect(),
        _ => vec![],
    }
}

/// `filter` of every `[[profile.*.scripts]]` entry whose `setup` is `setup`.
fn filtros_del_setup(texto: &str, setup: &str) -> Vec<Option<String>> {
    let doc: toml::Value = toml::from_str(texto).expect("parse .config/nextest.toml");
    let mut filtros = vec![];
    let Some(perfiles) = doc.get("profile").and_then(toml::Value::as_table) else {
        return filtros;
    };
    for perfil in perfiles.values() {
        let Some(scripts) = perfil.get("scripts").and_then(toml::Value::as_array) else {
            continue;
        };
        for script in scripts {
            let corre = script
                .get("setup")
                .is_some_and(|v| nombres_de_setup(v).contains(&setup));
            if corre {
                filtros.push(
                    script
                        .get("filter")
                        .and_then(toml::Value::as_str)
                        .map(str::to_string),
                );
            }
        }
    }
    filtros
}

/// SETUP-AISLADO-A-TODOS: the nextest isolation setup must cover every test
/// binary (`filter = "all()"`), not a hand-picked package list. A package
/// outside the filter inherits the real `~/.agent-relay`, and a test that
/// spawns `relay` writes into the machine registry; the binary lock only
/// catches the tests that name `CARGO_BIN_EXE_relay`.
#[test]
fn el_setup_de_aislamiento_cubre_todos_los_binarios_de_test() {
    let texto = std::fs::read_to_string(workspace_root().join(".config/nextest.toml"))
        .expect("read .config/nextest.toml");
    let filtros = filtros_del_setup(&texto, "aislar-maquina");
    assert!(
        !filtros.is_empty(),
        "no [[profile.*.scripts]] entry runs the aislar-maquina setup"
    );
    for filtro in filtros {
        assert_eq!(
            filtro.as_deref(),
            Some("all()"),
            "the isolation setup must cover every test binary: a package \
             outside it inherits the real ~/.agent-relay"
        );
    }
}

/// El parser a mano no entendía comillas simples, un `setup` en lista ni el
/// comentario final; el crate `toml` lee los tres.
#[test]
fn filtros_del_setup_lee_el_toml_completo() {
    let texto = r#"
[[profile.default.scripts]]
filter = 'all()' # antes era una lista de paquetes
setup = "aislar-maquina"

[[profile.ci.scripts]]
filter = "package(relay-cli)"
setup = ["otro", "aislar-maquina"]

[[profile.ci.scripts]]
filter = "package(relay-dist)"
setup = "otro"
"#;
    let mut filtros = filtros_del_setup(texto, "aislar-maquina");
    filtros.sort();
    assert_eq!(
        filtros,
        vec![
            Some("all()".to_string()),
            Some("package(relay-cli)".to_string()),
        ]
    );
}

/// SETUP-AISLADO-A-TODOS: the setup exports the suite marker to every test
/// binary (`filter = "all()"`), so a test that returns early on it is skipped
/// in silence and still reports green. No test under the filter may keep that
/// guard: drop it, or drop the marker for the test body with
/// `relay_core::testkit::SinSuite`.
#[test]
fn ningun_test_se_salta_cuando_el_setup_marca_la_suite() {
    // Partidos para que este archivo no se nombre a sí mismo como culpable.
    const MARCA: &str = concat!("AGENT_RELAY_TEST", "_REPO");
    const CLAVE: &str = concat!("SU", "ITE");
    const SALTO: &str = "is_ok";
    const AYUDA: &str = concat!("en_", "suite()");

    let texto = std::fs::read_to_string(workspace_root().join(".config/nextest.toml"))
        .expect("read .config/nextest.toml");
    assert!(
        filtros_del_setup(&texto, "aislar-maquina")
            .iter()
            .any(|f| f.as_deref() == Some("all()")),
        "the isolation setup no longer covers every binary: this lock assumes all()"
    );

    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    let mut culpables = vec![];
    for file in &files {
        let texto = std::fs::read_to_string(file).expect("read rs file");
        let lineas: Vec<&str> = texto.lines().collect();
        // Test lines, like `lineas_de_test`: the whole file under `tests/`
        // or a `*_pruebas.rs`, else from `#[cfg(test)]` on. The helper and
        // constant forms only count there: production branches on the
        // marker on purpose (that is what the marker is for), and inline
        // test modules in `src` are tests too.
        let inicio_test = if file.components().any(|c| c.as_os_str() == "tests")
            || file
                .file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with("_pruebas.rs"))
        {
            Some(0)
        } else {
            lineas.iter().position(|l| l.contains("#[cfg(test)]"))
        };
        for (n, linea) in lineas.iter().enumerate() {
            if linea.trim_start().starts_with("//") {
                continue;
            }
            let en_test = inicio_test.is_some_and(|i| n >= i);
            let ventana3 = lineas[n..(n + 3).min(lineas.len())].join(" ");
            let ventana4 = lineas[n..(n + 4).min(lineas.len())].join(" ");
            let salta = linea.contains(MARCA) && ventana3.contains(SALTO);
            let salta_clave = en_test
                && linea.contains(CLAVE)
                && ventana3.contains(SALTO)
                && ventana4.contains("return");
            let salta_ayuda = en_test && linea.contains(AYUDA) && ventana4.contains("return");
            if salta || salta_clave || salta_ayuda {
                let rel = file.strip_prefix(&root).unwrap_or(file);
                culpables.push(format!("{}:{}", rel.display(), n + 1));
                break;
            }
        }
    }
    assert!(
        culpables.is_empty(),
        "test skipped under the setup ({MARCA}=1): drop the guard or remove the \
         marker with relay_core::testkit::SinSuite\n{}",
        culpables.join("\n")
    );
}

/// El candado falla con un archivo nuevo que pide el binario, y falla si el
/// trinquete trae un archivo que ya no lo pide.
#[test]
fn el_candado_de_binario_falla_con_un_archivo_nuevo_y_con_uno_migrado() {
    let nuevo = vec!["relay-x/tests/it/nuevo.rs".to_string()];
    let problemas = veredicto_binario(&nuevo, &["relay-x/tests/it/viejo.rs"]);
    assert!(
        problemas
            .iter()
            .any(|l| l.contains("nuevo.rs") && l.contains("testkit::bin::relay!")),
        "{problemas:?}"
    );
    assert!(
        problemas
            .iter()
            .any(|l| l.contains("viejo.rs") && l.contains("solo se achica")),
        "{problemas:?}"
    );
    assert!(veredicto_binario(&nuevo, &["relay-x/tests/it/nuevo.rs"]).is_empty());
}

/// Una fila por doble compartido del testkit: qué se define, dónde vive el
/// único dueño y el trinquete de archivos que todavía lo repiten.
struct ReglaDoble {
    /// Nombre definido por el test (`fn <nombre>`) o `Mundo` para el `impl`.
    nombre: &'static str,
    /// Archivo del testkit que lo define.
    dueno: &'static str,
    /// Foto congelada del día que se agregó la regla: ninguna entrada nueva
    /// puede entrar al trinquete.
    linea_base: &'static [&'static str],
    /// Archivos que todavía violan la regla; solo se achica.
    violadores: &'static [&'static str],
}

/// TESTKIT-DOBLES: los dobles que cada test arma a mano (el epoch fijo de los
/// avisos y el mundo de las reglas) viven una vez en el testkit de su crate.
/// Una regla nueva es una fila acá, no una función nueva.
const DOBLES: &[ReglaDoble] = &[
    ReglaDoble {
        nombre: "epoch",
        dueno: "relay-avisos/src/testkit.rs",
        linea_base: &[
            "relay-avisos/tests/it/envio.rs",
            "relay-engine/tests/it/aviso_pr.rs",
            "relay-engine/tests/it/aviso_pr_cubre.rs",
            "relay-engine/tests/it/aviso_pr_mapa.rs",
            "relay-engine/tests/it/fuente_unica_r6.rs",
            "relay-engine/tests/it/pedido_propio.rs",
            "relay-engine/tests/it/prefirma_aplicar.rs",
            "relay-engine/tests/it/preview_espera.rs",
            "relay-engine/tests/it/registro_completar.rs",
            "relay-engine/tests/it/registro_pr.rs",
            "relay-engine/tests/it/registro_rework_hereda.rs",
            "relay-request/tests/it/alarmas.rs",
        ],
        violadores: &[],
    },
    ReglaDoble {
        nombre: "Mundo",
        dueno: "relay-engine-entrega/src/testkit.rs",
        linea_base: &[
            "relay-engine-motor/src/motor_real.rs",
            "relay-engine/tests/it/entrega_motor.rs",
            "relay-engine/tests/it/motor_reglas.rs",
            "relay-engine/tests/it/pr_quieta.rs",
            "relay-engine/tests/it/stuck.rs",
        ],
        violadores: &[],
    },
];

/// Módulo del dueño para el mensaje (`relay-core/src/testkit.rs` →
/// `relay_core::testkit`).
fn modulo(dueno: &str) -> String {
    let (crate_, resto) = dueno.split_once("/src/").unwrap_or(("", dueno));
    let resto = resto.trim_end_matches(".rs").replace('/', "::");
    format!("{crate_}::{resto}").replace('-', "_")
}

/// Si el segmento de test define el doble `nombre` fuera del testkit. Para
/// `Mundo` solo cuenta el trait de las reglas: un `impl Mundo` de
/// `merge_cadena`, del lanzador o de otro crate es otro contrato.
fn define_doble(nombre: &str, lineas: &[&str]) -> bool {
    let codigo = || {
        lineas
            .iter()
            .copied()
            .filter(|l| !l.trim_start().starts_with("//"))
    };
    if nombre != "Mundo" {
        // Solo definiciones con cuerpo: `fn epoch(&self) -> f64;` es la
        // declaración del trait, no una copia.
        return codigo().any(|l| defines(l, nombre) && l.contains('{'));
    }
    let mut importa_reglas = false;
    let mut implementa = false;
    for linea in codigo() {
        if linea.trim_start().starts_with("use ")
            && linea.contains("reglas")
            && (linea.contains("Mundo") || linea.contains('*'))
        {
            importa_reglas = true;
        }
        if linea.contains("impl") && linea.contains("Mundo for") {
            implementa = true;
            if linea.contains("reglas") {
                importa_reglas = true;
            }
        }
    }
    implementa && importa_reglas
}

/// Veredicto del trinquete de dobles: una violación nueva por archivo y una
/// entrada estancada por cada archivo listado que ya no viola.
fn veredicto_dobles(actuales: &[String], regla: &ReglaDoble) -> Vec<String> {
    let mut problemas = Vec::new();
    let uso = format!("{}::{}", modulo(regla.dueno), regla.nombre);
    for archivo in actuales {
        if !regla.violadores.contains(&archivo.as_str()) {
            problemas.push(format!(
                "{archivo}: define `{}` propio en código de test (usa {uso})",
                regla.nombre
            ));
        }
    }
    for archivo in regla.violadores {
        assert!(
            regla.linea_base.contains(archivo),
            "{archivo} no está en la línea base del trinquete de `{}`",
            regla.nombre
        );
        if !actuales.iter().any(|a| a == archivo) {
            problemas.push(format!(
                "{archivo}: ya no define `{}`; sácalo del trinquete (la lista solo se achica)",
                regla.nombre
            ));
        }
    }
    problemas
}

/// TESTKIT-DOBLES: ningún test define su propio `fn epoch` ni implementa el
/// `Mundo` de las reglas fuera del testkit compartido (el binario lo cubre
/// `no_test_launches_relay_outside_testkit_bin`).
#[test]
fn no_test_defines_its_own_shared_double() {
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut actuales: Vec<(&str, String)> = vec![];
    for file in &files {
        let rel = file
            .strip_prefix(root.join("crates"))
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(file).expect("read rs file");
        let Some(segmento) = lineas_de_test(&rel, &text) else {
            continue;
        };
        for regla in DOBLES {
            if rel == regla.dueno {
                continue;
            }
            if define_doble(regla.nombre, &segmento) {
                actuales.push((regla.nombre, rel.clone()));
            }
        }
    }

    let mut problemas = Vec::new();
    for regla in DOBLES {
        let de_regla: Vec<String> = actuales
            .iter()
            .filter(|(nombre, _)| *nombre == regla.nombre)
            .map(|(_, archivo)| archivo.clone())
            .collect();
        problemas.extend(veredicto_dobles(&de_regla, regla));
    }
    assert!(problemas.is_empty(), "{}", problemas.join("\n"));
}

/// El trinquete de dobles falla con un archivo nuevo y con uno ya migrado.
#[test]
fn el_candado_de_dobles_falla_con_un_archivo_nuevo_y_con_uno_migrado() {
    let regla = ReglaDoble {
        nombre: "epoch",
        dueno: "relay-avisos/src/testkit.rs",
        linea_base: &["relay-x/tests/it/viejo.rs"],
        violadores: &["relay-x/tests/it/viejo.rs"],
    };
    let problemas = veredicto_dobles(&["relay-x/tests/it/nuevo.rs".to_string()], &regla);
    assert!(
        problemas
            .iter()
            .any(|l| l.contains("nuevo.rs") && l.contains("relay_avisos::testkit::epoch")),
        "{problemas:?}"
    );
    assert!(
        problemas
            .iter()
            .any(|l| l.contains("viejo.rs") && l.contains("solo se achica")),
        "{problemas:?}"
    );
    assert!(veredicto_dobles(&["relay-x/tests/it/viejo.rs".to_string()], &regla).is_empty());
}

/// BASE-DE-TRABAJO-UNICA: the work base of a head (`merge-base main head`)
/// has one definition, `relay_git::base_de_trabajo`. A bare `"merge-base", `
/// argv (not `--is-ancestor`) anywhere else in a `src` tree fails. The
/// exception list only shrinks.
#[test]
fn merge_base_lives_only_in_ancestro() {
    const OWNER: &str = "relay-git/src/ancestro.rs";
    // Ancestry read by output comparison (`merge-base head remote == head`),
    // not a work base: documented at the call.
    const EXCEPTIONS: &[&str] = &["relay-dist/src/publish.rs"];
    let root = workspace_root();
    let mut files = vec![];
    collect_rs(&root.join("crates"), &mut files);
    assert!(!files.is_empty(), "no source files scanned");

    let mut violations: Vec<String> = vec![];
    let mut owner_hit = false;
    let mut exception_hits: Vec<&str> = vec![];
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
            if line.trim_start().starts_with("//")
                || !line.contains("\"merge-base\", ")
                || line.contains("\"--is-ancestor\"")
            {
                continue;
            }
            if rel == OWNER {
                owner_hit = true;
            } else if let Some(e) = EXCEPTIONS.iter().find(|e| rel == **e) {
                exception_hits.push(e);
            } else {
                violations.push(format!(
                    "{rel}:{}: merge-base outside relay_git::base_de_trabajo",
                    i + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "copied merge-base work bases:\n{}",
        violations.join("\n")
    );
    assert!(owner_hit, "{OWNER} defines no merge-base (stale owner?)");
    for e in EXCEPTIONS {
        assert!(
            exception_hits.contains(e),
            "exception {e} no longer calls merge-base: remove it from the list"
        );
    }
}

/// TESTKIT-EN-INGLES: the testkit identifiers are English. `PALABRAS_TESTKIT`
/// is the Spanish vocabulary frequent in this repo; `LINEA_BASE_TESTKIT` is
/// the frozen snapshot from the day the lock was added, so the list only
/// shrinks (a new word fails `the_spanish_word_list_only_shrinks`). Words the
/// testkit cannot avoid (trait method names of `Mundo`, `Reloj`, `Proceso`,
/// `Criador`, `Instante::nuevo`, `ruta_externa`, ...) are deliberately absent.
const PALABRAS_TESTKIT: &[&str] = &[
    "archivo",
    "casa",
    "construida",
    "contenido",
    "correr",
    "desde",
    "destino",
    "dormido",
    "entrada",
    "esperado",
    "fallo",
    "falso",
    "fin",
    "lanzados",
    "linea",
    "llamadas",
    "matado",
    "mensaje",
    "padre",
    "plantilla",
    "prefijo",
    "prueba",
    "rama",
    "remoto",
    "respuestas",
    "resultado",
    "salida",
    "semilla",
    "siguiente",
    "temporal",
    "texto",
    "unico",
    "veces",
];

/// Frozen snapshot of `PALABRAS_TESTKIT`: the lock list never grows back.
const LINEA_BASE_TESTKIT: &[&str] = &[
    "archivo",
    "casa",
    "construida",
    "contenido",
    "correr",
    "desde",
    "destino",
    "dormido",
    "entrada",
    "esperado",
    "fallo",
    "falso",
    "fin",
    "lanzados",
    "linea",
    "llamadas",
    "matado",
    "mensaje",
    "padre",
    "plantilla",
    "prefijo",
    "prueba",
    "rama",
    "remoto",
    "respuestas",
    "resultado",
    "salida",
    "semilla",
    "siguiente",
    "temporal",
    "texto",
    "unico",
    "veces",
];

/// Splits `texto` into identifier words: tokens of letters, digits and `_`,
/// cut at `_` and at lower→upper CamelCase boundaries, lowercased.
fn palabras_de_identificadores(texto: &str) -> Vec<String> {
    let mut partes = Vec::new();
    for token in texto.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        for trozo in token.split('_') {
            let mut actual = String::new();
            let mut previo_minuscula = false;
            for c in trozo.chars() {
                if c.is_uppercase() && previo_minuscula && !actual.is_empty() {
                    partes.push(actual.to_lowercase());
                    actual = String::new();
                }
                previo_minuscula = c.is_lowercase() || c.is_numeric();
                actual.push(c);
            }
            if !actual.is_empty() {
                partes.push(actual.to_lowercase());
            }
        }
    }
    partes
}

/// Spanish words used by the identifiers of `texto`.
fn palabras_espanolas(texto: &str, palabras: &[&str]) -> Vec<String> {
    palabras_de_identificadores(texto)
        .into_iter()
        .filter(|p| palabras.contains(&p.as_str()))
        .collect()
}

/// Every source file of the testkit modules of relay-core and relay-engine-entrega.
fn collect_testkit(out: &mut Vec<PathBuf>) {
    let root = workspace_root().join("crates");
    collect_rs(&root.join("relay-core").join("src").join("testkit"), out);
    out.push(root.join("relay-core").join("src").join("testkit.rs"));
    out.push(
        root.join("relay-engine-entrega")
            .join("src")
            .join("testkit.rs"),
    );
}

/// TESTKIT-EN-INGLES: no testkit identifier uses a Spanish word.
#[test]
fn testkit_identifiers_are_english() {
    let mut files = vec![];
    collect_testkit(&mut files);
    assert!(!files.is_empty(), "no testkit files scanned");

    let mut violations: Vec<String> = vec![];
    for file in &files {
        let text = std::fs::read_to_string(file).expect("read rs file");
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for palabra in palabras_espanolas(line, PALABRAS_TESTKIT) {
                violations.push(format!("{}:{}: `{palabra}`", file.display(), i + 1));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "testkit identifiers in Spanish:\n{}",
        violations.join("\n")
    );
}

/// The lock fails with a new Spanish identifier in the testkit.
#[test]
fn the_testkit_lock_fails_with_a_new_spanish_identifier() {
    let violaciones = palabras_espanolas("pub fn casa_de_prueba() {}", PALABRAS_TESTKIT);
    assert!(violaciones.iter().any(|v| v == "casa"), "{violaciones:?}");
    assert!(violaciones.iter().any(|v| v == "prueba"), "{violaciones:?}");
    assert!(
        palabras_espanolas("pub fn fixture_home() {}", PALABRAS_TESTKIT).is_empty(),
        "an English identifier must pass"
    );
}

/// The Spanish word list only shrinks: no word outside the frozen snapshot.
#[test]
fn the_spanish_word_list_only_shrinks() {
    for palabra in PALABRAS_TESTKIT {
        assert!(
            LINEA_BASE_TESTKIT.contains(palabra),
            "{palabra} is not in the baseline: the list only shrinks"
        );
    }
}

/// TESTS-UN-BINARIO-POR-CRATE (owner 2026-12-19): every `tests/*.rs` was its
/// own test binary, linked against the whole tree on every gate (~125 links a
/// run, and sccache does not cache a link). Every crate with integration
/// tests ships them as one binary: `autotests = false` plus a single
/// `[[test]]` at `tests/it/main.rs`, its layout kept closed by
/// `relay_core::testkit::layout::single_binary`. Crates allowed more than one
/// binary; the list only shrinks.
const MORE_THAN_ONE_TEST_BINARY: &[&str] = &[];

/// The command that moves a crate's stray tests under `tests/it/`.
const ONE_BINARY_FIX: &str = "sh scripts/consolidate-tests.sh";

/// The crate under `crates` has integration tests: a `tests/*.rs` or a
/// `tests/<dir>/main.rs` (each one a binary cargo would discover).
fn has_integration_tests(tests: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(tests) else {
        return false;
    };
    entries.flatten().any(|e| {
        let path = e.path();
        if path.is_dir() {
            path.join("main.rs").is_file()
        } else {
            path.extension().is_some_and(|x| x == "rs")
        }
    })
}

/// One line per crate under `crates` that does not ship its integration tests
/// as one binary, and one per `allowed` entry that already does (stale).
fn one_binary_verdict(crates: &Path, allowed: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(crates)
        .expect("read crates/")
        .flatten()
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut problems = Vec::new();
    for krate in &names {
        let dir = crates.join(krate);
        let tests = dir.join("tests");
        if !has_integration_tests(&tests) {
            continue;
        }
        let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).expect("read Cargo.toml");
        let lines: Vec<&str> = manifest.lines().map(str::trim).collect();
        let mut drift = Vec::new();
        if !lines.contains(&"autotests = false") {
            drift.push("Cargo.toml lacks `autotests = false`".to_string());
        }
        let targets = lines.iter().filter(|l| **l == "[[test]]").count();
        if targets != 1 || !lines.contains(&"path = \"tests/it/main.rs\"") {
            drift.push(format!(
                "Cargo.toml declares {targets} [[test]] target(s); expected one, \
                 name = \"it\", path = \"tests/it/main.rs\""
            ));
        }
        if let Err(e) = relay_core::testkit::layout::single_binary(
            &tests,
            &[],
            &format!("{ONE_BINARY_FIX} {krate}"),
        ) {
            drift.push(e);
        }
        let is_allowed = allowed.contains(&krate.as_str());
        if !drift.is_empty() && !is_allowed {
            problems.push(format!(
                "crates/{krate}: integration tests are not one binary: {}",
                drift.join("; ")
            ));
        }
        if drift.is_empty() && is_allowed {
            problems.push(format!(
                "crates/{krate} already ships one test binary: drop it from \
                 MORE_THAN_ONE_TEST_BINARY (the list only shrinks)"
            ));
        }
    }
    problems
}

#[test]
fn every_crate_ships_its_integration_tests_as_one_binary() {
    let problems = one_binary_verdict(&workspace_root().join("crates"), MORE_THAN_ONE_TEST_BINARY);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_one_binary_lock_names_a_crate_with_two_binaries_and_passes_one() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let krate = tmp.path().join("relay-x");
    std::fs::create_dir_all(krate.join("tests")).expect("mkdir");
    std::fs::write(krate.join("Cargo.toml"), "[package]\nname = \"relay-x\"\n").expect("write");
    std::fs::write(krate.join("tests/a.rs"), "").expect("write");
    std::fs::write(krate.join("tests/b.rs"), "").expect("write");
    let problems = one_binary_verdict(tmp.path(), &[]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("crates/relay-x"), "{problems:?}");
    assert!(problems[0].contains("autotests = false"), "{problems:?}");

    std::fs::create_dir_all(krate.join("tests/it")).expect("mkdir");
    for f in ["a.rs", "b.rs"] {
        std::fs::rename(krate.join("tests").join(f), krate.join("tests/it").join(f)).expect("mv");
    }
    std::fs::write(krate.join("tests/it/main.rs"), "mod a;\nmod b;\n").expect("write");
    std::fs::write(
        krate.join("Cargo.toml"),
        "[package]\nname = \"relay-x\"\nautotests = false\n\n[[test]]\nname = \"it\"\npath = \"tests/it/main.rs\"\n",
    )
    .expect("write");
    assert!(one_binary_verdict(tmp.path(), &[]).is_empty());
    let stale = one_binary_verdict(tmp.path(), &["relay-x"]);
    assert!(
        stale.len() == 1 && stale[0].contains("drop it"),
        "{stale:?}"
    );
}

/// True when `manifest` enables the workspace lints: a `[lints]` table
/// with `workspace = true` (the form every crate under `crates/` uses).
fn has_workspace_lints(manifest: &str) -> bool {
    let mut in_lints = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_lints = line == "[lints]";
            if in_lints && line.contains("workspace = true") {
                return true;
            }
            continue;
        }
        if in_lints && line == "workspace = true" {
            return true;
        }
    }
    false
}

/// One line per crate under `crates` whose `Cargo.toml` does not enable
/// `[lints] workspace = true`, so the workspace `unwrap_used`/`expect_used`
/// denies never reach its product code.
fn workspace_lints_verdict(crates: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(crates)
        .expect("read crates/")
        .flatten()
        .filter(|e| e.path().join("Cargo.toml").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut problems = Vec::new();
    for krate in &names {
        let manifest = std::fs::read_to_string(crates.join(krate).join("Cargo.toml"))
            .expect("read Cargo.toml");
        if !has_workspace_lints(&manifest) {
            problems.push(format!(
                "crates/{krate}: Cargo.toml lacks `[lints] workspace = true`"
            ));
        }
    }
    problems
}

#[test]
fn every_crate_enables_the_workspace_lints() {
    let problems = workspace_lints_verdict(&workspace_root().join("crates"));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_workspace_lints_lock_names_a_crate_without_lints_and_passes_one_with_them() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let krate = tmp.path().join("relay-x");
    std::fs::create_dir_all(&krate).expect("mkdir");
    std::fs::write(krate.join("Cargo.toml"), "[package]\nname = \"relay-x\"\n").expect("write");
    let problems = workspace_lints_verdict(tmp.path());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("crates/relay-x"), "{problems:?}");
    assert!(
        problems[0].contains("[lints] workspace = true"),
        "{problems:?}"
    );

    std::fs::write(
        krate.join("Cargo.toml"),
        "[package]\nname = \"relay-x\"\n\n[lints]\nworkspace = true\n",
    )
    .expect("write");
    assert!(workspace_lints_verdict(tmp.path()).is_empty());
}

/// Old-word lock (NOMBRE-6): the tree names the pre-rename word only in
/// the migration steps that recognize it and in historical fixtures.
/// The needle is composed so this file itself does not trip a plain
/// text search for the word.
const AGUJA_NOMBRE_VIEJO: &str = concat!("scr", "um");

/// Historical material that keeps the word byte-for-byte: a CHANGELOG
/// and copied receipts/tickets used as read-only fixtures.
const PREFIJOS_HISTORICOS_NOMBRE_VIEJO: &[&str] = &[
    "CHANGELOG",
    "crates/relay-core/tests/fixtures/recibos/",
    "crates/relay-rules/tests/fixtures/tickets/RUST-12-CONFIG.md",
];

/// (path, lines naming the old word) of every migration step that must
/// recognize the old spelling: the env/plist rewrite (NOMBRE-2), the
/// worktree marker rename (NOMBRE-3), the legacy worktrees root
/// (NOMBRE-4) and the installed-skill rename with its shell guard
/// (NOMBRE-5). Exact counts: a step that stops naming the word must
/// lower its entry here, and a new naming line fails until the entry
/// is raised on purpose.
const PERMITIDOS_NOMBRE_VIEJO: &[(&str, usize)] = &[
    ("adapters/grok/hook.test.js", 1),
    ("adapters/lib/shell_guard.js", 1),
    ("crates/relay-cli/tests/it/dist_cli.rs", 4),
    ("crates/relay-cli/tests/it/skill_al_dia_plugin.rs", 4),
    ("crates/relay-core/src/fs.rs", 1),
    ("crates/relay-dist/src/entradas.rs", 1),
    ("crates/relay-dist/src/instalar.rs", 2),
    ("crates/relay-dist/src/skill.rs", 6),
    ("crates/relay-dist/tests/it/canonicas.rs", 2),
    ("crates/relay-dist/tests/it/instalar.rs", 4),
    ("crates/relay-dist/tests/it/install_sin_atajos_py.rs", 1),
    ("crates/relay-dist/tests/it/nombre_skill.rs", 20),
    ("crates/relay-engine-base/src/instalacion.rs", 2),
    ("crates/relay-engine-base/src/lanzamiento.rs", 1),
    ("crates/relay-engine-motor/src/cierre_pasos.rs", 1),
    ("crates/relay-engine/tests/it/legacy_pass.rs", 4),
    ("crates/relay-engine/tests/it/poda_pareja.rs", 2),
    ("crates/relay-request/src/worktree_marca.rs", 1),
    ("crates/relay-request/tests/it/worktree_marca.rs", 1),
];

/// Directory names a tree walk never descends into: VCS/tool state and
/// build output, none of which is source the lock judges.
const DIRECTORIOS_QUE_EL_CANDADO_SALTA: &[&str] = &[
    ".claude",
    ".codex",
    ".codegraph",
    ".git",
    ".mcview",
    ".pytest_cache",
    ".sesiones",
    ".worktrees",
    "__pycache__",
    "bin",
    "node_modules",
    "reports",
    "target",
];

/// One hit per line naming the old word under `dir`: (relative path,
/// [(line number, trimmed line)]). Binary files are skipped.
fn hallazgos_nombre_viejo(
    dir: &Path,
    raiz: &Path,
    hallados: &mut std::collections::BTreeMap<String, Vec<(usize, String)>>,
) {
    let mut entradas: Vec<_> = std::fs::read_dir(dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .collect();
    entradas.sort_by_key(|e| e.file_name());
    for entrada in entradas {
        let ruta = entrada.path();
        let nombre = entrada.file_name().to_string_lossy().into_owned();
        if entrada.file_type().is_ok_and(|tipo| tipo.is_symlink()) {
            continue;
        }
        if ruta.is_dir() {
            // Tool/build dirs are only skipped at the root: a nested
            // `bin/` or `reports/` in source is still judged.
            let en_raiz = dir == raiz;
            if !(en_raiz && DIRECTORIOS_QUE_EL_CANDADO_SALTA.contains(&nombre.as_str())) {
                hallazgos_nombre_viejo(&ruta, raiz, hallados);
            }
            continue;
        }
        let Ok(rel) = ruta.strip_prefix(raiz) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        // This lock file and the machine-local config (gitignored,
        // never in the judged tree) are not judged.
        if rel == "crates/relay-core/tests/it/primitivas_unicas.rs"
            || rel == ".agent-relay/local.toml"
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&ruta) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let texto = String::from_utf8_lossy(&bytes);
        let hits: Vec<(usize, String)> = texto
            .lines()
            .enumerate()
            .filter(|(_, linea)| linea.to_lowercase().contains(AGUJA_NOMBRE_VIEJO))
            .map(|(i, linea)| (i + 1, linea.trim().chars().take(160).collect::<String>()))
            .collect();
        if !hits.is_empty() {
            hallados.insert(rel, hits);
        }
    }
}

/// One line per file that names the old word outside the agreed
/// count, plus one per stale entry: a listed step that stopped
/// naming the word must be removed from the list on purpose.
fn nombre_viejo_verdict(
    raiz: &Path,
    permitidos: &std::collections::BTreeMap<&str, usize>,
) -> Vec<String> {
    let mut hallados = std::collections::BTreeMap::new();
    hallazgos_nombre_viejo(raiz, raiz, &mut hallados);
    let mut fallas = Vec::new();
    for (rel, hits) in &hallados {
        if PREFIJOS_HISTORICOS_NOMBRE_VIEJO
            .iter()
            .any(|prefijo| rel.starts_with(prefijo))
        {
            continue;
        }
        let detalle: Vec<String> = hits
            .iter()
            .map(|(numero, linea)| format!("{numero}:{linea}"))
            .collect();
        match permitidos.get(rel.as_str()) {
            Some(&esperadas) if esperadas == hits.len() => {}
            Some(&esperadas) => fallas.push(format!(
                "{rel}: {} líneas nombran el nombre viejo (la lista permite \
                 {esperadas}): {}",
                hits.len(),
                detalle.join("; ")
            )),
            None => fallas.push(format!(
                "{rel}: {} líneas nombran el nombre viejo fuera de la \
                 migración: {}",
                hits.len(),
                detalle.join("; ")
            )),
        }
    }
    for (rel, esperadas) in permitidos {
        // A count that moved is already named above; this loop only
        // catches a listed step that stopped naming the word at all.
        if !hallados.contains_key(*rel) {
            fallas.push(format!(
                "{rel}: la lista permite {esperadas} líneas con el nombre \
                 viejo y hoy hay 0; actualiza la lista"
            ));
        }
    }
    fallas
}

#[test]
fn el_arbol_solo_nombra_el_nombre_viejo_en_la_migracion() {
    let permitidos: std::collections::BTreeMap<&str, usize> = PERMITIDOS_NOMBRE_VIEJO
        .iter()
        .map(|(ruta, n)| (*ruta, *n))
        .collect();
    let fallas = nombre_viejo_verdict(&workspace_root(), &permitidos);
    assert!(fallas.is_empty(), "{}", fallas.join("\n"));
}

#[test]
fn el_candado_del_nombre_viejo_nombra_un_archivo_nuevo_y_una_lista_rancia() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let raiz = tmp.path();
    let paso = raiz.join("crates/relay-dist/src/skill.rs");
    std::fs::create_dir_all(paso.parent().expect("parent")).expect("mkdir");
    std::fs::write(
        &paso,
        format!("const A: &str = \"{AGUJA_NOMBRE_VIEJO}-a\";\nconst B: &str = \"{AGUJA_NOMBRE_VIEJO}-b\";\n"),
    )
    .expect("write");
    std::fs::write(
        raiz.join("nuevo.rs"),
        format!("const VIEJA: &str = \"{AGUJA_NOMBRE_VIEJO}-dev.json\";\n"),
    )
    .expect("write");
    let permitidos: std::collections::BTreeMap<&str, usize> =
        std::collections::BTreeMap::from([("crates/relay-dist/src/skill.rs", 2)]);
    let fallas = nombre_viejo_verdict(raiz, &permitidos);
    assert_eq!(fallas.len(), 1, "{fallas:?}");
    assert!(fallas[0].contains("nuevo.rs"), "{fallas:?}");

    std::fs::write(
        &paso,
        format!("const A: &str = \"{AGUJA_NOMBRE_VIEJO}-a\";\n"),
    )
    .expect("write");
    let fallas = nombre_viejo_verdict(raiz, &permitidos);
    assert_eq!(fallas.len(), 2, "{fallas:?}");
    assert!(
        fallas.iter().any(|f| f.contains("la lista permite 2")),
        "{fallas:?}"
    );
}
