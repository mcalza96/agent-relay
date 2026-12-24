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
