#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Runner criteria and M-222 cover for the deleted Python tests.
//!
//! Criteria 1-3 of RUST-41 plus one named test per deleted `scripts/`
//! file, pinning what the port proves. What stays in Python (row
//! orchestration, git, config) keeps its remaining tests; the report
//! lists the split per file.

use relay_gate::candados;
use relay_gate::runner;
use relay_gate::verdict;
use relay_gate::{junit, resumen};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

// Criterion 1: a test printing the environment only sees the allowlist.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn entorno_solo_permitido() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let mut entorno = BTreeMap::new();
    entorno.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    entorno.insert("HOME".to_string(), "/hogar".to_string());
    entorno.insert("SECRETO".to_string(), "no-debe-salir".to_string());
    entorno.insert("PYTHONPATH".to_string(), "/otro".to_string());
    let corrida = runner::correr(
        &["sh".to_string(), "-c".to_string(), "env".to_string()],
        &PathBuf::from(base.path()),
        &entorno,
        &["PATH".to_string(), "HOME".to_string()],
        &BTreeMap::new(),
        &tmp,
        Some(30.0),
    )
    .expect("correr");
    assert!(!corrida.expiro);
    assert_eq!(corrida.codigo, Some(0));
    assert!(corrida.salida.contains("PATH=/usr/bin:/bin"));
    assert!(corrida.salida.contains("HOME=/hogar"));
    assert!(corrida
        .salida
        .contains(&format!("TMPDIR={}", tmp.display())));
    assert!(!corrida.salida.contains("SECRETO"));
    assert!(!corrida.salida.contains("PYTHONPATH"));
}

// On Windows the MSVC install roots reach the phase: rustc reads
// `ProgramFiles(x86)` / `ProgramFiles` to locate `vswhere`, and without
// them it falls back to Git Bash's GNU `link` (WIN-TESTS-ENTORNO). Names
// match case-insensitively on both the allowlist and the source map;
// `cmd` is only the probe that prints the phase environment.
#[cfg(windows)]
#[test]
fn entorno_windows_pasa_las_variables_msvc() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let mut entorno = BTreeMap::new();
    entorno.insert("pAtH".to_string(), "marca-path-0417".to_string());
    entorno.insert(
        "sYsTeMrOoT".to_string(),
        "marca-systemroot-0417".to_string(),
    );
    entorno.insert(
        "PROGRAMDATA".to_string(),
        "marca-programdata-0417".to_string(),
    );
    entorno.insert(
        "programfiles".to_string(),
        "marca-programfiles-0417".to_string(),
    );
    entorno.insert(
        "PrOgRaMfIlEs(x86)".to_string(),
        "marca-programfiles-x86-0417".to_string(),
    );
    entorno.insert("SECRETO".to_string(), "marca-secreto-0417".to_string());
    let cmd = std::env::var_os("ComSpec")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".to_string());
    let corrida = runner::correr(
        &[cmd, "/c".to_string(), "set".to_string()],
        &PathBuf::from(base.path()),
        &entorno,
        &[
            "path".to_string(),
            "systemroot".to_string(),
            "programdata".to_string(),
            "programfiles".to_string(),
            "programfiles(x86)".to_string(),
        ],
        &BTreeMap::new(),
        &tmp,
        Some(30.0),
    )
    .expect("correr");
    assert!(!corrida.expiro);
    assert_eq!(corrida.codigo, Some(0), "{}", corrida.salida);
    for marca in [
        "marca-path-0417",
        "marca-systemroot-0417",
        "marca-programdata-0417",
        "marca-programfiles-0417",
        "marca-programfiles-x86-0417",
    ] {
        assert!(
            corrida.salida.contains(marca),
            "{marca} missing: {}",
            corrida.salida
        );
    }
    assert!(
        !corrida.salida.contains("marca-secreto-0417"),
        "{}",
        corrida.salida
    );
    for nombre in [
        "SystemRoot",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
    ] {
        assert!(runner::ENTORNO_SUITE.contains(&nombre), "{nombre}");
    }
}

