//! `tipos_test` (D-334): red/green per rule, with one case per language
//! (`.rs`, `.py`, `.ts`, `.js`). Each diff is on an existing file unless
//! rule 1 needs a new file; that keeps the rules from stepping on each other.

#![allow(clippy::unwrap_used)]

use relay_gate::tipos_test::check;

fn to_strings(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|s| (*s).to_string()).collect()
}

// Rule 1: new test file without a paired module.

const NEW_WITHOUT_PAIR: &str = "diff --git a/tests/test_caso.py b/tests/test_caso.py\n\
 new file mode 100644\n\
 index 0000000..3b18e51\n\
 --- /dev/null\n\
 +++ b/tests/test_caso.py\n\
 @@ -0,0 +1,2 @@\n\
 +def test_caso():\n\
 +    assert True\n";

#[test]
fn test_types_r1_lone_new_rejects() {
    let out = check(NEW_WITHOUT_PAIR, &to_strings(&["tests/test_caso.py"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 1);
    assert_eq!(out[0].path, "tests/test_caso.py");
    assert_eq!(out[0].line, 1);
    assert!(
        out[0].message.contains("tests/test_caso.py:1"),
        "{}",
        out[0].message
    );
    assert!(out[0].message.contains("contract"), "{}", out[0].message);
}

const NEW_WITH_PAIR: &str = "diff --git a/src/contrato.py b/src/contrato.py\n\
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
fn test_types_r1_paired_new_passes() {
    let out = check(
        NEW_WITH_PAIR,
        &to_strings(&["src/contrato.py", "tests/test_caso.py"]),
    );
    assert!(out.is_empty(), "{out:?}");
}

const NEW_NON_TEST_ONLY: &str = "diff --git a/src/solo.py b/src/solo.py\n\
 new file mode 100644\n\
 index 0000000..3b18e51\n\
 --- /dev/null\n\
 +++ b/src/solo.py\n\
 @@ -0,0 +1,1 @@\n\
 +y = 2\n";

#[test]
fn test_types_r1_non_test_passes() {
    let out = check(NEW_NON_TEST_ONLY, &to_strings(&["src/solo.py"]));
    assert!(out.is_empty(), "{out:?}");
}

// Rule 2: name with incident id, one red per language.

#[test]
fn test_types_r2_rs_rejects() {
    let diff = "diff --git a/src/web.rs b/src/web.rs\n\
 index 1111111..2222222 100644\n\
 --- a/src/web.rs\n\
 +++ b/src/web.rs\n\
 @@ -10,2 +10,3 @@\n\
  fn vieja() {}\n\
 +fn corrige() {} // M-452\n\
  fn otra() {}\n";
    let out = check(diff, &to_strings(&["src/web.rs"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 2);
    assert_eq!(out[0].path, "src/web.rs");
    assert_eq!(out[0].line, 11);
    assert!(out[0].message.contains("M-452"), "{}", out[0].message);
    assert!(out[0].message.contains("commit"), "{}", out[0].message);
}

#[test]
fn test_types_r2_py_rejects() {
    let diff = "diff --git a/scripts/puente.py b/scripts/puente.py\n\
 index 1111111..2222222 100644\n\
 --- a/scripts/puente.py\n\
 +++ b/scripts/puente.py\n\
 @@ -4,1 +4,2 @@\n\
  def vieja():\n\
 +def test_nuevo(self):  # CAL-12\n";
    let out = check(diff, &to_strings(&["scripts/puente.py"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 2);
    assert_eq!(out[0].path, "scripts/puente.py");
    assert_eq!(out[0].line, 5);
    assert!(out[0].message.contains("CAL-12"), "{}", out[0].message);
}

#[test]
fn test_types_r2_ts_rejects() {
    let diff = "diff --git a/web/ruta.ts b/web/ruta.ts\n\
 index 1111111..2222222 100644\n\
 --- a/web/ruta.ts\n\
 +++ b/web/ruta.ts\n\
 @@ -1,1 +1,2 @@\n\
  const x = 1;\n\
 +test('M-7 corrige el desborde', () => {\n";
    let out = check(diff, &to_strings(&["web/ruta.ts"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 2);
    assert_eq!(out[0].line, 2);
}

#[test]
fn test_types_r2_js_rejects() {
    let diff = "diff --git a/web/cola.js b/web/cola.js\n\
 index 1111111..2222222 100644\n\
 --- a/web/cola.js\n\
 +++ b/web/cola.js\n\
 @@ -2,1 +2,2 @@\n\
  const x = 1;\n\
 +it('D-7 rechaza sin motivo', () => {\n";
    let out = check(diff, &to_strings(&["web/cola.js"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 2);
    assert_eq!(out[0].line, 3);
}

#[test]
fn test_types_r2_clean_passes() {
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
    let out = check(
        diff,
        &to_strings(&["src/a.rs", "s/b.py", "w/c.ts", "w/d.js", "src/e.rs"]),
    );
    assert!(out.is_empty(), "{out:?}");
}

// Rule 3: sleep or subprocess in a unitary path, one red per language.

#[test]
fn test_types_r3_rs_rejects() {
    let diff = "diff --git a/crates/x/unit/cache.rs b/crates/x/unit/cache.rs\n\
 index 1111111..2222222 100644\n\
 --- a/crates/x/unit/cache.rs\n\
 +++ b/crates/x/unit/cache.rs\n\
 @@ -1,2 +1,3 @@\n\
  fn vieja() {}\n\
 +    std::thread::sleep(std::time::Duration::from_millis(10));\n\
  fn otra() {}\n";
    let out = check(diff, &to_strings(&["crates/x/unit/cache.rs"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 3);
    assert_eq!(out[0].line, 2);
    assert!(
        out[0].message.contains("thread::sleep"),
        "{}",
        out[0].message
    );
    assert!(out[0].message.contains("unitary"), "{}", out[0].message);
}

#[test]
fn test_types_r3_py_rejects() {
    let diff = "diff --git a/tests/unit/test_cache.py b/tests/unit/test_cache.py\n\
 index 1111111..2222222 100644\n\
 --- a/tests/unit/test_cache.py\n\
 +++ b/tests/unit/test_cache.py\n\
 @@ -3,1 +3,2 @@\n\
      x = 1\n\
 +    time.sleep(1)\n";
    let out = check(diff, &to_strings(&["tests/unit/test_cache.py"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 3);
    assert_eq!(out[0].line, 4);
}

#[test]
fn test_types_r3_ts_rejects() {
    let diff = "diff --git a/web/src/unit/reintento.spec.ts b/web/src/unit/reintento.spec.ts\n\
 index 1111111..2222222 100644\n\
 --- a/web/src/unit/reintento.spec.ts\n\
 +++ b/web/src/unit/reintento.spec.ts\n\
 @@ -1,1 +1,2 @@\n\
  import { x } from './x';\n\
 +import { exec } from 'child_process';\n";
    let out = check(diff, &to_strings(&["web/src/unit/reintento.spec.ts"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 3);
    assert_eq!(out[0].line, 2);
}

#[test]
fn test_types_r3_js_rejects() {
    let diff = "diff --git a/lib/unit/cola.test.js b/lib/unit/cola.test.js\n\
 index 1111111..2222222 100644\n\
 --- a/lib/unit/cola.test.js\n\
 +++ b/lib/unit/cola.test.js\n\
 @@ -5,1 +5,2 @@\n\
    const x = 1;\n\
 +  child_process.exec('ls', cb);\n";
    let out = check(diff, &to_strings(&["lib/unit/cola.test.js"]));
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].rule, 3);
    assert_eq!(out[0].line, 6);
}

#[test]
fn test_types_r3_clean_passes() {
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
    let out = check(
        diff,
        &to_strings(&[
            "tests/unit/test_cache.py",
            "src/e2e/flujo.rs",
            "tests/unit/otro_test.rs",
        ]),
    );
    assert!(out.is_empty(), "{out:?}");
}
