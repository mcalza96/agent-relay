//! RUST-68 criterio 1: snapshot of `relay dev_worktree --help` and of the
//! routing of every live action, over scratch inbox fixtures.
//!
//! The per-action success paths live in their own files (`cerrar_cli`,
//! `descartar_cli`, `dev_worktree_cli`, `registrar_preview_cli`,
//! `reubicar_cli`, `retirar_ticket_cli`, ...); this file pins only the
//! contract: the help text, which side answers each action (native or the
//! Python bridge), and the usage errors. No `unwrap`/`expect`: failures are
//! asserted.

fn relay(args: &[&str]) -> (i32, String, String) {
    match relay_core::testkit::bin::relay!().args(args).output() {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        ),
        Err(e) => (-1, String::new(), e.to_string()),
    }
}

/// Byte-identical to `dev_worktree_help::help()`: the snapshot the ticket
/// asks for. A new action (or a rewording) must update both places at once.
const AYUDA: &str = "\
usage: relay dev_worktree <action> <root> [...]
live actions, one per line:
  aprobar <root> --pr N --sha SHA [--candados-ok M] [--sin-revisores M] [--sin-preview] [--nota T]: approve the PR head of a delivery
  cerrar <root> --pedido ID --integrado SHA: close a delivery
  cerrar_tras_merge <root> --pedido ID --pr N --sha SHA: close after the merge lands
  descartar <root> --pedido ID --causa CAUSA: discard a delivery
  detener <root> --pedido ID: stop a request's dev and keep its delivery
  entregar <root> --pedido ID --commit SHA [--probar]: deliver a commit for a request (--probar runs and records the delivery selection)
  mergear <root> (--pedido ID | --pr N): merge an approved PR
  registrar-pr <root> (--pedido ID | --pedido-propio) --pr N --sha SHA: register a PR
  registrar-preview <root> --pedido ID: register a preview
  retener <root> --pedido ID --motivo M: hold a delivery
  retirar_ticket <root> --ticket T --causa CAUSA: withdraw a ticket
  retirar_restos <root> --directorio DIR: withdraw leftover paths
  reubicar <root> --pedido ID [--continuar|--abortar]: rebase a delivery
  revisar <id> ok|devuelve [--motivo M] [--causa CAUSA] [--root R]: record the reviewer verdict
  soltar <root> --pedido ID: release a held delivery
";

fn inbox() -> tempfile::TempDir {
    let d = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => panic!("tempdir: {e}"),
    };
    // Los errores de uso se responden sobre un buzón válido: un dir pelado
    // ya no llega a la validación de flags (`require_inbox` falla antes).
    assert!(std::fs::create_dir_all(d.path().join(".lanzar")).is_ok());
    d
}

#[test]
fn help_without_action_is_the_snapshot() {
    let (code, out, err) = relay(&["dev_worktree"]);
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out, "", "{out}{err}");
    assert_eq!(err, AYUDA, "{err}");
}

