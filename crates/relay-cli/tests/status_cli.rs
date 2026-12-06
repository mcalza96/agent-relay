//! `relay status` nativo de punta a punta (RUST-70).
//!
//! Reemplazos Rust de los asserts Python que se borran en esta PR: cada
//! comando de fila corre el binario sobre una gestión temporal (sin git,
//! sin red, sin STATUS real) y verifica el código, la fila escrita y que
//! las demás filas quedan intactas.
//!
//! Solo std + el binario bajo prueba (`CARGO_BIN_EXE_relay`).
#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

fn binario() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

/// Gestión temporal con un `epic-x/STATUS.md` y tickets mínimos.
struct Gestion {
    dir: PathBuf,
}

impl Gestion {
    fn nueva() -> Gestion {
        let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("relay-status-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("epic-x").join("tickets")).unwrap();
        fs::create_dir_all(dir.join("inbox").join(".lanzar")).unwrap();
        Gestion { dir }
    }

    fn tablero(&self, filas: &str) {
        fs::write(
            self.dir.join("epic-x").join("STATUS.md"),
            format!(
                "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n\
                 |---|---|---|---|---|---|---|\n\
                 {filas}"
            ),
        )
        .unwrap();
    }

    fn ticket(&self, id: &str) {
        fs::write(
            self.dir
                .join("epic-x")
                .join("tickets")
                .join(format!("{id}.md")),
            format!("# {id}\n"),
        )
        .unwrap();
    }

    fn recibo_cerrado(&self, ticket: &str) {
        let pid = format!("{ticket}--PM-a--20261125120000-1");
        let datos = format!(
            "{{\"id\":\"{pid}\",\"ticket\":\"{ticket}\",\"project\":\"sin-repo\",\
             \"commit\":\"{}\",\"status\":\"closed\",\"gestion\": \"{}\"}}",
            "a".repeat(40),
            self.dir.display()
        );
        fs::write(
            self.dir
                .join("inbox")
                .join(".lanzar")
                .join(format!("{pid}.delivery")),
            datos,
        )
        .unwrap();
    }

    fn corre(&self, args: &[&str]) -> (i32, String, String) {
        let salida = Command::new(binario())
            .arg("status")
            .args(args)
            .env("SCRUM_GESTION", &self.dir)
            .output()
            .expect("el binario relay corre");
        (
            salida.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&salida.stdout).into_owned(),
            String::from_utf8_lossy(&salida.stderr).into_owned(),
        )
    }

    fn filas(&self) -> Vec<Vec<String>> {
        let texto = fs::read_to_string(self.dir.join("epic-x").join("STATUS.md")).unwrap();
        texto
            .lines()
            .filter_map(|l| {
                let cs: Vec<String> = l.split('|').skip(1).map(|c| c.trim().to_string()).collect();
                if cs.len() >= 7 && cs[0] != "Ticket" && !cs[0].is_empty() && cs[0] != "---" {
                    Some(cs)
                } else {
                    None
                }
            })
            .collect()
    }
}

