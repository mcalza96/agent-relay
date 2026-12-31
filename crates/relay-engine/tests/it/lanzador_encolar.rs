//! `relay inbox lanzar` (RUST-91A-LANZADOR): the criteria of
//! `launch_queue.lanzar` and `pedido_abierto`, one test each. Replaces the Python enqueue tests
//! (`test_retry_bloqueado`, `test_retry_blocked_rancio`, the open-request
//! cases of `test_pedido_vivo_unico` and `test_solape_sin_historia`).

#![allow(clippy::unwrap_used)]

use relay_engine::lanzador::encolar::{abierto_sin, encolar, Pedido, Puerto};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Caido;
impl Puerto for Caido {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        None
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        None
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
}

/// A project whose `.agent-relay/local.toml` points at a separate mailbox.
struct Mundo {
    _d: tempfile::TempDir,
    project: PathBuf,
    root: PathBuf,
    prompt: PathBuf,
}

fn mundo() -> Mundo {
    let d = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(d.path()).unwrap();
    let (project, gestion) = (base.join("app"), base.join("gestion"));
    let root = gestion.join("inbox");
    std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    relay_core::testkit::repo::init(&project).unwrap();
    std::fs::write(
        project.join(".agent-relay/local.toml"),
        format!("gestion = '{}'\n", gestion.display()),
    )
    .unwrap();
    std::fs::write(
        root.join(".pm-sessions.json"),
        json!({"PM-x": {"session": "ses_pm"}}).to_string(),
    )
    .unwrap();
    let prompt = gestion.join("T-1.md");
    std::fs::write(&prompt, "TO: dev T-1\n").unwrap();
    Mundo {
        _d: d,
        project,
        root,
        prompt,
    }
}

fn pedido<'a>(m: &'a Mundo, prompt: &'a str, retry: bool, cause: Option<&'a str>) -> Pedido<'a> {
    Pedido {
        root: &m.root,
        ticket: "T-1",
        prompt,
        sender: None,
        retry,
        cause,
        retry_sha: None,
        project: m.project.to_str(),
        harness: None,
        modelo: None,
        rework: None,
    }
}

/// Queue names from the single enumeration (FUENTE-UNICA-R4: rows, not
/// files — `show_queue` names are `<id><suffix>` exactly like the old walk).
fn cola(root: &Path, sufijo: &str) -> Vec<String> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let mut v: Vec<String> = relay_log::show_queue(base.as_ref(), root)
        .into_iter()
        .map(|e| e.name)
        .filter(|n| n.ends_with(sufijo))
        .collect();
    v.sort();
    v
}

/// Current receipt document of `id` (row first, legacy gaps inside relay-log).
fn fila(root: &Path, id: &str) -> Value {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let docs = relay_log::mostrar_recibos(base.as_ref(), root, &[pid]).unwrap();
    docs.get(id).cloned().flatten().unwrap()
}

/// Seeds a returned, escalated order: `superseded` receipt, a launch-log
/// row and the stored projection `Escalated` — the state the receipt does
/// not count and the machine still waits on.
fn sembrar_escalado(m: &Mundo, id: &str) {
    use std::io::Write as _;
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(m.root.join(".lanzar/log"))
        .unwrap();
    writeln!(
        log,
        "{}",
        json!({"id": id, "ticket": "T-1", "pm": "PM-x", "project": m.project, "session": "ses-1"})
    )
    .unwrap();
    std::fs::write(
        m.root.join(format!(".lanzar/{id}.delivery")),
        json!({"id": id, "ticket": "T-1", "status": "superseded", "session": "ses-1"}).to_string(),
    )
    .unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let pedido: relay_core::estado::Pedido = serde_json::from_value(json!({
        "id": id, "ticket": "T-1", "rama": format!("dev/{id}"), "pr": null,
        "intentos": [], "estado": {"Escalated": {"class": "rework_not_converging"}},
    }))
    .unwrap();
    let tx = base.transaction().unwrap();
    relay_log::proyeccion::guardar(&tx, &pedido, "2026-12-22T00:00:00Z").unwrap();
    tx.commit().unwrap();
}

#[test]
fn writes_the_request_with_its_id_and_fields() {
    let m = mundo();
    let epic = m.root.parent().unwrap().join("epic-ui/prompts/T-1.md");
    std::fs::create_dir_all(epic.parent().unwrap()).unwrap();
    std::fs::write(&epic, "TO: dev T-1\n").unwrap();
    let id = encolar(&pedido(&m, epic.to_str().unwrap(), false, None), &Caido).unwrap();
    // Candado RETIRO-PMS-CODIGO: a new launch id carries no PM segment
    // and the row records no `pm` field.
    assert!(id.starts_with("T-1--"), "{id}");
    let datos: Value = fila(&m.root, &id);
    // FUENTE-UNICA-R4: one row now — enqueue writes `pending`, then the
    // encolado transition lands on the same `.json` row.
    assert_eq!(datos["status"], "encolado");
    assert_eq!(datos["ticket"], "T-1");
    assert_eq!(datos["from"], "");
    assert!(datos.get("pm").is_none(), "no pm field: {datos}");
    assert_eq!(datos["project"], json!(m.project));
    assert_eq!(datos["expected"], "epic-ui/reports/T-1.md");
}