// Criterion 2: two runs over distinct trees keep separate outputs.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn corridas_distintas_no_se_esperan() {
    let inicio = std::time::Instant::now();
    std::thread::scope(|s| {
        let uno = s.spawn(|| {
            let base = tempdir();
            let tmp = base.path().join("tmp");
            std::fs::create_dir(&tmp).expect("tmp");
            let mut entorno = BTreeMap::new();
            entorno.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
            let corrida = runner::correr(
                &[
                    "sh".to_string(),
                    "-c".to_string(),
                    "echo $TMPDIR; sleep 1".to_string(),
                ],
                &PathBuf::from(base.path()),
                &entorno,
                &["PATH".to_string()],
                &BTreeMap::new(),
                &tmp,
                Some(30.0),
            )
            .expect("uno");
            (corrida, tmp, base)
        });
        let dos = s.spawn(|| {
            let base = tempdir();
            let tmp = base.path().join("tmp");
            std::fs::create_dir(&tmp).expect("tmp");
            let mut entorno = BTreeMap::new();
            entorno.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
            let corrida = runner::correr(
                &[
                    "sh".to_string(),
                    "-c".to_string(),
                    "echo $TMPDIR; sleep 1".to_string(),
                ],
                &PathBuf::from(base.path()),
                &entorno,
                &["PATH".to_string()],
                &BTreeMap::new(),
                &tmp,
                Some(30.0),
            )
            .expect("dos");
            (corrida, tmp, base)
        });
        let ((c1, t1, _b1), (c2, t2, _b2)) = (uno.join().unwrap(), dos.join().unwrap());
        assert!(!c1.expiro && !c2.expiro);
        assert!(c1.salida.contains(&t1.display().to_string()));
        assert!(c2.salida.contains(&t2.display().to_string()));
        assert!(!c1.salida.contains(&t2.display().to_string()));
        assert_ne!(t1, t2);
    });
    assert!(
        inicio.elapsed() < std::time::Duration::from_millis(1700),
        "distinct trees must not wait on each other"
    );
}

const JUNIT_PY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<testsuite tests="2" failures="1" errors="0" skipped="0">
  <testcase classname="scripts.tests.test_x.TestC" name="test_m" time="0.003">
    <failure message="nope">traza</failure>
  </testcase>
  <testcase classname="scripts.tests.test_x.TestC" name="test_ok" time="0.001"/>
</testsuite>
"#;

const JUNIT_NEXTEST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="3" failures="1" errors="0">
  <testsuite name="caja::pruebas" tests="3" failures="1" errors="0">
    <testcase name="ok_uno" classname="caja::pruebas" time="0.010"/>
    <testcase name="mal_dos" classname="caja::pruebas" time="0.020">
      <failure message="assertion failed">traza</failure>
    </testcase>
    <testcase name="salta_tres" classname="caja::pruebas" time="0.000">
      <skipped/>
    </testcase>
  </testsuite>
</testsuites>
"#;

// Criterion 3: python_unittest and nextest JUnit read with the same parser.
#[test]
fn junit_unittest_y_nextest_mismo_parser() {
    let vacio = BTreeSet::new();
    let (py, aviso_py, _) = junit::parse_bytes(JUNIT_PY.as_bytes(), 0.0, &vacio);
    let (nx, aviso_nx, _) = junit::parse_bytes(JUNIT_NEXTEST.as_bytes(), 0.0, &vacio);
    assert_eq!(aviso_py, None);
    assert_eq!(aviso_nx, None);
    let py = py.expect("py");
    let nx = nx.expect("nextest");
    assert_eq!(py.tests, 2);
    assert_eq!(py.fallidos, 1);
    assert_eq!(
        py.nombres,
        vec!["scripts.tests.test_x.TestC > test_m".to_string()]
    );
    assert_eq!(nx.tests, 3);
    assert_eq!(nx.fallidos, 1);
    assert_eq!(nx.saltados, 1);
    assert_eq!(nx.nombres, vec!["caja::pruebas > mal_dos".to_string()]);
}