impl Drop for Gestion {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn ayuda_muestra_los_ocho_subcomandos() {
    let salida = Command::new(binario())
        .args(["status", "--help"])
        .output()
        .expect("el binario relay corre");
    assert!(salida.status.success());
    let texto = String::from_utf8_lossy(&salida.stdout);
    for cmd in [
        "marcar",
        "reactivar",
        "alta",
        "depende",
        "reasignar",
        "revisar",
        "migrar",
        "sin-retroceso",
    ] {
        assert!(texto.contains(cmd), "falta {cmd} en `relay status --help`");
    }
}

#[test]
fn marcar_rechaza_derivado_con_receta() {
    // Replacement: test_status.py::MarcarTest::test_cli_sale_con_2_y_explica
    // (primera mitad: `closed` sobre `reported` sale 2 y explica).
    let g = Gestion::nueva();
    g.tablero("| TMP-1 mapeo | solo lectura | — | reported | — | — | 2026-11-01 |\n");
    let (rc, _, err) = g.corre(&["marcar", g.dir.to_str().unwrap(), "TMP-1", "closed"]);
    assert_eq!(rc, 2, "stderr: {err}");
    assert!(
        err.contains("no se escribe a mano"),
        "la receta explica: {err}"
    );
    assert_eq!(g.filas().len(), 1);
    assert_eq!(g.filas()[0][3], "reported");
}

#[test]
fn marcar_escribe_returned_y_no_toca_otra_fila() {
    // Replacement: test_status.py::MarcarTest::test_cli_sale_con_2_y_explica
    // (segunda mitad: `returned` con nota escribe la fila y nada más).
    let g = Gestion::nueva();
    g.tablero(
        "| TMP-1 mapeo | solo lectura | — | reported | — | — | 2026-11-01 |\n\
         | TMP-2 mapeo | solo lectura | — | pending | — | — | 2026-11-01 |\n",
    );
    let antes_otras: Vec<Vec<String>> = g.filas();
    let (rc, out, err) = g.corre(&[
        "marcar",
        g.dir.to_str().unwrap(),
        "TMP-1",
        "returned",
        "--nota",
        "M-9",
    ]);
    assert_eq!(rc, 0, "stdout: {out} stderr: {err}");
    assert!(out.contains("TMP-1: reported → returned"), "salida: {out}");
    let filas = g.filas();
    assert!(
        filas[0][3].starts_with("returned "),
        "celda: {}",
        filas[0][3]
    );
    assert!(
        filas[0][3].contains("M-9"),
        "la nota queda en la celda: {}",
        filas[0][3]
    );
    assert_eq!(filas[1], antes_otras[1], "la otra fila queda intacta");
}

#[test]
fn alta_agrega_fila_pending_con_hoy() {
    // Replacement: AltaTest::test_alta_agrega_la_fila_del_tablero_y_la_lee_pending.
    let g = Gestion::nueva();
    g.tablero("");
    g.ticket("ALTA-1");
    let (rc, out, err) = g.corre(&[
        "alta",
        g.dir.to_str().unwrap(),
        "ALTA-1",
        "--titulo",
        "Mapeo de filas",
        "--pm",
        "PM-tests",
    ]);
    assert_eq!(rc, 0, "stdout: {out} stderr: {err}");
    assert!(out.contains("ALTA-1: alta en "), "salida: {out}");
    let filas = g.filas();
    assert_eq!(filas.len(), 1);
    assert_eq!(filas[0][0], "ALTA-1 Mapeo de filas");
    assert_eq!(filas[0][1], "PM-tests");
    assert_eq!(filas[0][2], "—");
    assert!(
        filas[0][3].starts_with("pending "),
        "celda: {}",
        filas[0][3]
    );
}

#[test]
fn alta_duplicada_falla_sin_tocar() {
    // Replacement: AltaTest::test_id_duplicado_en_otra_epica_falla_sin_tocar_ni_un_status.
    let g = Gestion::nueva();
    g.tablero("");
    g.ticket("ALTA-3");
    let (rc, _, err) = g.corre(&[
        "alta",
        g.dir.to_str().unwrap(),
        "ALTA-3",
        "--titulo",
        "Nueva",
        "--pm",
        "PM-tests",
    ]);
    assert_eq!(rc, 0, "stderr: {err}");
    let antes = fs::read_to_string(g.dir.join("epic-x").join("STATUS.md")).unwrap();
    let (rc, _, err) = g.corre(&[
        "alta",
        g.dir.to_str().unwrap(),
        "ALTA-3",
        "--titulo",
        "Nueva",
        "--pm",
        "PM-tests",
    ]);
    assert_eq!(rc, 2, "stderr: {err}");
    assert!(err.contains("ya tiene fila"), "stderr: {err}");
    assert_eq!(
        fs::read_to_string(g.dir.join("epic-x").join("STATUS.md")).unwrap(),
        antes
    );
}

#[test]
fn alta_sin_ticket_falla() {
    // Replacement: AltaTest::test_sin_archivo_de_ticket_falla_sin_tocar_el_status.
    let g = Gestion::nueva();
    g.tablero("");
    let (rc, _, err) = g.corre(&[
        "alta",
        g.dir.to_str().unwrap(),
        "ALTA-4",
        "--titulo",
        "Sin ticket",
        "--pm",
        "PM-tests",
    ]);
    assert_eq!(rc, 2, "stderr: {err}");
    assert!(err.contains("sin archivo"), "stderr: {err}");
}

#[test]
fn alta_pipe_sin_escapar_falla() {
    // Replacement: AltaTest::test_pipe_sin_escapar_falla_sin_tocar_el_status.
    let g = Gestion::nueva();
    g.tablero("");
    g.ticket("ALTA-5");
    let antes = fs::read_to_string(g.dir.join("epic-x").join("STATUS.md")).unwrap();
    let (rc, _, err) = g.corre(&[
        "alta",
        g.dir.to_str().unwrap(),
        "ALTA-5",
        "--titulo",
        "A | B",
        "--pm",
        "PM-tests",
    ]);
    assert_eq!(rc, 2, "stderr: {err}");
    assert!(err.contains("sin escapar"), "stderr: {err}");
    assert_eq!(
        fs::read_to_string(g.dir.join("epic-x").join("STATUS.md")).unwrap(),
        antes
    );
}

#[test]
fn depende_reemplaza_celda_y_valida_existencia() {
    // Replacement: test_status_depende.py (reescritura + dependencia inexistente).
    let g = Gestion::nueva();
    g.tablero(
        "| DEP-1 x | PM-a | — | pending | — | — | 2026-11-01 |\n\
         | DEP-2 y | PM-a | — | pending | — | — | 2026-11-01 |\n",
    );
    let (rc, out, err) = g.corre(&["depende", g.dir.to_str().unwrap(), "DEP-1", "DEP-2"]);
    assert_eq!(rc, 0, "stdout: {out} stderr: {err}");
    assert!(out.contains("Depende «—» → «DEP-2»"), "salida: {out}");
    assert_eq!(g.filas()[0][2], "DEP-2");
    let (rc, _, err) = g.corre(&["depende", g.dir.to_str().unwrap(), "DEP-1", "DEP-FANTASMA"]);
    assert_eq!(rc, 2, "stderr: {err}");
    assert!(
        err.contains("DEP-FANTASMA"),
        "la receta nombra el ausente: {err}"
    );
}

#[test]
fn reasignar_cambia_lane() {
    // Replacement: AltaTest (REA-1: reasignar cambia la Lane y commitea).
    let g = Gestion::nueva();
    g.tablero("| REA-1 x | PM-viejo | — | pending | — | — | 2026-11-01 |\n");
    let (rc, out, err) = g.corre(&["reasignar", g.dir.to_str().unwrap(), "REA-1", "PM-nuevo"]);
    assert_eq!(rc, 0, "stdout: {out} stderr: {err}");
    assert!(
        out.contains("Lane «PM-viejo» → «PM-nuevo»"),
        "salida: {out}"
    );
    assert_eq!(g.filas()[0][1], "PM-nuevo");
}

#[test]
fn revisar_marca_estado_desconocido() {
    // Replacement: puente `status.revisar` (la fila con estado raro se marca).
    let g = Gestion::nueva();
    g.tablero("| RAR-1 x | PM-a | — | en el limbo | — | — | 2026-11-01 |\n");
    let (rc, out, _) = g.corre(&["revisar", g.dir.to_str().unwrap()]);
    assert_eq!(rc, 1);
    assert!(out.contains("FLAG"), "salida: {out}");
    assert!(out.contains("RAR-1"), "salida: {out}");
}

#[test]
fn migrar_informa_desfase_con_motivo() {
    // Replacement: test_estado_derivado.py::test_migracion_reporta_cambios_con_motivo
    // (informa cada fila desfasada con su motivo: sin recibos → pending,
    // con recibo `closed` → closed por entrega en origin/main).
    let g = Gestion::nueva();
    g.tablero(
        "| MIG-1 x | PM-a | — | in progress | — | — | 2026-11-01 |\n\
         | MIG-2 y | PM-a | — | in progress | — | — | 2026-11-01 |\n",
    );
    g.recibo_cerrado("MIG-2");
    let (rc, out, err) = g.corre(&["migrar", g.dir.to_str().unwrap()]);
    assert_eq!(rc, 0, "stderr: {err}");
    assert!(out.contains("MIG-1"), "salida: {out}");
    assert!(out.contains("in progress → pending"), "salida: {out}");
    assert!(out.contains("MIG-2"), "salida: {out}");
    assert!(out.contains("in progress → closed"), "salida: {out}");
    assert!(out.contains("entrega en origin/main"), "salida: {out}");
}

#[test]
fn reactivar_deferred_con_recibo_cerrado_da_closed() {
    // Replacement: test_status_reactivar.py::test_reactivar_deferred_con_recibo_en_main_da_closed
    // (recibo `closed`: deriva closed aunque la fila diga deferred).
    let g = Gestion::nueva();
    g.tablero("| T-2 espera | PM-a | — | deferred 2026-11-28 (espera X) | — | — | 2026-11-28 |\n");
    g.recibo_cerrado("T-2");
    let (rc, out, err) = g.corre(&[
        "reactivar",
        g.dir.to_str().unwrap(),
        "T-2",
        "--nota",
        "se destrabo",
    ]);
    assert_eq!(rc, 0, "stdout: {out} stderr: {err}");
    assert!(out.contains("T-2: deferred → closed"), "salida: {out}");
    let filas = g.filas();
    assert!(filas[0][3].starts_with("closed "), "celda: {}", filas[0][3]);
    assert!(
        filas[0][3].contains("reactivado: se destrabo"),
        "celda: {}",
        filas[0][3]
    );
}

#[test]
fn reactivar_deferred_sin_recibos_da_pending() {
    // Replacement: test_status_reactivar.py::test_reactivar_deferred_sin_recibos_da_pending_con_nota_y_cita
    // (sin recibos ni pedidos: deriva pending y escribe la nota).
    let g = Gestion::nueva();
    g.tablero("| T-1 espera | PM-a | — | deferred 2026-11-28 (espera X) | — | — | 2026-11-28 |\n");
    let (rc, out, err) = g.corre(&[
        "reactivar",
        g.dir.to_str().unwrap(),
        "T-1",
        "--nota",
        "se destrabo",
    ]);
    assert_eq!(rc, 0, "stdout: {out} stderr: {err}");
    assert!(out.contains("T-1: deferred → pending"), "salida: {out}");
    let filas = g.filas();
    assert!(
        filas[0][3].starts_with("pending "),
        "celda: {}",
        filas[0][3]
    );
    assert!(
        filas[0][3].contains("reactivado: se destrabo"),
        "celda: {}",
        filas[0][3]
    );
}

#[test]
fn sin_retroceso_sin_repo_omite() {
    // Replacement: freno omitido sin repo git (veredicto `omitido`, rc 0).
    let g = Gestion::nueva();
    g.tablero("| SR-1 x | PM-a | — | pending | — | — | 2026-11-01 |\n");
    let project = g.dir.join("no-repo");
    fs::create_dir_all(&project).unwrap();
    let salida = Command::new(binario())
        .args([
            "status",
            "sin-retroceso",
            project.to_str().unwrap(),
            "abc1234",
            g.dir.join("inbox").to_str().unwrap(),
        ])
        .env("SCRUM_GESTION", &g.dir)
        .output()
        .expect("el binario relay corre");
    assert_eq!(salida.status.code().unwrap_or(-1), 0);
    let texto = String::from_utf8_lossy(&salida.stdout);
    assert!(texto.contains("omitido"), "salida: {texto}");
}