#[test]
fn a_request_model_rides_in_its_row_and_none_writes_no_field() {
    let m = mundo();
    let epic = m.root.parent().unwrap().join("epic-ui/prompts/T-1.md");
    std::fs::create_dir_all(epic.parent().unwrap()).unwrap();
    std::fs::write(&epic, "TO: dev T-1\n").unwrap();
    let mut q = pedido(&m, epic.to_str().unwrap(), false, None);
    q.modelo = Some("opencode-go/grok-4.7");
    let id = encolar(&q, &Caido).unwrap();
    assert_eq!(fila(&m.root, &id)["modelo"], "opencode-go/grok-4.7");
}

#[test]
fn an_open_request_refuses_a_second_one() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let primero = encolar(&pedido(&m, p, false, None), &Caido).unwrap();
    assert_eq!(
        abierto_sin(&m.root, "T-1", false, &Caido, None),
        Some(primero.clone())
    );
    let err = encolar(&pedido(&m, p, false, None), &Caido).unwrap_err();
    assert!(
        err.contains("en cola, no reintentes") && err.contains(&primero),
        "{err}"
    );
    assert_eq!(cola(&m.root, ".json").len(), 1);
}

/// An escalated order holds its ticket: a plain launch refuses naming
/// `relay resolve`; with `--retry` the launch proceeds as before.
#[test]
fn an_escalated_order_blocks_without_retry_and_names_resolve() {
    let m = mundo();
    let id = "T-1--PM-x--20261220000000-1";
    sembrar_escalado(&m, id);
    assert_eq!(
        abierto_sin(&m.root, "T-1", false, &Caido, None),
        Some(id.to_string())
    );
    assert_eq!(abierto_sin(&m.root, "T-1", true, &Caido, None), None);
    let p = m.prompt.to_str().unwrap();
    let err = encolar(&pedido(&m, p, false, None), &Caido).unwrap_err();
    assert!(
        err.contains("relay resolve") && err.contains(id),
        "sin --retry nombra resolve y el pedido: {err}"
    );
    assert!(cola(&m.root, ".json").is_empty(), "nada se encoló");
    let nuevo = encolar(&pedido(&m, p, true, Some("bug-flujo")), &Caido).unwrap();
    assert_ne!(nuevo, id, "con --retry nace el pedido nuevo: {nuevo}");
    assert_eq!(cola(&m.root, ".json"), vec![format!("{nuevo}.json")]);
}

#[test]
fn retry_enqueues_and_supersedes_the_blocked_request() {
    let m = mundo();
    let viejo = "T-1--PM-x--20261201000000-1";
    std::fs::write(
        m.root.join(format!(".lanzar/{viejo}.json.blocked")),
        json!({"id": viejo, "ticket": "T-1", "pm": "PM-x", "status": "blocked"}).to_string(),
    )
    .unwrap();
    let p = m.prompt.to_str().unwrap();
    let nuevo = encolar(&pedido(&m, p, true, Some("bug-flujo")), &Caido).unwrap();
    assert_ne!(nuevo, viejo);
    assert_eq!(cola(&m.root, ".json"), vec![format!("{nuevo}.json")]);
    let datos = fila(&m.root, &nuevo);
    assert!(
        datos.get("expected").is_none(),
        "no epic folder, no expected: {datos}"
    );
    let recibo = fila(&m.root, viejo);
    // RETRY-DESDE-TRABAJANDO: a blocked predecessor never delivered, so it
    // lands `Descartado`, still pointing at its replacement.
    assert_eq!(recibo["status"], "descartado", "{recibo}");
    assert_eq!(recibo["superseded_by"], json!(nuevo), "{recibo}");
    let propio = fila(&m.root, &nuevo);
    assert_eq!(
        propio["status"], "encolado",
        "a retry gets its own encolado receipt: {propio}"
    );
}

/// A stored receipt keeps the harness and the profile it was launched with,
/// even when neither exists anymore.
#[test]
fn a_stored_receipt_of_a_retired_harness_and_profile_is_still_read() {
    let m = mundo();
    let id = "T-1--PM-x--20261201000000-1";
    let ruta = relay_log::live_receipt_path(&m.root, id);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    let guardado = json!({"id": id, "ticket": "T-1", "status": "lanzado",
                          "harness": "codex", "perfil": "solo_lectura"});
    std::fs::write(&ruta, guardado.to_string()).unwrap();
    let recibo = relay_engine_base::receipt_base::show(&m.root, id).unwrap();
    assert_eq!(recibo["status"], "lanzado", "{recibo}");
    assert_eq!(recibo["harness"], "codex", "{recibo}");
    assert_eq!(recibo["perfil"], "solo_lectura", "{recibo}");
}

#[test]
fn refuses_a_missing_prompt_and_the_project_as_mailbox() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let q = pedido(&m, "/no/existe.md", false, None);
    assert!(encolar(&q, &Caido)
        .unwrap_err()
        .starts_with("prompt not found"));
    let gestion = m.root.parent().unwrap().to_path_buf();
    let mut q = pedido(&m, p, false, None);
    q.root = &gestion;
    let err = encolar(&q, &Caido).unwrap_err();
    assert!(err.contains("es el proyecto, no el buzón"), "{err}");
    assert!(cola(&m.root, ".json").is_empty());
}

