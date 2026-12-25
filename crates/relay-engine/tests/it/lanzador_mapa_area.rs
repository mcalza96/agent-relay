//! MAPA-AREA-EN-ENCARGO: el prompt del encargo trae el mapa del área
//! que cita el ticket (un `orient` por objetivo entre backticks, `twins`
//! solo si crea código nuevo, tope de 40 líneas, fail-open con motivo).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine_base::lanzador::{
    mapa::{self, AREA_TOPE_LINEAS},
    prompt::{armar, Contexto},
};
use std::time::Duration;

fn contexto<'a>(gestion: &'a str, directorio: &'a str, area: Option<&'a str>) -> Contexto<'a> {
    Contexto {
        id: "P1",
        ticket: "T",
        pm: "PM-a",
        root: "/g/inbox",
        project: "/repo",
        gestion,
        directorio,
        rama: "dev/P1",
        base: "abc",
        helper: "dw.py",
        area,
        puntos: None,
        resultados: None,
        maqueta: None,
        solo_lectura: None,
        report_path: None,
        report_is_filled: false,
        mapas: None,
        dudas: 0,
        devoluciones: &[],
    }
}

fn area_de(ticket: &str, programa: &str) -> (Option<String>, mapa::MedicionArea) {
    mapa::generar_area_con(
        ticket,
        "",
        programa,
        Duration::from_secs(5),
        AREA_TOPE_LINEAS,
    )
}

/// Como [`area_de`] pero con un worktree real que listar.
fn area_en(dir: &str, ticket: &str, programa: &str) -> (Option<String>, mapa::MedicionArea) {
    mapa::generar_area_con(
        ticket,
        dir,
        programa,
        Duration::from_secs(5),
        AREA_TOPE_LINEAS,
    )
}

fn crear_archivo(raiz: &std::path::Path, rel: &str) {
    let ruta = raiz.join(rel);
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(ruta, "contenido\n").unwrap();
}

/// La línea `mapa-area` que `registrar_area` dejó en el tick log.
fn linea_mapa_area(raiz: &std::path::Path) -> String {
    let mut pila = vec![raiz.to_path_buf()];
    while let Some(actual) = pila.pop() {
        for entrada in std::fs::read_dir(&actual).unwrap().flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                pila.push(ruta);
            } else if let Ok(texto) = std::fs::read_to_string(&ruta) {
                if let Some(linea) = texto.lines().find(|l| l.contains("mapa-area")) {
                    return linea.to_string();
                }
            }
        }
    }
    String::new()
}

/// Un ticket que cita una ruta y un símbolo genera la sección con ambos.
#[test]
fn ruta_y_simbolo_citados_generan_la_seccion_con_ambos() {
    let ticket = "# T\n\nToca `crates/m/a.rs` y el símbolo `registrar`.\n";
    let (seccion, medicion) = area_de(ticket, "echo");
    let cuerpo = seccion.expect("echo responde, el mapa existe");
    assert!(cuerpo.contains("crates/m/a.rs"), "{cuerpo}");
    assert!(cuerpo.contains("registrar"), "{cuerpo}");
    assert!(
        cuerpo.contains("El mapa es guía, no alcance"),
        "la guía de una línea: {cuerpo}"
    );
    assert_eq!(medicion.motivo, None);
    assert_eq!(medicion.objetivos, 2);
    let p = armar(ticket, &contexto("", "", Some(&cuerpo)));
    let (i_ticket, i_area, i_entrega) = (
        p.find("Toca").expect("ticket kept"),
        p.find("## Mapa del área").expect("area section added"),
        p.find("Entrega aislada obligatoria")
            .expect("delivery suffix kept"),
    );
    assert!(i_ticket < i_area && i_area < i_entrega, "{p}");
}

/// Un ticket sin objetivos no genera la sección.
#[test]
fn ticket_sin_objetivos_no_genera_seccion() {
    let ticket = "# T\n\nCorrige el flujo sin tocar nada citado.\n";
    let (seccion, medicion) = area_de(ticket, "echo");
    assert_eq!(seccion, None);
    assert_eq!(medicion.motivo, Some("sin-objetivos"));
    let p = armar(ticket, &contexto("", "", seccion.as_deref()));
    assert!(!p.contains("Mapa del área"), "{p}");
}

