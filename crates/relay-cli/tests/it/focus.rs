//! FOCO-SIN-LINEAS: the focus stays at two levels, project and epic; the
//! legacy `focus/lines/` is ignored with one warning and never checked.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

const PROJECT: &str = "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | probar el ancla | 2026-12-09 | — | in force |\n";
const EPIC: &str = "# Focus of epic ui\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> mandar la epica ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-10 | objective | epic | mandar la epica ui | 2026-12-09 | — | in force |\n";
/// A line file that would flag if anyone still read it: bad state and an
/// executed directive left in the anchor.
const LINEA: &str = "# Focus of line ui\n\n**Level:** line\n**State:** roto\n**PM:** PM-ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-7 | objective | line | mandar la linea ui | 2026-12-09 | — | executed (rep.md) |\n";

fn gestion() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-focus-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(dir.join("focus").join("lines")).unwrap();
    std::fs::create_dir_all(dir.join("epic-ui")).unwrap();
    std::fs::write(
        dir.join(".agent-relay").join("local.toml"),
        format!("gestion = '{}'\n", dir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("focus").join("PROJECT.md"), PROJECT).unwrap();
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), EPIC).unwrap();
    std::fs::write(dir.join("focus").join("lines").join("ui.md"), LINEA).unwrap();
    dir
}

/// Turn identity vars every `relay` call in these tests clears.
const ENV_TURNO: [&str; 6] = [
    "AGENT_RELAY_BUZON",
    "PM_LINE",
    "AGENT_RELAY_GESTION",
    "GESTION",
    "AGENT_RELAY_TEST_REPO",
    "AGENT_RELAY_TEST_GESTION_DIR",
];

fn salida(cmd: &mut std::process::Command) -> (i32, String, String) {
    let salida = cmd.output().unwrap();
    (
        salida.status.code().unwrap_or(1),
        String::from_utf8_lossy(&salida.stdout).into_owned(),
        String::from_utf8_lossy(&salida.stderr).into_owned(),
    )
}

/// `relay <args> <dir>` with the turn identity cleared.
fn relay(args: &[&str], dir: &Path) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args).arg(dir);
    for var in ENV_TURNO {
        cmd.env_remove(var);
    }
    salida(&mut cmd)
}

/// `relay <args>` with `dir` as the working directory (a bare `focus` path
/// needs a cwd) and the turn identity cleared.
fn relay_en(args: &[&str], dir: &Path) -> (i32, String, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args).current_dir(dir);
    for var in ENV_TURNO {
        cmd.env_remove(var);
    }
    salida(&mut cmd)
}

fn cuenta(texto: &str, patrón: &str) -> usize {
    texto.matches(patrón).count()
}

