//! `checks_registro::exigir`: the tree checks of registrar-pr (frontera and
//! freno as checks, owner 2026-12-07).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_core::testkit::repo::git::run as git;
use relay_engine_servicio::checks_registro::{
    aviso_de, exigir, huerfanos_de, Contexto, Huerfano, PrevioVerde, AVISO_MARCA,
    CHECK_DIFF_CONOCIDO,
};
use relay_git::arbol::GitCli;
use std::path::Path;

fn proyecto(checks: &str) -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        format!("checks_registro = [{checks}]\n"),
    )
    .unwrap();
    relay_core::testkit::repo::git::init(p, "marca.txt", "del head\n").unwrap();
    let head = relay_core::testkit::repo::git::commit(p, "HEAD").unwrap();
    (d, head)
}

fn contexto<'a>(head: &'a str, inbox: &'a Path) -> Contexto<'a> {
    Contexto {
        base: "base-sha",
        head,
        inbox,
        candados_ok: Some("OK del dueño M-1: x"),
        // Injected: no test reads the host disk (GATE-DISCO-AISLADO).
        disco: relay_gate::tree::Disco::Fija {
            libre_gb: f64::INFINITY,
            min_gb: 0.0,
        },
        previo: None,
    }
}

/// The mcview-shaped check the reuse recognizes: fail-open diff whose
/// run leaves `marca` behind, so a test can tell whether it ran at all.
fn check_con_marca(marca: &Path) -> String {
    // No comillas simples: el fragmento viaja entre comillas simples del toml.
    // Ruta entre comillas dobles y con `/`: en Windows el shell se come las `\`.
    format!(
        "mcview --json --diff \"$GATE_BASE\" || true; touch \"{}\"",
        marca.display().to_string().replace('\\', "/")
    )
}

fn previo_para(head: &str, check: &str, base: &str) -> PrevioVerde {
    PrevioVerde {
        arbol: head.to_string(),
        base: base.to_string(),
        checks: vec![check.to_string()],
        verde: true,
        huerfanos: Some(Vec::new()),
    }
}

/// A fake `mcview` first on `PATH`: touching `marca` is how a test
/// tells the exact known check ran at all (its `|| true` swallows
/// every failure, so the run itself leaves no other trace). Returns
/// the bin dir (kept alive by the caller) and the previous `PATH`.
fn instalar_mcview_falso(marca: &Path) -> (tempfile::TempDir, Option<std::ffi::OsString>) {
    let dir = tempfile::tempdir().unwrap();
    let marca_sh = marca.display().to_string().replace('\\', "/");
    let sh = format!(
        "#!/bin/sh\ntouch \"{marca_sh}\"\necho '{{\"huerfanos_nuevos\":[{{\"name\":\"sintetico\",\
         \"file\":\"crates/ficticio/src/modulo.rs\"}}]}}'\n"
    );
    let cmd = format!(
        "@echo off\r\necho. > \"{}\"\r\necho {{\"huerfanos_nuevos\":[{{\"name\":\"sintetico\",\
         \"file\":\"crates/ficticio/src/modulo.rs\"}}]}}\r\n",
        marca.display()
    );
    relay_core::testkit::bin::write_double(dir.path(), "mcview", &sh, &cmd);
    #[cfg(windows)]
    {
        // Under `sh -c` Git Bash resolves the extensionless spelling.
        std::fs::write(dir.path().join("mcview"), &sh).unwrap();
        relay_core::fs::make_executable(&dir.path().join("mcview")).unwrap();
    }
    let viejo = std::env::var_os("PATH");
    std::env::set_var(
        "PATH",
        relay_core::testkit::bin::path_prepending(dir.path()),
    );
    (dir, viejo)
}

fn restaurar_path(viejo: Option<std::ffi::OsString>) {
    match viejo {
        Some(valor) => std::env::set_var("PATH", valor),
        None => std::env::remove_var("PATH"),
    }
}

fn marca_previa() -> Huerfano {
    Huerfano {
        nombre: "sintetico".to_string(),
        archivo: "crates/ficticio/src/modulo.rs".to_string(),
    }
}

