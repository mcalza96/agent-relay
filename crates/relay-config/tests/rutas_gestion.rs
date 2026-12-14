//! NR-ENGINE-RUTAS: la familia de rutas de gestión vive en `relay-config`.
//! Cada prueba fija el comportamiento que los llamadores del engine ya
//! usaban en sus copias: el ticket primero en orden, el inbox bajo la
//! gestión declarada, y la base/config que gobierna un camino.

#![allow(clippy::expect_used)]

use std::path::Path;

use relay_config::rutas;

fn sin_gestion_en_env() {
    std::env::remove_var("SCRUM_GESTION");
    std::env::remove_var("GESTION");
}

#[test]
fn ruta_ticket_halla_el_primero_en_orden() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let g = tmp.path();
    for epica in ["epic-b", "epic-a"] {
        let dir = g.join(epica).join("tickets");
        std::fs::create_dir_all(&dir).expect("tickets");
        std::fs::write(dir.join("T-1.md"), "# T-1\n").expect("ticket");
    }
    assert_eq!(
        rutas::ruta_ticket(g, "T-1"),
        Some(g.join("epic-a").join("tickets").join("T-1.md"))
    );
    assert_eq!(rutas::ruta_ticket(g, "T-9"), None);
}

#[test]
fn ruta_ticket_no_exige_prefijo_epic() {
    // La copia unificada no filtra por `epic-*`: cualquier hija con
    // `tickets/<T>.md` vale (en una gestion real solo `epic-*` la tiene).
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("otro").join("tickets");
    std::fs::create_dir_all(&dir).expect("tickets");
    std::fs::write(dir.join("T-2.md"), "# T-2\n").expect("ticket");
    assert_eq!(
        rutas::ruta_ticket(tmp.path(), "T-2"),
        Some(dir.join("T-2.md"))
    );
}

#[test]
fn raiz_inbox_e_inbox_de_cuelgan_de_gestion() {
    sin_gestion_en_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let proyecto = tmp.path().join("repo");
    std::fs::create_dir_all(proyecto.join(".agent-relay")).expect("config dir");
    std::fs::write(
        proyecto.join(".agent-relay").join("proyecto.toml"),
        "gestion = \"mi-gestion\"\n",
    )
    .expect("proyecto.toml");
    assert_eq!(rutas::raiz_inbox(Path::new("/g")), Path::new("/g/inbox"));
    assert_eq!(
        rutas::inbox_de(&proyecto),
        proyecto.join("mi-gestion").join("inbox")
    );
}

#[test]
fn gestion_raiz_prefiere_la_raiz_con_inbox_o_tablero() {
    // NR-CLI-RUTAS R2 (G-3579): una raíz que ya es gestión (lleva
    // `inbox/` o un tablero `epic-*/STATUS.md`) gana sobre la
    // `SCRUM_GESTION` exportada; sin esa marca manda la declarada.
    let tmp = tempfile::tempdir().expect("tempdir");
    let otra = tmp.path().join("otra");
    std::fs::create_dir_all(otra.join("inbox")).expect("otra inbox");
    std::env::set_var("SCRUM_GESTION", &otra);
    std::env::remove_var("GESTION");

    let con_inbox = tmp.path().join("con-inbox");
    std::fs::create_dir_all(con_inbox.join("inbox")).expect("inbox");
    assert_eq!(rutas::gestion_raiz(&con_inbox), con_inbox);

    let con_tablero = tmp.path().join("con-tablero");
    let epic = con_tablero.join("epic-a");
    std::fs::create_dir_all(&epic).expect("epic");
    std::fs::write(epic.join("STATUS.md"), "# STATUS\n").expect("board");
    assert_eq!(rutas::gestion_raiz(&con_tablero), con_tablero);

    let pelada = tmp.path().join("pelada");
    std::fs::create_dir_all(&pelada).expect("pelada");
    assert_eq!(rutas::gestion_raiz(&pelada), otra);
    sin_gestion_en_env();
}

