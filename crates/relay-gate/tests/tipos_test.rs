//! `tipos_test` (D-334): rojo/verde por regla, con un caso por lenguaje
//! (`.rs`, `.py`, `.ts`, `.js`). Cada diff es existente salvo que la regla 1
//! exija un archivo nuevo; así las reglas no se pisan entre sí.

#![allow(clippy::unwrap_used)]

use relay_gate::tipos_test::revisar;

fn con(rutas: &[&str]) -> Vec<String> {
    rutas.iter().map(|s| (*s).to_string()).collect()
}

// Regla 1: archivo de test nuevo sin módulo par.

const NUEVO_SIN_PAR: &str = "diff --git a/tests/test_caso.py b/tests/test_caso.py\n\
 new file mode 100644\n\
 index 0000000..3b18e51\n\
 --- /dev/null\n\
 +++ b/tests/test_caso.py\n\
 @@ -0,0 +1,2 @@\n\
 +def test_caso():\n\
 +    assert True\n";

#[test]
fn tipos_test_r1_sin_par_rechaza() {
    let fuera = revisar(NUEVO_SIN_PAR, &con(&["tests/test_caso.py"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 1);
    assert_eq!(fuera[0].archivo, "tests/test_caso.py");
    assert_eq!(fuera[0].linea, 1);
    assert!(
        fuera[0].mensaje.contains("tests/test_caso.py:1"),
        "{}",
        fuera[0].mensaje
    );
    assert!(
        fuera[0].mensaje.contains("contrato"),
        "{}",
        fuera[0].mensaje
    );
}

const NUEVO_CON_PAR: &str = "diff --git a/src/contrato.py b/src/contrato.py\n\
 index 1111111..2222222 100644\n\
 --- a/src/contrato.py\n\
 +++ b/src/contrato.py\n\
 @@ -1,2 +1,3 @@\n\
  x = 1\n\
 +y = 2\n\
 diff --git a/tests/test_caso.py b/tests/test_caso.py\n\
 new file mode 100644\n\
 index 0000000..3b18e51\n\
 --- /dev/null\n\
 +++ b/tests/test_caso.py\n\
 @@ -0,0 +1,2 @@\n\
 +def test_caso():\n\
 +    assert True\n";

#[test]
fn tipos_test_r1_con_par_pasa() {
    let fuera = revisar(
        NUEVO_CON_PAR,
        &con(&["src/contrato.py", "tests/test_caso.py"]),
    );
    assert!(fuera.is_empty(), "{fuera:?}");
}

const NUEVO_SOLO_NO_TEST: &str = "diff --git a/src/solo.py b/src/solo.py\n\
 new file mode 100644\n\
 index 0000000..3b18e51\n\
 --- /dev/null\n\
 +++ b/src/solo.py\n\
 @@ -0,0 +1,1 @@\n\
 +y = 2\n";

#[test]
fn tipos_test_r1_no_test_pasa() {
    let fuera = revisar(NUEVO_SOLO_NO_TEST, &con(&["src/solo.py"]));
    assert!(fuera.is_empty(), "{fuera:?}");
}

// Regla 2: nombre con id de incidente, un rojo por lenguaje.

#[test]
fn tipos_test_r2_rs_rechaza() {
    let diff = "diff --git a/src/web.rs b/src/web.rs\n\
 index 1111111..2222222 100644\n\
 --- a/src/web.rs\n\
 +++ b/src/web.rs\n\
 @@ -10,2 +10,3 @@\n\
  fn vieja() {}\n\
 +fn corrige() {} // M-452\n\
  fn otra() {}\n";
    let fuera = revisar(diff, &con(&["src/web.rs"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 2);
    assert_eq!(fuera[0].archivo, "src/web.rs");
    assert_eq!(fuera[0].linea, 11);
    assert!(fuera[0].mensaje.contains("M-452"), "{}", fuera[0].mensaje);
    assert!(fuera[0].mensaje.contains("commit"), "{}", fuera[0].mensaje);
}

#[test]
fn tipos_test_r2_py_rechaza() {
    let diff = "diff --git a/scripts/puente.py b/scripts/puente.py\n\
 index 1111111..2222222 100644\n\
 --- a/scripts/puente.py\n\
 +++ b/scripts/puente.py\n\
 @@ -4,1 +4,2 @@\n\
  def vieja():\n\
 +def test_nuevo(self):  # CAL-12\n";
    let fuera = revisar(diff, &con(&["scripts/puente.py"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 2);
    assert_eq!(fuera[0].archivo, "scripts/puente.py");
    assert_eq!(fuera[0].linea, 5);
    assert!(fuera[0].mensaje.contains("CAL-12"), "{}", fuera[0].mensaje);
}

#[test]
fn tipos_test_r2_ts_rechaza() {
    let diff = "diff --git a/web/ruta.ts b/web/ruta.ts\n\
 index 1111111..2222222 100644\n\
 --- a/web/ruta.ts\n\
 +++ b/web/ruta.ts\n\
 @@ -1,1 +1,2 @@\n\
  const x = 1;\n\
 +test('M-7 corrige el desborde', () => {\n";
    let fuera = revisar(diff, &con(&["web/ruta.ts"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 2);
    assert_eq!(fuera[0].linea, 2);
}

#[test]
fn tipos_test_r2_js_rechaza() {
    let diff = "diff --git a/web/cola.js b/web/cola.js\n\
 index 1111111..2222222 100644\n\
 --- a/web/cola.js\n\
 +++ b/web/cola.js\n\
 @@ -2,1 +2,2 @@\n\
  const x = 1;\n\
 +it('D-7 rechaza sin motivo', () => {\n";
    let fuera = revisar(diff, &con(&["web/cola.js"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 2);
    assert_eq!(fuera[0].linea, 3);
}

#[test]
fn tipos_test_r2_sin_id_pasa() {
    let diff = "diff --git a/src/a.rs b/src/a.rs\n\
 index 1111111..2222222 100644\n\
 --- a/src/a.rs\n\
 +++ b/src/a.rs\n\
 @@ -1,1 +1,2 @@\n\
  fn vieja() {}\n\
 +fn corrige_desborde() {}\n\
 diff --git a/s/b.py b/s/b.py\n\
 index 1111111..2222222 100644\n\
 --- a/s/b.py\n\
 +++ b/s/b.py\n\
 @@ -1,1 +1,2 @@\n\
  x = 1\n\
 +def test_corrige_desborde():\n\
 diff --git a/w/c.ts b/w/c.ts\n\
 index 1111111..2222222 100644\n\
 --- a/w/c.ts\n\
 +++ b/w/c.ts\n\
 @@ -1,1 +1,2 @@\n\
  const x = 1;\n\
 +test('corrige el desborde', () => {\n\
 diff --git a/w/d.js b/w/d.js\n\
 index 1111111..2222222 100644\n\
 --- a/w/d.js\n\
 +++ b/w/d.js\n\
 @@ -1,1 +1,2 @@\n\
  const x = 1;\n\
 +it('rechaza sin motivo', () => {\n\
 diff --git a/src/e.rs b/src/e.rs\n\
 index 1111111..2222222 100644\n\
 --- a/src/e.rs\n\
 +++ b/src/e.rs\n\
 @@ -1,1 +1,2 @@\n\
  fn vieja() {}\n\
 +fn mira() {} // ver M, el id va en el commit\n";
    let fuera = revisar(
        diff,
        &con(&["src/a.rs", "s/b.py", "w/c.ts", "w/d.js", "src/e.rs"]),
    );
    assert!(fuera.is_empty(), "{fuera:?}");
}

// Regla 3: sleep o subproceso en un unitario, un rojo por lenguaje.

#[test]
fn tipos_test_r3_rs_rechaza() {
    let diff = "diff --git a/crates/x/unit/cache.rs b/crates/x/unit/cache.rs\n\
 index 1111111..2222222 100644\n\
 --- a/crates/x/unit/cache.rs\n\
 +++ b/crates/x/unit/cache.rs\n\
 @@ -1,2 +1,3 @@\n\
  fn vieja() {}\n\
 +    std::thread::sleep(std::time::Duration::from_millis(10));\n\
  fn otra() {}\n";
    let fuera = revisar(diff, &con(&["crates/x/unit/cache.rs"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 3);
    assert_eq!(fuera[0].linea, 2);
    assert!(
        fuera[0].mensaje.contains("thread::sleep"),
        "{}",
        fuera[0].mensaje
    );
    assert!(
        fuera[0].mensaje.contains("unitario"),
        "{}",
        fuera[0].mensaje
    );
}

#[test]
fn tipos_test_r3_py_rechaza() {
    let diff = "diff --git a/tests/unit/test_cache.py b/tests/unit/test_cache.py\n\
 index 1111111..2222222 100644\n\
 --- a/tests/unit/test_cache.py\n\
 +++ b/tests/unit/test_cache.py\n\
 @@ -3,1 +3,2 @@\n\
      x = 1\n\
 +    time.sleep(1)\n";
    let fuera = revisar(diff, &con(&["tests/unit/test_cache.py"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 3);
    assert_eq!(fuera[0].linea, 4);
}

#[test]
fn tipos_test_r3_ts_rechaza() {
    let diff = "diff --git a/web/src/unit/reintento.spec.ts b/web/src/unit/reintento.spec.ts\n\
 index 1111111..2222222 100644\n\
 --- a/web/src/unit/reintento.spec.ts\n\
 +++ b/web/src/unit/reintento.spec.ts\n\
 @@ -1,1 +1,2 @@\n\
  import { x } from './x';\n\
 +import { exec } from 'child_process';\n";
    let fuera = revisar(diff, &con(&["web/src/unit/reintento.spec.ts"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 3);
    assert_eq!(fuera[0].linea, 2);
}

#[test]
fn tipos_test_r3_js_rechaza() {
    let diff = "diff --git a/lib/unit/cola.test.js b/lib/unit/cola.test.js\n\
 index 1111111..2222222 100644\n\
 --- a/lib/unit/cola.test.js\n\
 +++ b/lib/unit/cola.test.js\n\
 @@ -5,1 +5,2 @@\n\
    const x = 1;\n\
 +  child_process.exec('ls', cb);\n";
    let fuera = revisar(diff, &con(&["lib/unit/cola.test.js"]));
    assert_eq!(fuera.len(), 1, "{fuera:?}");
    assert_eq!(fuera[0].regla, 3);
    assert_eq!(fuera[0].linea, 6);
}

#[test]
fn tipos_test_r3_limpio_pasa() {
    let diff = "diff --git a/tests/unit/test_cache.py b/tests/unit/test_cache.py\n\
 index 1111111..2222222 100644\n\
 --- a/tests/unit/test_cache.py\n\
 +++ b/tests/unit/test_cache.py\n\
 @@ -1,1 +1,2 @@\n\
  x = 1\n\
 +    assert x == 1\n\
 diff --git a/src/e2e/flujo.rs b/src/e2e/flujo.rs\n\
 index 1111111..2222222 100644\n\
 --- a/src/e2e/flujo.rs\n\
 +++ b/src/e2e/flujo.rs\n\
 @@ -1,1 +1,2 @@\n\
  fn vieja() {}\n\
 +    std::thread::sleep(std::time::Duration::from_millis(10));\n\
 diff --git a/tests/unit/otro_test.rs b/tests/unit/otro_test.rs\n\
 index 1111111..2222222 100644\n\
 --- a/tests/unit/otro_test.rs\n\
 +++ b/tests/unit/otro_test.rs\n\
 @@ -1,1 +1,2 @@\n\
  fn vieja() {}\n\
 +    let execution = contar();\n";
    let fuera = revisar(
        diff,
        &con(&[
            "tests/unit/test_cache.py",
            "src/e2e/flujo.rs",
            "tests/unit/otro_test.rs",
        ]),
    );
    assert!(fuera.is_empty(), "{fuera:?}");
}