#[test]
fn the_prompt_tilde_only_expands_as_a_leading_prefix() {
    // A `~` in the middle of the path is literal (the shape of an 8.3
    // short name): the file under a `~`-named directory is found as-is.
    let m = mundo();
    let dir = m.prompt.parent().unwrap().join("with~tilde");
    std::fs::create_dir_all(&dir).unwrap();
    let medio = dir.join("T-tilde.md");
    std::fs::write(&medio, "TO: dev T-1\n").unwrap();
    let id = encolar(&pedido(&m, medio.to_str().unwrap(), false, None), &Caido).unwrap();
    assert!(id.starts_with("T-1--"), "{id}");

    // A leading `~` (either separator) expands against the home directory.
    for (i, prefijo) in ["~/", "~\\"].iter().enumerate() {
        let m = mundo();
        let casa = relay_core::entorno::casa().unwrap();
        let nombre = format!(".relay-tilde-prompt-{}-{i}.md", std::process::id());
        let en_casa = casa.join(&nombre);
        std::fs::write(&en_casa, "TO: dev T-1\n").unwrap();
        let arg = format!("{prefijo}{nombre}");
        let resultado = encolar(&pedido(&m, &arg, false, None), &Caido);
        let _ = std::fs::remove_file(&en_casa);
        let id = resultado.unwrap();
        assert!(id.starts_with("T-1--"), "{id}");
    }
}

struct Nacio(bool);
impl Puerto for Nacio {
    fn corriendo(&self, _: &Value) -> Option<bool> {
        Some(true)
    }
    fn estado(&self, _: &str) -> Option<&'static str> {
        Some("ocupada")
    }
    fn turno_ok(&self, _: &str) -> bool {
        false
    }
    fn nacio_muerta(&self, _: &Value) -> bool {
        self.0
    }
}

#[test]
fn a_session_born_dead_frees_the_retry_and_a_live_one_blocks() {
    let m = mundo();
    let pid = "T-1--PM-x--20261201000000-1";
    let fila = json!({"id": pid, "ticket": "T-1", "session": "ses_d", "status": "launched"});
    std::fs::write(m.root.join(".lanzar/log"), format!("{fila}\n")).unwrap();
    assert_eq!(abierto_sin(&m.root, "T-1", true, &Nacio(true), None), None);
    assert_eq!(
        abierto_sin(&m.root, "T-1", true, &Nacio(false), None),
        Some(pid.to_string())
    );
}

#[test]
fn a_log_line_without_a_queue_file_or_session_does_not_block() {
    // M-2933 (pedido nonato): una línea en el log sin `.json` ni sesión
    // cuenta como no lanzada: no bloquea un lanzar nuevo del mismo ticket.
    let m = mundo();
    let pid = "T-1--PM-x--20261201000000-1";
    let fila = json!({"id": pid, "ticket": "T-1", "pm": "PM-x", "project": "x",
        "directory": "y", "branch": format!("dev/{pid}"), "base": "abc"});
    std::fs::write(m.root.join(".lanzar/log"), format!("{fila}\n")).unwrap();
    assert_eq!(abierto_sin(&m.root, "T-1", false, &Caido, None), None);
    assert_eq!(abierto_sin(&m.root, "T-1", true, &Caido, None), None);
    let p = m.prompt.to_str().unwrap();
    let nuevo = encolar(&pedido(&m, p, false, None), &Caido).unwrap();
    assert_ne!(nuevo, pid);
}

#[test]
fn refuses_a_harness_without_its_mark() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let mut q = pedido(&m, p, false, None);
    q.harness = Some("no-existe-xyz");
    let err = encolar(&q, &Caido).unwrap_err();
    assert!(err.contains("harness invalido 'no-existe-xyz'"), "{err}");
    let mut q = pedido(&m, p, false, None);
    q.harness = Some("con/barra");
    let err = encolar(&q, &Caido).unwrap_err();
    assert!(err.contains("harness invalido 'con/barra'"), "{err}");
    assert!(cola(&m.root, ".json").is_empty());
}

/// The shipped adapters decide: a retired harness is refused at enqueue and
/// the message names the ones available (surfaces and doubles are not).
#[test]
fn refuses_a_retired_harness_naming_the_available_ones() {
    let _lock = crate::vinculo::skill_env_lock();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::env::set_var("AGENT_RELAY_SKILL", &repo);
    let m = mundo();
    let mut q = pedido(&m, m.prompt.to_str().unwrap(), false, None);
    q.harness = Some("codex");
    let err = encolar(&q, &Caido).unwrap_err();
    assert!(
        err.contains("harness invalido 'codex': available: claude, grok, opencode;"),
        "{err}"
    );
    assert!(cola(&m.root, ".json").is_empty());
}

/// PUE-2: with the installed skill symlinked to the source checkout (the
/// dev/dogfood layout), enqueuing from that checkout is not a skill copy.
#[cfg(unix)]
#[test]
fn enqueues_when_the_installed_skill_symlinks_to_the_project() {
    let _lock = crate::vinculo::skill_env_lock();
    let m = mundo();
    let link = m.project.parent().unwrap().join("skill-link");
    std::os::unix::fs::symlink(&m.project, &link).unwrap();
    let previo = std::env::var_os("AGENT_RELAY_SKILL");
    std::env::set_var("AGENT_RELAY_SKILL", &link);
    let r = encolar(&pedido(&m, m.prompt.to_str().unwrap(), false, None), &Caido);
    match previo {
        Some(v) => std::env::set_var("AGENT_RELAY_SKILL", v),
        None => std::env::remove_var("AGENT_RELAY_SKILL"),
    }
    let id = r.expect("symlinked source checkout enqueues");
    assert!(cola(&m.root, ".json").contains(&format!("{id}.json")));
}

