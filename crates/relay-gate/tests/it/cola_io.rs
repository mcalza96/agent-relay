//! Queue file I/O (`cola_io`): lock, read, atomic rewrite and enqueue over a
//! temporary gestion.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_gate::cola::{self, Nuevo, REEMPLAZADO};
use relay_gate::cola_io::{self, COLA};
use serde_json::{Map, Value};
use std::fs;

fn nuevo(sha: &str, tipo: &str, ticket: Option<&str>) -> Nuevo {
    Nuevo {
        proyecto: "/p/app".to_string(),
        nombre: "app".to_string(),
        sha: Some(sha.to_string()),
        tipo: tipo.to_string(),
        head: None,
        pr: None,
        ticket: ticket.map(str::to_string),
        clase: Some("mejora".to_string()),
        quien: Some("PM-x".to_string()),
        etapa: Some(tipo.to_string()),
        extra: Map::new(),
        ahora_ts: 1_700_000_000.0,
        ahora_iso: "2024-01-01T00:00:00+00:00".to_string(),
    }
}

#[test]
fn a_missing_queue_reads_empty_and_the_first_enqueue_creates_it() {
    let dir = tempfile::tempdir().unwrap();
    assert!(cola_io::leer(dir.path()).unwrap().is_empty());
    let hecha = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t1").unwrap();
    assert_eq!(hecha.fila.sha.as_deref(), Some("aaa"));
    assert_eq!(hecha.dueno_reemplazado, None);
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0].id, hecha.fila.id);
}

#[test]
fn the_same_live_request_is_not_queued_twice() {
    let dir = tempfile::tempdir().unwrap();
    let una = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t1").unwrap();
    let otra = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t2").unwrap();
    assert_eq!(una.fila.id, otra.fila.id);
    assert_eq!(cola_io::leer(dir.path()).unwrap().len(), 1);
}

#[test]
fn a_newer_delivery_displaces_the_live_one_and_hands_back_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let vieja = cola_io::enqueue(dir.path(), nuevo("aaa", "entrega", Some("T-1")), "t1").unwrap();
    // The drainer took the old row: it now has a running owner.
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0].estado = "corriendo".to_string();
    filas[0].resto.insert("dueno".into(), Value::from(4242));
    cola_io::escribir(dir.path(), &filas).unwrap();

    let nueva = cola_io::enqueue(dir.path(), nuevo("bbb", "entrega", Some("T-1")), "t2").unwrap();
    assert_ne!(nueva.fila.id, vieja.fila.id);
    assert_eq!(nueva.dueno_reemplazado, Some(4242));
    let filas = cola_io::leer(dir.path()).unwrap();
    let desplazada = filas.iter().find(|p| p.id == vieja.fila.id).unwrap();
    assert_eq!(desplazada.estado, REEMPLAZADO);
    assert_eq!(desplazada.resto.get("fin"), Some(&Value::from("t2")));
}

#[test]
fn blank_and_non_object_lines_are_skipped_and_the_rewrite_drops_them() {
    let dir = tempfile::tempdir().unwrap();
    let ses = cola_io::sesiones(dir.path()).unwrap();
    fs::write(ses.join(COLA), "\n[1,2]\n\n").unwrap();
    assert!(cola_io::leer(dir.path()).unwrap().is_empty());
    cola_io::enqueue(dir.path(), nuevo("aaa", "merge", None), "t1").unwrap();
    let texto = fs::read_to_string(ses.join(COLA)).unwrap();
    assert_eq!(texto.lines().count(), 1);
    assert!(!ses.read_dir().unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains(".tmp-")));
}

#[test]
fn an_unknown_type_is_refused_and_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    assert!(cola_io::enqueue(dir.path(), nuevo("aaa", "otro", None), "t1").is_err());
    assert!(!dir.path().join(".sesiones").join(COLA).exists());
}

fn con_pedido(sha: &str, ticket: &str, root: &str) -> Nuevo {
    let mut n = nuevo(sha, "entrega", Some(ticket));
    n.extra.insert("root".into(), Value::from(root));
    n.extra.insert("request_id".into(), Value::from(ticket));
    n
}