// M-222 cubre `test_gate_junit_fallos.py` + `test_conteo_canarios.py`:
// names and counts come from the JUnit, and known failures never count.
#[test]
fn cubre_fallos_conocidos_no_cuentan() {
    let conocidos: BTreeSet<String> = ["scripts.tests.test_x.TestC > test_m".to_string()].into();
    let (resumen, aviso, _) = junit::parse_bytes(JUNIT_PY.as_bytes(), 0.0, &conocidos);
    assert_eq!(aviso, None);
    let resumen = resumen.expect("resumen");
    assert_eq!(resumen.fallidos, 0);
    assert_eq!(resumen.fallos, 0);
    assert!(resumen.nombres.is_empty());
    assert_eq!(
        resumen.conocidos,
        vec!["scripts.tests.test_x.TestC > test_m".to_string()]
    );
    let conteo = resumen::count(Some(&resumen)).expect("conteo");
    assert_eq!(conteo.corridos, 2);
    assert!(resumen::failure_names(Some(&resumen)).is_none());
}

// M-222 cubre `test_candados.py` + `test_candados_base_pr.py`: the scan
// half (removed asserts, summary). Base selection stays in the `locks`
// bridge, covered by the remaining entrega tests.
#[test]
fn cubre_candados_escanean_y_resumen() {
    let diff = "diff --git a/scripts/tests/test_x.py b/scripts/tests/test_x.py\n\
                --- a/scripts/tests/test_x.py\n\
                +++ b/scripts/tests/test_x.py\n\
                @@ -1 +1 @@\n\
                -        self.assertEqual(a, b)\n\
                +        self.assertEqual(a, c)\n\
                -    assert y > 0\n";
    let pruebas: BTreeSet<String> = ["scripts/tests/test_x.py".to_string()].into();
    let hallados = candados::borrados_en_diff(diff, "abc", &pruebas);
    assert_eq!(hallados.len(), 2);
    assert_eq!(hallados[0].linea, "self.assertEqual(a, b)");
    assert_eq!(hallados[1].linea, "assert y > 0");
    assert_eq!(
        candados::resumen(&hallados, 3),
        "2 assert borrados en scripts/tests/test_x.py"
    );
}

#[test]
fn resumen_capa_los_ficheros_a_tres_sin_tocar_el_conteo_de_asserts() {
    let mut hallados: Vec<candados::Hallazgo> = Vec::new();
    for (ruta, n) in [
        ("tests/a.py", 3),
        ("tests/b.py", 1),
        ("tests/c.py", 1),
        ("tests/d.py", 1),
        ("tests/e.py", 1),
    ] {
        for i in 0..n {
            hallados.push(candados::Hallazgo {
                referencia: "abc".to_string(),
                ruta: ruta.to_string(),
                linea: format!("assert {i}"),
            });
        }
    }
    assert_eq!(hallados.len(), 7);
    assert_eq!(
        candados::resumen(&hallados, candados::ARCHIVOS_EN_RESUMEN),
        "7 assert borrados en tests/a.py, tests/b.py, tests/c.py y 2 más"
    );
}

fn diff_de_un_archivo(ruta: &str, cuerpo: &str) -> String {
    format!("diff --git a/{ruta} b/{ruta}\n--- a/{ruta}\n+++ b/{ruta}\n{cuerpo}")
}