#[test]
fn anchor_sin_linea_imprime_proyecto_y_epica() {
    let dir = gestion();
    let (rc, texto, _) = relay(&["focus", "anchor"], &dir.join("epic-ui"));
    assert_eq!(rc, 0);
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("focus").join("PROJECT.md").display()
        )),
        "trae el proyecto:\n{texto}"
    );
    assert!(texto.contains("probar el ancla"), "palabras del proyecto");
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("epic-ui").join("EPIC.md").display()
        )),
        "trae la épica:\n{texto}"
    );
    assert!(texto.contains("mandar la epica ui"), "palabras de la épica");
    assert_eq!(
        cuenta(&texto, "[focus]"),
        1,
        "un aviso único por focus/lines/:\n{texto}"
    );
    assert!(
        texto.contains("focus/lines") && texto.contains("is ignored"),
        "el aviso nombra focus/lines/:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_no_menciona_lineas_y_las_ignora() {
    let dir = gestion();
    let (rc, texto, _) = relay(&["focus", "check"], &dir);
    assert_eq!(rc, 0, "nada que marcar fuera de líneas:\n{texto}");
    assert!(
        !texto.contains("lines/ui.md") && !texto.contains("level 'line'"),
        "no menciona el nivel de línea:\n{texto}"
    );
    assert!(
        !texto.contains("D-7") && !texto.contains("state \"roto\""),
        "no revisa el archivo de línea:\n{texto}"
    );
    assert_eq!(
        cuenta(&texto, "[focus]"),
        1,
        "un aviso único por focus/lines/:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn la_plantilla_de_focus_pasa_el_check() {
    let plantilla = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/FOCUS.md");
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("focus").arg("check").arg(&plantilla);
    let salida = cmd.output().unwrap();
    let texto = String::from_utf8_lossy(&salida.stdout);
    assert_eq!(
        salida.status.code(),
        Some(0),
        "la plantilla pasa focus check:\n{texto}"
    );
    assert!(texto.trim().is_empty(), "sin banderas:\n{texto}");
}

#[test]
fn stale_days_es_error_de_uso() {
    let dir = gestion();
    let (rc, texto, error) = relay(&["focus", "check", "--stale-days", "30"], &dir);
    assert_eq!(rc, 2, "--stale-days ya no existe");
    assert!(!texto.contains("30"), "no toma 30 como archivo:\n{texto}");
    assert!(
        error.contains("--stale-days"),
        "el error nombra el flag:\n{error}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn el_flag_line_ya_no_existe() {
    let dir = gestion();
    let (rc, _, _) = relay(&["focus", "anchor", "--line", "ui"], &dir);
    assert_eq!(rc, 2, "--line es error de uso");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reglas_ticket_imprime_proyecto_y_epicas_activas() {
    let dir = gestion();
    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo del proyecto\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-1 | objective | project | objetivo del proyecto | 2026-12-09 | — |  | in force |\n| D-70 | constraint | project | regla de ticket del proyecto ZZZ | 2026-12-10 | — | ticket | in force |\n| D-71 | constraint | project | regla normal del proyecto | 2026-12-11 | — | — | in force |\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("epic-ui").join("EPIC.md"),
        "# Focus of epic ui\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> objetivo de la epica\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-72 | constraint | epic | regla de ticket de epica activa ZZZ | 2026-12-10 | — | ticket | in force |\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("epic-pausa")).unwrap();
    std::fs::write(
        dir.join("epic-pausa").join("EPIC.md"),
        "# Focus of epic pausa\n\n**Level:** epic\n**State:** paused\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-73 | constraint | epic | regla de ticket de epica pausada ZZZ | 2026-12-10 | — | ticket | in force |\n",
    )
    .unwrap();
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("focus").arg("reglas").arg(&dir).arg("ticket");
    for var in ENV_TURNO {
        cmd.env_remove(var);
    }
    let (rc, texto, error) = salida(&mut cmd);
    assert_eq!(rc, 0, "focus reglas sale 0: {error}");
    assert!(
        texto.contains("- D-70 (project): regla de ticket del proyecto ZZZ"),
        "la regla del proyecto sale entera:\n{texto}"
    );
    assert!(
        texto.contains("- D-72 (epic): regla de ticket de epica activa ZZZ"),
        "la de la épica activa sale entera:\n{texto}"
    );
    assert!(
        !texto.contains("epica pausada ZZZ"),
        "la de la épica pausada no sale:\n{texto}"
    );
    assert!(
        !texto.contains("regla normal del proyecto"),
        "las que no son ticket no salen:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn claim_no_pide_by_y_cuenta_las_epicas() {
    let dir = gestion();
    let (rc, texto, _) = relay(&["focus", "claim", "D", "--repo"], &dir);
    assert_eq!(rc, 0);
    assert_eq!(texto.trim(), "D-11", "D-1 y D-10 tomados, sigue D-11");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn archivar_trabaja_sobre_la_epica() {
    let dir = gestion();
    let ejecutada = format!(
        "{EPIC}| D-11 | decision | epic | ya hecha | 2026-12-10 | — | executed (rep.md) |\n"
    );
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), ejecutada).unwrap();
    for ruta in [&dir, &dir.join("epic-ui")] {
        let (rc, texto, _) = relay(&["focus", "archivar", "--dry-run"], ruta);
        assert_eq!(rc, 0);
        assert!(
            texto.contains("EPIC.md: 1 directivas a ## Archived"),
            "archiva la fila ejecutada de la épica desde {}:\n{texto}",
            ruta.display()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn archivar_revisado_marca_proyecto_aunque_no_mueva_y_dry_run_no_escribe() {
    let dir = gestion();
    let ruta_proyecto = dir.join("focus").join("PROJECT.md");
    let (rc, texto, _) = relay(&["focus", "archivar", "--dry-run", "--revisado"], &dir);
    assert_eq!(rc, 0, "el dry-run sale 0:\n{texto}");
    assert!(
        texto.contains("PROJECT.md: marca Reviewed sin escribir (--dry-run)"),
        "el dry-run no dice que la escribió:\n{texto}"
    );
    assert_eq!(
        std::fs::read_to_string(&ruta_proyecto).unwrap(),
        PROJECT,
        "--dry-run no escribe la marca"
    );
    let (rc, texto, _) = relay(&["focus", "archivar", "--revisado"], &dir);
    assert_eq!(rc, 0, "archivar --revisado sale 0:\n{texto}");
    assert!(
        texto.contains("PROJECT.md: marca Reviewed escrita"),
        "el cambio se nombra:\n{texto}"
    );
    let marcacion = std::fs::read_to_string(&ruta_proyecto).unwrap();
    assert_eq!(cuenta(&marcacion, "**Reviewed:**"), 1, "una sola marca");
    let linea = marcacion
        .lines()
        .find(|l| l.starts_with("**Reviewed:**"))
        .unwrap();
    assert!(
        linea.ends_with("(D-1)"),
        "la marca nombra el mayor id del archivo: {linea}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("epic-ui").join("EPIC.md")).unwrap(),
        EPIC,
        "la marca solo va en PROJECT.md"
    );
    let (rc, _, _) = relay(&["focus", "archivar", "--revisado"], &dir);
    assert_eq!(rc, 0);
    let remarcado = std::fs::read_to_string(&ruta_proyecto).unwrap();
    assert_eq!(
        cuenta(&remarcado, "**Reviewed:**"),
        1,
        "la segunda vez deja una sola línea:\n{remarcado}"
    );
    let (rc, _, _) = relay(&["focus", "archivar"], &dir);
    assert_eq!(rc, 0);
    assert_eq!(
        std::fs::read_to_string(&ruta_proyecto).unwrap(),
        remarcado,
        "archivar sin --revisado no toca la marca"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn archivar_revisado_marca_y_mueve_en_la_misma_escritura() {
    let dir = gestion();
    let ruta_proyecto = dir.join("focus").join("PROJECT.md");
    let texto = format!(
        "{PROJECT}| D-2 | decision | project | ya hecha sintetica | 2026-12-10 | — | executed (rep.md) |\n"
    );
    std::fs::write(&ruta_proyecto, texto).unwrap();
    let (rc, texto_salida, _) = relay(&["focus", "archivar", "--revisado"], &dir);
    assert_eq!(rc, 0, "sale 0:\n{texto_salida}");
    let marcado = std::fs::read_to_string(&ruta_proyecto).unwrap();
    assert_eq!(cuenta(&marcado, "**Reviewed:**"), 1);
    assert!(
        marcado.contains("**Reviewed:**") && marcado.lines().any(|l| l.ends_with("(D-2)")),
        "la marca cubre la fila movida:\n{marcado}"
    );
    let posicion_archived = marcado.find("## Archived").unwrap();
    assert!(
        marcado[posicion_archived..].contains("D-2"),
        "la fila quedó bajo ## Archived:\n{marcado}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ancla_avisa_de_diez_reglas_nuevas_y_tras_revisar_el_aviso_desaparece() {
    fn proyecto(nuevas: usize) -> String {
        let mut texto = String::from(
            "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n**Reviewed:** 2026-12-09 (D-1)\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | probar el ancla | 2026-12-09 | — | in force |\n",
        );
        for i in 2..(2 + nuevas) {
            texto.push_str(&format!(
                "| D-{i} | nuance | project | regla sintetica {i} | 2026-12-10 | — | in force |\n"
            ));
        }
        texto
    }
    let dir = gestion();
    let ruta_proyecto = dir.join("focus").join("PROJECT.md");
    std::fs::write(&ruta_proyecto, proyecto(9)).unwrap();
    let (rc, ancla, _) = relay(&["ancla"], &dir);
    assert_eq!(rc, 0);
    assert!(
        !ancla.contains("reglas nuevas sin revisar"),
        "con 9 nuevas no hay aviso:\n{ancla}"
    );
    std::fs::write(&ruta_proyecto, proyecto(10)).unwrap();
    let (rc, ancla, _) = relay(&["ancla"], &dir);
    assert_eq!(rc, 0);
    let aviso = ancla
        .find("Hay 10 reglas nuevas sin revisar")
        .unwrap_or_else(|| panic!("con 10 nuevas el aviso está arriba:\n{ancla}"));
    let objetivo = ancla.find("probar el ancla").unwrap();
    assert!(
        aviso < objetivo,
        "el aviso va junto a los de arriba, antes del objetivo:\n{ancla}"
    );
    assert!(
        ancla.contains(&format!(
            "`relay focus archivar {} --revisado`",
            dir.display()
        )),
        "el aviso nombra el comando que lo borra:\n{ancla}"
    );
    let (rc, _, _) = relay(&["focus", "archivar", "--revisado"], &dir);
    assert_eq!(rc, 0);
    let (rc, ancla, _) = relay(&["ancla"], &dir);
    assert_eq!(rc, 0);
    assert!(
        !ancla.contains("reglas nuevas sin revisar"),
        "tras --revisado el aviso desaparece sin mover filas:\n{ancla}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ancla_con_foco_lleno_conserva_el_aviso_bajo_el_tope() {
    let dir = gestion();
    let ruta_proyecto = dir.join("focus").join("PROJECT.md");
    let mut texto = String::from(
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n**Reviewed:** 2026-12-09 (D-1)\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | probar el ancla | 2026-12-09 | — | in force |\n",
    );
    let largas = "palabra sintetica ".repeat(10);
    for i in 2..=81 {
        texto.push_str(&format!(
            "| D-{i} | nuance | project | {largas}{i} | 2026-12-10 | — | in force |\n"
        ));
    }
    std::fs::write(&ruta_proyecto, texto).unwrap();
    let (rc, ancla, _) = relay(&["ancla"], &dir);
    assert_eq!(rc, 0);
    assert!(
        ancla.chars().count() <= 9_500,
        "la salida no pasa el tope: {}",
        ancla.chars().count()
    );
    assert!(
        ancla.contains("Hay 80 reglas nuevas sin revisar"),
        "con el foco lleno el aviso se conserva:\n{ancla}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_no_marca_tamano_por_solo_filas_ticket_ni_plan_de_epica() {
    let dir = gestion();
    let mut proyecto = String::from(
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-1 | objective | project | probar el ancla | 2026-12-09 | — |  | in force |\n",
    );
    for i in 2..=71 {
        proyecto.push_str(&format!(
            "| D-{i} | nuance | project | regla de ticket sintetica {i} | 2026-12-10 | — | ticket | in force |\n"
        ));
    }
    std::fs::write(dir.join("focus").join("PROJECT.md"), proyecto).unwrap();
    let mut epica = String::from(
        "# Focus of epic ui\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> mandar la epica ui\n\n## Plan\n\n",
    );
    for i in 1..=200 {
        epica.push_str(&format!("Linea de plan sintetica {i}\n"));
    }
    epica.push_str(
        "\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-10 | objective | epic | mandar la epica ui | 2026-12-09 | — | in force |\n",
    );
    for i in 11..=17 {
        epica.push_str(&format!(
            "| D-{i} | nuance | epic | regla sintetica {i} | 2026-12-10 | — | in force |\n"
        ));
    }
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), epica).unwrap();
    let (rc, texto, _) = relay(&["focus", "check"], &dir);
    assert_eq!(rc, 0, "el check sale 0:\n{texto}");
    assert!(
        !texto.contains("anchor is"),
        "ni las filas ticket del proyecto ni el plan de la épica marcan tamaño:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_de_focus_relativo_ilega_a_las_epicas() {
    let dir = gestion();
    // A flag inside the epic: only visible when the gestion of `focus` is `.`.
    let epica = format!(
        "{EPIC}| D-11 | decision | epic | ya hecha | 2026-12-10 | — | executed (rep.md) |\n"
    );
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), epica).unwrap();
    let (rc, texto, _) = relay_en(&["focus", "check", "focus/"], &dir);
    assert_eq!(rc, 0, "el foco relativo se revisa:\n{texto}");
    assert!(
        texto.contains("D-11 is executed"),
        "la épica entra aunque el foco venga relativo:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_de_un_archivo_de_lineas_solo_avisa() {
    let dir = gestion();
    let linea = dir.join("focus").join("lines").join("ui.md");
    let (rc, texto, _) = relay(&["focus", "check"], &linea);
    assert_eq!(rc, 0);
    assert_eq!(cuenta(&texto, "[focus]"), 1, "solo el aviso:\n{texto}");
    assert!(
        !texto.contains("FLAG"),
        "no lintea el archivo de línea:\n{texto}"
    );
    assert!(
        !texto.contains("D-7")
            && !texto.contains("level 'line'")
            && !texto.contains("state \"roto\""),
        "no menciona su contenido:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn claim_rechaza_by_retirado() {
    let dir = gestion();
    let (rc, texto, error) = relay_en(&["focus", "claim", "--by", "PM-x"], &dir);
    assert_eq!(rc, 2, "--by ya no existe");
    assert!(texto.trim().is_empty(), "no imprime un id:\n{texto}");
    assert!(error.contains("--by"), "el error lo nombra:\n{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Synthetic epic (invented names) carrying a `## Resultados` table:
/// `P1` already cumple with an escaped pipe in its evidence, `P2`/`P3`
/// are still `no cumple` behind the placeholder dash.
const EPICA_CON_RESULTADOS: &str = "# Épica sintética de prueba\n\nPárrafo previo que no se toca.\n\n## Resultados\n\nLo que tiene que ser cierto para darla por lograda.\n\n| Id | Resultado | Estado | Evidencia |\n|---|---|---|---|\n| P1 | La primera condición sintética | cumple | informe \\| sintético |\n| P2 | La segunda condición sintética | no cumple | — |\n| P3 | La tercera condición sintética | no cumple | — |\n\n## Tickets\n\n| Ticket | Qué |\n|---|---|\n| SINT-1 | condición previa que tampoco se toca |\n";
const EPICA_SIN_RESULTADOS: &str =
    "# Épica sintética sin resultados\n\nSin sección de resultados.\n";

/// Gestion with one epic carrying `## Resultados` and one without it.
fn gestion_resultados() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-focus-res-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("epic-alfa")).unwrap();
    std::fs::create_dir_all(dir.join("epic-beta")).unwrap();
    std::fs::write(dir.join("epic-alfa").join("EPIC.md"), EPICA_CON_RESULTADOS).unwrap();
    std::fs::write(dir.join("epic-beta").join("EPIC.md"), EPICA_SIN_RESULTADOS).unwrap();
    dir
}

fn epica_alfa(dir: &Path) -> PathBuf {
    dir.join("epic-alfa").join("EPIC.md")
}

#[test]
fn resultados_lee_la_tabla_de_una_epica() {
    let dir = gestion_resultados();
    let ruta = epica_alfa(&dir).display().to_string();
    let (rc, texto, error) = relay_en(
        &["focus", "resultados", &dir.display().to_string(), "--json"],
        &dir,
    );
    assert_eq!(rc, 0, "resultados lee la tabla:\n{texto}{error}");
    let json: serde_json::Value = serde_json::from_str(&texto).expect("json válido");
    let filas = json["epicas"][0]["resultados"].as_array().expect("filas");
    assert_eq!(filas.len(), 3, "tres filas de la tabla:\n{texto}");
    assert_eq!(filas[0]["id"], "P1");
    assert_eq!(filas[0]["resultado"], "La primera condición sintética");
    assert_eq!(filas[0]["estado"], "cumple");
    // The escaped pipe in the source cell reads back as a plain `|`.
    assert_eq!(filas[0]["evidencia"], "informe | sintético");
    assert_eq!(filas[1]["estado"], "no cumple");
    assert_eq!(
        std::fs::read_to_string(epica_alfa(&dir)).unwrap(),
        EPICA_CON_RESULTADOS,
        "leer no toca el archivo:\n{ruta}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resultados_lista_faltan_omite_sin_seccion_y_json() {
    let dir = gestion_resultados();
    let gestion = dir.display().to_string();
    let (rc, texto, error) = relay_en(&["focus", "resultados", &gestion], &dir);
    assert_eq!(
        rc, 0,
        "sin error aunque una épica no tenga sección:\n{texto}{error}"
    );
    assert!(
        texto.contains("epic-alfa"),
        "nombra la épica con sección:\n{texto}"
    );
    assert!(
        texto.contains("1 de 3 cumple"),
        "cuenta cuántos cumplen:\n{texto}"
    );
    assert!(
        texto.contains("P2"),
        "lista P2 entre los que faltan:\n{texto}"
    );
    assert!(
        texto.contains("La segunda condición sintética"),
        "texto de P2:\n{texto}"
    );
    assert!(
        texto.contains("P3"),
        "lista P3 entre los que faltan:\n{texto}"
    );
    assert!(
        !texto.contains("epic-beta"),
        "la épica sin sección se omite:\n{texto}"
    );
    // Named epic: same answer, only for that epic, `--json` included.
    let (rc, texto, _) = relay_en(&["focus", "resultados", &gestion, "epic-alfa"], &dir);
    assert_eq!(rc, 0);
    assert!(
        texto.contains("epic-alfa") && texto.contains("P2"),
        "épica nombrada:\n{texto}"
    );
    let (rc, texto, _) = relay_en(
        &["focus", "resultados", &gestion, "epic-beta", "--json"],
        &dir,
    );
    assert_eq!(rc, 0, "nombrar una sin sección tampoco es error");
    assert!(!texto.contains("epic-beta"), "y sigue omitida:\n{texto}");
    let (rc, texto, error) = relay_en(&["focus", "resultados", &gestion, "--json"], &dir);
    assert_eq!(rc, 0, "json:\n{texto}{error}");
    let json: serde_json::Value = serde_json::from_str(&texto).expect("json válido");
    let epicas = json["epicas"].as_array().expect("lista de épicas");
    assert_eq!(epicas.len(), 1, "solo la épica con sección:\n{texto}");
    assert_eq!(epicas[0]["epica"], "epic-alfa");
    assert_eq!(epicas[0]["cumple"], 1);
    assert_eq!(epicas[0]["total"], 3);
    let faltan = epicas[0]["faltan"].as_array().expect("faltan");
    assert_eq!(faltan.len(), 2, "faltan P2 y P3:\n{texto}");
    assert_eq!(faltan[0]["id"], "P2");
    assert_eq!(faltan[1]["id"], "P3");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resultado_cumple_con_evidencia_no_toca_el_resto_y_escapa_pipe() {
    let dir = gestion_resultados();
    let ruta = epica_alfa(&dir);
    let ruta_txt = ruta.display().to_string();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "resultado",
            &ruta_txt,
            "P2",
            "cumple",
            "--evidencia",
            "medición | semanal aprobada",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "marca P2 cumple:\n{texto}{error}");
    assert!(
        texto.contains("P2") && texto.contains("cumple"),
        "confirma el cambio:\n{texto}"
    );
    let esperado = EPICA_CON_RESULTADOS.replace(
        "| P2 | La segunda condición sintética | no cumple | — |",
        "| P2 | La segunda condición sintética | cumple | medición \\| semanal aprobada |",
    );
    assert_eq!(
        std::fs::read_to_string(&ruta).unwrap(),
        esperado,
        "solo cambia la fila de P2 y el `|` va escapado"
    );
    // And the escaped evidence still reads back as one cell.
    let (rc, texto, _) = relay_en(
        &["focus", "resultados", &dir.display().to_string(), "--json"],
        &dir,
    );
    assert_eq!(rc, 0);
    let json: serde_json::Value = serde_json::from_str(&texto).expect("json válido");
    assert_eq!(
        json["epicas"][0]["cumple"], 2,
        "ahora cumplen P1 y P2:\n{texto}"
    );
    assert_eq!(
        json["epicas"][0]["resultados"][1]["evidencia"],
        "medición | semanal aprobada"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resultado_sin_evidencia_se_rechaza_y_no_cambia() {
    let dir = gestion_resultados();
    let ruta = epica_alfa(&dir);
    let ruta_txt = ruta.display().to_string();
    for args in [
        vec!["focus", "resultado", &ruta_txt, "P2", "cumple"],
        vec![
            "focus",
            "resultado",
            &ruta_txt,
            "P2",
            "cumple",
            "--evidencia",
            "  ",
        ],
        vec![
            "focus",
            "resultado",
            &ruta_txt,
            "P2",
            "cumple",
            "--evidencia",
            "—",
        ],
    ] {
        let (rc, texto, error) = relay_en(&args, &dir);
        assert_ne!(rc, 0, "sin evidencia se rechaza: {args:?}\n{texto}{error}");
        assert!(
            texto.contains("evidencia") || error.contains("evidencia"),
            "el rechazo nombra la evidencia: {args:?}\n{texto}{error}"
        );
        assert_eq!(
            std::fs::read_to_string(&ruta).unwrap(),
            EPICA_CON_RESULTADOS,
            "el archivo no cambia al rechazar: {args:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resultado_no_cumple_devuelve_la_fila_con_motivo() {
    let dir = gestion_resultados();
    let ruta = epica_alfa(&dir);
    let ruta_txt = ruta.display().to_string();
    // Two bare words (`no` `cumple`) name the same state as one argument.
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "resultado",
            &ruta_txt,
            "P1",
            "no",
            "cumple",
            "--evidencia",
            "se cayó la medición sintética",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "devuelve P1 a no cumple:\n{texto}{error}");
    let esperado = EPICA_CON_RESULTADOS.replace(
        "| P1 | La primera condición sintética | cumple | informe \\| sintético |",
        "| P1 | La primera condición sintética | no cumple | se cayó la medición sintética |",
    );
    assert_eq!(
        std::fs::read_to_string(&ruta).unwrap(),
        esperado,
        "solo cambia la fila de P1, con el motivo como evidencia"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_avisa_id_repetido_estado_desconocido_y_cumple_sin_evidencia() {
    let dir = gestion_resultados();
    let mala = "# Épica sintética con errores\n\n## Resultados\n\n| Id | Resultado | Estado | Evidencia |\n|---|---|---|---|\n| P1 | Condición uno sintética | cumple | — |\n| P1 | Condición uno repetida | cumple | informe |\n| P9 | Condición nueve sintética | a medias | — |\n";
    std::fs::write(epica_alfa(&dir), mala).unwrap();
    let ruta_txt = epica_alfa(&dir).display().to_string();
    let (rc, texto, error) = relay_en(&["focus", "check", &ruta_txt], &dir);
    assert_eq!(rc, 0, "check corre:\n{texto}{error}");
    assert!(texto.contains("FLAG"), "marca banderas:\n{texto}");
    assert!(
        texto.contains("P1") && (texto.contains("repeats") || texto.contains("repetido")),
        "avisa el id repetido:\n{texto}"
    );
    assert!(
        texto.contains("P9") && (texto.contains("unknown") || texto.contains("desconocido")),
        "avisa el estado desconocido:\n{texto}"
    );
    assert!(
        texto.contains("cumple sin evidencia") || texto.contains("cumple without evidencia"),
        "avisa el cumple sin evidencia:\n{texto}"
    );
    // The well-formed epic raises none of those flags.
    std::fs::write(epica_alfa(&dir), EPICA_CON_RESULTADOS).unwrap();
    let (rc, texto, _) = relay_en(&["focus", "check", &ruta_txt], &dir);
    assert_eq!(rc, 0);
    assert!(
        !texto.contains("repeats")
            && !texto.contains("unknown estado")
            && !texto.contains("cumple sin evidencia")
            && !texto.contains("cumple without evidencia"),
        "la tabla válida no se marca:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Epic with one `cumple`, one `no cumple` and one `retirado`
/// (invented ids/text): the summary counts only the in-force rows.
const EPICA_CON_RETIRADO: &str = "# Épica sintética retirada\n\n## Resultados\n\n| Id | Resultado | Estado | Evidencia |\n|---|---|---|---|\n| P1 | La primera condición sintética | cumple | informe sintético |\n| P2 | La segunda condición sintética | no cumple | — |\n| P4 | La cuarta condición descartada sintética | retirado | descartada por el dueño sintético |\n";

#[test]
fn resultado_retirado_con_motivo_cambia_solo_esa_linea_y_sin_motivo_no_cambia() {
    let dir = gestion_resultados();
    let ruta = epica_alfa(&dir);
    std::fs::write(&ruta, EPICA_CON_RESULTADOS).unwrap();
    let ruta_txt = ruta.display().to_string();
    // Sin motivo se rechaza y el archivo no cambia.
    let (rc, texto, error) = relay_en(&["focus", "resultado", &ruta_txt, "P3", "retirado"], &dir);
    assert_ne!(rc, 0, "retirado sin motivo se rechaza:\n{texto}{error}");
    assert_eq!(
        std::fs::read_to_string(&ruta).unwrap(),
        EPICA_CON_RESULTADOS,
        "el archivo no cambia al rechazar"
    );
    // Con motivo cambia solo esa línea.
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "resultado",
            &ruta_txt,
            "P3",
            "retirado",
            "--evidencia",
            "descartada por el dueño sintético",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "marca P3 retirado:\n{texto}{error}");
    let esperado = EPICA_CON_RESULTADOS.replace(
        "| P3 | La tercera condición sintética | no cumple | — |",
        "| P3 | La tercera condición sintética | retirado | descartada por el dueño sintético |",
    );
    assert_eq!(
        std::fs::read_to_string(&ruta).unwrap(),
        esperado,
        "solo cambia la fila de P3"
    );
    // `no cumple --evidencia` la devuelve a vigente.
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "resultado",
            &ruta_txt,
            "P3",
            "no cumple",
            "--evidencia",
            "vuelve a estar vigente sintético",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "vuelve a vigente:\n{texto}{error}");
    assert!(
        std::fs::read_to_string(&ruta)
            .unwrap()
            .contains("| P3 | La tercera condición sintética | no cumple | vuelve a estar vigente sintético |"),
        "la fila vuelve a no cumple con su motivo"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resultados_excluye_retirados_del_total_y_faltan_y_los_muestra_aparte() {
    let dir = gestion_resultados();
    let ruta = epica_alfa(&dir);
    std::fs::write(&ruta, EPICA_CON_RETIRADO).unwrap();
    let gestion = dir.display().to_string();
    let (rc, texto, error) = relay_en(&["focus", "resultados", &gestion], &dir);
    assert_eq!(rc, 0, "resultados corre:\n{texto}{error}");
    assert!(
        texto.contains("1 de 2 cumple"),
        "el total excluye el retirado:\n{texto}"
    );
    let idx_retirados = texto
        .find("retirados:")
        .expect("sección aparte de retirados");
    let antes = &texto[..idx_retirados];
    assert!(antes.contains("P2"), "P2 falta:\n{texto}");
    assert!(
        !antes.contains("P4"),
        "P4 no está entre los que faltan:\n{texto}"
    );
    assert!(
        texto[idx_retirados..].contains("P4")
            && texto[idx_retirados..].contains("descartada por el dueño sintético"),
        "el retirado sale aparte con su motivo:\n{texto}"
    );
    // `--json`: total/faltan tampoco lo incluyen; resultados sí; lista nueva `retirados`.
    let (rc, texto, error) = relay_en(&["focus", "resultados", &gestion, "--json"], &dir);
    assert_eq!(rc, 0, "json:\n{texto}{error}");
    let json: serde_json::Value = serde_json::from_str(&texto).expect("json válido");
    let epica = &json["epicas"][0];
    assert_eq!(epica["total"], 2, "total sin retirados:\n{texto}");
    assert_eq!(epica["cumple"], 1);
    let faltan = epica["faltan"].as_array().expect("faltan");
    assert_eq!(faltan.len(), 1, "falta uno solo:\n{texto}");
    assert_eq!(faltan[0]["id"], "P2");
    assert_eq!(
        epica["resultados"].as_array().expect("resultados").len(),
        3,
        "resultados sigue trayendo las tres:\n{texto}"
    );
    let retirados = epica["retirados"].as_array().expect("lista retirados");
    assert_eq!(retirados.len(), 1, "{texto}");
    assert_eq!(retirados[0]["id"], "P4");
    assert_eq!(retirados[0]["estado"], "retirado");
    assert_eq!(
        retirados[0]["evidencia"],
        "descartada por el dueño sintético"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_marca_retirado_sin_motivo_y_acepta_con_motivo() {
    let dir = gestion_resultados();
    let ruta = epica_alfa(&dir);
    let ruta_txt = ruta.display().to_string();
    let mala = "# Épica sintética\n\n## Resultados\n\n| Id | Resultado | Estado | Evidencia |\n|---|---|---|---|\n| P1 | Condición sintética retirada sin motivo | retirado | — |\n| P2 | Condición sintética de estado desconocido | a medias | — |\n";
    std::fs::write(&ruta, mala).unwrap();
    let (rc, texto, error) = relay_en(&["focus", "check", &ruta_txt], &dir);
    assert_eq!(rc, 0, "check corre:\n{texto}{error}");
    assert!(
        texto.contains("P1")
            && (texto.contains("retirado sin evidencia")
                || texto.contains("retirado without evidencia")),
        "marca la fila retirada sin motivo:\n{texto}"
    );
    assert!(
        texto.contains("retirado") && texto.contains("cumple") && texto.contains("no cumple"),
        "el mensaje de estado desconocido nombra los tres estados:\n{texto}"
    );
    // Con motivo no se marca.
    std::fs::write(&ruta, EPICA_CON_RETIRADO).unwrap();
    let (rc, texto, _) = relay_en(&["focus", "check", &ruta_txt], &dir);
    assert_eq!(rc, 0);
    assert!(
        !texto.contains("retirado sin evidencia")
            && !texto.contains("retirado without evidencia")
            && !texto.contains("unknown estado"),
        "el retirado válido no se marca:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn la_referencia_nombra_el_retirado_y_que_solo_el_dueno_retira() {
    let referencia = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../references/focus-log.md");
    let texto = std::fs::read_to_string(&referencia).expect("focus-log.md legible");
    assert!(
        texto.contains("retirado") && texto.contains("no cumple") && texto.contains("cumple"),
        "nombra los tres estados junto a los otros dos"
    );
    assert!(
        texto.contains("solo el dueño retira un resultado"),
        "dice que solo el dueño retira un resultado"
    );
}

#[test]
fn la_referencia_explica_la_seccion_resultados() {
    let referencia = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../references/focus-log.md");
    let texto = std::fs::read_to_string(&referencia).expect("focus-log.md legible");
    assert!(
        texto.contains("## Resultados de la épica"),
        "la sección existe"
    );
    assert!(
        texto.contains("no cumple") && texto.contains("cumple"),
        "nombra los dos estados"
    );
    assert!(
        texto.contains("relay focus resultados") && texto.contains("relay focus resultado"),
        "nombra ambos comandos"
    );
    assert!(
        texto.contains("--evidencia"),
        "la evidencia es obligatoria y se dice"
    );
    assert!(
        texto.contains("**Aporta a:**"),
        "la cabecera **Aporta a:** se documenta junto a la sección"
    );
}

#[test]
fn la_referencia_dice_que_install_pone_el_hook_y_el_tope() {
    let referencia = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../references/focus-log.md");
    let texto = std::fs::read_to_string(&referencia).expect("focus-log.md legible");
    assert!(
        texto.contains("`relay install") && texto.contains("SessionStart"),
        "el hook lo pone relay install"
    );
    assert!(
        texto.contains("${CLAUDE_PROJECT_DIR}"),
        "el hook corre el ancla sobre el proyecto (forma args sin consola)"
    );
    assert!(
        texto.contains("\"args\"") && texto.contains("compaction"),
        "la referencia nombra la forma args y el disparo tras compactar"
    );
    assert!(
        texto.contains("9.500") && texto.contains("caracteres"),
        "nombra el tope de la salida en caracteres"
    );
}

#[test]
fn la_referencia_pide_anotar_tras_compactar_lo_que_el_dueno_dijo() {
    let texto = leer_repo("references/focus-log.md");
    let seccion = texto
        .split("## When the supervisor writes and re-reads")
        .nth(1)
        .expect("la sección existe")
        .split("## Keep the anchor small")
        .next()
        .expect("la sección cierra");
    assert!(
        seccion.contains("Right after a compaction, before following the summary")
            && seccion.contains("note what the owner said and it is not yet written down"),
        "en esa sección pide anotar tras compactar lo que el dueño dijo y aún no está guardado"
    );
    assert!(
        seccion.contains("compare the owner's instructions the summary carries against the focus")
            && seccion.contains("verbatim words"),
        "y dice cómo: comparar el resumen con el foco y anotar textual lo que falte"
    );
}

/// Repo file by path relative to the workspace root (guides and templates).
fn leer_repo(rel: &str) -> String {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    std::fs::read_to_string(&ruta).unwrap_or_else(|e| panic!("{rel} legible: {e}"))
}

#[test]
fn check_usa_la_fecha_del_nombre_sin_cabecera() {
    let dir = gestion();
    // The newest directive in force is dated 2026-12-21.
    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        PROJECT.replace("2026-12-09", "2026-12-21"),
    )
    .unwrap();
    let decisiones = dir.join("decisiones");
    std::fs::create_dir_all(&decisiones).unwrap();
    let vigente = "estado: vigente\n";
    for (nombre, texto) in [
        ("bravo-2026-11-21.md", vigente),
        ("zulu-2026-12-24.md", vigente),
        ("sindate.md", vigente),
        ("2026-12-24-tango.md", vigente),
        ("2026-11-21-uva.md", vigente),
        ("lima-2026-12-25.md", "estado: vigente\nfecha: pronto\n"),
        ("mike-2026-12-24.md", "estado: vigente\nfecha: 2026-11-01\n"),
        ("viejo-2026-12-24.md", "estado: cumplida\n"),
        ("nube-2026-13-40.md", vigente),
    ] {
        std::fs::write(decisiones.join(nombre), texto).unwrap();
    }
    let (rc, texto, _) = relay(&["focus", "check"], &dir);
    assert_eq!(rc, 0, "check siempre sale 0 aunque marque:\n{texto}");
    for esperada in [
        "zulu-2026-12-24.md (2026-12-24) sin fila que lo cite",
        "2026-12-24-tango.md (2026-12-24) sin fila que lo cite",
        "lima-2026-12-25.md (2026-12-25) sin fila que lo cite",
    ] {
        assert!(texto.contains(esperada), "marca {esperada}:\n{texto}");
    }
    for nombre in [
        "bravo-2026-11-21",
        "sindate",
        "2026-11-21-uva",
        "mike-2026-12-24",
        "viejo-2026-12-24",
        "nube-2026-13-40",
    ] {
        assert!(
            !texto.contains(&format!("FLAG {nombre}")),
            "no marca {nombre}:\n{texto}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn la_guia_no_presenta_lanes_como_areas_de_archivos() {
    let modo = leer_repo("references/file-mode.md");
    assert!(
        modo.contains(
            "tickets pueden tocar el mismo archivo y la cola de merge resuelve el choque"
        ),
        "file-mode dice qué resuelve el choque"
    );
    for (rel, prohibida) in [
        ("references/file-mode.md", "A lane is a set of files"),
        ("references/file-mode.md", "Declare the lanes"),
        ("references/prompts.md", "lanes the agent must not touch"),
        ("references/inbox.md", "files of another lane"),
        ("templates/TICKET.md", "<LANE>"),
        ("templates/PROMPT.md", "<LANE>"),
        ("templates/PROMPT.md", "outside lane"),
        ("templates/REVIEW.md", "outside the lane"),
        ("templates/FOCUS.md", "a lane"),
    ] {
        let texto = leer_repo(rel);
        assert!(
            !texto.contains(prohibida),
            "{rel} ya no presenta lanes como áreas: sigue {prohibida:?}"
        );
    }
}

#[test]
fn la_columna_lane_es_el_buzon_responsable() {
    let modo = leer_repo("references/file-mode.md");
    assert!(
        modo.contains("`Lane` column holds the mailbox responsible for the row"),
        "file-mode documenta la columna Lane como el buzón responsable"
    );
    let plantilla = leer_repo("templates/STATUS.md");
    assert!(
        plantilla.contains("| Ticket | Lane |"),
        "la plantilla conserva el nombre de la columna"
    );
    assert!(
        plantilla.contains("holds the mailbox"),
        "la plantilla documenta Lane como el buzón responsable"
    );
}

#[test]
fn la_referencia_dice_lo_que_focus_check_hace() {
    let texto = leer_repo("references/focus-log.md");
    assert!(
        texto.contains("still exits `0`"),
        "focus check sale con 0 aunque marque"
    );
    assert!(
        texto.contains("never carries the verdict"),
        "el veredicto va en las líneas FLAG, no en el código de salida"
    );
    assert!(
        texto.contains("sin fila que lo cite"),
        "nombra el FLAG de decisiones sin fila"
    );
    for prohibida in ["retorna `1`", "en `--stale-days`", "has gone quiet"] {
        assert!(
            !texto.contains(prohibida),
            "focus-log ya no dice {prohibida:?}"
        );
    }
}

#[test]
fn archivar_no_toma_el_valor_de_epic_como_path() {
    let dir = gestion();
    let ejecutada = format!(
        "{EPIC}| D-11 | decision | epic | ya hecha | 2026-12-10 | — | executed (rep.md) |\n"
    );
    std::fs::write(dir.join("epic-ui").join("EPIC.md"), &ejecutada).unwrap();
    // Without PATH, the value of --epic is not a path.
    let (rc, texto, error) = relay_en(&["focus", "archivar", "--epic", "epic-ui"], &dir);
    assert_eq!(rc, 2, "sin PATH es error de uso:\n{texto}{error}");
    assert!(!texto.contains("## Archived"), "no archiva nada:\n{texto}");
    // With PATH, --epic names the epic instead of adding a positional.
    let (rc, texto, _) = relay_en(
        &["focus", "archivar", "--dry-run", "--epic", "epic-ui", "."],
        &dir,
    );
    assert_eq!(rc, 0);
    assert!(
        texto.contains("EPIC.md: 1 directivas a ## Archived"),
        "archiva la épica nombrada:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_en_epica_usa_el_numero_global_e_imprime_id_y_archivo() {
    let dir = gestion();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--epic",
            "epic-ui",
            "--palabras",
            "regla sintética nueva de prueba",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "agregar en la épica corre:\n{texto}{error}");
    assert!(
        texto.contains("D-11"),
        "imprime el id: el máximo global es D-10 aunque el destino sea la épica:\n{texto}"
    );
    assert!(texto.contains("EPIC.md"), "imprime el archivo:\n{texto}");
    let epica = std::fs::read_to_string(dir.join("epic-ui").join("EPIC.md")).unwrap();
    let fila = epica.lines().find(|l| l.contains("D-11")).unwrap();
    assert!(
        fila.contains("| nuance | epic | regla sintética nueva de prueba |"),
        "tipo por defecto nuance y alcance de la épica: {fila}"
    );
    assert!(
        fila.contains("| — | in force |"),
        "supersedes por defecto y en vigor: {fila}"
    );
    assert_eq!(
        fila.matches('|').count(),
        8,
        "siete celdas como el encabezado: {fila}"
    );
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--proyecto",
            "--palabras",
            "regla sintética del proyecto",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "agregar en el proyecto corre:\n{texto}{error}");
    assert!(
        texto.contains("D-12"),
        "el número sigue siendo global: {texto}"
    );
    let proyecto = std::fs::read_to_string(dir.join("focus").join("PROJECT.md")).unwrap();
    assert!(
        proyecto.contains("| D-12 | nuance | project | regla sintética del proyecto |"),
        "alcance del proyecto: {proyecto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_sin_destino_recuerda_epica_y_dueno_y_no_escribe() {
    let dir = gestion();
    let ruta = dir.join("epic-ui").join("EPIC.md");
    let antes = std::fs::read_to_string(&ruta).unwrap();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--palabras",
            "regla sin destino sintética",
        ],
        &dir,
    );
    assert_eq!(rc, 2, "sin destino es error de uso:\n{texto}{error}");
    assert!(
        error.contains("épica") && error.contains("dueño"),
        "recuerda que lo normal es la épica y que el proyecto lo dice el dueño:\n{error}"
    );
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), antes);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_rechaza_sin_escribir_y_deja_el_archivo_identico() {
    let dir = gestion();
    let ruta = dir.join("epic-ui").join("EPIC.md");
    let antes = std::fs::read_to_string(&ruta).unwrap();
    let gestion_txt = dir.display().to_string();
    for (extra, esperado, motivo) in [
        (vec!["--palabras", "mandar la epica ui"], 1, "duplicada"),
        (vec!["--palabras", ""], 1, "vacías"),
        (
            vec!["--palabras", "texto sintético", "--raro", "x"],
            2,
            "desconocida",
        ),
        (
            vec!["--palabras", "texto sintético", "--tipo", "objective"],
            2,
            "objective",
        ),
    ] {
        let mut args = vec!["focus", "agregar", &gestion_txt, "--epic", "epic-ui"];
        args.extend(extra);
        let (rc, texto, error) = relay_en(&args, &dir);
        assert_eq!(rc, esperado, "{motivo}:\n{texto}{error}");
        assert_eq!(
            std::fs::read_to_string(&ruta).unwrap(),
            antes,
            "el rechazo {motivo} deja el archivo idéntico"
        );
    }
    let (rc, _, _) = relay_en(
        &[
            "focus",
            "agregar",
            &gestion_txt,
            "--epic",
            "epic-nope",
            "--palabras",
            "texto sintético",
        ],
        &dir,
    );
    assert_eq!(rc, 1, "archivo inexistente es rechazo código 1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_reemplaza_y_archiva_en_una_escritura() {
    let dir = gestion();
    let ruta = dir.join("epic-ui").join("EPIC.md");
    std::fs::write(
        &ruta,
        "# Focus of epic ui\n\n**Level:** epic\n**State:** active\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-10 | constraint | epic | regla vieja sintética | 2026-12-09 | — | — | in force |\n",
    )
    .unwrap();
    let antes = std::fs::read_to_string(dir.join("focus").join("PROJECT.md")).unwrap();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--epic",
            "epic-ui",
            "--palabras",
            "regla nueva sintética",
            "--reemplaza",
            "D-10",
            "--cuando",
            "ticket",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "reemplazar corre:\n{texto}{error}");
    assert!(
        texto.contains("D-11") && texto.contains("D-10") && texto.contains("EPIC.md"),
        "imprime el id, el archivo y la archivada:\n{texto}"
    );
    let epica = std::fs::read_to_string(&ruta).unwrap();
    assert_eq!(epica.matches("## Archived").count(), 1, "{epica}");
    let pos_arch = epica.find("## Archived").unwrap();
    let pos_vieja = epica.find("regla vieja sintética").unwrap();
    assert!(
        pos_vieja > pos_arch,
        "la vieja queda bajo ## Archived:\n{epica}"
    );
    assert!(
        epica.contains("superseded by D-11"),
        "la vieja queda superseded por la nueva:\n{epica}"
    );
    assert!(
        epica.contains("| D-11 | nuance | epic | regla nueva sintética |")
            && epica.contains("| D-10 | ticket | in force |"),
        "la nueva nombra lo reemplazado y su When ticket:\n{epica}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("focus").join("PROJECT.md")).unwrap(),
        antes,
        "el otro archivo no se toca"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_crea_la_tabla_en_una_epica_sin_tabla() {
    let dir = gestion();
    let ruta = dir.join("epic-ui").join("EPIC.md");
    std::fs::write(
        &ruta,
        "# E\n\nSin tabla todavía.\n\n## Archived\n\n| D-1 | nuance | epic | archivada sintética | 2025-01-01 | — | superseded by D-2 |\n",
    )
    .unwrap();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--epic",
            "epic-ui",
            "--palabras",
            "regla en tabla creada sintética",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "agregar sin tabla corre:\n{texto}{error}");
    let epica = std::fs::read_to_string(&ruta).unwrap();
    assert!(
        epica.contains("| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |"),
        "la tabla nace con el encabezado de la plantilla:\n{epica}"
    );
    assert!(
        epica.contains("| nuance | epic | regla en tabla creada sintética |"),
        "la fila va en la tabla creada: {epica}"
    );
    assert!(
        epica.find("regla en tabla creada sintética").unwrap() < epica.find("## Archived").unwrap(),
        "la tabla creada va antes de ## Archived:\n{epica}"
    );
    assert_eq!(epica.matches("## Archived").count(), 1, "{epica}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_conserva_los_finales_crlf_y_las_palabras_no_se_tocan() {
    let dir = gestion();
    let ruta = dir.join("epic-ui").join("EPIC.md");
    let texto = EPIC.replace('\n', "\r\n");
    std::fs::write(&ruta, &texto).unwrap();
    let (rc, texto_salida, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--epic",
            "epic-ui",
            "--palabras",
            "uno | dos\ntres sintético",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "agregar con CRLF corre:\n{texto_salida}{error}");
    let epica = std::fs::read_to_string(&ruta).unwrap();
    assert!(
        epica.starts_with(&texto),
        "el archivo original queda byte por byte:\n{epica:?}"
    );
    let fila = epica.split('\n').find(|l| l.contains("D-11")).unwrap();
    assert!(
        fila.contains("uno \\| dos tres sintético") && fila.ends_with('\r'),
        "la fila nueva escapa el pipe, junta el salto y conserva el CRLF: {fila:?}"
    );
    let (rc, ancla, error) = relay_en(
        &["ancla", &dir.display().to_string(), "--epic", "epic-ui"],
        &dir,
    );
    assert_eq!(rc, 0, "el ancla corre:\n{ancla}{error}");
    assert!(
        ancla.contains("uno | dos tres sintético"),
        "relay ancla entrega las palabras completas:\n{ancla}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_en_proyecto_en_la_raiz_no_se_bloquea() {
    // A bare focus dir (PROJECT.md in the gestion root itself): the
    // gestion lock and the atomic write's directory lock would be the
    // same directory, taken twice.
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-focus-raiz-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("PROJECT.md"),
        "# P\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | objetivo sintético | 2026-01-01 | — | in force |\n",
    )
    .unwrap();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--proyecto",
            "--palabras",
            "regla en la raiz sintética",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "agrega sin bloquearse:\n{texto}{error}");
    assert!(texto.contains("D-2"), "sigue el número global: {texto}");
    let proyecto = std::fs::read_to_string(dir.join("PROJECT.md")).unwrap();
    assert!(
        proyecto.contains("| D-2 | nuance | project | regla en la raiz sintética |"),
        "la fila quedó escrita: {proyecto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_dos_procesos_a_la_vez_no_repiten_numero() {
    let dir = gestion();
    let gestion_txt = dir.display().to_string();
    let mut hijos = Vec::new();
    for palabras in ["proceso uno sintético", "proceso dos sintético"] {
        let mut cmd = relay_core::testkit::bin::relay!();
        cmd.arg("focus").arg("agregar").arg(&gestion_txt).args([
            "--epic",
            "epic-ui",
            "--palabras",
            palabras,
        ]);
        for var in ENV_TURNO {
            cmd.env_remove(var);
        }
        hijos.push(cmd.spawn().unwrap());
    }
    for hijo in hijos {
        let salida = hijo.wait_with_output().unwrap();
        assert_eq!(
            salida.status.code(),
            Some(0),
            "cada proceso agrega:\n{}",
            String::from_utf8_lossy(&salida.stderr)
        );
    }
    let epica = std::fs::read_to_string(dir.join("epic-ui").join("EPIC.md")).unwrap();
    for esperado in [
        "proceso uno sintético",
        "proceso dos sintético",
        "D-11",
        "D-12",
    ] {
        assert!(epica.contains(esperado), "falta {esperado}:\n{epica}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_proyecto_y_epica_en_la_raiz_a_la_vez_no_repiten_numero() {
    // Bare layout (PROJECT.md in the gestion root): --proyecto and --epic
    // take the same lock, so concurrent processes hand out distinct
    // global numbers instead of both reading the same maximum.
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "relay-focus-raiz-agregar-{n}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("epic-ui")).unwrap();
    std::fs::write(
        dir.join("PROJECT.md"),
        "# P\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-3 | objective | project | objetivo raiz sintético | 2026-01-01 | — | in force |\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("epic-ui").join("EPIC.md"),
        "# E\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-10 | objective | epic | objetivo epica sintético | 2026-01-01 | — | in force |\n",
    )
    .unwrap();
    let gestion_txt = dir.display().to_string();
    let mut destinos: Vec<Vec<&str>> = vec![vec!["--proyecto"], vec!["--epic", "epic-ui"]];
    let palabras = [
        "proyecto en la raiz sintético",
        "epica en la raiz sintético",
    ];
    let mut hijos = Vec::new();
    for (destino, palabras) in destinos.drain(..).zip(palabras) {
        let mut cmd = relay_core::testkit::bin::relay!();
        cmd.arg("focus").arg("agregar").arg(&gestion_txt);
        cmd.args(destino).args(["--palabras", palabras]);
        for var in ENV_TURNO {
            cmd.env_remove(var);
        }
        hijos.push(cmd.spawn().unwrap());
    }
    for hijo in hijos {
        let salida = hijo.wait_with_output().unwrap();
        assert_eq!(
            salida.status.code(),
            Some(0),
            "cada proceso agrega:\n{}",
            String::from_utf8_lossy(&salida.stderr)
        );
    }
    let proyecto = std::fs::read_to_string(dir.join("PROJECT.md")).unwrap();
    let epica = std::fs::read_to_string(dir.join("epic-ui").join("EPIC.md")).unwrap();
    assert!(
        (proyecto.contains("| D-11 |") && epica.contains("| D-12 |"))
            || (proyecto.contains("| D-12 |") && epica.contains("| D-11 |")),
        "los dos destinos reciben números distintos:\n{proyecto}{epica}"
    );
    let ambos = format!("{proyecto}{epica}");
    for esperado in [
        "proyecto en la raiz sintético",
        "epica en la raiz sintético",
    ] {
        assert!(ambos.contains(esperado), "falta {esperado}:\n{ambos}");
    }
    assert_eq!(ambos.matches("| D-11 |").count(), 1, "{ambos}");
    assert_eq!(ambos.matches("| D-12 |").count(), 1, "{ambos}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_incluye_el_maximo_del_destino_fuera_de_epic_guion() {
    // The destination's own numbers count toward the global maximum even
    // when its directory is not an `epic-*` the scan would visit.
    let dir = gestion();
    std::fs::create_dir_all(dir.join("cosa")).unwrap();
    let ruta = dir.join("cosa").join("EPIC.md");
    std::fs::write(
        &ruta,
        EPIC.replace("D-10", "D-42")
            .replace("mandar la epica ui", "regla del destino sintético"),
    )
    .unwrap();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &dir.display().to_string(),
            "--epic",
            "cosa",
            "--palabras",
            "regla nueva tras D-42 sintética",
        ],
        &dir,
    );
    assert_eq!(rc, 0, "agregar en el destino corre:\n{texto}{error}");
    assert!(
        texto.contains("D-43"),
        "el máximo incluye el propio destino (D-42), no solo el resto (D-10): {texto}"
    );
    let destino = std::fs::read_to_string(&ruta).unwrap();
    assert!(
        destino.contains("| D-43 | nuance | epic | regla nueva tras D-42 sintética |"),
        "la fila sigue al máximo del destino: {destino}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_opcion_final_sin_valor_dice_que_le_falta_el_valor() {
    let dir = gestion();
    let gestion_txt = dir.display().to_string();
    let ruta = dir.join("epic-ui").join("EPIC.md");
    let antes = std::fs::read_to_string(&ruta).unwrap();
    for (extra, flag) in [
        (vec!["--epic", "epic-ui", "--palabras"], "--palabras"),
        (
            vec!["--proyecto", "--palabras", "texto sintético", "--tipo"],
            "--tipo",
        ),
        (
            vec!["--proyecto", "--palabras", "texto sintético", "--alcance"],
            "--alcance",
        ),
        (
            vec!["--proyecto", "--palabras", "texto sintético", "--reemplaza"],
            "--reemplaza",
        ),
        (
            vec!["--proyecto", "--palabras", "texto sintético", "--cuando"],
            "--cuando",
        ),
        (
            vec!["--proyecto", "--palabras", "texto sintético", "--epic"],
            "--epic",
        ),
    ] {
        let mut args = vec!["focus", "agregar", &gestion_txt];
        args.extend(extra);
        let (rc, texto, error) = relay_en(&args, &dir);
        assert_eq!(rc, 2, "opción final sin valor es uso:\n{texto}{error}");
        assert!(
            error.contains(&format!("falta el valor de {flag}")),
            "dice que le falta el valor a {flag}:\n{error}"
        );
        assert!(
            !error.contains("desconocida"),
            "no la llama desconocida:\n{error}"
        );
    }
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), antes);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agregar_reemplaza_busca_el_id_ausente_exacto_no_por_subcadena() {
    // `--reemplaza "D-10, D-1"`: D-10 is the missing one (nowhere), D-1
    // only exists in the project file. Naming D-1 as the one found in
    // another file would match `D-1` inside `D-10` by substring.
    let dir = gestion();
    let ruta = dir.join("epic-ui").join("EPIC.md");
    let texto_epica = "# E\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-5 | nuance | epic | regla presente sintética del destino | 2026-01-01 | — | in force |\n";
    std::fs::write(&ruta, texto_epica).unwrap();
    let gestion_txt = dir.display().to_string();
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &gestion_txt,
            "--epic",
            "epic-ui",
            "--palabras",
            "regla nueva sintética exacta",
            "--reemplaza",
            "D-10, D-1",
        ],
        &dir,
    );
    assert_eq!(
        rc, 1,
        "reemplazar un id ausente se rechaza:\n{texto}{error}"
    );
    assert!(
        error.contains("D-10: no está en este archivo"),
        "el ausente nombrado es D-10 entero:\n{error}"
    );
    assert!(
        !error.contains("solo acepta reglas de este archivo"),
        "no atribuye el ausente a otro archivo por subcadena:\n{error}"
    );
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), texto_epica);
    // The exact lookup still names the other file for the id that is
    // really there.
    let (rc, texto, error) = relay_en(
        &[
            "focus",
            "agregar",
            &gestion_txt,
            "--epic",
            "epic-ui",
            "--palabras",
            "regla nueva sintética exacta",
            "--reemplaza",
            "D-1",
        ],
        &dir,
    );
    assert_eq!(
        rc, 1,
        "reemplazar desde otro archivo se rechaza:\n{texto}{error}"
    );
    assert!(
        error.contains("D-1 está en")
            && error.contains("PROJECT.md")
            && error.contains("solo acepta reglas de este archivo"),
        "el id exacto presente en otro archivo se nombra:\n{error}"
    );
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), texto_epica);
    let _ = std::fs::remove_dir_all(&dir);
}
