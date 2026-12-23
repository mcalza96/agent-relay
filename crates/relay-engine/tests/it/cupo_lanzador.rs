//! The launcher's machine quota: one cap per lane and one line for every
//! project. A free dev slot goes to the oldest queued request (owner,
//! 2026-12-21), so no project holds a share nor jumps the line.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

fn gestion(dir: &std::path::Path, nombre: &str) -> std::path::PathBuf {
    let g = dir.join(nombre);
    std::fs::create_dir_all(g.join("inbox/.lanzar")).unwrap();
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    std::fs::write(
        g.join("epic-x/STATUS.md"),
        "| Ticket | Title | Owner | State |\n|---|---|---|---|\n",
    )
    .unwrap();
    g
}

/// REVISORES-FUERA-DEL-CUPO: the two lanes count only their own live
/// requests: with the dev lane full a lens still fits, and with the review
/// round full the next dev still does.
#[test]
fn each_lane_counts_only_its_own_requests() {
    use relay_engine_base::cupo::{Recursos, Tipo};
    let tmp = tempfile::tempdir().unwrap();
    let casa = tmp.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("config.toml"),
        "[topes]\ndevs_maquina = 6\nrevisores_maquina = 3\n",
    )
    .unwrap();
    let a = gestion(tmp.path(), "a-gestion");
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let puede = |vivos, tipo| {
        relay_engine::lanzador::cupo_maquina::puede(
            &a,
            vivos,
            tipo,
            &|_| Some(false),
            &Recursos::default(),
        )
    };
    // A count no cap admits closes only its own lane.
    assert!(!puede(usize::MAX / 2, Tipo::Dev).0, "the dev lane is full");
    assert!(
        puede(0, Tipo::Revisor).0,
        "the review lane is not the dev's"
    );
    assert!(
        !puede(usize::MAX / 2, Tipo::Revisor).0,
        "the review lane is full"
    );
    let (dev, motivo) = puede(5, Tipo::Dev);
    assert!(
        dev,
        "a full review round does not hold the sixth dev: {motivo:?}"
    );
}

/// A machine with room for `tope` devs and two registered projects, a and b.
fn maquina(dir: &Path, tope: usize) -> (PathBuf, PathBuf, PathBuf) {
    let casa = dir.join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    std::fs::write(
        casa.join("config.toml"),
        format!("[topes]\ndevs_maquina = {tope}\n"),
    )
    .unwrap();
    let a = gestion(dir, "a-gestion");
    let b = gestion(dir, "b-gestion");
    // Both registered repos carry their motor on: the arrival line only
    // counts requests whose project would launch with a free slot.
    for repo in ["a", "b"] {
        let casa_repo = dir.join(repo).join(".agent-relay");
        std::fs::create_dir_all(&casa_repo).unwrap();
        std::fs::write(casa_repo.join("proyecto.toml"), "motor = true\n").unwrap();
    }
    let registro: String = [("a", &a), ("b", &b)]
        .iter()
        .map(|(repo, g)| {
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                dir.join(repo).display(),
                g.display()
            )
        })
        .collect();
    std::fs::write(casa.join("proyectos.toml"), registro).unwrap();
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    (casa, a, b)
}

/// The board of `gestion`: one row `(ticket, state, depends)` each.
fn tablero(gestion: &Path, filas: &[(&str, &str, &str)]) {
    let mut texto = String::from("| Ticket | Title | Owner | State |\n|---|---|---|---|\n");
    for (ticket, estado, depende) in filas {
        texto.push_str(&format!("| {ticket} | t | {depende} | {estado} |\n"));
    }
    std::fs::write(gestion.join("epic-x/STATUS.md"), texto).unwrap();
}

/// Queues `ticket` in `gestion`, arrived at `segundo` of one fixed minute.
fn encolar(gestion: &Path, ticket: &str, segundo: u32, extra: serde_json::Value) {
    let id = format!("{ticket}--20261221000000-1");
    let mut datos = serde_json::json!({"id": id, "ticket": ticket, "retry": false});
    if let (Some(d), Some(e)) = (datos.as_object_mut(), extra.as_object()) {
        d.extend(e.clone());
    }
    let base = relay_log::conectar(&relay_log::ruta_db(&gestion.join("inbox"))).unwrap();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.json', ?3)",
        (
            &id,
            datos.to_string(),
            format!("2026-12-21T00:00:{segundo:02}Z"),
        ),
    )
    .unwrap();
}

fn puede(gestion: &Path, vivos: usize) -> (bool, Option<String>) {
    relay_engine::lanzador::cupo_maquina::puede(
        gestion,
        vivos,
        relay_engine_base::cupo::Tipo::Dev,
        &|_| Some(false),
        &relay_engine_base::cupo::Recursos::default(),
    )
}

