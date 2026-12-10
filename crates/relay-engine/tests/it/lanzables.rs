//! RUST-52 launch planner: parity with `board/launchable.py`, one case per
//! motive family, and the 500-ticket budget.
//!
//! The gather runs over a committed copy of the Python snapshot fixture
//! (`fixtures/gestion`, expected rows in `fixtures/lanzables-esperado.json`)
//! with a fixed `Diffs` stub (no git); the motive cases drive `evaluar`
//! directly over hand-built projections.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_engine::lanzables::{
    deps_fila, evaluar, Candidato, Cupo, Espera, EstadoEspera, Proyeccion,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Fixed `Diffs`: no git, every file effect empty (unit scope).
struct DiffsFijos;

impl relay_engine::proyeccion::Diffs for DiffsFijos {
    fn nombres(&self, _repo: &str, _rango: &str) -> Vec<String> {
        Vec::new()
    }
    fn trabajo(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    fn revision(&self, _repo: &str, _rev: &str) -> Option<String> {
        None
    }
    fn en_main(&self, _repo: &str, _sha: &str) -> bool {
        false
    }
    fn ancestro(&self, _repo: &str, _head: &str, _main: &str) -> bool {
        false
    }
    fn principal(&self, _repo: &str) -> Option<String> {
        None
    }
}

fn copiar(recurso: &Path, destino: &Path) {
    if recurso.is_dir() {
        std::fs::create_dir_all(destino).unwrap();
        let mut entradas: Vec<_> = std::fs::read_dir(recurso).unwrap().collect();
        entradas.sort_by_key(|e| e.as_ref().map(|e| e.path()).unwrap_or_default());
        for entrada in entradas {
            let entrada = entrada.unwrap();
            copiar(&entrada.path(), &destino.join(entrada.file_name()));
        }
    } else {
        std::fs::copy(recurso, destino).unwrap();
    }
}

fn leer_esperado() -> Vec<serde_json::Value> {
    let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("lanzables-esperado.json");
    serde_json::from_str(&std::fs::read_to_string(ruta).unwrap()).unwrap()
}

/// Parity with the Python snapshot: same tickets, motives and file sets.
#[test]
fn paridad_con_el_snapshot_python() {
    let tmp = tempfile::tempdir().unwrap();
    copiar(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("gestion"),
        &tmp.path().join("gestion"),
    );
    let gestion = tmp.path().join("gestion");
    let memo = tmp.path().join("memo");
    std::fs::create_dir_all(&memo).unwrap();
    let entrada = relay_engine::proyeccion::Entrada {
        gestion: &gestion,
        casa: None,
        ahora_min: None,
        ahora_epoch: None,
        memo_dir: &memo,
        registros_linea: None,
        estados: None,
    };
    let filas = evaluar(&relay_engine::proyeccion::leer(&entrada, &DiffsFijos));
    let esperado = leer_esperado();
    assert_eq!(filas.len(), esperado.len(), "mismas filas que Python");
    let por_ticket: BTreeMap<&str, &relay_engine::lanzables::Fila> =
        filas.iter().map(|f| (f.ticket.as_str(), f)).collect();
    for fila in &esperado {
        let ticket = fila.get("ticket").and_then(|v| v.as_str()).unwrap();
        let got = por_ticket
            .get(ticket)
            .unwrap_or_else(|| panic!("falta {ticket}"));
        for clave in [
            "motivo",
            "pm",
            "files",
            "linea",
            "avisar",
            "cumplidas",
            "alertas",
        ] {
            assert_eq!(
                serde_json::to_value(got).unwrap().get(clave),
                fila.get(clave),
                "{clave} de {ticket}"
            );
        }
    }
}

/// One launchable candidate: lane owner, files, no blockers.
fn candidato(ticket: &str) -> Candidato {
    Candidato {
        ticket: ticket.to_string(),
        lane: "pm/linea-0".to_string(),
        depende: String::new(),
        celdas: String::new(),
        pedido_abierto: None,
        parte_anterior: None,
        espera: Vec::new(),
        avisar: None,
        congelado: None,
        archivos: vec!["src/a.py".to_string()],
        linea_declarada: Some("linea-0".to_string()),
        semilla: false,
        hijo: None,
        solape: BTreeMap::new(),
        sin_linea: BTreeMap::new(),
    }
}

fn proyeccion(candidatos: Vec<Candidato>) -> Proyeccion {
    Proyeccion {
        candidatos,
        cerrados: BTreeSet::new(),
        dropped: BTreeSet::new(),
        pms: vec!["PM-linea-0".to_string()],
        duenos: BTreeMap::new(),
        integrados: BTreeMap::new(),
        lineas_llenas: BTreeSet::new(),
        registros_linea: BTreeSet::new(),
        cupo: Cupo {
            puede: true,
            motivo: None,
        },
        alertas: BTreeMap::new(),
    }
}

fn motivo_de(p: &Proyeccion, ticket: &str) -> Option<String> {
    evaluar(p)
        .into_iter()
        .find(|f| f.ticket == ticket)
        .and_then(|f| f.motivo)
}

#[test]
fn motivo_bloqueado_por_pedido_abierto() {
    let mut c = candidato("T-1");
    c.pedido_abierto = Some("Q-1".to_string());
    assert_eq!(
        motivo_de(&proyeccion(vec![c]), "T-1").as_deref(),
        Some("pedido abierto: Q-1")
    );
}

/// A ticket with only discarded requests is launchable with motive `None`:
/// discarded requests (any spelling) are no live attempt. One live attempt
/// keeps the ticket blocked naming its id.
#[test]
fn ticket_with_only_discarded_requests_is_launchable() {
    use relay_engine::cola_lanzar::{pedido_abierto, EntradaCola};
    let discarded = |id: &str, estado: &str| EntradaCola {
        id: id.to_string(),
        ticket: Some("T-1".to_string()),
        estado: estado.to_string(),
    };
    for estado in ["discarded", "descartado", "superseded", "dropped", "closed"] {
        assert_eq!(
            pedido_abierto(&[], &[discarded("Q-9", estado)], "T-1", false),
            None,
            "{estado} is no live attempt"
        );
    }
    assert_eq!(
        pedido_abierto(&[], &[discarded("Q-1", "lanzado")], "T-1", false),
        Some("Q-1".to_string())
    );
    let filas = evaluar(&proyeccion(vec![candidato("T-1")]));
    let fila = filas.iter().find(|f| f.ticket == "T-1").unwrap();
    assert_eq!(fila.motivo, None);
    assert_eq!(fila.avisar, Some(String::new()));
}

#[test]
fn motivo_choque_en_una_linea() {
    let mut c = candidato("T-1");
    c.solape.insert(
        "src/a.py".to_string(),
        BTreeMap::from([("linea-0".to_string(), vec!["T-X".to_string()])]),
    );
    assert_eq!(
        motivo_de(&proyeccion(vec![c]), "T-1").as_deref(),
        Some("espera a T-X en la línea linea-0")
    );
}

#[test]
fn motivo_congelado_copia_el_texto() {
    let texto = "la decisión M-1 congela `src/*.py` y T-1 toca `src/a.py`";
    let mut c = candidato("T-1");
    c.congelado = Some(texto.to_string());
    assert_eq!(
        motivo_de(&proyeccion(vec![c]), "T-1").as_deref(),
        Some(texto)
    );
}

#[test]
fn motivo_espera_pendiente() {
    let mut c = candidato("T-1");
    c.espera = vec![Espera {
        cond: "merge:#12".to_string(),
        estado: EstadoEspera::Pendiente,
    }];
    assert_eq!(
        motivo_de(&proyeccion(vec![c]), "T-1").as_deref(),
        Some("espera: merge:#12")
    );
}

#[test]
fn motivo_sin_cupo_cierra_las_lanzables() {
    // `lanzables()` en Python: todo motivo de cupo que empieza con `sin cupo`
    // se publica exactamente como `sin cupo`; el texto de parte justa sobrevive.
    let bloqueado = {
        let mut c = candidato("T-0");
        c.archivos = Vec::new();
        c
    };
    let filas = evaluar(&Proyeccion {
        candidatos: vec![bloqueado, candidato("T-1")],
        cupo: Cupo {
            puede: false,
            motivo: Some("sin cupo de máquina (12/12)".to_string()),
        },
        ..proyeccion(Vec::new())
    });
    let por_ticket: BTreeMap<&str, _> = filas.iter().map(|f| (f.ticket.as_str(), f)).collect();
    assert_eq!(por_ticket["T-1"].motivo.as_deref(), Some("sin cupo"));
    assert_eq!(por_ticket["T-1"].avisar, None);
    assert!(por_ticket["T-1"].cumplidas.is_empty());
    assert_eq!(
        por_ticket["T-0"].motivo.as_deref(),
        Some("sin archivos declarados")
    );
    let filas = evaluar(&Proyeccion {
        candidatos: vec![candidato("T-1")],
        cupo: Cupo {
            puede: false,
            motivo: Some("parte justa llena (6/6) y repo-b espera".to_string()),
        },
        ..proyeccion(Vec::new())
    });
    assert_eq!(
        filas[0].motivo.as_deref(),
        Some("parte justa llena (6/6) y repo-b espera")
    );
}

#[test]
fn depende_sin_guion_tambien_cuenta() {
    // RUST-52: el parser Python acepta `PRED` sin guion; el binario lo
    // ignoraba y `predecesor abierto` dejaba de frenar (test_2..test_9).
    let vacias = BTreeSet::new();
    assert_eq!(
        deps_fila("depende: PRED", "SUC", &vacias),
        vec!["PRED".to_string()]
    );
    assert_eq!(
        deps_fila("depende: T-UNO, PRED", "SUC", &vacias),
        vec!["PRED".to_string(), "T-UNO".to_string()]
    );
}

/// `en_main` always true: the delivery merged, but parts are pending.
struct DiffsTodoEnMain;

impl relay_engine::proyeccion::Diffs for DiffsTodoEnMain {
    fn nombres(&self, _repo: &str, _rango: &str) -> Vec<String> {
        Vec::new()
    }
    fn trabajo(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    fn revision(&self, _repo: &str, _rev: &str) -> Option<String> {
        None
    }
    fn en_main(&self, _repo: &str, _sha: &str) -> bool {
        true
    }
    fn ancestro(&self, _repo: &str, _head: &str, _main: &str) -> bool {
        false
    }
    fn principal(&self, _repo: &str) -> Option<String> {
        None
    }
}

/// Parts pending stay candidates even with the delivery merged (RUST-52:
/// `derivacion` covers deliveries with `## Partes`, like `estado_derivado`).
#[test]
fn partes_pendientes_siguen_candidatas_con_entrega_en_main() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path().join("gestion");
    let epic = gestion.join("epic-x");
    let raiz = gestion.join("inbox").join(".lanzar");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::create_dir_all(&raiz).unwrap();
    std::fs::write(
        epic.join("STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | T-2 | pm/a |  | pending |  |  |  |\n\
         | OTRO-CERRADO | pm/a |  | closed |  |  |  |\n",
    )
    .unwrap();
    std::fs::write(
        epic.join("tickets").join("T-2.md"),
        "# T-2\n\n## Partes\n\n- p1 — depende: —\n- p2 — depende: OTRO-CERRADO\n\n\
         ## Files\n\n- `scripts/t2.py`\n",
    )
    .unwrap();
    std::fs::write(
        epic.join("tickets").join("OTRO-CERRADO.md"),
        "# OTRO-CERRADO\n\n## Files\n\n- `scripts/x.py`\n",
    )
    .unwrap();
    std::fs::write(gestion.join("inbox").join("PM-a.md"), "").unwrap();
    std::fs::write(
        raiz.join("T-2--PM-a--001.delivery"),
        serde_json::json!({
            "id": "T-2--PM-a--001", "ticket": "T-2", "project": "repo",
            "commit": "a".repeat(40), "status": "delivered",
        })
        .to_string(),
    )
    .unwrap();
    let memo = tmp.path().join("memo");
    std::fs::create_dir_all(&memo).unwrap();
    let entrada = relay_engine::proyeccion::Entrada {
        gestion: &gestion,
        casa: None,
        ahora_min: None,
        ahora_epoch: None,
        memo_dir: &memo,
        registros_linea: None,
        estados: None,
    };
    let filas = evaluar(&relay_engine::proyeccion::leer(&entrada, &DiffsTodoEnMain));
    let por_ticket: BTreeMap<&str, _> = filas.iter().map(|f| (f.ticket.as_str(), f)).collect();
    let fila = por_ticket.get("T-2").unwrap_or_else(|| panic!("falta T-2"));
    assert_eq!(fila.motivo, None);
}

/// 500 tickets evaluate in under 50 ms (same budget as the sweep pass).
#[test]
fn quinientos_tickets_en_menos_de_50ms() {
    let candidatos: Vec<Candidato> = (0..500).map(|i| candidato(&format!("T-{i}"))).collect();
    let inicio = std::time::Instant::now();
    let filas = evaluar(&proyeccion(candidatos));
    assert_eq!(filas.len(), 500);
    assert!(
        inicio.elapsed() < std::time::Duration::from_millis(50),
        "presupuesto: {:?}",
        inicio.elapsed()
    );
}

// RUST-52 replacements for the Python launchable tests whose private helpers moved here.
fn una_espera(
    depende: &str,
    verdes: &[&str],
    ahora_min: Option<u32>,
) -> (Vec<Espera>, Option<String>) {
    let vacio = BTreeSet::new();
    let verdes: BTreeSet<String> = verdes.iter().map(|s| (*s).to_string()).collect();
    relay_engine::lanzables::resolver_espera(
        depende,
        &vacio,
        &vacio,
        &BTreeSet::new(),
        &vacio,
        &verdes,
        ahora_min,
    )
}

#[test]
fn hora_pendiente_antes_y_cumplida_desde_la_hora() {
    assert_eq!(
        una_espera("espera: hora:09:30", &[], Some(9 * 60 + 29)).0[0].estado,
        EstadoEspera::Pendiente
    );
    assert_eq!(
        una_espera("espera: hora:09:30", &[], Some(9 * 60 + 30)).0[0].estado,
        EstadoEspera::Cumplida
    );
    assert_eq!(
        una_espera("espera: hora:09:30", &[], None).0[0].estado,
        EstadoEspera::Pendiente
    );
}

#[test]
fn linea_verde_se_cumple_con_evidencia_de_la_linea() {
    assert_eq!(
        una_espera("espera: linea-verde:rust", &[], None).0[0].estado,
        EstadoEspera::Pendiente
    );
    assert_eq!(
        una_espera("espera: linea-verde:rust", &["rust"], None).0[0].estado,
        EstadoEspera::Cumplida
    );
}

#[test]
fn al_cumplirse_avisar_conserva_un_solo_separador() {
    let (_, aviso) = una_espera(
        "espera: decision:M-9; al-cumplirse: avisar:claude",
        &[],
        None,
    );
    assert_eq!(aviso.as_deref(), Some("avisar:claude"));
}

#[test]
fn diff_de_dos_lineas_abiertas_bloquea_por_solape() {
    let mut c = candidato("T-1");
    c.solape.insert(
        "src/a.py".to_string(),
        BTreeMap::from([
            ("a".to_string(), vec!["T-X".to_string()]),
            ("b".to_string(), vec!["T-Y".to_string()]),
        ]),
    );
    assert_eq!(
        motivo_de(&proyeccion(vec![c]), "T-1").as_deref(),
        Some("solapa en líneas abiertas a, b")
    );
}

#[cfg(unix)]
#[test]
fn ruta_absoluta_por_un_symlink_se_relativiza_contra_el_repo_real() {
    // `/var` vs `/private/var` on macOS: the registry stores the realpath.
    let tmp = tempfile::tempdir().expect("tmp");
    let real = tmp.path().join("real");
    std::fs::create_dir_all(real.join("proj")).expect("proj");
    let alias = tmp.path().join("alias");
    std::os::unix::fs::symlink(&real, &alias).expect("symlink");
    let repo = std::fs::canonicalize(real.join("proj")).expect("canon");
    let ruta = alias.join("proj/scripts/x.py");
    assert_eq!(
        relay_engine::proyeccion::rutas::ruta_relativa(&ruta.to_string_lossy(), &repo),
        "scripts/x.py"
    );
}

#[test]
fn fila_open_se_lee_como_estado_escrito() {
    use relay_engine::proyeccion::estado_escrito;
    assert_eq!(estado_escrito("open 2026-11-19").as_deref(), Some("open"));
    assert_eq!(estado_escrito("opener").as_deref(), None);
}

/// Seeds and out-of-order children report their own motive through the
/// same query `relay lanzables --json` serves.
#[test]
fn semilla_e_hijo_fuera_de_orden_frenan_con_su_motivo() {
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path().join("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).unwrap();
    std::fs::create_dir_all(gestion.join("inbox")).unwrap();
    std::fs::write(
        epic.join("STATUS.md"),
        "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
         |---|---|---|---|---|---|---|\n\
         | SEM-1 | pm/a |  | pending |  |  |  |\n\
         | H-A | pm/a |  | pending |  |  |  |\n\
         | H-B | pm/a |  | pending |  |  |  |\n",
    )
    .unwrap();
    for (id, texto) in [
        (
            "SEM-1",
            "# SEM-1\n\nclase: bug\n\nestado: semilla\n\n## Files\n\n- `src/s.py`\n",
        ),
        (
            "H-A",
            "# H-A\n\n**Madre:** `epic-x/tickets/MADRE.md`\n\n## Files\n\n- `src/ha.py`\n",
        ),
        (
            "H-B",
            "# H-B\n\n**Madre:** `epic-x/tickets/MADRE.md`\n\n## Files\n\n- `src/hb.py`\n",
        ),
    ] {
        std::fs::write(epic.join("tickets").join(format!("{id}.md")), texto).unwrap();
    }
    std::fs::write(gestion.join("inbox").join("PM-a.md"), "").unwrap();
    let memo = tmp.path().join("memo");
    std::fs::create_dir_all(&memo).unwrap();
    let entrada = relay_engine::proyeccion::Entrada {
        gestion: &gestion,
        casa: None,
        ahora_min: None,
        ahora_epoch: None,
        memo_dir: &memo,
        registros_linea: None,
        estados: None,
    };
    let filas = evaluar(&relay_engine::proyeccion::leer(&entrada, &DiffsFijos));
    let por_ticket: BTreeMap<&str, _> = filas.iter().map(|f| (f.ticket.as_str(), f)).collect();
    assert_eq!(
        por_ticket["SEM-1"].motivo.as_deref(),
        Some("SEM-1 es semilla: detalla el ticket y borra `estado: semilla` antes de lanzar")
    );
    assert_eq!(por_ticket["H-A"].motivo, None);
    assert_eq!(
        por_ticket["H-B"].motivo.as_deref(),
        Some(
            "H-B es hijo 2 de epic-x/tickets/MADRE.md: declara Depende (al menos el hermano anterior)"
        )
    );
}