// BORRAR-FUNCIONES-AL-DUENO (punto 1): la regla pura por casos — borrada,
// movida, renombrada en el bloque, dos quitadas con un nombre nuevo,
// mismo nombre dos veces quitado y una agregado, en archivo de test, con
// atributo de test y solo cambio de firma.
#[test]
fn funciones_borradas_casos_de_la_tabla() {
    let pruebas: BTreeSet<String> = ["tests/test_x.py".to_string()].into();
    let nombres = |diff: &str| {
        candados::funciones_borradas_en_diff(diff, &pruebas)
            .into_iter()
            .map(|f| f.nombre)
            .collect::<Vec<_>>()
    };
    let borrada = diff_de_un_archivo(
        "src/a.rs",
        "@@ -1,2 +1,1 @@\n-fn viejo() {}\n fn queda() {}\n",
    );
    assert_eq!(nombres(&borrada), ["viejo"], "{borrada}");
    let movida = format!(
        "{}{}",
        diff_de_un_archivo(
            "src/a.rs",
            "@@ -1,2 +1,1 @@\n-fn viejo() {}\n fn queda() {}\n"
        ),
        diff_de_un_archivo(
            "src/b.rs",
            "@@ -1,1 +1,2 @@\n fn otro() {}\n+fn viejo() {}\n"
        ),
    );
    assert!(nombres(&movida).is_empty(), "{movida}");
    let renombrada = diff_de_un_archivo(
        "src/a.rs",
        "@@ -1,1 +1,1 @@\n-fn viejo() {}\n+fn nuevo() {}\n",
    );
    assert!(nombres(&renombrada).is_empty(), "{renombrada}");
    let dos_y_una = diff_de_un_archivo(
        "src/a.rs",
        "@@ -1,2 +1,1 @@\n-fn uno() {}\n-fn dos() {}\n+fn tres() {}\n",
    );
    assert_eq!(nombres(&dos_y_una), ["dos"], "{dos_y_una}");
    let doble_quitada = diff_de_un_archivo(
        "src/a.rs",
        "@@ -1,2 +1,1 @@\n-fn repetida() {}\n-fn repetida() {}\n+fn repetida() {}\n",
    );
    assert_eq!(nombres(&doble_quitada), ["repetida"], "{doble_quitada}");
    let en_test = diff_de_un_archivo(
        "tests/test_x.py",
        "@@ -1,2 +1,1 @@\n-def test_viejo():\n def test_queda():\n",
    );
    assert!(nombres(&en_test).is_empty(), "{en_test}");
    let con_atributo = diff_de_un_archivo(
        "src/a.rs",
        "@@ -1,3 +1,1 @@\n-#[test]\n-fn de_prueba() {}\n fn queda() {}\n",
    );
    assert!(nombres(&con_atributo).is_empty(), "{con_atributo}");
    let solo_firma = diff_de_un_archivo(
        "src/a.rs",
        "@@ -1,1 +1,1 @@\n-fn cambia(a: i32) {}\n+fn cambia(a: &str) {}\n",
    );
    assert!(nombres(&solo_firma).is_empty(), "{solo_firma}");
    let firma_y_renombre = diff_de_un_archivo(
        "src/a.rs",
        "@@ -1,2 +1,2 @@\n-fn cambia(a: i32) {}\n-fn viejo() {}\n\
         +fn cambia(a: &str) {}\n+fn nuevo() {}\n",
    );
    assert!(nombres(&firma_y_renombre).is_empty(), "{firma_y_renombre}");
}

#[test]
fn cada_forma_admitida_de_definicion_se_reconoce() {
    let formas = [
        ("fn Alfa() {}", "Alfa"),
        ("pub fn Beta() {}", "Beta"),
        ("pub(crate) async unsafe fn Gamma() {}", "Gamma"),
        ("pub const fn Iota() {}", "Iota"),
        ("def delta():", "delta"),
        ("async def epsilon():", "epsilon"),
        ("func Zeta() {", "Zeta"),
        ("func (s Servidor) Metodo() {", "Metodo"),
        ("function eta() {", "eta"),
        ("export async function theta() {", "theta"),
        ("export async function* Gen() {", "Gen"),
    ];
    for (linea, nombre) in formas {
        let diff = diff_de_un_archivo("src/x.txt", &format!("@@ -1,1 +1,0 @@\n-{linea}\n"));
        let borradas = candados::funciones_borradas_en_diff(&diff, &BTreeSet::new());
        assert_eq!(borradas.len(), 1, "{linea}: {borradas:?}");
        assert_eq!(borradas[0].nombre, nombre, "{linea}");
        assert_eq!(borradas[0].ruta, "src/x.txt", "{linea}");
    }
    // Una expresión con la palabra dentro no es una definición.
    for linea in ["let f = function() {};", "x = fnord(y)"] {
        let diff = diff_de_un_archivo("src/x.txt", &format!("@@ -1,1 +1,0 @@\n-{linea}\n"));
        assert!(
            candados::funciones_borradas_en_diff(&diff, &BTreeSet::new()).is_empty(),
            "{linea}"
        );
    }
}