/// The one free slot goes to the request that arrived first, whatever its
/// project and however many devs that project already runs.
#[test]
fn the_free_slot_goes_to_the_oldest_request_of_any_project() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&b, "B-1", 10, serde_json::json!({}));
    encolar(&a, "A-1", 20, serde_json::json!({}));
    let (primero, motivo) = puede(&b, 5);
    assert!(primero, "b arrived first, with five live: {motivo:?}");
    let (segundo, motivo) = puede(&a, 5);
    assert!(!segundo, "a arrived later and waits");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó B-1 de b"));
    // With a slot for each, nobody waits for the other's launch.
    let (ambos, motivo) = puede(&a, 4);
    assert!(ambos, "two free slots cover both: {motivo:?}");
}

/// An older request its own launcher would skip never holds the line.
#[test]
fn a_request_that_cannot_launch_does_not_hold_the_line() {
    let tmp = tempfile::tempdir().unwrap();
    let (casa, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(
        &b,
        &[
            ("B-0", "deferred", "—"),
            ("B-1", "pending", "—"),
            ("B-2", "pending", "—"),
            ("B-3", "pending", "depende: B-0"),
            ("B-4", "pending", "—"),
            ("B-5", "pending", "—"),
        ],
    );
    encolar(&a, "A-1", 50, serde_json::json!({}));
    encolar(&b, "B-1", 10, serde_json::json!({"rol": "revisor"}));
    encolar(&b, "B-2", 11, serde_json::json!({"status": "blocked"}));
    encolar(&b, "B-3", 12, serde_json::json!({}));
    encolar(&b, "B-4", 13, serde_json::json!({"harness": "agotado"}));
    std::fs::write(b.join("inbox/.cuota-agotado"), "{}").unwrap();
    let (pasa, motivo) = puede(&a, 5);
    assert!(
        pasa,
        "a review, a block, an open dependency, a spent quota: {motivo:?}"
    );
    encolar(&b, "B-5", 14, serde_json::json!({}));
    assert!(!puede(&a, 5).0, "B-5 only lacks a slot and came first");
    let pausa = b.join("inbox/.pausa");
    std::fs::write(&pausa, "claude B-5\n").unwrap();
    let (pasa, motivo) = puede(&a, 5);
    assert!(pasa, "under a pause b launches nothing: {motivo:?}");
    std::fs::remove_file(&pausa).unwrap();
    let ruta = casa.join("proyectos.toml");
    let registro = std::fs::read_to_string(&ruta).unwrap();
    std::fs::write(
        &ruta,
        format!("{registro}[[pausado]]\ngestion = '{}'\n", b.display()),
    )
    .unwrap();
    let (pausada, motivo) = puede(&a, 5);
    assert!(pausada, "a paused project launches nothing: {motivo:?}");
}

/// A queued request of a project with its motor off never holds the
/// line: the older request of that project does not stop the other
/// project, and turning its motor on puts it back in line.
#[test]
fn a_project_with_the_motor_off_does_not_hold_the_line() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    let repo_a = tmp.path().join("a");
    std::fs::write(
        repo_a.join(".agent-relay/proyecto.toml"),
        "gate = \"true\"\n",
    )
    .unwrap();
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&a, "A-1", 10, serde_json::json!({}));
    encolar(&b, "B-1", 20, serde_json::json!({}));
    let (pasa, motivo) = puede(&b, 5);
    assert!(
        pasa,
        "a is older but its motor is off, so b launches: {motivo:?}"
    );
    std::fs::write(repo_a.join(".agent-relay/proyecto.toml"), "motor = true\n").unwrap();
    let (espera, motivo) = puede(&b, 5);
    assert!(!espera, "with a's motor on, b still waits: {motivo:?}");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó A-1 de a"));
}

/// The asking project with its motor off still waits behind an older
/// request of a project with its motor on: the motor filter drops only
/// the others' requests, never the asker's own line.
#[test]
fn an_asker_with_the_motor_off_still_waits_for_an_older_request() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    let repo_a = tmp.path().join("a");
    std::fs::write(
        repo_a.join(".agent-relay/proyecto.toml"),
        "gate = \"true\"\n",
    )
    .unwrap();
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&b, "B-1", 10, serde_json::json!({}));
    encolar(&a, "A-1", 20, serde_json::json!({}));
    let (espera, motivo) = puede(&a, 5);
    assert!(
        !espera,
        "a asks with its motor off, but b arrived first: {motivo:?}"
    );
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó B-1 de b"));
}