/// Con mcview ausente el encargo sale sin mapa y con la razón.
#[test]
fn mcview_ausente_sale_sin_mapa_y_con_la_razon() {
    let ticket = "# T\n\nToca `crates/m/a.rs`.\n";
    let (seccion, medicion) = area_de(ticket, "mcview-que-no-existe");
    let cuerpo = seccion.expect("fallar abierto: sale una línea con el motivo");
    assert!(cuerpo.contains("motivo=sin-programa"), "{cuerpo}");
    assert!(!cuerpo.contains("###"), "sin mapa, solo la razón: {cuerpo}");
    assert_eq!(medicion.motivo, Some("sin-programa"));
    let p = armar(ticket, &contexto("", "", Some(&cuerpo)));
    assert!(p.contains("## Mapa del área"), "{p}");
    assert!(p.contains("motivo=sin-programa"), "{p}");
}

/// El tope de líneas se respeta aunque el `orient` devuelva cien.
// The orient double is a `#!/bin/sh` script; Windows has no `sh`
// (WIN-CI-BLOQUEANTE).
#[cfg(unix)]
#[test]
fn tope_de_lineas_se_respeta() {
    let d = tempfile::tempdir().unwrap();
    let guion = d.path().join("orient-largo.sh");
    std::fs::write(&guion, "#!/bin/sh\nseq 1 100\n").unwrap();
    relay_core::fs::make_executable(&guion).unwrap();
    let ticket = "# T\n\nToca `crates/m/a.rs`.\n";
    let (seccion, _) = mapa::generar_area_con(
        ticket,
        "",
        guion.to_str().unwrap(),
        Duration::from_secs(5),
        AREA_TOPE_LINEAS,
    );
    let cuerpo = seccion.expect("el stub responde, el mapa existe");
    let lineas = cuerpo.lines().count();
    assert!(
        lineas <= AREA_TOPE_LINEAS,
        "tope de {AREA_TOPE_LINEAS}, hay {lineas}: {cuerpo}"
    );
    assert!(cuerpo.contains("truncado"), "{cuerpo}");
}

/// `twins` solo cuando el ticket crea código nuevo.
#[test]
fn twins_solo_si_el_ticket_crea_codigo() {
    let crea = "# T\n\nCrea un módulo nuevo en `src/a.rs`.\n";
    let (seccion, _) = area_de(crea, "echo");
    let cuerpo = seccion.expect("echo responde");
    assert!(cuerpo.contains("src/a.rs"), "{cuerpo}");
    assert!(
        !cuerpo.contains("--no-twins"),
        "crea código: con twins: {cuerpo}"
    );
    let arregla = "# T\n\nCorrige el error en `src/a.rs`.\n";
    let (seccion, _) = area_de(arregla, "echo");
    let cuerpo = seccion.expect("echo responde");
    assert!(
        cuerpo.contains("--no-twins"),
        "no crea código: sin twins: {cuerpo}"
    );
}

/// Las frases citadas con espacios no son objetivos; no hay duplicados.
#[test]
fn frases_citadas_no_son_objetivos() {
    assert_eq!(
        mapa::objetivos_del_ticket(
            "Lee `esta guía` y toca `src/a.rs`, `src/a.rs` y `mod::simbolo`."
        ),
        vec!["src/a.rs".to_string(), "mod::simbolo".to_string()]
    );
    assert!(mapa::objetivos_del_ticket("Sin citas.").is_empty());
}

/// MAPA-LEE-EL-TICKET (2): lo que no puede ser ruta ni símbolo queda
/// fuera (números, opciones, `/`, puntuación, fechas), la `:línea` se
/// quita y manda el orden rutas → `a::b` → con `_`/mayúscula interior
/// → palabras simples, sin tope de cantidad en la elección.
#[test]
fn objetivos_descarta_basura_y_ordena_por_clase() {
    let ticket = "Mira `registrar`, `40`, `-p`, `/`, `...`, `2026-12-25`, \
        `mod::simbolo`, `generar_area`, `crates/m/a.rs:123`, `reap.rs::muertos`, \
        `MedicionArea` y `otra_cosa`.";
    assert_eq!(
        mapa::objetivos_del_ticket(ticket),
        vec![
            "crates/m/a.rs".to_string(),
            "mod::simbolo".to_string(),
            "reap.rs::muertos".to_string(),
            "generar_area".to_string(),
            "MedicionArea".to_string(),
            "otra_cosa".to_string(),
            "registrar".to_string(),
        ]
    );
}