/// Replaces `test_gate_cola_reemplazo.py::DescartarTest::test_retirar_pedido_saca_encolado_y_corriendo`.
#[test]
fn withdraw_takes_out_queued_and_running_rows_and_hands_back_running_owners() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("inbox").display().to_string();
    let encolado = cola_io::enqueue(dir.path(), con_pedido("8888", "R-2", &root), "t1").unwrap();
    let corriendo = cola_io::enqueue(dir.path(), con_pedido("9999", "R-3", &root), "t1").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    for fila in filas.iter_mut().filter(|p| p.id == corriendo.fila.id) {
        fila.estado = "corriendo".to_string();
        fila.resto.insert("dueno".into(), Value::from(999));
    }
    cola_io::escribir(dir.path(), &filas).unwrap();
    let ids = |d: &std::path::Path| -> Vec<String> {
        cola_io::leer(d)
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect()
    };

    let hecho = cola_io::withdraw(dir.path(), Some(&root), "R-2").unwrap();
    assert_eq!(hecho.ids, vec![encolado.fila.id]);
    assert!(hecho.duenos.is_empty());
    assert_eq!(ids(dir.path()), vec![corriendo.fila.id.clone()]);

    let hecho = cola_io::withdraw(dir.path(), Some(&root), "R-3").unwrap();
    assert_eq!(hecho.ids, vec![corriendo.fila.id]);
    assert_eq!(hecho.duenos, vec![999]);
    assert!(ids(dir.path()).is_empty());
}

#[test]
fn wait_marks_the_row_with_its_hold_time_and_an_unknown_id_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let fila = cola_io::enqueue(dir.path(), nuevo("aaa", "merge", None), "t1").unwrap();
    assert!(!cola_io::wait(dir.path(), "G-404", "m", vec![], "t2").unwrap());
    assert!(cola_io::wait(
        dir.path(),
        &fila.fila.id,
        "main1",
        vec!["t::x".into()],
        "t3"
    )
    .unwrap());
    let filas = cola_io::leer(dir.path()).unwrap();
    assert_eq!(filas[0].resto.get("fin"), Some(&Value::from("t3")));
    assert_ne!(filas[0].estado, "encolado");
}

fn merge_de_pr(sha: Option<&str>, head: Option<&str>) -> Nuevo {
    let mut n = nuevo("x", "merge", Some("T-9"));
    n.sha = sha.map(str::to_string);
    n.head = head.map(str::to_string);
    n.pr = Some(77);
    n
}

/// Replaces `test_retry_misma_pr.py::ColaIdempotenteTest::test_segundo_actor_recibe_el_gid_ya_encolado`.
#[test]
fn a_second_actor_merging_the_same_pr_gets_the_running_gate_id() {
    let dir = tempfile::tempdir().unwrap();
    let primera = cola_io::enqueue(dir.path(), merge_de_pr(Some("h0"), Some("h0")), "t1").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0].estado = "corriendo".to_string();
    cola_io::escribir(dir.path(), &filas).unwrap();
    let segunda = cola_io::enqueue(dir.path(), merge_de_pr(None, None), "t2").unwrap();
    assert_eq!(primera.fila.id, "G-1");
    assert_eq!(segunda.fila.id, primera.fila.id);
    assert_eq!(cola_io::leer(dir.path()).unwrap().len(), 1);
}

/// Replaces `test_retry_misma_pr.py::ColaIdempotenteTest::test_head_distinto_si_abre_otro_gate`.
#[test]
fn another_head_of_the_same_pr_opens_another_gate() {
    let dir = tempfile::tempdir().unwrap();
    let primera = cola_io::enqueue(dir.path(), merge_de_pr(Some("h0"), Some("h0")), "t1").unwrap();
    let otra = cola_io::enqueue(dir.path(), merge_de_pr(Some("h1"), Some("h1")), "t2").unwrap();
    assert_ne!(otra.fila.id, primera.fila.id);
    assert_eq!(otra.fila.id, "G-2");
}