/// Opens a quiet-queue episode in `gestion` whose pedido `id` first
/// failed (`fallo`, with `detalle`) `hace_s` seconds ago, through the
/// same `cola_quieta_en` the tick writes.
fn episodio_quieto(
    gestion: &Path,
    hace_s: f64,
    id: &str,
    fallo: relay_engine_base::lanzador::tick::MotivoFallo,
    detalle: &str,
) {
    use relay_engine_base::lanzador::tick::{cola_activa, cola_quieta_en, Omitido};
    let inbox = gestion.join("inbox");
    cola_activa(&inbox);
    let desde = relay_core::entorno::epoch_now() - hace_s;
    cola_quieta_en(&inbox, &[Omitido::con_fallo(id, fallo, detalle)], desde).expect("episode note");
}

/// Opens a quiet episode whose only skip is a normal one (`motivo`):
/// no failure account, however long it has been open.
fn episodio_sin_fallo(gestion: &Path, hace_s: f64, id: &str, motivo: &str) {
    use relay_engine_base::lanzador::tick::{cola_activa, cola_quieta_en, Omitido};
    let inbox = gestion.join("inbox");
    cola_activa(&inbox);
    let desde = relay_core::entorno::epoch_now() - hace_s;
    cola_quieta_en(&inbox, &[Omitido::new(id, motivo)], desde).expect("episode note");
}

const FALLO_RESERVA: relay_engine_base::lanzador::tick::MotivoFallo =
    relay_engine_base::lanzador::tick::MotivoFallo::ErrorAlReservar;
const ID_A1: &str = "A-1--20261221000000-1";

/// TURNO-NO-RETENIDO punto 1: with a young quiet episode the older
/// request still holds the line; past 5 minutes it stops counting in
/// `esperando()` and the other project launches.
#[test]
fn a_quiet_project_stops_holding_the_line_after_five_minutes() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&a, "A-1", 10, serde_json::json!({}));
    encolar(&b, "B-1", 20, serde_json::json!({}));
    episodio_quieto(&a, 60.0, ID_A1, FALLO_RESERVA, "reserva ocupada");
    let (espera, motivo) = puede(&b, 5);
    assert!(!espera, "before 5 minutes b waits: {motivo:?}");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó A-1 de a"));
    episodio_quieto(&a, 301.0, ID_A1, FALLO_RESERVA, "reserva ocupada");
    let (pasa, motivo) = puede(&b, 5);
    assert!(pasa, "after 5 minutes b launches: {motivo:?}");
}

/// TURNO-NO-RETENIDO punto 2: a launch closes the episode (`cola_activa`,
/// what the tick calls when something launches) and the request counts
/// again by its original arrival time.
#[test]
fn on_launch_the_quiet_episode_closes_and_the_oldest_counts_again() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&a, "A-1", 10, serde_json::json!({}));
    encolar(&b, "B-1", 20, serde_json::json!({}));
    episodio_quieto(&a, 301.0, ID_A1, FALLO_RESERVA, "reserva ocupada");
    assert!(puede(&b, 5).0, "the stale episode lets b through");
    relay_engine_base::lanzador::tick::cola_activa(&a.join("inbox"));
    let (espera, motivo) = puede(&b, 5);
    assert!(!espera, "after launching, a is back in line: {motivo:?}");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó A-1 de a"));
}

/// TURNO-NO-RETENIDO punto 3: crossing the 5 minutes sends one notice
/// to the supervisor (the PO mailbox by default) with the recorded
/// motivo, and later passes of the same episode send nothing more.
#[test]
fn one_notice_per_quiet_episode_at_the_five_minute_crossing() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&a, "A-1", 10, serde_json::json!({}));
    encolar(&b, "B-1", 20, serde_json::json!({}));
    let avisos = |gestion: &Path| {
        relay_notify::mailbox::Mailbox::new(&gestion.join("inbox"), "PO")
            .unwrap()
            .messages()
            .unwrap()
            .into_iter()
            .filter(|m| m.text.contains("cola quieta"))
            .collect::<Vec<_>>()
    };
    episodio_quieto(&a, 60.0, ID_A1, FALLO_RESERVA, "reserva ocupada");
    assert!(!puede(&b, 5).0, "before the crossing b waits");
    assert!(avisos(&a).is_empty(), "no notice before 5 minutes");
    episodio_quieto(&a, 301.0, ID_A1, FALLO_RESERVA, "reserva ocupada");
    assert!(puede(&b, 5).0, "at the crossing b launches");
    assert!(puede(&b, 5).0, "later passes still let b through");
    assert!(puede(&a, 5).0, "a's own pass does not renotify either");
    let avisos = avisos(&a);
    assert_eq!(
        avisos.len(),
        1,
        "one notice per episode: {:?}",
        avisos.iter().map(|m| &m.text).collect::<Vec<_>>()
    );
    assert!(
        avisos[0]
            .text
            .contains("error al reservar: reserva ocupada"),
        "the notice carries the recorded motivo: {}",
        avisos[0].text
    );
}