/// PUE-2: a real installed copy of the skill still refuses at enqueue with
/// the current message.
#[test]
fn a_real_installed_skill_copy_still_refuses_at_enqueue() {
    let _lock = crate::vinculo::skill_env_lock();
    let m = mundo();
    let previo = std::env::var_os("AGENT_RELAY_SKILL");
    std::env::set_var("AGENT_RELAY_SKILL", &m.project);
    let r = encolar(&pedido(&m, m.prompt.to_str().unwrap(), false, None), &Caido);
    match previo {
        Some(v) => std::env::set_var("AGENT_RELAY_SKILL", v),
        None => std::env::remove_var("AGENT_RELAY_SKILL"),
    }
    let err = r.unwrap_err();
    assert!(
        err.contains(
            "es la skill instalada o un snapshot suyo, no la aplicación; \
             encola desde el checkout de la aplicación o con --repo <checkout de la aplicación>"
        ),
        "{err}"
    );
    assert!(cola(&m.root, ".json").is_empty());
}

/// The exact usage refusing a retry without a closed cause (RETRY-CAUSA-REVISION:
/// the retry accepts the review list).
const RETRY_USAGE: &str = "usage: relay inbox lanzar ROOT --ticket T --prompt P [--from X] [--repo R] [--harness H] [--modelo M] [--retry [SHA] --causa {rojo-dev|alcance-partido|sin-sesion|sin-avance|bug-flujo|choque-pr|premisa-falsa|revision-alcance|revision-calidad}]";

#[test]
fn a_retry_without_a_cause_refuses_with_the_exact_usage() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    assert_eq!(
        encolar(&pedido(&m, p, true, None), &Caido).unwrap_err(),
        RETRY_USAGE
    );
    assert!(cola(&m.root, ".json").is_empty());
}

/// Records a `Devuelto` with a closed review cause on `id`, the way
/// `revisar … devuelve` leaves it: the receipt restates the verdict with
/// the cause on top, and the typed event lands in the table.
fn devuelve_con_causa(root: &Path, id: &str, causa: &str) {
    use relay_request::recibo_escritor::{actualizar, Cambio};
    let mut datos = serde_json::Map::new();
    datos.insert("causa".into(), json!(causa));
    datos.insert("motivo".into(), json!("falta evidencia"));
    datos.insert(
        "revision".into(),
        json!({"veredicto": "devuelve", "motivo": "falta evidencia", "causa": causa}),
    );
    actualizar(
        root,
        id,
        &Cambio {
            a: Some("superseded".into()),
            datos,
            ..Cambio::default()
        },
        "revisar-test",
    )
    .unwrap();
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    base.execute(
        "INSERT INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
         VALUES(?1, NULL, 'Devuelto', ?2, 'PM-x', '2026-12-14T00:00:00Z', ?3)",
        rusqlite::params![
            id,
            json!({"Devuelto": {"pedido": id, "motivo": "falta evidencia",
                                "actor": "PM-x", "en": "2026-12-14T00:00:00Z"}})
            .to_string(),
            format!("test-devuelto/{id}"),
        ],
    )
    .unwrap();
}

/// RETRY-CAUSA-REVISION: a retry accepts the review causes, so rework after
/// a `devuelve` relaunches with its real cause instead of a relabel.
#[test]
fn a_retry_with_a_revision_cause_passes() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let r = encolar(&pedido(&m, p, true, Some("revision-calidad")), &Caido);
    assert!(r.is_ok(), "retry with revision-calidad passes: {r:?}");
    let nuevo = r.unwrap();
    assert_eq!(cola(&m.root, ".json"), vec![format!("{nuevo}.json")]);
}

/// RETRY-CAUSA-REVISION: a retry without `--causa` inherits the previous
/// request's `Devuelto` cause instead of refusing with the usage.
#[test]
fn a_retry_without_a_cause_inherits_the_devuelto_one() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let viejo = encolar(&pedido(&m, p, false, None), &Caido).unwrap();
    devuelve_con_causa(&m.root, &viejo, "revision-calidad");
    let r = encolar(&pedido(&m, p, true, None), &Caido);
    assert!(r.is_ok(), "retry inherits the Devuelto cause: {r:?}");
    assert_ne!(r.unwrap(), viejo);
}

/// RETRY-CAUSA-REVISION: an explicit `--causa` wins over the `Devuelto`
/// one, even when they differ.
#[test]
fn a_retry_with_an_explicit_cause_wins_over_the_devuelto_one() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let viejo = encolar(&pedido(&m, p, false, None), &Caido).unwrap();
    devuelve_con_causa(&m.root, &viejo, "revision-calidad");
    let r = encolar(&pedido(&m, p, true, Some("rojo-dev")), &Caido);
    assert!(r.is_ok(), "explicit causa wins: {r:?}");
}

/// RETRY-CAUSA-REVISION: a retry without `--causa` after a non-`Devuelto`
/// predecessor still refuses with the usage naming the full list.
#[test]
fn a_retry_without_a_cause_nor_a_devuelto_refuses_with_the_full_usage() {
    use relay_request::recibo_escritor::{actualizar, Cambio};
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let viejo = encolar(&pedido(&m, p, false, None), &Caido).unwrap();
    // Close the predecessor without any typed event: nothing to inherit.
    let mut datos = serde_json::Map::new();
    datos.insert("motivo".into(), json!("ya no hace falta"));
    actualizar(
        &m.root,
        &viejo,
        &Cambio {
            a: Some("descartado".into()),
            datos,
            ..Cambio::default()
        },
        "cerrar-test",
    )
    .unwrap();
    assert_eq!(
        encolar(&pedido(&m, p, true, None), &Caido).unwrap_err(),
        RETRY_USAGE,
        "{viejo}"
    );
    assert!(RETRY_USAGE.contains("revision-alcance") && RETRY_USAGE.contains("revision-calidad"));
}