#[test]
fn claim_takes_merges_first_marks_the_drainer_and_under_load_takes_deliveries_first() {
    let dir = tempfile::tempdir().unwrap();
    let entrega = cola_io::enqueue(dir.path(), nuevo("e1", "entrega", Some("T-1")), "t").unwrap();
    let merge = cola_io::enqueue(dir.path(), merge_de_pr(Some("h0"), Some("h0")), "t").unwrap();
    let otra = cola_io::enqueue(dir.path(), nuevo("e2", "entrega", Some("T-2")), "t").unwrap();

    let primera = cola_io::claim(dir.path(), 1, 0, false, 41)
        .unwrap()
        .unwrap();
    assert_eq!(primera.id, merge.fila.id);
    assert_eq!(primera.estado, "corriendo");
    assert_eq!(primera.resto.get("drenador"), Some(&Value::from(41)));
    assert!(cola_io::claim(dir.path(), 1, 0, false, 41)
        .unwrap()
        .is_none());

    let dir = tempfile::tempdir().unwrap();
    let _ = (entrega, otra);
    let entrega = cola_io::enqueue(dir.path(), nuevo("e1", "entrega", Some("T-1")), "t").unwrap();
    cola_io::enqueue(dir.path(), merge_de_pr(Some("h0"), Some("h0")), "t").unwrap();
    let cargada = cola_io::claim(dir.path(), 1, 0, true, 42).unwrap().unwrap();
    assert_eq!(cargada.id, entrega.fila.id);
}

#[test]
fn record_verdict_leaves_it_on_the_row_and_an_unknown_id_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let fila = cola_io::enqueue(dir.path(), nuevo("a", "entrega", Some("T-1")), "t").unwrap();
    assert!(!cola_io::record_verdict(dir.path(), "G-9", "ok", "", 1.0).unwrap());
    assert!(cola_io::record_verdict(dir.path(), &fila.fila.id, "rojo", "1 fallo", 5.0).unwrap());
    let fila = &cola_io::leer(dir.path()).unwrap()[0];
    assert_eq!(
        cola::veredicto_de(fila, 5.0),
        Some(("rojo".into(), "1 fallo".into()))
    );
}

#[test]
fn an_old_row_with_a_relative_root_reads_back_absolute_against_the_gestion() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("inbox")).unwrap();
    let ses = cola_io::sesiones(dir.path()).unwrap();
    fs::write(
        ses.join(COLA),
        "{\"id\":\"G-1\",\"seq\":1,\"proyecto\":\"/p\",\"tipo\":\"merge\",\"estado\":\"encolado\",\"root\":\"inbox\"}\n",
    )
    .unwrap();
    let fila = &cola_io::leer(dir.path()).unwrap()[0];
    let esperada = relay_core::fs::canonical(&dir.path().join("inbox")).unwrap();
    assert_eq!(
        fila.resto.get("root"),
        Some(&Value::from(esperada.display().to_string()))
    );
}

/// DROP-MERGED-PRS: a PR merged by hand leaves the queue before any claim;
/// an open PR, a delivery, and a PR GitHub cannot answer for all stay.
#[test]
fn a_merge_whose_pr_is_no_longer_open_leaves_the_queue_and_doubt_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let pr = |n: u64, head: &str| {
        let mut m = merge_de_pr(Some(head), Some(head));
        m.pr = Some(n);
        cola_io::enqueue(dir.path(), m, "t").unwrap().fila.id
    };
    let mergeada = pr(1325, "a1");
    let abierta = pr(1331, "b1");
    let dudosa = pr(1332, "c1");
    let entrega = cola_io::enqueue(dir.path(), nuevo("e1", "entrega", Some("T-1")), "t").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    for f in &mut filas {
        f.resto
            .insert("project".into(), serde_json::Value::from("/repo"));
    }
    cola_io::escribir(dir.path(), &filas).unwrap();

    let gh = |proyecto: &str, n: u64| {
        assert_eq!(proyecto, "/repo");
        match n {
            1325 => Some(false),
            1331 => Some(true),
            _ => None,
        }
    };
    let quitadas = cola_io::purge_closed_prs(dir.path(), &gh).unwrap();
    assert_eq!(quitadas, vec![mergeada]);
    let ids: Vec<String> = cola_io::leer(dir.path())
        .unwrap()
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(ids, vec![abierta, dudosa, entrega.fila.id]);
    assert!(cola_io::purge_closed_prs(dir.path(), &gh)
        .unwrap()
        .is_empty());
}

// ---------------------------------------------------------------------------
// M-93380: the finish reads the same signature rows `firmar::exigir` reads.
// ---------------------------------------------------------------------------

