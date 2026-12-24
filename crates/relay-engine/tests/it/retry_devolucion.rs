//! LANZAR-TRAE-DEVOLUCION (+ RETRY-TRAE-DEVOLUCION): todo lanzamiento de
//! un ticket trae las devoluciones vigentes, sea `--retry` o no; lo ya
//! integrado (posterior `Mergeada`) no vuelve a aparecer.
//!
//! Los criterios del ticket, a través de las API que ya existen (así
//! en `main` fallan por aserción sobre el prompt, no por compilación):
//! `Real::prompt` (el prompt tal como lo recibe el dev) con y sin retry,
//! con y sin devolución previa y con y sin merge posterior.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_engine::lanzador::real::Real;
use relay_engine_base::lanzador::lanzar::Mundo;
use relay_git::arbol::GitCli;
use relay_harness::lanzar_opencode::LanzarOpencode;
use relay_request::recibo_escritor::{actualizar, Cambio};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const TICKET: &str = "T-9";
const MOTIVO: &str = "Falta la evidencia del gate: el recibo trae «ok» pero el hilo adjunto dice todo lo contrario.\nSegunda línea con «comillas» y ñ.";
const POR: &str = "PM-x";
const CAUSA: &str = "revision-calidad";
const FECHA: &str = "2026-12-14T10:00:00+00:00";
const SHA_VIEJO: &str = "abcdef1234567890abcdef1234567890abcdef12";
const SHA_VIEJO_2: &str = "1234567890abcdef1234567890abcdef12345678";

struct Montaje {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    project: PathBuf,
    gestion: PathBuf,
}

fn montaje() -> Montaje {
    let tmp = tempfile::tempdir().unwrap();
    let base = relay_core::fs::canonical(tmp.path()).unwrap();
    let (project, gestion) = (base.join("app"), base.join("gestion"));
    let root = gestion.join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    Montaje {
        _tmp: tmp,
        root,
        project,
        gestion,
    }
}

/// Un pedido previo devuelto, como lo deja `revisar … devuelve`: la
/// revisión con veredicto, motivo, causa, autor, fecha y commit, más el
/// motivo y la causa en la raíz del recibo.
fn devuelve(root: &Path, pid: &str, motivo: &str, sha: &str) {
    let mut datos = Map::new();
    datos.insert("ticket".into(), json!(TICKET));
    datos.insert("commit".into(), json!(sha));
    datos.insert("motivo".into(), json!(motivo));
    datos.insert("causa".into(), json!(CAUSA));
    datos.insert(
        "revision".into(),
        json!({"veredicto": "devuelve", "motivo": motivo, "causa": CAUSA,
               "por": POR, "fecha": FECHA, "commit": sha}),
    );
    actualizar(
        root,
        pid,
        &Cambio {
            a: Some("superseded".into()),
            datos,
            ..Cambio::default()
        },
        "revisar-test",
    )
    .unwrap();
}

fn entrada(m: &Montaje, id: &str, retry: bool) -> Value {
    json!({"id": id, "ticket": TICKET, "pm": POR,
        "project": m.project.to_string_lossy(), "gestion": m.gestion.to_string_lossy(),
        "directory": m.project.to_string_lossy(), "branch": format!("dev/{id}"),
        "base": "abc1234", "retry": retry,
        "_prompt_text": "TO: dev-T-9\n\nHaz T-9\n"})
}

/// El prompt tal como lo recibe el dev al lanzar `entry`.
fn prompt_de(m: &Montaje, entry: &Value) -> String {
    let git = GitCli;
    let adapter = LanzarOpencode;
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
    Mundo::prompt(&mut real, entry)
}

/// Criterio 1: un retry tras un `devuelve` trae la sección con el motivo
/// literal, quién devolvió, causa, fecha y SHA devuelto, más el cierre.
#[test]
fn el_retry_tras_un_devuelve_trae_la_seccion_con_el_motivo_literal() {
    let m = montaje();
    devuelve(&m.root, "T-9--PM-x--viejo", MOTIVO, SHA_VIEJO);
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", true));
    assert!(p.contains("## Devolución que corriges"), "{p}");
    assert!(
        p.contains(MOTIVO),
        "el motivo va literal, sin recortar: {p}"
    );
    assert!(p.contains(SHA_VIEJO), "{p}");
    assert!(p.contains(POR), "{p}");
    assert!(p.contains(CAUSA), "{p}");
    assert!(p.contains(FECHA), "{p}");
    assert!(p.contains("T-9--PM-x--viejo"), "{p}");
    assert!(
        p.contains(
            "Si al terminar tu HEAD es el SHA devuelto, no entregues: escribe [bloqueo] al supervisor."
        ),
        "{p}"
    );
}