// M-222 cubre `test_gate_ok_con_fallos.py`: exit 0 with JUnit failures
// is still red, and the count rules it.
#[test]
fn cubre_verde_y_conteo() {
    assert!(verdict::es_verde(
        "ok",
        Some("abc"),
        &[],
        None,
        false,
        false,
        false
    ));
    assert!(verdict::es_verde(
        "ok-incremental",
        Some("abc"),
        &[],
        None,
        false,
        false,
        false
    ));
    assert!(!verdict::es_verde(
        "rojo",
        Some("abc"),
        &[],
        None,
        false,
        false,
        false
    ));
    assert!(!verdict::es_verde(
        "ok",
        None,
        &[],
        None,
        false,
        false,
        false
    ));
    assert!(!verdict::es_verde(
        "ok",
        Some("a"),
        &[],
        None,
        false,
        false,
        true
    ));
    assert!(!verdict::es_verde(
        "ok",
        Some("a"),
        &[],
        Some("completa"),
        true,
        true,
        false
    ));
    assert!(verdict::cuenta_con_fallos(1, 0));
    assert!(verdict::cuenta_con_fallos(0, 1));
    assert!(!verdict::cuenta_con_fallos(0, 0));
}

// M-222 cubre `test_gate_rojo_con_causa.py` +
// `test_rojo_incremental_mudo.py`: every red keeps a legible cause,
// at most three tests.
#[test]
fn cubre_detalle_rojo_acotado() {
    let detalle = verdict::detalle_rechazo(
        1,
        &[
            "a".to_string(),
            "b".to_string(),
            "c".to_string(),
            "d".to_string(),
        ],
        false,
        Some("cargo fmt --check"),
    );
    assert_eq!(
        detalle,
        "gate rechazado (1); se conserva el worktree; tests fallidos: a, b, c"
    );
    assert_eq!(
        verdict::detalle_rechazo(2, &[], true, None),
        "gate incremental rechazado (2); se conserva el worktree"
    );
    let salida = "4638 tests ok\n[fase-roja] cargo fmt --check\nDiff in x.rs\n";
    assert_eq!(
        verdict::detalle_rechazo(1, &[], true, verdict::fase_roja(salida)),
        "gate incremental rechazado (1); se conserva el worktree; fase roja: cargo fmt --check"
    );
}

// M-222 cubre `test_gate_fases.py` (row carries the real run output)
// through the bounded run itself.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn cubre_corrida_devuelve_salida_y_codigo() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let corrida = runner::correr(
        &[
            "sh".to_string(),
            "-c".to_string(),
            "echo hola; exit 3".to_string(),
        ],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(30.0),
    )
    .expect("correr");
    assert_eq!(corrida.codigo, Some(3));
    assert!(corrida.salida.contains("hola"));
    assert!(!corrida.expiro);
}

// The timeout kills the child and the gate stays red.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn cubre_corrida_con_tope_expira() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let corrida = runner::correr(
        &["sh".to_string(), "-c".to_string(), "sleep 30".to_string()],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(1.0),
    )
    .expect("correr");
    assert!(corrida.expiro);
}

// Missing JUnit is a notice, never a verdict (`test_junit_obligatorio`).
#[test]
fn cubre_junit_ausente_es_aviso() {
    let base = tempdir();
    let (resumen, aviso, _) =
        junit::parse_file(&base.path().join("no-existe.xml"), 0.0, &BTreeSet::new())
            .expect("parse_file");
    assert_eq!(resumen, None);
    assert_eq!(aviso.as_deref(), Some("junit declarado y no generado"));
}