#[test]
fn previo_verde_del_mismo_arbol_no_repites_el_control() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let (_bin, viejo) = instalar_mcview_falso(&marca);
    let (d, head) = proyecto(&format!("'{CHECK_DIFF_CONOCIDO}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, CHECK_DIFF_CONOCIDO, &head);
    p.huerfanos = Some(vec![marca_previa()]);
    c.previo = Some(p);
    let resultado = exigir(d.path(), &GitCli, &c);
    restaurar_path(viejo);
    assert_eq!(resultado, Ok(()));
    assert!(!marca.exists(), "el control no vuelve a correr");
}

/// The warning the reuse prints is built from the preserved marks:
/// header plus one line per mark with module path and file.
#[test]
fn aviso_de_las_marcas_previas_lleva_modulo_y_ruta() {
    assert!(CHECK_DIFF_CONOCIDO.contains(AVISO_MARCA));
    assert_eq!(
        aviso_de(&[marca_previa()]),
        vec![
            "[huerfanos-registro] aviso: 1 símbolo(s) de producto sin uso de producto en el head (no bloquea)".to_string(),
            "  - ficticio::modulo::sintetico (crates/ficticio/src/modulo.rs)".to_string(),
        ]
    );
    assert!(aviso_de(&[]).is_empty());
}

/// A previous result without the orphan datum (`huerfanos: None`)
/// proves nothing about the warning: the control runs.
#[test]
fn previo_sin_el_dato_de_huerfanos_corre_el_control() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let (_bin, viejo) = instalar_mcview_falso(&marca);
    let (d, head) = proyecto(&format!("'{CHECK_DIFF_CONOCIDO}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, CHECK_DIFF_CONOCIDO, &head);
    p.huerfanos = None;
    c.previo = Some(p);
    let resultado = exigir(d.path(), &GitCli, &c);
    restaurar_path(viejo);
    assert_eq!(resultado, Ok(()));
    assert!(marca.exists(), "sin el dato de huérfanos: el control corre");
}

/// Only the exact known check is reusable: the same check with an
/// extra command after `;` runs, however well everything else matches.
#[test]
fn previo_con_un_comando_extra_corre_el_control() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let (_bin, viejo) = instalar_mcview_falso(&marca);
    let check = format!(
        "{CHECK_DIFF_CONOCIDO}; touch \"{}\"",
        marca.display().to_string().replace('\\', "/")
    );
    let (d, head) = proyecto(&format!("'{check}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, &check, &head);
    p.huerfanos = Some(vec![marca_previa()]);
    c.previo = Some(p);
    let resultado = exigir(d.path(), &GitCli, &c);
    restaurar_path(viejo);
    assert_eq!(resultado, Ok(()));
    assert!(marca.exists(), "comando extra tras ';': el control corre");
}

/// A check that diffs against another base is not the known check,
/// however well everything else matches: it runs.
#[test]
fn previo_con_otra_base_en_el_check_corre_el_control() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let (_bin, viejo) = instalar_mcview_falso(&marca);
    let check = "printf \"[huerfanos-registro]\\n\"; mcview --json --diff main || true";
    let (d, head) = proyecto(&format!("'{check}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, check, &head);
    p.huerfanos = Some(vec![marca_previa()]);
    c.previo = Some(p);
    let resultado = exigir(d.path(), &GitCli, &c);
    restaurar_path(viejo);
    assert_eq!(resultado, Ok(()));
    assert!(marca.exists(), "otra base en el check: el control corre");
}

#[test]
fn previo_de_otro_arbol_corre_el_control() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let (_bin, viejo) = instalar_mcview_falso(&marca);
    let (d, head) = proyecto(&format!("'{CHECK_DIFF_CONOCIDO}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, CHECK_DIFF_CONOCIDO, &head);
    p.arbol = "otro-arbol".to_string();
    c.previo = Some(p);
    let resultado = exigir(d.path(), &GitCli, &c);
    restaurar_path(viejo);
    assert_eq!(resultado, Ok(()));
    assert!(marca.exists(), "árbol distinto: el control corre");
}

#[test]
fn previo_con_otra_configuracion_corre_el_control() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let (_bin, viejo) = instalar_mcview_falso(&marca);
    let (d, head) = proyecto(&format!("'{CHECK_DIFF_CONOCIDO}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, CHECK_DIFF_CONOCIDO, &head);
    p.checks = Vec::new();
    c.previo = Some(p);
    let resultado = exigir(d.path(), &GitCli, &c);
    restaurar_path(viejo);
    assert_eq!(resultado, Ok(()));
    assert!(marca.exists(), "configuración distinta: el control corre");
}

#[test]
fn previo_con_otra_base_corre_el_control() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let (_bin, viejo) = instalar_mcview_falso(&marca);
    let (d, head) = proyecto(&format!("'{CHECK_DIFF_CONOCIDO}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, CHECK_DIFF_CONOCIDO, &head);
    p.base = "otra-base".to_string();
    c.previo = Some(p);
    let resultado = exigir(d.path(), &GitCli, &c);
    restaurar_path(viejo);
    assert_eq!(resultado, Ok(()));
    assert!(marca.exists(), "base distinta: el control corre");
}

#[test]
fn previo_rojo_corre_el_control_y_sigue_bloqueando() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let inbox = tempfile::tempdir().unwrap();
    let marca = inbox.path().join("corrio");
    let check = format!("{}; exit 1", check_con_marca(&marca));
    let (d, head) = proyecto(&format!("'{check}'"));
    let mut c = contexto(&head, inbox.path());
    c.base = &head;
    let mut p = previo_para(&head, &check, &head);
    p.verde = false;
    c.previo = Some(p);
    let e = exigir(d.path(), &GitCli, &c).unwrap_err();
    assert!(marca.exists(), "resultado rojo: el control corre");
    assert!(e.contains("en rojo"), "{e}");
}

#[test]
fn sin_checks_declarados_registra() {
    let d = tempfile::tempdir().unwrap();
    let c = contexto("abc", d.path());
    assert_eq!(exigir(d.path(), &GitCli, &c), Ok(()));
}

#[test]
fn los_checks_ven_el_arbol_del_head_y_el_contexto() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let (d, head) = proyecto(
        r#"'grep -q "del head" marca.txt', 'test "$GATE_HEAD" = "$(git rev-parse HEAD)" && test "$GATE_BASE" = base-sha', 'test "$RELAY_CANDADOS_OK" = "OK del dueño M-1: x"'"#,
    );
    let inbox = tempfile::tempdir().unwrap();
    assert_eq!(
        exigir(d.path(), &GitCli, &contexto(&head, inbox.path())),
        Ok(())
    );
}

#[test]
fn un_check_rojo_no_registra_y_cita_su_salida() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let (d, head) =
        proyecto(r#"'true', 'echo "frontera: violación sin deuda X"; exit 1', 'echo nunca'"#);
    let inbox = tempfile::tempdir().unwrap();
    let e = exigir(d.path(), &GitCli, &contexto(&head, inbox.path())).unwrap_err();
    assert!(
        e.starts_with("check `echo \"frontera: violación sin` en rojo:"),
        "{e}"
    );
    assert!(e.contains("frontera: violación sin deuda X"), "{e}");
    assert!(!e.contains("nunca"), "phases stop at the first red: {e}");
}

#[test]
fn un_head_que_porta_su_check_se_juzga_con_su_propia_lista() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    // main's list calls a module the head deletes; the head ports the check.
    let (d, _) = proyecto("'test -f viejo.py'");
    let p = d.path();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "checks_registro = ['test ! -f viejo.py']\n",
    )
    .unwrap();
    git(p, &["commit", "-qam", "porta el check"]);
    let head = git(p, &["rev-parse", "HEAD"]);
    // The checkout that registers still holds main's list.
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        "checks_registro = ['test -f viejo.py']\n",
    )
    .unwrap();
    let c = contexto(&head, p);
    assert_eq!(exigir(p, &GitCli, &c), Ok(()));
}

// HUERFANOS-REGISTRO (PM decision A): the 7-case table pins what today's
// mcview marks. Recorded `mcview --json --diff <base>` output at each fixture
// head lives in `crates/relay-engine/tests/fixtures/huerfanos/<pr>.json`
// (mcview 0.2.0, 2026-12-18). The SHAs are fixed fixtures of this repository's
// history: #2057 e63b1c0720d0..5c5c39a39, #2060 1a2e949459f4..6a7f3b3e8,
// #2059 1a2e949459f4..0aa76e9de, #2062 1a2e94945..a61fb79a0,
// #2044 93573ec01dbc..fb511535e, #2063 1a2e94945..37ada40fc,
// #2064 1a2e94945..7003bfd4e.
#[test]
fn option_a_marks_the_measured_fixtures() {
    let casos: &[(&str, &str, &[&str])] = &[
        ("2057", include_str!("../fixtures/huerfanos/2057.json"), &[]),
        // #2060 is a documented gap, never a pass: the rule must mark
        // `relay_gate::verdict::es_rojo` and today's mcview does not. In the
        // base its only caller (`rechazo_mecanico`) was already unreachable
        // from product, so `huerfanos_nuevos` (newly orphan) does not list
        // it; the rule needs direct per-symbol product references, which
        // mcview's CLI does not expose. The mcview adjustment is its own
        // project's pedido.
        ("2060", include_str!("../fixtures/huerfanos/2060.json"), &[]),
        (
            "2059",
            include_str!("../fixtures/huerfanos/2059.json"),
            &[
                "relay_avisos::resuelto::evidencia_pr",
                "relay_avisos::resuelto::evidencia_ticket",
            ],
        ),
        (
            "2062",
            include_str!("../fixtures/huerfanos/2062.json"),
            &["relay_observe::observar::indicadores::observa_gates"],
        ),
        ("2044", include_str!("../fixtures/huerfanos/2044.json"), &[]),
        ("2063", include_str!("../fixtures/huerfanos/2063.json"), &[]),
        ("2064", include_str!("../fixtures/huerfanos/2064.json"), &[]),
    ];
    for (pr, salida, esperado) in casos {
        let marcas = huerfanos_de(&format!("{AVISO_MARCA}\n{salida}"))
            .unwrap_or_else(|| panic!("PR #{pr}: the warning section parses"));
        let vistas: Vec<String> = marcas
            .iter()
            .map(|m| format!("{}::{}", m.modulo(), m.nombre))
            .collect();
        assert_eq!(vistas, *esperado, "PR #{pr}");
    }
}

// LIVIANO-SIN-RANURA: the registrar-pr checks run no build, so they hold

// no slot: with the only slot held, they still finish at once and leave no
// gate wait marker behind.
#[test]
fn checks_without_build_do_not_wait_on_the_held_slot() {
    use std::time::{Duration, Instant};
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot();
    let home = std::path::PathBuf::from(std::env::var_os("HOME").expect("isolated HOME"));
    // The run resolves its slot dir the way the shim does: AGENT_RELAY_DIR
    // first, else HOME/.agent-relay. Pin both at the isolated registry so
    // the holder below contends on the same dir the run would take.
    let previous_registry = std::env::var_os("AGENT_RELAY_DIR");
    std::env::set_var("AGENT_RELAY_DIR", home.join(".agent-relay"));
    let slot_dir = relay_gate::ranuras::dir_ranuras(&home.join(".agent-relay"));
    let holder =
        relay_gate::ranuras::take_slot(&slot_dir, 1, Duration::from_millis(10), &mut |_| {
            panic!("the holder takes the free slot at once")
        })
        .unwrap();
    let (d, head) = proyecto("'true'");
    let inbox = tempfile::tempdir().unwrap();
    let inicio = Instant::now();
    let resultado = exigir(d.path(), &GitCli, &contexto(&head, inbox.path()));
    let tardo = inicio.elapsed();
    println!("checks with the slot held took {tardo:?}");
    assert_eq!(resultado, Ok(()));
    assert!(
        tardo < Duration::from_secs(20),
        "checks with no build must not wait on the held slot: {tardo:?}"
    );
    let marcas: Vec<_> = std::fs::read_dir(&slot_dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(".espera-gate-"))
                .collect()
        })
        .unwrap_or_default();
    assert!(marcas.is_empty(), "checks leave no gate wait marker");
    match previous_registry {
        Some(value) => std::env::set_var("AGENT_RELAY_DIR", value),
        None => std::env::remove_var("AGENT_RELAY_DIR"),
    }
    drop(holder);
}