#[test]
fn a_retry_with_a_free_text_cause_refuses_with_the_exact_usage() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    for raw in ["ya no", "Rojo-dev", ""] {
        assert_eq!(
            encolar(&pedido(&m, p, true, Some(raw)), &Caido).unwrap_err(),
            RETRY_USAGE,
            "{raw:?}"
        );
    }
    assert!(cola(&m.root, ".json").is_empty());
}

#[test]
fn a_retry_stores_its_cause_in_the_superseded_receipt() {
    let m = mundo();
    let viejo = "T-1--PM-x--20261201000000-1";
    std::fs::write(
        m.root.join(format!(".lanzar/{viejo}.json.blocked")),
        json!({"id": viejo, "ticket": "T-1", "pm": "PM-x", "status": "blocked"}).to_string(),
    )
    .unwrap();
    let p = m.prompt.to_str().unwrap();
    let nuevo = encolar(&pedido(&m, p, true, Some("rojo-dev")), &Caido).unwrap();
    let recibo: Value = fila(&m.root, viejo);
    // RETRY-DESDE-TRABAJANDO: the blocked predecessor never delivered, so
    // it lands `Descartado` (not `Devuelto`/`superseded`).
    assert_eq!(recibo["status"], "descartado");
    assert_eq!(recibo["superseded_by"], json!(nuevo));
    assert_eq!(recibo["causa"], "rojo-dev");
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    // CONS-MAQUINA R2: the blocked entry was never launched (no pedido
    // exists in the machine), so superseding it records no `Descartado`
    // event and invents no intermediate walk; the cause lands in the
    // receipt row above, which the per-day reader accounts.
    let filas: Vec<String> = base
        .prepare("SELECT datos FROM eventos WHERE pedido = ?1 AND tipo = 'Descartado'")
        .unwrap()
        .query_map([viejo], |fila| fila.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        filas.is_empty(),
        "a never-launched entry records no Descartado event: {filas:?}"
    );
}

/// The gestion is a git checkout too: as `--repo` (or the cwd) it is
/// refused, never queued with no `[roles.dev]` behind it (12-12:
/// NR-ENGINE-DESPERTAR/TEXTO blocked on harness '').
#[test]
fn refuses_the_gestion_as_the_application_repo() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let gestion = m.root.parent().unwrap().to_str().unwrap().to_string();
    let mut q = pedido(&m, p, false, None);
    q.project = Some(&gestion);
    let err = encolar(&q, &Caido).unwrap_err();
    assert!(err.contains("es la gestión, no la aplicación"), "{err}");
    assert!(cola(&m.root, ".json").is_empty());
}

/// PUE-3 (issue #2566 falla 4): with the application checkout already
/// resolved as `--repo` and no external gestion declared, the default
/// inbox is nested in the checkout; the refusal names the exact fix
/// (declaration, env, `relay init`/`setup`) instead of suggesting
/// `--repo` again.
#[test]
fn nested_default_inbox_names_the_exact_fix_without_repo() {
    let m = mundo();
    let app = m
        .root
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("app-anidada");
    let inbox = app.join("inbox");
    std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    let p = m.prompt.to_str().unwrap();
    let mut q = pedido(&m, p, false, None);
    q.root = &inbox;
    q.project = Some(app.to_str().unwrap());
    let err = encolar(&q, &Caido).unwrap_err();
    assert!(err.contains("gestion = '<gestión externa>'"), "{err}");
    assert!(
        err.contains(&format!("{}/.agent-relay/local.toml", app.display())),
        "{err}"
    );
    assert!(
        err.contains("AGENT_RELAY_GESTION=<gestión externa>"),
        "{err}"
    );
    assert!(err.contains("relay init <gestión externa>"), "{err}");
    assert!(err.contains("relay setup"), "{err}");
    assert!(!err.contains("usa --repo"), "{err}");
    assert!(cola(&inbox, ".json").is_empty());
}

/// Records `id` as a launched request of T-1 whose session is alive.
fn launched_alive(m: &Mundo, id: &str) {
    // The request launched with a live session. `sin-lector` is not
    // consultable, so the fail-closed liveness counts it as alive — the
    // same answer the motor's `sin-dev-vivo` gives without a live harness.
    // Seeded through the importer, like a launched predecessor.
    let doc = json!({"id": id, "ticket": "T-1", "pm": "PM-x",
        "project": m.project, "branch": format!("dev/{id}"),
        "base": "0".repeat(40), "session": "ses_viva_1",
        "harness": "sin-lector", "status": "lanzado"});
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    relay_log::importar_recibo(
        &mut base,
        &m.root,
        &pid,
        &doc,
        "2026-12-01T12:00:00-03:00",
        "lanzar",
        "test.vivo/sesion-viva",
    )
    .unwrap();
    drop(base);
    std::fs::write(
        m.root.join(".lanzar/log"),
        format!(
            "{}\n",
            json!({"id": id, "ticket": "T-1", "session": "ses_viva_1"})
        ),
    )
    .unwrap();
}