/// MAPA-LEE-EL-TICKET (2): una cita que no resuelve no gasta cupo;
/// diez rutas inexistentes antes de una válida no la tapan.
#[test]
fn diez_basura_antes_de_una_ruta_valida_no_gastan_cupo() {
    let d = tempfile::tempdir().unwrap();
    crear_archivo(d.path(), "crates/m/a.rs");
    let mut ticket = String::from("Toca");
    for i in 0..10 {
        ticket.push_str(&format!(" `fantasma{i}.rs`,"));
    }
    ticket.push_str(" y `crates/m/a.rs`.");
    let (seccion, medicion) = area_en(d.path().to_str().unwrap(), &ticket, "echo");
    let cuerpo = seccion.expect("la ruta válida resuelve");
    assert!(cuerpo.contains("crates/m/a.rs"), "{cuerpo}");
    assert!(!cuerpo.contains("fantasma"), "{cuerpo}");
    assert_eq!(medicion.objetivos, 1);
}

/// MAPA-LEE-EL-TICKET (2): una ruta por su final se completa cuando
/// es única en el worktree y se descarta cuando es ambigua;
/// `archivo.rs::simbolo` completa igual.
#[test]
fn ruta_por_el_final_unico_se_completa_y_la_ambigua_se_descarta() {
    let d = tempfile::tempdir().unwrap();
    crear_archivo(d.path(), "src/reap.rs");
    crear_archivo(d.path(), "src/unico.rs");
    let dir = d.path().to_str().unwrap();
    let (seccion, medicion) = area_en(dir, "Toca `reap.rs::muertos` y `unico.rs`.", "echo");
    let cuerpo = seccion.expect("ambas rutas completan");
    assert!(cuerpo.contains("src/reap.rs::muertos"), "{cuerpo}");
    assert!(cuerpo.contains("src/unico.rs"), "{cuerpo}");
    assert_eq!(medicion.objetivos, 2);

    // Dos formas de la misma ruta completan a una sola cita.
    let (seccion, medicion) = area_en(
        dir,
        "Toca `reap.rs::muertos` y `src/reap.rs::muertos`.",
        "echo",
    );
    let cuerpo = seccion.expect("la ruta única resuelve");
    assert_eq!(
        cuerpo.matches("### `src/reap.rs::muertos`").count(),
        1,
        "{cuerpo}"
    );
    assert_eq!(medicion.objetivos, 1);

    crear_archivo(d.path(), "crates/reap.rs");
    let (seccion, medicion) = area_en(dir, "Toca `reap.rs::muertos`.", "echo");
    let cuerpo = seccion.expect("sale la razón, sin mapa");
    assert!(
        !cuerpo.contains("###"),
        "la ambigua no se consulta: {cuerpo}"
    );
    assert_eq!(medicion.objetivos, 0);
}