fn firma(ses: &std::path::Path, pr: u64, sha: &str, por: &str) {
    use std::fmt::Write;
    let ruta = ses.join("aprobaciones.jsonl");
    let mut previo = fs::read_to_string(&ruta).unwrap_or_default();
    writeln!(
        previo,
        "{{\"pr\":{pr},\"sha\":\"{sha}\",\"por\":\"{por}\"}}"
    )
    .unwrap();
    fs::write(&ruta, previo).unwrap();
}

#[test]
fn a_recorded_signature_covers_its_exact_pr_and_head_only() {
    let dir = tempfile::tempdir().unwrap();
    // No file, no signature.
    assert!(!cola_io::hay_firma(dir.path(), 7, &"h".repeat(40)));
    let ses = cola_io::sesiones(dir.path()).unwrap();
    // A broken line never counts, and other roles never sign.
    fs::write(ses.join("aprobaciones.jsonl"), "no-json\n").unwrap();
    firma(&ses, 7, &"h".repeat(40), "bot");
    assert!(!cola_io::hay_firma(dir.path(), 7, &"h".repeat(40)));
    // Another head or another PR is not this row's signature.
    firma(&ses, 7, &"o".repeat(40), "tecnica");
    firma(&ses, 8, &"h".repeat(40), "tecnica");
    assert!(!cola_io::hay_firma(dir.path(), 7, &"h".repeat(40)));
    assert!(cola_io::hay_firma(dir.path(), 7, &"o".repeat(40)));
    // Either signing role over the exact head counts.
    firma(&ses, 7, &"h".repeat(40), "tecnica");
    assert!(cola_io::hay_firma(dir.path(), 7, &"h".repeat(40)));
    assert!(!cola_io::hay_firma(dir.path(), 9, &"h".repeat(40)));
}

// ---------------------------------------------------------------------------
// MAQUINA-CONTRATO-C: an entrega row of a project that opted in
// (`maquina_transiciones = true` in its `.agent-relay/proyecto.toml`) needs
// a report with a valid `## Transiciones` section when its ticket is on
// disk; without the opt-in the row enqueues unchecked, and merge rows are
// never re-checked (registrar-pr covered them at registration). A row with
// no ticket file keeps the old behavior (the fixtures above ride on that).
// ---------------------------------------------------------------------------

fn con_reporte(dir: &std::path::Path, ticket: &str, texto: Option<&str>) {
    let tickets = dir.join("epic-x/tickets");
    fs::create_dir_all(&tickets).unwrap();
    fs::write(tickets.join(format!("{ticket}.md")), "# ticket\n").unwrap();
    if let Some(texto) = texto {
        let reports = dir.join("epic-x/reports");
        fs::create_dir_all(&reports).unwrap();
        fs::write(reports.join(format!("{ticket}.md")), texto).unwrap();
    }
}

/// A project dir whose `proyecto.toml` carries the opt-in key (`exige`) or
/// simply lacks it (the off-by-default case a foreign project lives in).
fn proyecto(dir: &std::path::Path, exige: bool) -> String {
    let carpeta = dir.join("proj/.agent-relay");
    fs::create_dir_all(&carpeta).unwrap();
    let texto = if exige {
        "maquina_transiciones = true\n"
    } else {
        "motor = true\n"
    };
    fs::write(carpeta.join("proyecto.toml"), texto).unwrap();
    dir.join("proj").display().to_string()
}

fn entrega(proyecto: String, ticket: &str) -> Nuevo {
    let mut n = nuevo("aaa", "entrega", Some(ticket));
    n.proyecto = proyecto;
    n
}