/// RETRY-CON-DEV-VIVO: `lanzar --retry` refuses while the original's
/// session is alive (same `sesion_viva` the motor uses for
/// `sin-dev-vivo`), naming `descartar --detener`. Nothing is enqueued and
/// the original is not discarded.
#[test]
fn retry_refuses_under_a_live_dev_without_discarding() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    let viejo = encolar(&pedido(&m, p, false, None), &Caido).unwrap();
    launched_alive(&m, &viejo);
    let err = encolar(&pedido(&m, p, true, Some("bug-flujo")), &Caido).unwrap_err();
    assert!(err.contains("tiene su dev vivo"), "{err}");
    assert!(err.contains("descartar --detener"), "{err}");
    assert_eq!(cola(&m.root, ".json"), vec![format!("{viejo}.json")]);
    assert_eq!(fila(&m.root, &viejo)["status"], json!("lanzado"));
}

/// A reviewer still reading the returned head is not the dev: the retry of
/// the order it reviews goes to the queue.
#[test]
fn a_live_reviewer_does_not_hold_the_retry_back() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    launched_alive(&m, "REV-T-1--20261223--08ccc969baa4--inverso");
    let nuevo = encolar(&pedido(&m, p, true, Some("bug-flujo")), &Caido).unwrap();
    assert_eq!(cola(&m.root, ".json"), vec![format!("{nuevo}.json")]);
}

/// Writes the board with the one row of `ticket`.
fn board(m: &Mundo, ticket: &str, depends: &str, note: &str) -> PathBuf {
    let gestion = m.root.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
    std::fs::write(
        gestion.join("epic-x/STATUS.md"),
        format!(
            "| Ticket | PM | Depende | Estado | Nota |\n|---|---|---|---|---|\n\
             | {ticket} uno | PM-x | {depends} | pending 2026-12-20 | {note} |\n"
        ),
    )
    .unwrap();
    gestion
}

/// LANZAR-RESPETA-ESPERA: a launch by hand and `lanzables` answer the same
/// for a held row. An owner exception cited in it lets a launch by hand
/// through; the motor still leaves the row alone.
#[test]
fn a_held_row_refuses_the_launch_as_lanzables_does() {
    for (depends, note, hold, exception) in [
        ("—", "NO lanzar", Some("marca «NO lanzar»"), false),
        ("espera: merge:#12", "—", Some("espera: merge:#12"), false),
        (
            "—",
            "NO lanzar; [decisión-dueño] M-7",
            Some("marca «NO lanzar»"),
            true,
        ),
        (
            "espera: merge:#12",
            "decisiones/ya.md",
            Some("espera: merge:#12"),
            true,
        ),
        ("—", "—", None, false),
    ] {
        let m = mundo();
        let gestion = board(&m, "T-1", depends, note);
        let rows = relay_engine::proyeccion::lanzables(&relay_engine::proyeccion::Entrada {
            gestion: &gestion,
            casa: None,
            ahora_min: None,
            estados: None,
        });
        assert_eq!(rows.len(), 1, "{depends} | {note}");
        assert_eq!(rows[0].motivo.as_deref(), hold, "{depends} | {note}");
        assert_eq!(rows[0].espera_ajena, hold.is_some(), "{depends} | {note}");

        let launched = encolar(&pedido(&m, m.prompt.to_str().unwrap(), false, None), &Caido);
        match hold.filter(|_| !exception) {
            Some(reason) => {
                let err = launched.unwrap_err();
                assert!(err.contains(reason) && err.contains("quita la"), "{err}");
                assert!(err.contains("[decisión-dueño] M-NNN"), "{err}");
                assert!(cola(&m.root, ".json").is_empty(), "nothing queued");
            }
            None => assert_eq!(
                cola(&m.root, ".json"),
                vec![format!("{}.json", launched.unwrap())]
            ),
        }
    }
}

/// The hold is only for a new order: `--retry`, the motor's rework and a
/// ticket without a row launch as before.
#[test]
fn a_hold_leaves_retry_rework_and_a_rowless_ticket_alone() {
    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    board(&m, "T-2", "—", "NO lanzar");
    let first = encolar(&pedido(&m, p, false, None), &Caido).unwrap();
    board(&m, "T-1", "espera: merge:#12", "NO lanzar");
    let mut rework = pedido(&m, p, false, None);
    rework.rework = Some(&first);
    assert_eq!(encolar(&rework, &Caido).as_deref(), Ok(first.as_str()));

    let m = mundo();
    let p = m.prompt.to_str().unwrap();
    board(&m, "T-1", "espera: merge:#12", "NO lanzar");
    encolar(&pedido(&m, p, true, Some("bug-flujo")), &Caido).unwrap();
}

/// ENCOLAR-SIN-CARRERA seed: an order imported at `status` (typed
/// projection walked by the importer), as a rework finds it. Returns
/// the synthetic base sha the attempt carries.
fn semilla(m: &Mundo, pid: &str, status: &str, session: Option<&str>) -> String {
    let base = "a".repeat(40);
    let mut doc = json!({
        "id": pid, "ticket": "T-1", "pm": "PM-x", "project": m.project,
        "branch": format!("dev/{pid}"), "base": base, "status": status,
    });
    if let Some(session) = session {
        doc["session"] = json!(session);
    }
    let pid_t = relay_core::ids::PedidoId::nuevo(pid).unwrap();
    let mut base_db = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    relay_log::importar_recibo(
        &mut base_db,
        &m.root,
        &pid_t,
        &doc,
        "2026-12-01T12:00:00-03:00",
        "lanzar",
        &format!("test.semilla/{pid}"),
    )
    .unwrap();
    base
}

