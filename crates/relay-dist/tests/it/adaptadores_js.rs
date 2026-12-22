//! Every JavaScript file the adapters ship parses as an ES module.
//!
//! `adapters/opencode/inbox.js` once carried an `export` inside a
//! function body: the harness logged «failed to load plugin» and went on
//! without it, so idle sessions lost their open commitments for days
//! while every Rust test stayed green.

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Compiles each argument as an ES module without linking or running it,
/// and prints one line per file that does not parse.
const PARSE_ALL: &str = r#"
const { readFileSync } = require("node:fs");
const { SourceTextModule } = require("node:vm");
for (const file of process.argv.slice(1)) {
  try { new SourceTextModule(readFileSync(file, "utf8"), { identifier: file }); }
  catch (e) { console.log(`${file}: ${e.message}`); }
}
"#;

/// The files that do not parse, one line each with the parser's message.
/// One `node` for the whole list: a process per file took six seconds.
fn broken(files: &[PathBuf]) -> String {
    let out = Command::new("node")
        .args([
            "--no-warnings",
            "--experimental-vm-modules",
            "-e",
            PARSE_ALL,
        ])
        .arg("--")
        .args(files)
        .output()
        .expect("`node` on PATH: the adapters are JavaScript");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `.js` files under `dir`, tests included.
fn js_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("adapters listing") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            js_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "js") {
            out.push(path);
        }
    }
}

#[test]
fn every_adapter_script_parses_as_a_module() {
    let adapters = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let mut files = Vec::new();
    js_files(&adapters, &mut files);
    assert!(
        files.iter().any(|f| f.ends_with("opencode/inbox.js")),
        "the listing reaches the opencode plugins: {files:?}"
    );
    assert_eq!(broken(&files), "");
}

#[test]
fn an_export_inside_a_function_is_rejected() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bad = tmp.path().join("bad.js");
    std::fs::write(&bad, "export function a() {\nexport function b() {}\n}\n").expect("fixture");
    let detail = broken(&[bad]);
    assert!(detail.contains("Unexpected token 'export'"), "{detail}");
}