// R2 (G-2729, `test_entrega_atrasada_guarda_merge_base_no_tip`): partial
// summaries (no `conocidos`/`errores_mensajes`, like the gate row mock)
// parse, as the Python reader tolerated them.
#[test]
fn cubre_resumen_parcial_cuenta() {
    let resumen: junit::Summary = serde_json::from_value(serde_json::json!({
        "tests": 10, "fallos": 0, "fallidos": 0, "errores": 0,
        "saltados": 0, "nombres": [], "flaky": 0, "lentos": []
    }))
    .expect("resumen parcial");
    let conteo = resumen::count(Some(&resumen)).expect("conteo");
    assert_eq!((conteo.corridos, conteo.fallidos), (10, 0));
    assert_eq!(resumen::failure_names(Some(&resumen)), None);
}

// R2 (G-2729, `test_gate_colgado_rojo_en_segundos_sin_huerfanos_ni_cache`):
// the timeout kills the whole group: grandchildren die too, red in seconds.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn cubre_tope_mata_grupo_sin_huerfanos() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let inicio = std::time::Instant::now();
    let corrida = runner::correr(
        &[
            "sh".to_string(),
            "-c".to_string(),
            "echo $$; sleep 30 & echo $!; wait".to_string(),
        ],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(1.0),
    )
    .expect("correr");
    assert!(corrida.expiro);
    assert!(inicio.elapsed() < std::time::Duration::from_secs(20));
    let mut lineas = corrida.salida.lines();
    let pids: Vec<i32> = [lineas.next().unwrap_or(""), lineas.next().unwrap_or("")]
        .iter()
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    assert_eq!(pids.len(), 2);
    for pid in pids {
        assert!(
            !relay_core::proceso::viva(pid),
            "pid {pid} outlived the sweep"
        );
    }
}

// R2 (G-2729, `test_hijo_en_sesion_propia_rojo_en_tope_mas_10`): a setsid
// child is still the shell's child, so the tree sweep kills it with the
// rest: red well under timeout + margin, no hang.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn cubre_hijo_sesion_propia_no_cuelga() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let inicio = std::time::Instant::now();
    let corrida = runner::correr(
        &[
            "sh".to_string(),
            "-c".to_string(),
            "python3 -c 'import os,time; os.setsid(); time.sleep(30)' & sleep 30".to_string(),
        ],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(1.0),
    )
    .expect("correr");
    let duracion = inicio.elapsed();
    assert!(corrida.expiro);
    assert!(duracion < std::time::Duration::from_secs(12));
}

// R2: a fully reparented orphan (double fork) holding stdout does not hang
// the gate: the reader join is bounded, like the second
// `communicate(timeout=5)` before it (this orphan prints nothing).
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn cubre_huerfano_reparentado_descarta_salida() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let inicio = std::time::Instant::now();
    let corrida = runner::correr(
        &[
            "sh".to_string(),
            "-c".to_string(),
            "python3 -c 'import os,time; c=os.fork(); (os.setsid(), os.fork() or time.sleep(25), os._exit(0)) if c==0 else None' & sleep 25".to_string(),
        ],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(1.0),
    )
    .expect("correr");
    let duracion = inicio.elapsed();
    assert!(corrida.expiro);
    assert_eq!(corrida.salida, "");
    assert!(duracion < std::time::Duration::from_secs(12));
}

// R2 (G-2729, `test_hijo_en_sesion_propia_rojo_en_tope_mas_10`):
// fractional timeouts expire on time, not on the 900 s default.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn cubre_tope_fraccionado_expira() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let inicio = std::time::Instant::now();
    let corrida = runner::correr(
        &["sh".to_string(), "-c".to_string(), "sleep 30".to_string()],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(0.1),
    )
    .expect("correr");
    assert!(corrida.expiro);
    assert!(inicio.elapsed() < std::time::Duration::from_secs(5));
}