#[test]
fn dir_gestion_respeta_inbox_y_umbrales() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let g = tmp.path();
    // Un inbox pertenece a su padre.
    assert_eq!(rutas::dir_gestion(&g.join("inbox")), g.to_path_buf());
    // Un dir con `umbrales.json` es su propia gestion.
    let legado = g.join("vieja");
    std::fs::create_dir_all(&legado).expect("legado");
    std::fs::write(legado.join("umbrales.json"), "{}").expect("umbrales");
    assert_eq!(rutas::dir_gestion(&legado), legado);
    // Si no, manda el checkout git.
    let repo = g.join("repo");
    std::fs::create_dir_all(repo.join(".git")).expect("git");
    assert_eq!(rutas::dir_gestion(&repo), repo);
}

#[test]
fn resolver_base_sube_hasta_config_o_git() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    let hondo = repo.join("a").join("b");
    std::fs::create_dir_all(&hondo).expect("dirs");
    std::fs::create_dir_all(repo.join(".git")).expect("git");
    assert_eq!(rutas::resolver_base(&hondo), repo);
    // Un archivo resuelve por su directorio.
    let f = hondo.join("x.rs");
    std::fs::write(&f, "").expect("file");
    assert_eq!(rutas::resolver_base(&f), repo);
    // La config manda aunque no haya `.git`.
    let cfg = tmp.path().join("cfg");
    std::fs::create_dir_all(cfg.join(".agent-relay")).expect("config dir");
    std::fs::write(
        cfg.join(".agent-relay").join("proyecto.toml"),
        "motor = false\n",
    )
    .expect("proyecto.toml");
    assert_eq!(rutas::resolver_base(&cfg.join("sub")), cfg);
}

#[test]
fn rutas_de_gestion_solo_absolutiza_cabezas_de_gestion() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let g = tmp.path().join("g");
    let w = tmp.path().join("w");
    std::fs::create_dir_all(g.join("epic-a")).expect("epica");
    std::fs::create_dir_all(&w).expect("worktree");
    let texto = "lee epic-a/tickets/T-1.md y docs/guia.md";
    let gs = g.to_string_lossy().into_owned();
    let ws = w.to_string_lossy().into_owned();
    let fuera = rutas::rutas_de_gestion(texto, &gs, &ws);
    assert!(
        fuera.contains(&format!("{gs}/epic-a/tickets/T-1.md")),
        "{fuera}"
    );
    assert!(fuera.contains("docs/guia.md"), "{fuera}");
    // Cabeza presente en el worktree: pasa tal cual.
    std::fs::create_dir_all(w.join("epic-a")).expect("epica en worktree");
    let dentro = rutas::rutas_de_gestion(texto, &gs, &ws);
    assert!(
        dentro.contains("epic-a/tickets/T-1.md") && !dentro.contains(&gs),
        "{dentro}"
    );
}

#[test]
fn raiz_buzon_deja_el_buzon_tal_cual() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for marca in [".relay", ".lanzar"] {
        let buzon = tmp.path().join(marca.trim_start_matches('.'));
        std::fs::create_dir_all(buzon.join(marca)).expect("buzon");
        let esperado = std::fs::canonicalize(&buzon).expect("canonico");
        assert_eq!(rutas::raiz_buzon(&buzon), Ok(esperado), "{marca}");
    }
}

#[test]
fn raiz_buzon_resuelve_la_gestion_a_su_inbox() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).expect("inbox");
    let esperado = std::fs::canonicalize(&inbox).expect("canonico");
    assert_eq!(rutas::raiz_buzon(&gestion), Ok(esperado.clone()));
    // El inbox mismo no se re-resuelve.
    assert_eq!(rutas::raiz_buzon(&inbox), Ok(esperado));
}

#[test]
fn raiz_buzon_falla_nombrando_la_ruta() {
    let tmp = tempfile::tempdir().expect("tempdir");
    // Ni buzon ni gestion con uno: dir pelado.
    let pelado = tmp.path().join("pelado");
    std::fs::create_dir_all(&pelado).expect("pelado");
    // Gestion con `inbox/` que no es buzon: tampoco vale.
    let gestion = tmp.path().join("gestion");
    std::fs::create_dir_all(gestion.join("inbox")).expect("inbox vacio");
    for raiz in [&pelado, &gestion] {
        let err = rutas::raiz_buzon(raiz).expect_err("no es buzon");
        assert!(err.contains("no es un buzón de agent-relay"), "{err}");
        assert!(err.contains(&raiz.to_string_lossy().into_owned()), "{err}");
    }
}