/// Criterio 1 (varias): las devoluciones encadenadas van todas, de la más
/// reciente a la más antigua.
#[test]
fn las_devoluciones_encadenadas_van_de_la_mas_reciente_a_la_mas_antigua() {
    let m = montaje();
    devuelve(&m.root, "T-9--PM-x--a1", "primer motivo", SHA_VIEJO);
    devuelve(&m.root, "T-9--PM-x--a2", "segundo motivo", SHA_VIEJO_2);
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", true));
    assert!(
        p.contains("primer motivo") && p.contains("segundo motivo"),
        "{p}"
    );
    let (i2, i1) = (
        p.find("segundo motivo").unwrap(),
        p.find("primer motivo").unwrap(),
    );
    // `a2` ordena después de `a1`: su bloque va primero.
    assert!(i2 < i1, "{p}");
}

/// Criterio 2: un retry sin devolución previa (rescate de un dev caído) no
/// trae la sección.
#[test]
fn el_retry_sin_devolucion_previa_no_trae_la_seccion() {
    let m = montaje();
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", true));
    assert!(!p.contains("Devolución que corriges"), "{p}");
}

/// LANZAR-TRAE-DEVOLUCION criterio 1: un pedido nuevo, sin `--retry`, de
/// un ticket con un pedido `Devuelto` trae la sección con el motivo literal.
#[test]
fn el_pedido_nuevo_sin_retry_trae_la_seccion_con_el_motivo_literal() {
    let m = montaje();
    devuelve(&m.root, "T-9--PM-x--viejo", MOTIVO, SHA_VIEJO);
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--otro", false));
    assert!(p.contains("## Devolución que corriges"), "{p}");
    assert!(
        p.contains(MOTIVO),
        "el motivo va literal, sin recortar: {p}"
    );
    assert!(p.contains(SHA_VIEJO), "{p}");
    assert!(p.contains(POR), "{p}");
    assert!(p.contains(CAUSA), "{p}");
    assert!(p.contains(FECHA), "{p}");
    assert!(p.contains("T-9--PM-x--viejo"), "{p}");
    assert!(
        p.contains(
            "Si al terminar tu HEAD es el SHA devuelto, no entregues: escribe [bloqueo] al supervisor."
        ),
        "{p}"
    );
}

/// Un pedido `Mergeada` posterior, como lo deja un merge: recibo con
/// `status` `mergeado` posterior a la devolución (ordena después por
/// `created` y, a igualdad, por id).
fn mergea(root: &Path, pid: &str) {
    std::fs::write(
        root.join(".lanzar").join(format!("{pid}.delivery")),
        json!({"id": pid, "ticket": TICKET, "status": "mergeado",
               "commit": SHA_VIEJO_2, "created": "2026-12-14T11:00:00+00:00"})
        .to_string(),
    )
    .unwrap();
}

fn ticket_en(m: &Montaje) {
    let dir = m.gestion.join("epic-x").join("tickets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{TICKET}.md")),
        "# T-9 · demo\n\n## Qué hacer\n\n1. **Primera cosa.** Hacer algo.\n",
    )
    .unwrap();
}

/// PROMPT-REPORTE-YA-CREADO: en un lanzamiento real el reporte se crea
/// antes de armar el prompt, y el prompt trae su ruta absoluta con la
/// orden de completarlo en sitio, no de escribirlo de nuevo.
#[test]
fn el_prompt_real_trae_la_ruta_del_reporte_ya_creado() {
    let m = montaje();
    ticket_en(&m);
    let ruta = relay_engine::delivery_check::report_of(&m.gestion, TICKET).unwrap();
    assert!(
        !ruta.exists(),
        "sin lanzamiento aún no hay reporte: {ruta:?}"
    );
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", false));
    assert!(ruta.is_file(), "el lanzamiento creó el reporte antes: {p}");
    let ruta_txt = ruta.to_string_lossy();
    assert!(p.contains(&format!("ya está creado en {ruta_txt}")), "{p}");
    assert!(
        p.contains("léelo y edita solo las celdas y marcas pendientes"),
        "{p}"
    );
    assert!(p.contains("sin reescribir el archivo"), "{p}");
    assert!(!p.contains("escribe el reporte"), "{p}");
}

