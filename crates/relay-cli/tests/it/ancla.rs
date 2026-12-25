//! RUST-ANCLA criterion 4: `relay ancla` composes the project and the epic; a
//! legacy `focus/lines/` is ignored with one warning. The pending block stays.

#![allow(clippy::unwrap_used, clippy::expect_used)]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

/// Temp project acting as its own gestion: valid project and epic focus
/// files, plus a legacy line file that must be ignored.
fn proyecto() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("relay-ancla-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(dir.join("focus").join("lines")).unwrap();
    std::fs::create_dir_all(dir.join("epic-ui")).unwrap();
    std::fs::write(
        dir.join(".agent-relay").join("local.toml"),
        format!("gestion = '{}'\n", dir.display()),
    )
    .unwrap();
    std::fs::write(
        dir.join(".agent-relay").join("proyecto.toml"),
        "[roles.pm]\nbuzon = \"PM-ui\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> probar el ancla\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | objective | project | probar el ancla | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("epic-ui").join("EPIC.md"),
        "# Focus of epic ui\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> mandar la epica ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-10 | objective | epic | mandar la epica ui | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("focus").join("lines").join("ui.md"),
        "# Focus of line ui\n\n**Level:** line\n**State:** active\n**PM:** PM-ui\n\n## Objective\n\n> mandar la linea ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-2 | objective | line | mandar la linea ui | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    dir
}

/// `relay ancla <proyecto> [args]` with a controlled turn identity.
fn corre(dir: &Path, buzon: Option<&str>, extra: &[&str]) -> (i32, String) {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.arg("ancla").arg(dir).args(extra);
    for var in [
        "AGENT_RELAY_BUZON",
        "PM_LINE",
        "AGENT_RELAY_GESTION",
        "GESTION",
        "AGENT_RELAY_TEST_REPO",
        "AGENT_RELAY_TEST_GESTION_DIR",
    ] {
        cmd.env_remove(var);
    }
    if let Some(b) = buzon {
        cmd.env("AGENT_RELAY_BUZON", b);
    }
    let salida = cmd.output().unwrap();
    let rc = salida.status.code().unwrap_or(1);
    (rc, String::from_utf8_lossy(&salida.stdout).into_owned())
}

fn cuenta(texto: &str, patrón: &str) -> usize {
    texto.matches(patrón).count()
}

#[test]
fn ancla_compone_proyecto_y_epica() {
    let dir = proyecto();
    let (rc, texto) = corre(&dir, None, &["--epic", "epic-ui"]);
    assert_eq!(rc, 0, "con épica sale 0");
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("focus").join("PROJECT.md").display()
        )),
        "trae el ancla del proyecto"
    );
    assert!(
        texto.contains("probar el ancla"),
        "trae las palabras del PO"
    );
    assert!(
        texto.contains(&format!(
            "<!-- {} -->",
            dir.join("epic-ui").join("EPIC.md").display()
        )),
        "trae el ancla de la épica"
    );
    assert!(
        texto.contains("mandar la epica ui"),
        "trae las palabras de la épica"
    );
    assert!(
        !texto.contains("lines/ui.md") && !texto.contains("mandar la linea ui"),
        "ignora el nivel de línea"
    );
    assert_eq!(
        cuenta(&texto, "[focus]"),
        1,
        "un solo aviso por focus/lines/:\n{texto}"
    );
    assert!(
        texto.contains("focus/lines") && texto.contains("is ignored"),
        "el aviso nombra focus/lines/:\n{texto}"
    );
    assert!(
        texto.contains("[pendientes]"),
        "trae el bloque de pendientes"
    );
    assert!(texto.contains("PO:"), "el bloque es del PO");
    assert!(
        !texto.contains("[ancla]"),
        "el foco válido no deja banderas"
    );
}