/// MAPA-LEE-EL-TICKET (3): tres citas con salida `--json` larga se
/// ven las tres dentro del tope, resumidas (dónde, quién lo usa y de
/// qué depende), no truncadas a la primera.
#[cfg(unix)]
#[test]
fn tres_salidas_largas_se_ven_las_tres_resumidas() {
    let d = tempfile::tempdir().unwrap();
    for rel in ["crates/a.rs", "crates/b.rs", "crates/c.rs"] {
        crear_archivo(d.path(), rel);
    }
    let entrantes: String = (0..30)
        .map(|i| format!(r#"{{"file":"crates/u{i}.rs","refs":1.0}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let salientes: String = (0..30)
        .map(|i| format!(r#"{{"file":"crates/d{i}.rs","refs":1.0}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let json = format!(
        r#"{{"target":"x","kind":"path","files":["crates/x.rs"],"incoming":[{entrantes}],"outgoing":[{salientes}],"incoming_total":30,"outgoing_total":30}}"#
    );
    let guion = d.path().join("orient-largo-json.sh");
    std::fs::write(&guion, format!("#!/bin/sh\ncat <<'JSON'\n{json}\nJSON\n")).unwrap();
    relay_core::fs::make_executable(&guion).unwrap();
    let ticket = "Toca `crates/a.rs`, `crates/b.rs` y `crates/c.rs`.";
    let (seccion, medicion) = area_en(d.path().to_str().unwrap(), ticket, guion.to_str().unwrap());
    let cuerpo = seccion.expect("las tres citas resuelven");
    for objetivo in ["crates/a.rs", "crates/b.rs", "crates/c.rs"] {
        assert!(cuerpo.contains(objetivo), "se ve {objetivo}: {cuerpo}");
    }
    assert!(
        cuerpo.contains("lo usa:"),
        "el resumen nombra usuarios: {cuerpo}"
    );
    assert!(
        cuerpo.contains("depende de:"),
        "el resumen nombra dependencias: {cuerpo}"
    );
    assert!(cuerpo.contains("crates/x.rs"), "dónde está: {cuerpo}");
    assert!(
        cuerpo.lines().count() <= AREA_TOPE_LINEAS,
        "dentro del tope: {cuerpo}"
    );
    assert_eq!(medicion.objetivos, 3);
}

/// MAPA-LEE-EL-TICKET (4): el registro `mapa-area` dice cuántas
/// citas resolvieron, cuántas se ven y cuáles fallaron.
#[test]
fn registro_area_dice_resueltas_vistas_y_fallidas() {
    let d = tempfile::tempdir().unwrap();
    crear_archivo(d.path(), "crates/m/a.rs");
    let ticket = "Toca `crates/m/a.rs` y `fantasma.rs`.";
    let (seccion, medicion) = area_en(d.path().to_str().unwrap(), ticket, "echo");
    assert!(seccion.expect("la válida sale").contains("crates/m/a.rs"));
    let raiz = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(raiz.path().join(".lanzar")).unwrap();
    mapa::registrar_area(raiz.path(), &medicion);
    let linea = linea_mapa_area(raiz.path());
    assert!(linea.contains("resueltas=1"), "{linea}");
    assert!(linea.contains("vistas=1"), "{linea}");
    assert!(linea.contains("fallidas=1"), "{linea}");
    assert!(linea.contains("fantasma.rs"), "{linea}");
}

/// MAPA-LEE-EL-TICKET (ticket: sin mcview o pasado el tiempo el
/// encargo sale igual y con la razón): un `orient` que no termina a
/// tiempo deja la línea de motivo y la cita entre las fallidas.
#[cfg(unix)]
#[test]
fn pasado_el_tiempo_el_encargo_sale_con_la_razon() {
    let d = tempfile::tempdir().unwrap();
    let guion = d.path().join("orient-lento.sh");
    std::fs::write(&guion, "#!/bin/sh\nsleep 5\n").unwrap();
    relay_core::fs::make_executable(&guion).unwrap();
    let ticket = "Toca `crates/m/a.rs`.";
    let (seccion, medicion) = mapa::generar_area_con(
        ticket,
        "",
        guion.to_str().unwrap(),
        Duration::from_millis(200),
        AREA_TOPE_LINEAS,
    );
    let cuerpo = seccion.expect("fallar abierto: sale la línea con el motivo");
    assert!(cuerpo.contains("motivo=timeout"), "{cuerpo}");
    assert!(!cuerpo.contains("###"), "{cuerpo}");
    let raiz = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(raiz.path().join(".lanzar")).unwrap();
    mapa::registrar_area(raiz.path(), &medicion);
    let linea = linea_mapa_area(raiz.path());
    assert!(linea.contains("resueltas=0"), "{linea}");
    assert!(linea.contains("fallidas=1"), "{linea}");
    assert!(linea.contains("crates/m/a.rs"), "{linea}");
}

/// MAPA-LEE-EL-TICKET (1): el mapa se calcula sobre el contenido del
/// ticket, no sobre el encargo (que solo cita la ruta del ticket);
/// sin ticket legible se usa el encargo, como hasta hoy.
#[cfg(unix)]
#[test]
fn el_mapa_sale_del_ticket_y_sin_ticket_del_encargo() {
    use relay_engine::lanzador::real::Real;
    use relay_engine_base::lanzador::lanzar::Mundo;
    use serde_json::{json, Value};
    use std::path::PathBuf;

    struct Montaje {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        project: PathBuf,
        gestion: PathBuf,
        bin: PathBuf,
    }

    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let project = base.join("app");
    let gestion = base.join("gestion");
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    crear_archivo(&project, "crates/m/a.rs");
    let tickets = gestion.join("epic-uno").join("tickets");
    std::fs::create_dir_all(&tickets).unwrap();
    std::fs::write(
        tickets.join("MAPA-TEST.md"),
        "# MAPA-TEST\n\nToca `crates/m/a.rs`.\n",
    )
    .unwrap();
    let bin = tempfile::tempdir().unwrap();
    let doble = bin.path().to_path_buf();
    let sh = "#!/bin/sh\nprintf '%s\\n' '{\\\"files\\\":[\\\"crates/m/a.rs\\\"],\\\"incoming\\\":[],\\\"outgoing\\\":[],\\\"incoming_total\\\":0,\\\"outgoing_total\\\":0}'\n";
    relay_core::testkit::bin::write_double(
        &doble,
        "mcview",
        sh,
        "@echo off\r\necho {\"files\":[]}\r\n",
    );
    let m = Montaje {
        _tmp: tmp,
        root,
        project,
        gestion,
        bin: doble,
    };

    let prompt_de = |entry: &Value| -> String {
        let viejo = std::env::var_os("PATH");
        std::env::set_var("PATH", relay_core::testkit::bin::path_prepending(&m.bin));
        let git = relay_git::arbol::GitCli;
        let adapter = relay_harness::lanzar_opencode::LanzarOpencode;
        let corriendo = |_: &Value| None;
        let mut real = Real {
            root: &m.root,
            relay: None,
            git: &git,
            adapter: &adapter,
            harness: "opencode",
            binario: "opencode",
            modelo: None,
            tienda: None,
            corriendo: &corriendo,
            dev: None,
            superficie: None,
            hospedado: None,
        };
        let p = Mundo::prompt(&mut real, entry);
        match viejo {
            Some(valor) => std::env::set_var("PATH", valor),
            None => std::env::remove_var("PATH"),
        }
        p
    };
    let seccion_mapa = |p: &str| -> String {
        let i = p.find("## Mapa del área").expect("hay sección de mapa");
        let resto = &p[i..];
        match resto[1..].find("\n## ") {
            Some(j) => resto[..j + 1].to_string(),
            None => resto.to_string(),
        }
    };
    let entrada = |id: &str, prompt_text: &str| {
        json!({"id": id, "ticket": "MAPA-TEST", "pm": "PM-x",
            "project": m.project.to_string_lossy(), "gestion": m.gestion.to_string_lossy(),
            "directory": m.project.to_string_lossy(), "branch": format!("dev/{id}"),
            "base": "abc1234", "retry": false,
            "_prompt_text": prompt_text})
    };

    // El encargo no cita código: solo manda al ticket. El mapa trae
    // la cita del ticket y no la que solo aparece en el encargo.
    let p = prompt_de(&entrada(
        "MAPA-TEST--PM-x--uno",
        "TO: dev\n\nLee el ticket y toca `crates/fantasma.rs`.\n",
    ));
    let seccion = seccion_mapa(&p);
    assert!(seccion.contains("crates/m/a.rs"), "{seccion}");
    assert!(!seccion.contains("fantasma"), "{seccion}");

    // Sin ticket legible, el mapa sale del encargo, como hasta hoy.
    std::fs::remove_file(tickets.join("MAPA-TEST.md")).unwrap();
    let p = prompt_de(&entrada(
        "MAPA-TEST--PM-x--dos",
        "TO: dev\n\nToca `crates/m/a.rs`.\n",
    ));
    let seccion = seccion_mapa(&p);
    assert!(seccion.contains("crates/m/a.rs"), "{seccion}");
}