// M-6490: a removed assert with a multi-byte char (`·`) right before a byte the
// scanner probes used to panic slicing the `str` mid-char (rc=101 in costos #383).
#[test]
fn candados_multibyte_no_panic() {
    let diff = "diff --git a/scripts/tests/test_x.py b/scripts/tests/test_x.py\n\
                --- a/scripts/tests/test_x.py\n\
                +++ b/scripts/tests/test_x.py\n\
                @@ -1 +1 @@\n\
                -        expect(page.getByText('OT 81 · Motor listo para cotizar')).toBeVisible()\n\
                -    titulo = 'ñ·é'\n";
    let pruebas: BTreeSet<String> = ["scripts/tests/test_x.py".to_string()].into();
    let hallados = candados::borrados_en_diff(diff, "abc", &pruebas);
    assert_eq!(hallados.len(), 1);
    assert_eq!(
        hallados[0].linea,
        "expect(page.getByText('OT 81 · Motor listo para cotizar')).toBeVisible()"
    );
}

// GATE-HANG-TRACE: what a run printed before the timeout survives the kill,
// even when an orphan keeps stdout open: the hung test is named in the log.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn tope_conserva_la_salida_parcial_con_huerfano() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let corrida = runner::correr(
        &[
            "sh".to_string(),
            "-c".to_string(),
            "echo antes-del-cuelgue; echo traza >&2; python3 -c 'import os,time; c=os.fork(); (os.setsid(), os.fork() or time.sleep(25), os._exit(0)) if c==0 else None' & sleep 25".to_string(),
        ],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(1.0),
    )
    .expect("correr");
    assert!(corrida.expiro);
    assert!(
        corrida.salida.contains("antes-del-cuelgue"),
        "{}",
        corrida.salida
    );
    assert!(corrida.salida.contains("traza"), "{}", corrida.salida);
}

// GATE-LOG-IN-ORDER: a phase that writes stderr and then stdout (cargo's
// build noise, then a `cargo fmt --check` diff) keeps that order, so the
// failing output ends the log instead of sitting above every stderr line.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn stdout_after_stderr_stays_after_it() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let corrida = runner::correr(
        &[
            "sh".to_string(),
            "-c".to_string(),
            "echo noise >&2; sleep 0.2; echo diff-at-the-end".to_string(),
        ],
        &PathBuf::from(base.path()),
        &BTreeMap::new(),
        &[],
        &BTreeMap::new(),
        &tmp,
        Some(30.0),
    )
    .expect("correr");
    let ruido = corrida.salida.find("noise").expect("stderr kept");
    let diff = corrida.salida.find("diff-at-the-end").expect("stdout kept");
    assert!(ruido < diff, "out of order: {:?}", corrida.salida);
}

// COLA-UNA-PUERTA: a running gate is followed in its queue row's log; the
// phase header and both streams land there as they arrive, not at the end.
#[cfg(unix)] // sh trampoline: Windows has no sh (WIN-CI-BLOQUEANTE)
#[test]
fn a_gate_phase_streams_to_the_live_log_while_it_runs() {
    let base = tempdir();
    let tmp = base.path().join("tmp");
    std::fs::create_dir(&tmp).expect("tmp");
    let log = base.path().join("G-1.log");
    std::env::set_var(runner::EN_VIVO, &log);
    let mut entorno = BTreeMap::new();
    entorno.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    runner::anotar_en_vivo("[gate] fase 1/1: echo");
    let corrida = runner::correr(
        &[
            "sh".into(),
            "-c".into(),
            "echo fuera; echo error >&2".into(),
        ],
        base.path(),
        &entorno,
        &["PATH".to_string()],
        &BTreeMap::new(),
        &tmp,
        Some(30.0),
    )
    .expect("corre");
    assert_eq!(corrida.codigo, Some(0));
    let vivo = std::fs::read_to_string(&log).expect("live log");
    for linea in ["[gate] fase 1/1: echo", "fuera", "error"] {
        assert!(vivo.contains(linea), "{linea} missing in {vivo:?}");
    }
}
