//! Single definitions (epic net-reduce): one owner list per shared `fn`.
//! This test scans every `crates/*/src` tree and fails when a table
//! `fn <name>` at a word boundary (the same shape as the acceptance `rg`)
//! is defined outside its owner files. An empty owner list means the name
//! must not be defined at all.
//! `linea_activa` lives in `relay-request` (D9 del mapa); the engine only
//! adapts its own `Diffs` to that owner's trait.
//! Later tickets only add rows, never loosen one.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

const TABLE: &[(&str, &[&str])] = &[
    ("leer_lineas", &["relay-engine/src/proyeccion/lineas.rs"]),
    ("leer_sesiones", &["relay-engine/src/proyeccion/lineas.rs"]),
    ("ruta_normal", &["relay-engine/src/proyeccion/rutas.rs"]),
    ("ruta_relativa", &["relay-engine/src/proyeccion/rutas.rs"]),
    ("repo_registrado", &["relay-engine/src/proyeccion/rutas.rs"]),
    ("linea_activa", &["relay-request/src/lineas.rs"]),
    // NR-HOMONIMOS-A1: `evidencia_ticket` is one rule in two signatures:
    // the pure `(ticket, estado)` wording lives in `relay-avisos`, the IO
    // `(ticket, root)` half only resolves the state and delegates to it.
    (
        "evidencia_ticket",
        &[
            "relay-avisos/src/resuelto.rs",
            "relay-engine/src/resuelto_io.rs",
        ],
    ),
    // NR-HOMONIMOS-A1: `head_registrado` lives in `relay-request/src/recibos.rs`
    // (the engine `receipt_base` copy died here).
    ("head_registrado", &["relay-request/src/recibos.rs"]),
    // NR-HOMONIMOS-A1: `pedidos_de_pr` over `(root, pr)` lives in
    // `relay-request/src/recibos.rs` (sorted file fallback); the SQL
    // `(base, pr)` helper keeps its other home in `relay-log/src/consultas.rs`.
    // The engine `receipt_base` copy died here.
    (
        "pedidos_de_pr",
        &["relay-request/src/recibos.rs", "relay-log/src/consultas.rs"],
    ),
    // NR-HOMONIMOS-A1: `ticket_de_pedido` lives in `relay-rules/src/trailer.rs`
    // (the lowest crate both board and request already share); the board and
    // request copies died here.
    ("ticket_de_pedido", &["relay-rules/src/trailer.rs"]),
    // NR-HOMONIMOS-A1: `sha_valido` is a legitimate homonym, not merged:
    // `firmar` needs the exact 40-char head (approval goes over the exact
    // head), `trailer` accepts a 7..=40 sha-or-prefix (status prefix match).
    // Both homes are locked so no third copy appears.
    (
        "sha_valido",
        &["relay-engine/src/firmar.rs", "relay-rules/src/trailer.rs"],
    ),
    // NR-HOMONIMOS-A1: `es_id` is four distinct concepts sharing a name
    // (decision `D-` ids, ticket ids, `prefijo+N` owner ids, lexer id chars),
    // not merged. The four homes are locked so no fifth copy appears.
    (
        "es_id",
        &[
            "relay-board/src/ancla_check.rs",
            "relay-core/src/ticket_id.rs",
            "relay-engine/src/decision_dueno.rs",
            "relay-rules/src/token.rs",
        ],
    ),
    // NR-HOMONIMOS-A1: `es_verdad` lives in `relay-core/src/json.rs`
    // (reconciliar rule: blank strings read as absent); the reconciliar
    // and cola copies died here.
    ("es_verdad", &["relay-core/src/json.rs"]),
    // NR-HOMONIMOS-A1: `es_fin_ancla` lives in `relay-board/src/ancla.rs`
    // (exact `## Archived`/`## Log` marker, as the writer emits it);
    // the tolerant `focus` copy died here.
    ("es_fin_ancla", &["relay-board/src/ancla.rs"]),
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
            "relay-cli/src/cmd/dev_worktree_tras_merge.rs",
            "relay-engine/src/aprobar.rs",
            "relay-engine/src/revisar_aplicar.rs",
        ],
    ),
    (
        "leer_recibo",
        &[
            "relay-cli/src/cmd/dev_worktree_cerrar_pasos.rs",
            "relay-engine/src/registro_pr.rs",
        ],
    ),
    ("recibos", &[]),
    ("recibos_de", &["relay-engine/src/resuelto_io.rs"]),
    ("temp_dirs_for", &[]),
    ("ruta_dia", &[]),
    ("fin_efectivo", &[]),
    ("ok_dueno", &[]),
    ("ruta_ticket", &["relay-config/src/rutas.rs"]),
    ("raiz_inbox", &["relay-config/src/rutas.rs"]),
    ("inbox_de", &["relay-config/src/rutas.rs"]),
    ("dir_gestion", &["relay-config/src/rutas.rs"]),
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
            "relay-engine/src/empujon.rs",
            "relay-engine/src/firma_ops.rs",
            "relay-engine/src/lanzables/motivo.rs",
            "relay-engine/src/lanzador/aviso.rs",
            "relay-engine/src/lanzador/reap.rs",
            "relay-engine/src/lanzamiento.rs",
            "relay-engine/src/merge_auto.rs",
            "relay-engine/src/merge_cli.rs",
            "relay-engine/src/plazos.rs",
            "relay-engine/src/prefirma.rs",
            "relay-engine/src/reconciliar.rs",
            "relay-engine/src/registro_preview.rs",
            "relay-engine/src/reparo_registro.rs",
            "relay-engine/src/revisar_aplicar.rs",
            "relay-engine/src/vida.rs",
            "relay-gate/src/cola_reintento.rs",
            "relay-gate/src/nulo.rs",
            "relay-git/src/github.rs",
            "relay-log/src/importar.rs",
            "relay-observe/src/metricas.rs",
            "relay-observe/src/metricas/fuentes.rs",
            "relay-observe/src/metricas/medir.rs",
            "relay-request/src/integrar_reglas.rs",
            "relay-request/src/lineas_abrir.rs",
            "relay-request/src/lineas_cierre.rs",
            "relay-request/src/lineas_integra.rs",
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
    (
        "sigue_abierta",
        &["relay-cli/src/cmd/dev_worktree_integrar_pr.rs"],
    ),
    (
        "registrar_linea",
        &["relay-cli/src/cmd/dev_worktree_integrar_pr.rs"],
    ),
    (
        "cerrar_sin_merge",
        &["relay-cli/src/cmd/dev_worktree_sin_merge.rs"],
    ),
    (
        "cerrar_linea",
        &["relay-cli/src/cmd/dev_worktree_cerrar_linea.rs"],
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