/// The queue document of `<id>.json` as the launcher enumerates it.
fn entrada_cola(root: &Path, id: &str) -> Option<Value> {
    let base = relay_log::connect_if_present(&relay_log::ruta_db(root));
    relay_log::show_queue(base.as_ref(), root)
        .into_iter()
        .find(|e| e.name == format!("{id}.json"))
        .map(|e| e.data)
}

/// Appends a launch-log line for `pid` (the predecessor shape the
/// enqueue reads when it reviews earlier attempts of the ticket).
fn anotar_log(m: &Mundo, pid: &str) {
    use std::io::Write as _;
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(m.root.join(".lanzar/log"))
        .unwrap();
    writeln!(
        log,
        "{}",
        json!({"id": pid, "ticket": "T-1", "project": m.project})
    )
    .unwrap();
}

/// ENCOLAR-SIN-CARRERA point 1: a simulated launcher polls the queue and
/// takes the row the moment it appears (claim + launch registration,
/// the real launcher's take). The rework keeps its id, so on the old
/// order the row appeared before the `encolado` annotation and the take
/// stranded it in `Trabajando`; the annotation must land first, the
/// re-queue must succeed, and the order ends `Trabajando` with no
/// `Caido`/`Escalated` fall recorded against it.
#[test]
fn un_lanzador_que_toma_la_fila_al_aparecer_no_tumba_el_reintento() {
    use relay_core::entorno::Reloj as _;
    let m = mundo();
    let pid = "T-1--PM-x--20261201000000-1";
    let base = semilla(&m, pid, "superseded", Some("ses-vieja"));
    // A second, supersedable predecessor: the enqueue reviews and
    // supersedes it between publishing and annotating on the old order,
    // which is the window the simulated launcher races.
    let otro = "T-1--PM-x--20251201000000-2";
    semilla(&m, otro, "sin_entrega", None);
    anotar_log(&m, otro);
    // The rework's own first step (`rework::relanzar`): `Reintentado`
    // moves the typed order to `Encolado` under attempt I-2.
    let pid_t = relay_core::ids::PedidoId::nuevo(pid).unwrap();
    let mut base_db = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    relay_log::registrar(
        &mut base_db,
        &relay_core::evento::Evento::Reintentado {
            pedido: pid_t.clone(),
            intento: relay_core::ids::IntentoId::nuevo("I-2").unwrap(),
            base: relay_core::ids::Sha::nuevo(base).unwrap(),
            actor: relay_core::evento::Actor::nuevo("motor").unwrap(),
            en: relay_core::entorno::Sistema.ahora(),
        },
        relay_log::Origen::numerado("test.rework"),
        None,
    )
    .unwrap();
    drop(base_db);

    let root_poll = m.root.clone();
    let pid_poll = pid.to_string();
    let lanzador = std::thread::spawn(move || {
        use rusqlite::OptionalExtension as _;
        // Poll the row suffix directly on one connection: cheap enough
        // to take the row in the same beat it is published in.
        let base_poll = relay_log::conectar(&relay_log::ruta_db(&root_poll)).unwrap();
        let limite = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < limite {
            let texto: Option<String> = base_poll
                .query_row(
                    "SELECT datos FROM recibos WHERE id = ?1 AND sufijo = '.json'",
                    [&pid_poll],
                    |f| f.get(0),
                )
                .optional()
                .ok()
                .flatten();
            if let Some(mut entry) = texto
                .as_deref()
                .and_then(|t| serde_json::from_str::<Value>(t).ok())
            {
                entry["status"] = json!("launching");
                let cuando = relay_engine_base::consumidor::ahora_iso();
                let ruta_claim = root_poll
                    .join(".lanzar")
                    .join(format!("{pid_poll}.json.claim"));
                if relay_engine::lanzador::reserva::escribir(
                    &root_poll,
                    &ruta_claim,
                    &entry,
                    &cuando,
                )
                .is_ok()
                    && relay_engine::lanzador::registrar::registrar(
                        &root_poll,
                        &entry,
                        "ses-simulada",
                        "",
                        None,
                        &cuando,
                    )
                    .is_ok()
                {
                    return true;
                }
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        false
    });

    let p = m.prompt.to_str().unwrap();
    let mut q = pedido(&m, p, false, None);
    q.rework = Some(pid);
    let resultado = encolar(&q, &Caido);
    assert_eq!(
        resultado.as_deref(),
        Ok(pid),
        "el reintento entra a la cola: {resultado:?}"
    );
    assert!(
        lanzador.join().unwrap(),
        "el lanzador simulado tomó la fila"
    );

    let base_db = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let estado = relay_log::proyeccion::leer(&base_db, &pid_t)
        .unwrap()
        .unwrap()
        .estado()
        .clone();
    assert_eq!(estado, relay_core::estado::Estado::Trabajando);
    let caidos: i64 = base_db
        .query_row(
            "SELECT COUNT(*) FROM eventos WHERE pedido = ?1 AND tipo IN ('Caido', 'Escalated')",
            [pid],
            |f| f.get(0),
        )
        .unwrap();
    assert_eq!(caidos, 0, "sin Caido ni Escalated tras la toma");
}

/// ENCOLAR-SIN-CARRERA point 2: when the `encolado` annotation cannot
/// land — the typed projection stands `Entregado` with no `Reintentado`
/// before it, so `Encolado` is more than one step away and the single
/// writer refuses the write — the enqueue fails and leaves no `.json`
/// queue row anyone could take.
#[test]
fn si_la_anotacion_falla_no_queda_fila_tomable() {
    let m = mundo();
    let pid = "T-1--PM-x--20261201000000-1";
    semilla(&m, pid, "delivered", Some("ses-vieja"));

    let p = m.prompt.to_str().unwrap();
    let mut q = pedido(&m, p, false, None);
    q.rework = Some(pid);
    let err = encolar(&q, &Caido).unwrap_err();
    assert!(err.contains("Entregado"), "{err}");
    assert!(
        entrada_cola(&m.root, pid).is_none(),
        "sin fila `.json` tomable: {:?}",
        cola(&m.root, ".json")
    );
}

/// Stored-projection legacy spelling of `id` (`None` without a row).
fn proyeccion_legacy(root: &Path, id: &str) -> Option<String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
    let pid = relay_core::ids::PedidoId::nuevo(id).unwrap();
    relay_log::proyeccion::leer(&base, &pid)
        .unwrap()
        .map(|p| relay_log::proyectar_recibo::estado_legacy(p.estado()).to_string())
}

/// REWORK-NO-CAE-POR-REVISOR: a predecessor whose reviewer finished between
/// the snapshot and its retirement — stored projection already
/// `Descartado`, raw receipt still reading the pre-race state the snapshot
/// armed the list with — counts as retired: the retry enqueues, exactly one
/// queue row stands, and the new order is `Encolado` (never `Caido` nor
/// `Escalated`). Without the tolerance the retirement write's refusal
/// (`el recibo está en «descartado»`) sinks the published retry.
#[test]
fn un_predecesor_ya_final_al_retirar_no_hunde_el_rework() {
    use relay_request::recibo_escritor::{actualizar, Cambio};
    let m = mundo();
    let rev = "REV-T-1--20261223--08ccc969baa4--inverso";
    launched_alive(&m, rev);
    // The reviewer finishes: the receipt is discarded for real — raw row
    // and stored projection both land `Descartado`.
    let mut datos = serde_json::Map::new();
    datos.insert("motivo".into(), json!("revisión cerrada"));
    actualizar(
        &m.root,
        rev,
        &Cambio {
            a: Some("descartado".into()),
            datos,
            ..Cambio::default()
        },
        "revisar-test",
    )
    .unwrap();
    assert_eq!(
        proyeccion_legacy(&m.root, rev).as_deref(),
        Some("descartado"),
        "el revisor terminó antes del retiro"
    );
    // The race snapshot: what the list-building and the retirement's first
    // read saw before the discard landed — the raw row still reads the
    // pre-race `lanzado` while the projection already stands final.
    let base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    base.execute(
        "UPDATE recibos SET datos = json_replace(datos, '$.status', 'lanzado') \
         WHERE json_extract(datos, '$.id') = ?1",
        [rev],
    )
    .unwrap();
    drop(base);

    let p = m.prompt.to_str().unwrap();
    let nuevo = encolar(&pedido(&m, p, true, Some("bug-flujo")), &Caido)
        .expect("un predecesor ya final cuenta como retirado");
    assert_eq!(cola(&m.root, ".json"), vec![format!("{nuevo}.json")]);
    assert_eq!(fila(&m.root, &nuevo)["status"], "encolado");
    assert_eq!(
        proyeccion_legacy(&m.root, rev).as_deref(),
        Some("descartado"),
        "el predecesor queda Descartado, sin Caido ni Escalated"
    );
}

/// REWORK-NO-CAE-POR-REVISOR (punto 3): a retirement failure whose
/// predecessor is not final stays an error exactly as before — here the
/// projected `Mergeado` (not terminal) refuses the `Devuelto` its delivery
/// selects, and the launch fails instead of swallowing the refusal.
#[test]
fn un_fallo_distinto_al_retirar_sigue_siendo_error() {
    let m = mundo();
    let rev = "REV-T-1--20261223--08ccc969baa4--inverso";
    launched_alive(&m, rev);
    // Park the projection at `Mergeado`: delivered, so the retirement
    // selects `superseded`, but `Devuelto` from `Mergeado` is invalid and
    // `Mergeado` is not a final state.
    let mut base = relay_log::conectar(&relay_log::ruta_db(&m.root)).unwrap();
    let maquina: relay_core::estado::Pedido = serde_json::from_value(json!({
        "id": rev, "ticket": "T-1", "rama": format!("dev/{rev}"), "pr": null,
        "intentos": [], "estado": "Mergeado",
    }))
    .unwrap();
    let tx = base.transaction().unwrap();
    relay_log::proyeccion::guardar(&tx, &maquina, "2026-12-22T00:00:00Z").unwrap();
    tx.commit().unwrap();
    drop(base);
    assert_eq!(proyeccion_legacy(&m.root, rev).as_deref(), Some("mergeado"));

    let p = m.prompt.to_str().unwrap();
    let err = encolar(&pedido(&m, p, true, Some("bug-flujo")), &Caido).unwrap_err();
    assert!(err.contains("failed"), "{err}");
}