#[test]
fn ancla_sin_epica_no_inventa_un_nivel() {
    let dir = proyecto();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0);
    assert!(texto.contains("probar el ancla"), "trae el proyecto");
    assert!(
        !texto.contains(&format!(
            "<!-- {} -->",
            dir.join("epic-ui").join("EPIC.md").display()
        )) && !texto.contains("mandar la epica ui"),
        "sin épica no la inventa"
    );
    assert_eq!(cuenta(&texto, "[focus]"), 1, "un solo aviso:\n{texto}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// One long accented directive text per id, so a whole line is recognizable.
fn texto_largo(n: usize) -> String {
    format!(
        "instrucción número {n} con tildes áéíóú ñ y más palabras para ocupar espacio {n}: repetir la frase completa sin cortarla nunca en la salida del ancla áéíóú"
    )
}

#[test]
fn ancla_larga_cabe_en_9500_sin_cortar_ninguna_instruccion() {
    let dir = proyecto();
    let objetivo = "objetivo entero con tildes áéíóú y ñ";
    let mut filas = String::new();
    for n in 1..=60usize {
        filas.push_str(&format!(
            "| D-{n} | constraint | project | {} | 2026-12-01 | — | in force |\n",
            texto_largo(n)
        ));
    }
    filas.push_str("| D-99 | nuance | project | texto superado que no debe salir | 2026-12-01 | — | superseded by D-60 |\n");
    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        format!(
            "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> {objetivo}\n\n## Directives in force\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n{filas}"
        ),
    )
    .unwrap();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "la salida llega entera:\n{texto}");
    assert!(
        texto.chars().count() <= 9_500,
        "nunca pasa de 9.500 caracteres, mide {}:\n{texto}",
        texto.chars().count()
    );
    assert!(texto.contains(objetivo), "el objetivo va entero");
    let (_, resto) = texto
        .split_once("Sin caber en la salida:")
        .expect("las que no caben se nombran al final");
    // El pie es una sección: tras él vienen pendientes/épicas/formato.
    let pie = resto.split("\n\n").next().expect("sección del pie");
    assert!(
        pie.contains(&dir.join("focus").join("PROJECT.md").display().to_string()),
        "el pie nombra la ruta: {pie}"
    );
    let nombrados: Vec<&str> = pie
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|t| t.starts_with("D-"))
        .collect();
    for n in 1..=60usize {
        let id = format!("D-{n}");
        let linea = format!("- {id} (project): {}", texto_largo(n));
        let visible = texto.contains(&linea);
        let nombrada = nombrados.contains(&id.as_str());
        assert!(
            visible != nombrada,
            "{id}: visible={visible} nombrada={nombrada}, exactamente una de las dos"
        );
    }
    assert!(!nombrados.contains(&"D-99"), "la superada no va al pie");
    assert!(
        !texto.contains("texto superado que no debe salir"),
        "una fila superseded no sale"
    );
    let p60 = texto.find("- D-60 ").expect("la más nueva sale");
    let p59 = texto.find("- D-59 ").expect("la segunda sale");
    assert!(p60 < p59, "de la más nueva a la más antigua");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ancla_corta_trae_todas_las_instrucciones_sin_lista_final() {
    let dir = proyecto();
    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo corto\n\n## Directives in force\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | project | primera instrucción corta | 2026-12-01 | — | in force |\n| D-2 | constraint | T-07 | segunda instrucción corta | 2026-12-03 | — | in force |\n| D-3 | decision | project | tercera instrucción corta | 2026-12-02 | — | in force |\n| D-3b | nuance | project | instrucción con sufijo en el id | 2026-12-04 | — | in force |\n| D-9 | nuance | project | instrucción superada | 2026-12-02 | — | superseded by D-3 |\n",
    )
    .unwrap();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "{texto}");
    assert!(texto.contains("> objetivo corto"), "el objetivo va entero");
    for linea in [
        "- D-1 (project): primera instrucción corta",
        "- D-2 (T-07): segunda instrucción corta",
        "- D-3 (project): tercera instrucción corta",
        "- D-3b (project): instrucción con sufijo en el id",
    ] {
        assert!(texto.contains(linea), "sale entera: {linea}\n{texto}");
    }
    let p2 = texto.find("- D-2 ").unwrap();
    let p3 = texto.find("- D-3 ").unwrap();
    let p1 = texto.find("- D-1 ").unwrap();
    let p3b = texto.find("- D-3b ").unwrap();
    assert!(
        p2 < p1 && p1 < p3 && p3 < p3b,
        "por kind (constraint, decision, nuance) y dentro de cada kind la más nueva primero:\n{texto}"
    );
    assert!(
        !texto.contains("Sin caber"),
        "sin lista final cuando cabe todo"
    );
    assert!(
        !texto.contains("instrucción superada"),
        "la superada no sale"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn diferencia_sobre_el_ancla_real_trae_solo_la_directiva_nueva_y_pendientes() {
    use relay_engine_servicio::despertar_ancla::{diferencia, filas_ancla};

    fn foco(filas: &str) -> String {
        format!(
            "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo real\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n{filas}"
        )
    }

    let dir = proyecto();
    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        foco(
            "| D-1 | constraint | project | instrucción previa uno | 2026-12-01 | — | in force |\n| D-2 | constraint | project | instrucción previa dos | 2026-12-02 | — | in force |\n",
        ),
    )
    .unwrap();
    let (rc, texto1) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "{texto1}");
    let previas = filas_ancla(texto1.trim_end());
    assert!(
        previas.contains_key("D-1") && previas.contains_key("D-2"),
        "las previas son las del texto real: {previas:?}\n{texto1}"
    );

    std::fs::write(
        dir.join("focus").join("PROJECT.md"),
        foco(
            "| D-1 | constraint | project | instrucción previa uno | 2026-12-01 | — | in force |\n| D-2 | constraint | project | instrucción previa dos | 2026-12-02 | — | in force |\n| D-3 | constraint | project | instrucción completamente nueva | 2026-12-03 | — | in force |\n",
        ),
    )
    .unwrap();
    let (rc, texto2) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "{texto2}");

    let entrega = diferencia(texto2.trim_end(), Some(&previas));
    assert!(
        entrega.contains("- D-3 (project): instrucción completamente nueva"),
        "solo la nueva:\n{entrega}"
    );
    assert!(
        !entrega.contains("- D-1 ") && !entrega.contains("- D-2 "),
        "las demás no vuelven a salir:\n{entrega}"
    );
    assert!(
        entrega.contains("[pendientes]"),
        "los pendientes acompañan a la diferencia:\n{entrega}"
    );
    assert!(
        entrega.starts_with("Cambio de ancla"),
        "es la diferencia, no el ancla entera:\n{entrega}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn el_buzon_del_turno_sigue_armando_el_bloque_de_pendientes() {
    let dir = proyecto();
    let (rc, texto) = corre(&dir, Some("PM-ui"), &[]);
    assert_eq!(rc, 0, "con buzón sale 0");
    assert!(texto.contains("PM-ui:"), "el bloque es del buzón");
    assert!(
        texto.contains("filas: ninguna sin cerrar"),
        "el bloque lista sus filas"
    );
    assert!(
        !texto.contains("lines/ui.md"),
        "el buzón ya no trae la línea"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ancla_nombra_epicas_con_instrucciones_y_no_repite_la_incluida() {
    let dir = proyecto();
    std::fs::create_dir_all(dir.join("epic-vacia")).unwrap();
    std::fs::write(
        dir.join("epic-vacia").join("EPIC.md"),
        "# Focus of epic vacia\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> nada vigente aquí\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | project | texto superado | 2026-12-01 | — | superseded by D-9 |\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("epic-dos")).unwrap();
    std::fs::write(
        dir.join("epic-dos").join("EPIC.md"),
        "# Focus of epic dos\n\n**Level:** epic\n**State:** active\n\n## Objective\n\n> mandar la epica dos\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | epic | regla de la epica dos | 2026-12-09 | — | in force |\n",
    )
    .unwrap();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "{texto}");
    assert!(
        texto.contains("epic-ui (1)"),
        "nombra la épica con su cantidad:\n{texto}"
    );
    assert!(
        texto.contains("epic-dos (1)"),
        "y la segunda, solo con su cantidad:\n{texto}"
    );
    assert!(
        texto.contains("(relay ancla <proyecto> --epic <épica>):"),
        "y cómo leerlas:\n{texto}"
    );
    assert_eq!(
        cuenta(&texto, "relay ancla <proyecto> --epic"),
        1,
        "el comando aparece una sola vez, no por épica:\n{texto}"
    );
    assert!(
        !texto.contains("epic-vacia"),
        "sin filas in force no se nombra:\n{texto}"
    );
    assert!(
        !texto.contains("- D-1 (project): probar el ancla"),
        "la fila objective igual al objetivo del proyecto no se repite:\n{texto}"
    );
    let (rc, texto) = corre(&dir, None, &["--epic", "epic-ui"]);
    assert_eq!(rc, 0, "{texto}");
    assert!(
        !texto.contains("epic-ui (") && texto.contains("epic-dos (1)"),
        "con --epic esa épica no se repite en la línea y la otra sigue:\n{texto}"
    );
    assert!(
        !texto.contains("- D-10 (epic): mandar la epica ui"),
        "la fila objective igual al objetivo de la épica no se repite:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ancla_real_nombra_la_ultima_anotada_y_no_la_lee_como_instruccion() {
    use relay_engine_servicio::despertar_ancla::filas_ancla;

    let dir = proyecto();
    let ruta = dir.join("focus").join("PROJECT.md");
    std::fs::write(
        &ruta,
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo real\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-1 | constraint | project | primera instrucción anotada | 2026-12-01 | — | in force |\n| D-7 | constraint | project | instrucción misma fecha arriba | 2026-12-05 | — | in force |\n| D-8 | constraint | project | instrucción misma fecha abajo | 2026-12-05 | — | in force |\n| D-9 | constraint | project | instrucción archivada más nueva | 2026-12-20 | — | superseded by D-8 |\n",
    )
    .unwrap();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "la salida llega entera:\n{texto}");
    let esperada = format!(
        "Última instrucción anotada en {}: D-8 (2026-12-05).",
        ruta.display()
    );
    assert!(
        texto.contains(&esperada),
        "nombra la in force más nueva y, a igual fecha, la de más abajo: {esperada}\n{texto}"
    );
    let linea = texto
        .lines()
        .find(|l| l.contains("Última instrucción anotada"))
        .expect("la línea fija sale en la salida real");
    assert!(
        linea.contains("se comparan con el foco las instrucciones del dueño que trae el resumen"),
        "pide comparar el resumen con el foco: {linea}"
    );
    assert!(
        linea.contains("palabras textuales") && linea.contains("EPIC.md de su épica"),
        "las que falten se anotan textuales en esa ruta o en su EPIC.md: {linea}"
    );
    assert!(
        linea.chars().count() - ruta.display().to_string().chars().count() <= 300,
        "sin contar la ruta no pasa de 300: {}",
        linea.chars().count() - ruta.display().to_string().chars().count()
    );
    assert!(
        texto
            .find("Última instrucción anotada")
            .expect("línea fija")
            < texto.find("- D-8 ").expect("instrucción"),
        "va antes de las instrucciones:\n{texto}"
    );
    assert!(
        filas_ancla(linea).is_empty(),
        "filas_ancla no lee la línea como instrucción: {:?}",
        filas_ancla(linea)
    );
    let (rc2, texto2) = corre(&dir, None, &[]);
    assert_eq!(rc2, 0, "{texto2}");
    assert_eq!(
        texto2, texto,
        "dos ejecuciones sin cambios dan el mismo texto"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ancla_sin_filas_vigentes_dice_que_no_hay_ninguna_y_sin_project_no_hay_linea() {
    let dir = proyecto();
    let ruta = dir.join("focus").join("PROJECT.md");
    std::fs::write(
        &ruta,
        "# Focus of project DEMO\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> objetivo real\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n|---|---|---|---|---|---|---|\n| D-9 | constraint | project | instrucción archivada | 2026-12-20 | — | superseded by D-8 |\n",
    )
    .unwrap();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "{texto}");
    assert!(
        texto.contains(&format!(
            "Todavía no hay ninguna instrucción anotada en {}.",
            ruta.display()
        )),
        "sin filas vigentes la línea lo dice:\n{texto}"
    );
    assert!(
        texto.contains("palabras textuales"),
        "y aun así pide anotar las que falten:\n{texto}"
    );

    std::fs::remove_file(&ruta).unwrap();
    let (rc, texto) = corre(&dir, None, &[]);
    assert_eq!(rc, 0, "{texto}");
    assert!(
        !texto.contains("Última instrucción anotada")
            && !texto.contains("Todavía no hay ninguna instrucción anotada")
            && !texto.contains("se comparan con el foco las instrucciones del dueño"),
        "sin PROJECT.md la línea no sale:\n{texto}"
    );
    assert!(
        texto.contains("the project objective is not written down"),
        "ya hay un aviso para ese caso:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn epica_pausada_entrega_enteras_sus_reglas_ticket() {
    // `focus reglas` and `alta` skip epics that are not active, so naming
    // their ids there would point to a text nobody prints.
    let dir = proyecto();
    std::fs::write(
        dir.join("epic-ui").join("EPIC.md"),
        "# Focus of epic ui\n\n**Level:** epic\n**State:** paused\n\n## Objective\n\n> mandar la epica ui\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | When | Status |\n|---|---|---|---|---|---|---|---|\n| D-10 | constraint | epic | regla de epica pausada ZZZ | 2026-12-09 | — | ticket | in force |\n",
    )
    .unwrap();
    let (rc, texto) = corre(&dir, None, &["--epic", "epic-ui"]);
    assert_eq!(rc, 0);
    assert!(
        texto.contains("- D-10 (epic): regla de epica pausada ZZZ"),
        "la regla sale entera:\n{texto}"
    );
    assert!(
        !texto.contains("Reglas solo para crear tickets"),
        "no manda a buscarla donde no está:\n{texto}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