/// TURNO-NO-RETENIDO punto 1 (precisado): only the expired pedido stops
/// counting. A sibling pedido of the same project, with no failure of
/// its own, still holds the line by its arrival.
#[test]
fn only_the_expired_request_stops_counting_its_siblings_still_hold() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—"), ("A-2", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&a, "A-1", 10, serde_json::json!({}));
    encolar(&a, "A-2", 15, serde_json::json!({}));
    encolar(&b, "B-1", 20, serde_json::json!({}));
    episodio_quieto(&a, 301.0, ID_A1, FALLO_RESERVA, "reserva ocupada");
    let (espera, motivo) = puede(&b, 5);
    assert!(!espera, "a-2 never failed: b still waits: {motivo:?}");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó A-2 de a"));
}

/// TURNO-NO-RETENIDO punto 1 (precisado): an expired pedido does not
/// jump its own project's turn — with an older launchable request of
/// another project ahead of it, its own project still waits.
#[test]
fn an_expired_request_still_waits_for_an_older_launchable_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&b, "B-1", 5, serde_json::json!({}));
    encolar(&a, "A-1", 10, serde_json::json!({}));
    episodio_quieto(&a, 301.0, ID_A1, FALLO_RESERVA, "reserva ocupada");
    let (espera, motivo) = puede(&a, 5);
    assert!(!espera, "a's expired pedido does not jump b: {motivo:?}");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó B-1 de b"));
    assert!(puede(&b, 5).0, "b, the oldest, goes first");
}

/// TURNO-NO-RETENIDO puntos 1 y 3 (precisados): a project whose only
/// pedidos wait on an open predecessor for over 5 minutes sends no
/// notice (a normal wait opens no account), and a launchable pedido
/// arriving later still holds the line by its arrival.
#[test]
fn an_open_predecessor_episode_never_notifies_nor_silences_the_line() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    tablero(
        &a,
        &[("A-0", "pending", "—"), ("A-1", "pending", "depende: A-0")],
    );
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&a, "A-1", 10, serde_json::json!({}));
    encolar(&b, "B-1", 20, serde_json::json!({}));
    episodio_sin_fallo(&a, 301.0, ID_A1, "predecesor abierto");
    let avisos = relay_notify::mailbox::Mailbox::new(&a.join("inbox"), "PO")
        .unwrap()
        .messages()
        .unwrap()
        .into_iter()
        .filter(|m| m.text.contains("cola quieta"))
        .count();
    assert!(puede(&b, 5).0, "the predecessor-blocked pedido never held");
    assert_eq!(avisos, 0, "no notice for a normal wait");
    // A launchable pedido of a, older than b's, arrives: b waits again.
    tablero(
        &a,
        &[
            ("A-0", "pending", "—"),
            ("A-1", "pending", "depende: A-0"),
            ("A-2", "pending", "—"),
        ],
    );
    encolar(&a, "A-2", 15, serde_json::json!({}));
    let (espera, motivo) = puede(&b, 5);
    assert!(!espera, "the launchable a-2 holds the line: {motivo:?}");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó A-2 de a"));
    let avisos = relay_notify::mailbox::Mailbox::new(&a.join("inbox"), "PO")
        .unwrap()
        .messages()
        .unwrap()
        .into_iter()
        .filter(|m| m.text.contains("cola quieta"))
        .count();
    assert_eq!(avisos, 0, "still no notice: nothing expired");
}

/// A returned request keeps its place: requeued last, it still goes before
/// the requests made after it, in its own queue and against other projects.
#[test]
fn a_returned_request_keeps_the_time_it_was_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let (_casa, a, b) = maquina(tmp.path(), 6);
    tablero(&a, &[("A-1", "pending", "—"), ("A-2", "pending", "—")]);
    tablero(&b, &[("B-1", "pending", "—")]);
    encolar(&a, "A-1", 10, serde_json::json!({}));
    encolar(&b, "B-1", 20, serde_json::json!({}));
    // Asked at 20:59:30 -0300 (23:59:30Z the day before), requeued at :50.
    encolar(
        &a,
        "A-2",
        50,
        serde_json::json!({
            "id": "A-2--20261220205930-7",
            "retry": true,
            "created": "2026-12-20 21:00 -0300",
        }),
    );
    let cola: Vec<String> = relay_engine::lanzador::elegir::cola_pendiente(&a.join("inbox"))
        .iter()
        .map(|c| c.campo("ticket").unwrap().to_string())
        .collect();
    assert_eq!(cola, ["A-2", "A-1"], "the rework goes first");
    let (pasa, motivo) = puede(&b, 5);
    assert!(!pasa, "b arrived after the rework was asked");
    assert_eq!(motivo.as_deref(), Some("sin cupo: antes llegó A-2 de a"));
}
