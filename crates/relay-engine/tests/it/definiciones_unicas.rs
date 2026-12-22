//! Single definitions (epic net-reduce): one owner list per shared `fn`.
//! This test scans every `crates/*/src` tree and fails when a table
//! `fn <name>` at a word boundary (the same shape as the acceptance `rg`)
//! is defined outside its owner files. An empty owner list means the name
//! must not be defined at all.
//! Later tickets only add rows, never loosen one.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

const TABLE: &[(&str, &[&str])] = &[
    ("leer_lineas", &[]),
    ("leer_sesiones", &[]),
    ("ruta_normal", &[]),
    ("ruta_relativa", &[]),
    ("repo_registrado", &[]),
    ("linea_activa", &[]),
    (
        "depende_declarada",
        &["relay-engine/src/proyeccion/tickets.rs"],
    ),
    (
        "es_sin_entrega",
        &["relay-engine/src/proyeccion/tickets.rs"],
    ),
    // NR-ENGINE-MOTOR: receipt readers live in `receipt_base`; a wrapper
    // with one of these names may only remain where named here (excluded
    // files migrating later and same-named helpers of another kind).
    (
        "recibo",
        &[
            "relay-cli/src/cmd/dev_worktree_descartar.rs",
            "relay-engine-motor/src/tras_merge.rs",
            "relay-engine-entrega/src/aprobar.rs",
            "relay-engine-entrega/src/revisar_aplicar.rs",
        ],
    ),
    ("leer_recibo", &["relay-engine-motor/src/registro_pr.rs"]),
    ("recibos", &[]),
    ("recibos_de", &["relay-engine-entrega/src/resuelto_io.rs"]),
    ("temp_dirs_for", &[]),
    ("ruta_dia", &[]),
    ("fin_efectivo", &[]),
    ("ok_dueno", &[]),
    ("ruta_ticket", &["relay-config/src/rutas.rs"]),
    ("raiz_inbox", &["relay-config/src/rutas.rs"]),
    ("inbox_de", &["relay-config/src/rutas.rs"]),
    ("resolver_base", &["relay-config/src/rutas.rs"]),
    ("rutas_de_gestion", &["relay-config/src/rutas.rs"]),
    // NR-ENGINE-DESPERTAR: time primitives live in `relay_core::tiempo`.
    // `instante_de` and `civil_desde_dias` keep their same-named helpers
    // of another domain (log receipts, observe metrics) where named here.
    ("parsear_iso", &["relay-core/src/tiempo.rs"]),
    ("iso_segundos", &["relay-core/src/tiempo.rs"]),
    ("parsear_estampa", &["relay-core/src/tiempo.rs"]),
    ("waketime_de", &["relay-core/src/tiempo.rs"]),
    (
        "instante_de",
        &["relay-core/src/tiempo.rs", "relay-log/src/importar.rs"],
    ),
    (
        "civil_desde_dias",
        &[
            "relay-core/src/tiempo.rs",
            "relay-observe/src/metricas/fecha.rs",
            "relay-observe/src/observar/formato.rs",
        ],
    ),
    ("ahora_iso", &["relay-core/src/tiempo.rs"]),
    // NR-ENGINE-TEXTO: JSON `texto` readers live in `relay-core/src/json.rs`
    // (the dominant `&str` + `""` shape). Every other `fn texto` keeps a
    // different shape or meaning, or migrates in a later ticket; `text`
    // keeps its own homes, and `texto_string` has no definition yet.
    (
        "texto",
        &[
            "relay-core/src/json.rs",
            "relay-avisos/src/siguiente.rs",
            "relay-avisos/src/terminados.rs",
            "relay-cli/src/cmd/gate_ejecutar.rs",
            "relay-engine/src/avanzar.rs",
            "relay-engine-base/src/firma_ops",
            "relay-engine-base/src/lanzables/motivo",
            "relay-engine/src/lanzador/aviso.rs",
            "relay-engine-entrega/src/lanzador/reap.rs",
            "relay-engine-base/src/lanzamiento.rs",
            "relay-engine-entrega/src/merge_auto.rs",
            "relay-engine-entrega/src/merge_cli.rs",
            "relay-engine-base/src/plazos.rs",
            "relay-engine/src/prefirma.rs",
            "relay-engine-motor/src/reconciliar.rs",
            "relay-engine-servicio/src/registro_preview.rs",
            "relay-engine-entrega/src/revisar_aplicar.rs",
            "relay-engine-base/src/vida.rs",
            "relay-gate/src/cola_reintento.rs",
            "relay-gate/src/nulo.rs",
            "relay-git/src/github.rs",
            "relay-log/src/importar.rs",
            "relay-observe/src/metricas.rs",
            "relay-observe/src/metricas/fuentes.rs",
            "relay-observe/src/metricas/medir.rs",
            "relay-request/src/identidad.rs",
        ],
    ),
    (
        "text",
        &[
            "relay-core/src/json.rs",
            "relay-engine/src/delivery.rs",
            "relay-engine/src/recursos.rs",
            "relay-notify/src/mailbox.rs",
        ],
    ),
    ("gestion_of", &[]),
    ("gestion_de_buzon", &[]),
    // NR-CLI-RUTAS R2: the single `gestion_raiz` lives in relay-config
    // next to `gestion_declarada`; relay-cli delegates to it.
    ("gestion_raiz", &["relay-config/src/rutas.rs"]),
    ("gestion_de_raiz", &[]),
    ("receipts", &[]),
    ("mailbox_root_str", &[]),
    ("texto_string", &[]),
    // NR-CLI-TEXTO: the relay-cli JSON readers delegate to
    // `relay_core::json::texto`; `texto_usuario` lives in relay-avisos and
    // `texto_ancla` in relay-board.
    ("texto_marcado", &[]),
    ("text_field", &[]),
    ("expandir", &[]),
    ("texto_usuario", &["relay-avisos/src/evidencia.rs"]),
    ("texto_ancla", &["relay-board/src/ancla.rs"]),
    ("es_id_dep", &[]),
    // NR-CLI-TIEMPO: clock and civil-date copies in relay-cli are gone;
    // the primitives live in `relay_core::tiempo` / `entorno`.
    ("parse_fecha", &[]),
    ("hoy_texto", &[]),
    ("edad_fila", &[]),
    ("dias_entre", &[]),
    ("desfase", &[]),
    ("fin_tras", &[]),
    ("ahora_min", &[]),
    ("gestion_arg", &[]),
    ("texto_pendientes", &[]),
    // NR-CLI-SALIDA: one output plumbing in relay-cli (`cmd/args.rs` +
    // `salida.rs`); the two `fail` copies of other domains keep their
    // owners. Clocks live in relay-core (`epoch_now` in entorno;
    // `civil_from_days` was renamed `civil_desde_dias` in tiempo, already
    // tabled above, so the old name must not exist anywhere).
    ("parse_args", &[]),
    ("opcion", &[]),
    ("bridge_now", &[]),
    (
        "fail",
        &["relay-gate/src/delivery.rs", "relay-engine/src/rotar.rs"],
    ),
    ("civil_from_days", &[]),
    ("epoch_now", &["relay-core/src/entorno.rs"]),
    // RUTA-PROPIA-LINUX: the running binary's live path lives with
    // `exe_real` in entorno; callers must not read `current_exe()` directly.
    ("exe_actual", &["relay-core/src/entorno.rs"]),
    ("stamp", &[]),
    ("tz_offset_s", &[]),
    ("_texto_para_prueba", &[]),
    // NR-CLI-WORKTREE: the free dev_worktree helpers keep a single owner;
    // `cerrar_sin_merge` names the post-flight excluded file so the later
    // cut cannot grow a second definition.
    (
        "retirar_ticket",
        &["relay-cli/src/cmd/dev_worktree_retirar_ticket.rs"],
    ),
    ("sigue_abierta", &[]),
    ("registrar_linea", &[]),
    (
        "cerrar_sin_merge",
        &["relay-cli/src/cmd/dev_worktree_sin_merge.rs"],
    ),
    ("cerrar_linea", &[]),
    // NR-HOMONIMOS-A1: one anchor-end rule (`focus.rs`, case-insensitive);
    // the strict `ancla.rs` copy now reuses it.
    // NR-HOMONIMOS-A1: one pedido-ticket rule (`rules::trailer`);
    // the `board` and `request` copies now reuse it.
    // NR-HOMONIMOS-A1: one delivered-ids rule per shape (SQL in `log`,
    // root-based in `request`); the engine copy now reuses `request`.
    // NR-HOMONIMOS-A1: one merge-head rule (`request::recibos`, over its
    // own delivered-ids enumeration); the engine copy is gone.
    // NR-HOMONIMOS-A1: legitimate homonyms, locked as a set. `sha_valido`
    // is strict (40-char `_SHA`) in `firmar` and lenient (`SHA_RE` 7..40,
    // short-sha prefix match) in `trailer`; merging either way breaks the
    // other side's callers.
    (
        "sha_valido",
        &[
            "relay-engine-base/src/firmar.rs",
            "relay-rules/src/trailer.rs",
        ],
    ),
    // `es_id` names four different domains: `D-<n>` directives
    // (`ancla_check`), ticket ids (`core::ticket_id`), `M-N`/`D-N` word ids
    // with prefix (`decision_dueno`) and identifier chars (`token`).
    (
        "es_id",
        &[
            "relay-board/src/ancla_check.rs",
            "relay-core/src/ticket_id.rs",
            "relay-engine-servicio/src/decision_dueno.rs",
            "relay-rules/src/token.rs",
        ],
    ),
    ("head_registrado", &["relay-request/src/recibos.rs"]),
    (
        "pedidos_de_pr",
        &["relay-log/src/consultas.rs", "relay-request/src/recibos.rs"],
    ),
    ("es_verdad", &["relay-core/src/json.rs"]),
    ("ticket_de_pedido", &["relay-core/src/ticket_id.rs"]),
    ("es_fin_ancla", &["relay-board/src/focus.rs"]),
    // NR-HOMONIMOS-A2: registry-session rule in engine::destinatario;
    // dist (publish role) and the cli adapter name another question.
    (
        "sesion_de",
        &[
            "relay-cli/src/cmd/dist.rs",
            "relay-dist/src/publish.rs",
            "relay-engine/src/destinatario.rs",
        ],
    ),
    // NR-HOMONIMOS-A2: payload-field rule in dist::skill; fuentes
    // (`str(value)`) and pulso (display scalar) are other readers.
    (
        "texto_de",
        &[
            "relay-cli/src/cmd/pulso.rs",
            "relay-dist/src/skill.rs",
            "relay-observe/src/metricas/fuentes.rs",
        ],
    ),
    // NR-HOMONIMOS-A2: one cli state-dir rule (`mapa`, parameterized);
    // the motor's gestion dir is another concept.
    ("dir_estado", &["relay-cli/src/cmd/mapa.rs"]),
    ("dir_estado_en", &["relay-cli/src/cmd/mapa.rs"]),
    ("dir_estado_gestion", &["relay-engine-motor/src/daemon.rs"]),
    // NR-HOMONIMOS-A2: three unread questions, renamed by concept
    // (recent window, any, concrete mid); the bare name is ambiguous.
    ("sin_leer", &[]),
    ("sin_leer_reciente", &["relay-cli/src/cmd/turn_end.rs"]),
    ("mid_sin_leer", &["relay-request/src/alarmas.rs"]),
    // NR-HOMONIMOS-A2: ticket_de names ten questions (pedido prefix,
    // launch/queue record, receipt map, commitment outcome/object, board
    // cell, first live ticket); legitimate set, locked like es_id in A1.
    (
        "ticket_de",
        &[
            "relay-avisos/src/compromiso.rs",
            "relay-avisos/src/siguiente.rs",
            "relay-board/src/ancla_mapa.rs",
            "relay-cli/src/cmd/dev_worktree_entregar_encolado.rs",
            "relay-engine/src/avanzar.rs",
            "relay-engine-servicio/src/novedades",
            "relay-engine-motor/src/registro_completar",
            "relay-engine/src/tablero.rs",
            "relay-request/src/register_pr.rs",
        ],
    ),
    // NR-HOMONIMOS-A2: whole log text with an empty default; the gate's
    // reader keeps the error instead.
    ("leer_log", &["relay-engine-servicio/src/despertar.rs"]),
    ("leer_log_o_error", &["relay-gate/src/ratchet.rs"]),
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

#[test]
fn each_shared_definition_lives_only_in_its_owner() {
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
            for (name, owners) in TABLE {
                if defines(line, name) {
                    if owners.iter().any(|o| rel.starts_with(o)) {
                        if !owner_hits.contains(name) {
                            owner_hits.push(name);
                        }
                    } else {
                        let esperado = if owners.is_empty() {
                            "must not exist"
                        } else {
                            "outside its owner"
                        };
                        violations.push(format!("{rel}:{}: fn {name} {esperado}", i + 1));
                    }
                }
            }
        }
    }
    for (name, owners) in TABLE {
        if !owners.is_empty() {
            assert!(
                owner_hits.contains(name),
                "owner of {name} defines no `fn {name}` (stale table?)"
            );
        }
    }
    assert!(
        violations.is_empty(),
        "duplicate definitions:\n{}",
        violations.join("\n")
    );
}

/// RUTA-PROPIA-LINUX lock: no production `current_exe()` outside
/// `relay-core/src/entorno.rs`, the single owner that turns the operating
/// system's path into a live one (`exe_actual`, stripping Linux's
/// ` (deleted)` suffix after an install replaced the binary). Production
/// lines only: comments and `#[cfg(test)]` modules are out of scope.
#[test]
fn no_current_exe_outside_entorno() {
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
            if line.contains("current_exe()") {
                violations.push(format!(
                    "{rel}:{}: current_exe() outside entorno (use relay_core::entorno::exe_actual)",
                    i + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "resolve the running binary through exe_actual:\n{}",
        violations.join("\n")
    );
}