#[test]
fn explicit_help_flag_answers_the_same_snapshot() {
    // The single dispatch answers `--help` with the native snapshot on
    // stdout and exit 0; bare `dev_worktree` (no flag) keeps exit 2.
    let (code, out, err) = relay(&["dev_worktree", "--help"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(out, AYUDA, "{out}");
    assert_eq!(err, "", "{err}");
}

#[test]
fn unknown_action_names_itself_before_the_snapshot() {
    let (code, out, err) = relay(&["dev_worktree", "noexiste"]);
    assert_eq!(code, 2, "{out}{err}");
    assert_eq!(out, "", "{out}{err}");
    assert!(
        err.contains("unknown dev_worktree action 'noexiste'"),
        "{err}"
    );
    assert!(err.ends_with(AYUDA), "{err}");
}

#[test]
fn native_usage_errors_come_from_the_binary() {
    let dir = inbox();
    let root = dir.path().to_string_lossy().to_string();
    for (args, espera) in [
        (
            vec!["dev_worktree", "retener", &root],
            "retener requiere --pedido",
        ),
        (
            vec!["dev_worktree", "soltar", &root],
            "soltar requiere --pedido",
        ),
        (
            vec!["dev_worktree", "revisar"],
            "uso: relay dev_worktree revisar",
        ),
        (
            vec!["dev_worktree", "aprobar"],
            "uso: relay dev_worktree aprobar",
        ),
    ] {
        let (code, _, err) = relay(&args);
        assert_eq!(code, 2, "{args:?} {err}");
        assert!(err.contains(espera), "{args:?} {err}");
        assert!(!err.contains("Traceback"), "{args:?} {err}");
    }
}

#[test]
fn malformed_cerrar_answers_the_native_usage() {
    let dir = inbox();
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&["dev_worktree", "cerrar", &root]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--pedido"), "{err}");
}

#[test]
fn entregar_help_is_native_usage() {
    let (code, out, err) = relay(&["dev_worktree", "entregar", "--help"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(err, "", "{err}");
    for flag in [
        "uso: relay dev_worktree entregar",
        "--pedido",
        "--commit",
        "--regate",
        "--revisar",
        "--completo",
    ] {
        assert!(out.contains(flag), "{out}");
    }
}

fn arbol_de(dir: &std::path::Path, base: &std::path::Path, rutas: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        rutas.push(
            path.strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .to_string(),
        );
        if path.is_dir() {
            arbol_de(&path, base, rutas);
        }
    }
}

/// `--help` con los argumentos completos nunca ejecuta: el despacho
/// central responde el uso de la acción (stdout, salida 0) sin llegar al
/// router, así que ninguna acción conocida crea ni cambia archivo alguno
/// en el inbox.
#[test]
fn help_con_argumentos_completos_no_ejecuta_ninguna_accion() {
    let dir = inbox();
    let root = dir.path().to_string_lossy().to_string();
    let mut antes = Vec::new();
    arbol_de(dir.path(), dir.path(), &mut antes);
    antes.sort();

    let casos: Vec<Vec<&str>> = vec![
        vec!["aprobar", &root, "--pr", "1", "--sha", "abc123"],
        vec!["cerrar", &root, "--pedido", "P-1", "--integrado", "abc123"],
        vec![
            "cerrar_tras_merge",
            &root,
            "--pedido",
            "P-1",
            "--pr",
            "1",
            "--sha",
            "abc123",
        ],
        vec!["descartar", &root, "--pedido", "P-1", "--causa", "rojo-dev"],
        vec!["detener", &root, "--pedido", "P-1"],
        vec!["entregar", &root, "--pedido", "P-1", "--commit", "abc123"],
        vec!["mergear", &root, "--pedido", "P-1"],
        vec![
            "registrar-pr",
            &root,
            "--pedido",
            "P-1",
            "--pr",
            "1",
            "--sha",
            "abc123",
        ],
        vec!["registrar-preview", &root, "--pedido", "P-1"],
        vec!["retener", &root, "--pedido", "P-1", "--motivo", "m"],
        vec!["retirar_restos", &root, "--directorio", &root],
        vec![
            "retirar_ticket",
            &root,
            "--ticket",
            "T-1",
            "--causa",
            "rojo-dev",
        ],
        vec!["reubicar", &root, "--pedido", "P-1"],
        vec!["revisar", "P-1", "ok", "--root", &root],
        vec!["soltar", &root, "--pedido", "P-1"],
    ];
    for accion_args in &casos {
        let accion = accion_args[0];
        for flag in ["--help", "-h"] {
            let mut args: Vec<&str> = vec!["dev_worktree"];
            args.extend(accion_args.iter().copied());
            args.push(flag);
            let (code, out, err) = relay(&args);
            assert_eq!(code, 0, "{args:?} {out}{err}");
            assert!(
                out.contains(&format!("dev_worktree {accion}"))
                    || out.contains(&format!("usage: {accion}"))
                    || out.contains("retirar_ticket"),
                "{args:?} {out}"
            );
            assert_eq!(err, "", "{args:?} {err}");
        }
    }
    let mut despues = Vec::new();
    arbol_de(dir.path(), dir.path(), &mut despues);
    despues.sort();
    assert_eq!(despues, antes, "la ayuda ejecutó una acción");
}

/// CAUSAS-Y-DESCARTE (13:02): a notice only names `dev_worktree` commands
/// the binary actually has. Scan the aviso-producing crates' sources for
/// `dev_worktree <token>` and require the token on the live action list
/// (plus the internal `migrar-descartes` and the `unknown dev_worktree
/// action` phrase).
#[test]
fn notices_only_name_live_dev_worktree_actions() {
    const LIVE: &[&str] = &[
        "aprobar",
        "cerrar",
        "cerrar_tras_merge",
        "descartar",
        "detener",
        "entregar",
        "mergear",
        "registrar-pr",
        "registrar-preview",
        "retener",
        "retirar_restos",
        "retirar_ticket",
        "reubicar",
        "revisar",
        "soltar",
        "migrar-descartes",
        "action",
    ];
    fn escanea(dir: &std::path::Path, offenders: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                escanea(&path, offenders);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let Ok(texto) = std::fs::read_to_string(&path) else {
                    continue;
                };
                for (i, _) in texto.match_indices("dev_worktree") {
                    // A command in text (`relay dev_worktree X`): module
                    // paths (`crate::dev_worktree_descartar`) follow `:` or
                    // `_` and are not commands.
                    let antes = texto[..i].chars().last();
                    if !matches!(antes, None | Some(' ' | '"' | '`' | '\n' | '\t')) {
                        continue;
                    }
                    let resto = texto[i + "dev_worktree".len()..].trim_start();
                    if !resto.starts_with(|c: char| c.is_ascii_lowercase()) {
                        continue;
                    }
                    let token: String = resto
                        .chars()
                        .take_while(|c| c.is_ascii_lowercase() || *c == '-' || *c == '_')
                        .collect();
                    if !token.is_empty() && !LIVE.contains(&token.as_str()) {
                        offenders.push(format!("{}: {token}", path.display()));
                    }
                }
            }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    for name in [
        "relay-engine",
        "relay-engine-base",
        "relay-engine-lanzador",
        "relay-engine-merge",
        "relay-engine-servicio",
        "relay-engine-entrega",
        "relay-engine-motor",
        "relay-avisos",
        "relay-cli",
    ] {
        escanea(&crates.join(name).join("src"), &mut offenders);
    }
    assert!(
        offenders.is_empty(),
        "notices name dead actions: {offenders:?}"
    );
}

#[test]
fn entregar_without_commit_is_a_native_usage_error() {
    let dir = inbox();
    let root = dir.path().to_string_lossy().to_string();
    let (code, _, err) = relay(&["dev_worktree", "entregar", &root, "--pedido", "P"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--commit"), "{err}");
}