#[test]
fn a_row_without_a_transitions_section_is_rejected_with_the_reason() {
    // Opted-in delivery row, report without the section.
    let dir = tempfile::tempdir().unwrap();
    con_reporte(
        dir.path(),
        "T-1",
        Some("# T-1\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
    );
    let err = cola_io::enqueue(dir.path(), entrega(proyecto(dir.path(), true), "T-1"), "t1")
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("no trae la sección `## Transiciones`"),
        "{err}"
    );
    assert!(cola_io::leer(dir.path()).unwrap().is_empty());

    // Opted-in delivery row, report with an unknown transition.
    let dir = tempfile::tempdir().unwrap();
    con_reporte(
        dir.path(),
        "T-9",
        Some("# T-9\n\n## Transiciones\n\n- cambio -> Nope -> PrAbierta\n"),
    );
    let err = cola_io::enqueue(dir.path(), entrega(proyecto(dir.path(), true), "T-9"), "t1")
        .unwrap_err()
        .to_string();
    assert!(err.contains("no está en el catálogo"), "{err}");
    assert!(cola_io::leer(dir.path()).unwrap().is_empty());

    // Ticket on disk, report missing entirely.
    let dir = tempfile::tempdir().unwrap();
    con_reporte(dir.path(), "T-1", None);
    let err = cola_io::enqueue(dir.path(), entrega(proyecto(dir.path(), true), "T-1"), "t1")
        .unwrap_err()
        .to_string();
    assert!(err.contains("falta el reporte"), "{err}");
    assert!(cola_io::leer(dir.path()).unwrap().is_empty());
}

#[test]
fn a_row_with_a_valid_transitions_section_enqueues() {
    let dir = tempfile::tempdir().unwrap();
    con_reporte(
        dir.path(),
        "T-1",
        Some("# T-1\n\naaa\n\n## Decisiones fuera del ticket\n\nNinguna.\n\n## Transiciones\n\n- gate entrega -> Entregado -> ARevision\n"),
    );
    let hecha =
        cola_io::enqueue(dir.path(), entrega(proyecto(dir.path(), true), "T-1"), "t1").unwrap();
    assert_eq!(cola_io::leer(dir.path()).unwrap().len(), 1);
    assert_eq!(hecha.fila.ticket.as_deref(), Some("T-1"));
}

#[test]
fn a_row_without_a_transitions_section_enqueues_when_the_project_did_not_opt_in() {
    let dir = tempfile::tempdir().unwrap();
    con_reporte(
        dir.path(),
        "T-1",
        Some("# T-1\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
    );
    let hecha = cola_io::enqueue(
        dir.path(),
        entrega(proyecto(dir.path(), false), "T-1"),
        "t1",
    )
    .unwrap();
    assert_eq!(cola_io::leer(dir.path()).unwrap().len(), 1);
    assert_eq!(hecha.fila.ticket.as_deref(), Some("T-1"));
}

#[test]
fn a_merge_row_without_a_transitions_section_enqueues() {
    // Even opted in, a merge row is never re-checked: registrar-pr already
    // covered the PR at registration time.
    let dir = tempfile::tempdir().unwrap();
    con_reporte(
        dir.path(),
        "T-9",
        Some("# T-9\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
    );
    let mut merge = merge_de_pr(Some("h0"), Some("h0"));
    merge.proyecto = proyecto(dir.path(), true);
    let hecha = cola_io::enqueue(dir.path(), merge, "t1").unwrap();
    assert_eq!(cola_io::leer(dir.path()).unwrap().len(), 1);
    assert_eq!(hecha.fila.tipo, "merge");
}

#[test]
fn claim_skips_a_retry_still_inside_its_backoff_wait() {
    // GATE-FETCH-ESPERA: un reintento con `no_antes_de` futuro no se reclama;
    // vencida la espera, la misma fila sale. Sin la espera, el claim pasaria
    // de inmediato (asi falla en main: `is_none` sobre `Some`).
    let dir = tempfile::tempdir().unwrap();
    let hecha = cola_io::enqueue(dir.path(), merge_de_pr(Some("h0"), Some("h0")), "t").unwrap();
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0]
        .resto
        .insert("no_antes_de".into(), Value::from(9_000_000_000.0));
    cola_io::escribir(dir.path(), &filas).unwrap();
    assert!(cola_io::claim(dir.path(), 1, 0, false, 41)
        .unwrap()
        .is_none());
    let mut filas = cola_io::leer(dir.path()).unwrap();
    filas[0]
        .resto
        .insert("no_antes_de".into(), Value::from(1.0));
    cola_io::escribir(dir.path(), &filas).unwrap();
    assert_eq!(
        cola_io::claim(dir.path(), 1, 0, false, 41)
            .unwrap()
            .unwrap()
            .id,
        hecha.fila.id
    );
}