/// PROMPT-REPORTE-YA-CREADO: en un rework el reporte ya existe, lleno:
/// el prompt pide actualizar lo que cambió y el archivo previo queda
/// intacto (no se empieza de nuevo).
#[test]
fn el_prompt_real_de_un_rework_pide_actualizar_el_reporte_lleno() {
    let m = montaje();
    ticket_en(&m);
    devuelve(&m.root, "T-9--PM-x--viejo", MOTIVO, SHA_VIEJO);
    let ruta = relay_engine::delivery_check::report_of(&m.gestion, TICKET).unwrap();
    std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
    std::fs::write(&ruta, "reporte lleno previo\n").unwrap();
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", true));
    let ruta_txt = ruta.to_string_lossy();
    assert!(
        p.contains(&format!("ya está creado y lleno en {ruta_txt}")),
        "{p}"
    );
    assert!(p.contains("actualiza lo que cambió"), "{p}");
    assert!(p.contains("no empieces de nuevo"), "{p}");
    assert!(!p.contains("escribe el reporte"), "{p}");
    assert_eq!(
        std::fs::read_to_string(&ruta).unwrap(),
        "reporte lleno previo\n"
    );
}

/// PROMPT-REPORTE-YA-CREADO: sin reporte (no se pudo crear: el ticket
/// no existe en gestión) el prompt conserva el texto actual.
#[test]
fn sin_reporte_el_prompt_real_conserva_el_texto_de_escribirlo() {
    let m = montaje();
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", false));
    assert!(
        p.contains("escribe el reporte en gestión citando ese SHA"),
        "{p}"
    );
    assert!(!p.contains("ya está creado"), "{p}");
}

/// ENCARGO-PIDE-MAPAS: el lanzamiento inicial trae, una sola vez y con
/// los comandos del proyecto, el paso de orientar antes de editar y el
/// de revisar el diff tras el último cambio. Los comandos son
/// sintéticos: si el prompt nombrara una herramienta fija, fallaría.
#[test]
fn el_prompt_real_con_mapa_declarado_pide_orientar_y_diff_con_los_comandos_del_proyecto() {
    let m = montaje();
    std::fs::create_dir_all(m.project.join(".agent-relay")).unwrap();
    std::fs::write(
        m.project.join(".agent-relay/proyecto.toml"),
        "[entrega.mapas]\n\
         orientar = [\"herramienta-sintetica --orientar\"]\n\
         diff = [\"herramienta-sintetica --diff main\"]\n",
    )
    .unwrap();
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", false));
    assert_eq!(
        p.matches("herramienta-sintetica --orientar <archivo>")
            .count(),
        1,
        "{p}"
    );
    assert_eq!(
        p.matches("herramienta-sintetica --diff main").count(),
        1,
        "{p}"
    );
    assert!(p.contains("solo de texto"), "{p}");
    assert!(p.contains("nadie pide pegar las salidas"), "{p}");
}

/// ENCARGO-PIDE-MAPAS: sin `[entrega.mapas]` el prompt real no pide
/// ninguna consulta de mapas (queda igual que hoy).
#[test]
fn el_prompt_real_sin_mapa_declarado_no_pide_consultas() {
    let m = montaje();
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", false));
    assert!(!p.contains("consulta el mapa"), "{p}");
    assert!(!p.contains("revisa el diff contra main"), "{p}");
}

/// DUDAS-ANTES-DE-ENTREGAR: el lanzamiento inicial pide las dudas una
/// sola vez cuando `[entrega] dudas` está declarado, y no las pide sin
/// la clave (queda igual que hoy).
#[test]
fn el_prompt_real_con_dudas_declaradas_pide_anotarlas_y_probarlas() {
    let m = montaje();
    std::fs::create_dir_all(m.project.join(".agent-relay")).unwrap();
    std::fs::write(
        m.project.join(".agent-relay/proyecto.toml"),
        "[entrega]\ndudas = 3\n",
    )
    .unwrap();
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", false));
    assert_eq!(p.matches("hasta 3 situaciones concretas").count(), 1, "{p}");
    assert!(p.contains("## Dudas"), "{p}");
    assert!(p.contains("corregida: <test>"), "{p}");
}

#[test]
fn el_prompt_real_sin_dudas_no_pide_ninguna_duda() {
    let m = montaje();
    let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", false));
    assert!(!p.contains("situaciones concretas"), "{p}");
    assert!(!p.contains("## Dudas"), "{p}");
}

/// LANZAR-TRAE-DEVOLUCION criterio 2: la devolución anterior a un pedido
/// `Mergeada` posterior del mismo ticket no se trae.
#[test]
fn la_devolucion_superada_por_un_merge_posterior_no_se_trae() {
    let m = montaje();
    devuelve(&m.root, "T-9--PM-x--a1", MOTIVO, SHA_VIEJO);
    mergea(&m.root, "T-9--PM-x--a2");
    for retry in [true, false] {
        let p = prompt_de(&m, &entrada(&m, "T-9--PM-x--nuevo", retry));
        assert!(
            !p.contains("Devolución que corriges"),
            "lo integrado no vuelve (retry={retry}): {p}"
        );
        assert!(!p.contains(MOTIVO), "retry={retry}: {p}");
    }
}
