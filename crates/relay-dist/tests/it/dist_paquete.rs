//! `dist build --binario` release tarball (RELEASE-PAQUETE-COMPLETO):
//! the installed-skill tree with `bin/relay`, and nothing else — no
//! Rust sources, tests, `.agent-relay/` or machine data. Fixture names
//! are invented; the shape mirrors a skill checkout.

#![allow(clippy::expect_used)]

use relay_dist::paquete;
use std::path::Path;

fn repo_demo() -> tempfile::TempDir {
    repo_demo_en(true)
}

fn repo_demo_en(con_templates: bool) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    for d in [
        "adapters",
        "adapters/demo",
        "adapters/demo/tests",
        "references",
        "templates",
        "schemas",
        ".claude-plugin",
        ".agent-relay",
        "crates/demo/src",
        "scripts",
        "tests",
    ] {
        std::fs::create_dir_all(dir.join(d)).expect("mkdir");
    }
    let _ = relay_core::testkit::git::init(dir, "SKILL.md", "# demo skill\n").expect("repo");
    // Untracked marker, like the real workspace manifest.
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    let mut ficheros = vec![
        ("LICENSE", "MIT\n"),
        ("README.md", "# demo\n"),
        ("adapters/demo/adapter.toml", "name = \"demo\"\n"),
        ("adapters/demo/hook.js", "export default 1\n"),
        ("adapters/demo/extra.test.js", "test(1)\n"),
        ("adapters/demo/tests/t.js", "test(2)\n"),
        ("references/guia.md", "# guía\n"),
        ("schemas/demo.v1.json", "{}\n"),
        (".claude-plugin/marketplace.json", "{}\n"),
        ("crates/demo/src/lib.rs", "pub fn x() {}\n"),
        ("scripts/demo.py", "X = 1\n"),
        ("tests/demo.rs", "fn t() {}\n"),
        (".agent-relay/proyecto.toml", "skill_min = \"0.1.0\"\n"),
    ];
    if con_templates {
        ficheros.push(("templates/PLANTILLA.md", "# plantilla\n"));
    }
    for (archivo, contenido) in ficheros {
        relay_core::testkit::git::commit_file(dir, archivo, contenido, "suma").expect("cometer");
    }
    tmp
}

fn binario_demo(dir: &Path) -> std::path::PathBuf {
    let ruta = dir.join("relay-falso");
    std::fs::write(&ruta, b"#!/bin/sh\necho demo\n").expect("binario falso");
    ruta
}

/// Inflates our gzip (stored blocks only) and checks the trailer.
fn descomprimir(gz: &[u8]) -> Vec<u8> {
    assert_eq!(&gz[..3], b"\x1f\x8b\x08", "magic gzip");
    assert_eq!(gz[3], 0, "sin campos extra");
    let mut fuera = Vec::new();
    let mut p = 10;
    loop {
        let cabecera = gz[p];
        let ultimo = cabecera & 1 == 1;
        assert_eq!((cabecera >> 1) & 3, 0, "bloque almacenado");
        let largo = u16::from_le_bytes([gz[p + 1], gz[p + 2]]) as usize;
        let negado = u16::from_le_bytes([gz[p + 3], gz[p + 4]]);
        assert_eq!(negado, !(largo as u16), "LEN/NLEN");
        fuera.extend_from_slice(&gz[p + 5..p + 5 + largo]);
        p += 5 + largo;
        if ultimo {
            break;
        }
    }
    let isize_esperado = u32::from_le_bytes([gz[p + 4], gz[p + 5], gz[p + 6], gz[p + 7]]);
    assert_eq!(isize_esperado as usize, fuera.len(), "ISIZE del trailer");
    fuera
}

fn octal(campo: &[u8]) -> u32 {
    let texto = String::from_utf8_lossy(campo);
    let digitos = texto.trim_matches('\0').trim();
    u32::from_str_radix(digitos, 8).expect("octal")
}

/// `(nombre, modo, contenido)` of every tar entry, files and dirs.
fn entradas(tar: &[u8]) -> Vec<(String, u32, Vec<u8>)> {
    let mut fuera = Vec::new();
    let mut p = 0;
    while p + 512 <= tar.len() {
        let bloque = &tar[p..p + 512];
        if bloque.iter().all(|b| *b == 0) {
            break;
        }
        let crudo = String::from_utf8_lossy(&bloque[..100]);
        let nombre = crudo.trim_matches('\0').to_string();
        let prefijo = String::from_utf8_lossy(&bloque[345..500]);
        let prefijo = prefijo.trim_matches('\0');
        let nombre = if prefijo.is_empty() {
            nombre
        } else {
            format!("{prefijo}/{nombre}")
        };
        let modo = octal(&bloque[100..108]);
        let tamano = octal(&bloque[124..136]) as usize;
        let contenido = if bloque[156] == b'5' {
            Vec::new()
        } else {
            tar[p + 512..p + 512 + tamano].to_vec()
        };
        fuera.push((nombre, modo, contenido));
        p += 512 + tamano.div_ceil(512) * 512;
    }
    fuera
}

#[test]
fn paquete_arme_la_estructura_de_la_skill_y_excluye_lo_demas() {
    let tmp = repo_demo();
    let binario = binario_demo(tmp.path());
    let salida = tmp.path().join("salida");
    let git = relay_git::GitCli;
    let hecho = paquete::construye(&git, tmp.path(), &binario, "linux-x86_64", &salida)
        .expect("construye el paquete");
    assert_eq!(
        hecho.paquete.file_name().expect("nombre").to_string_lossy(),
        "relay-linux-x86_64.tar.gz"
    );
    let gz = std::fs::read(&hecho.paquete).expect("paquete");
    let sha_txt = std::fs::read_to_string(&hecho.sha).expect("sha");
    assert_eq!(
        sha_txt,
        format!(
            "{}  relay-linux-x86_64.tar.gz\n",
            relay_dist::stored_zip::sha256_hex(&gz)
        )
    );
    let tar = descomprimir(&gz);
    let todas = entradas(&tar);
    let ficheros: Vec<&str> = todas
        .iter()
        .filter(|(n, _, _)| !n.ends_with('/'))
        .map(|(n, _, _)| n.as_str())
        .collect();
    assert_eq!(
        ficheros,
        vec![
            ".claude-plugin/marketplace.json",
            "LICENSE",
            "README.md",
            "SKILL.md",
            "adapters/demo/adapter.toml",
            "adapters/demo/hook.js",
            "bin/relay",
            "references/guia.md",
            "schemas/demo.v1.json",
            "templates/PLANTILLA.md",
        ]
    );
    for (nombre, _, _) in &todas {
        assert!(
            !nombre.ends_with(".rs"),
            "fuente Rust en el paquete: {nombre}"
        );
        assert!(!nombre.contains("tests/"), "tests en el paquete: {nombre}");
        assert!(!nombre.contains(".test."), "test en el paquete: {nombre}");
        assert!(
            !nombre.starts_with(".agent-relay"),
            "datos de máquina: {nombre}"
        );
        assert!(
            !nombre.starts_with("crates/"),
            "crates en el paquete: {nombre}"
        );
        assert!(
            !nombre.starts_with("scripts/"),
            "scripts en el paquete: {nombre}"
        );
    }
    let bin = todas
        .iter()
        .find(|(n, _, _)| n == "bin/relay")
        .expect("bin/relay en el paquete");
    assert_eq!(bin.1, 0o755, "bin/relay ejecutable");
    assert_eq!(bin.2, b"#!/bin/sh\necho demo\n");
    let skill = todas
        .iter()
        .find(|(n, _, _)| n == "SKILL.md")
        .expect("SKILL.md en el paquete");
    assert_eq!(skill.1, 0o644);
    assert!(todas.iter().any(|(n, _, _)| n == "adapters/demo/"));
}

#[test]
fn windows_package_carries_relay_exe_not_relay() {
    let tmp = repo_demo();
    let binario = binario_demo(tmp.path());
    let git = relay_git::GitCli;
    let hecho = paquete::construye(
        &git,
        tmp.path(),
        &binario,
        "windows-x86_64",
        &tmp.path().join("salida-win"),
    )
    .expect("construye el paquete de Windows");
    assert_eq!(
        hecho.paquete.file_name().expect("nombre").to_string_lossy(),
        "relay-windows-x86_64.tar.gz"
    );
    let gz = std::fs::read(&hecho.paquete).expect("paquete");
    let todas = entradas(&descomprimir(&gz));
    let exe = todas
        .iter()
        .find(|(n, _, _)| n == "bin/relay.exe")
        .expect("bin/relay.exe en el paquete de Windows");
    assert_eq!(exe.1, 0o755, "bin/relay.exe ejecutable");
    assert_eq!(exe.2, b"#!/bin/sh\necho demo\n");
    assert!(
        !todas.iter().any(|(n, _, _)| n == "bin/relay"),
        "el paquete de Windows no lleva bin/relay: {todas:?}"
    );
    let version = relay_dist::build::Version {
        corta: "abc1234".to_string(),
        larga: "f".repeat(40),
    };
    let texto = paquete::manifiesto(&["SKILL.md".to_string()], &version, "windows-x86_64");
    assert!(texto.contains("\n  bin/relay.exe\n"), "{texto}");
    assert!(!texto.contains("\n  bin/relay\n"), "{texto}");
}

#[test]
fn paquete_falla_si_falta_una_entrada_requerida() {
    let tmp = repo_demo_en(false);
    let git = relay_git::GitCli;
    let binario = binario_demo(tmp.path());
    let err = paquete::construye(
        &git,
        tmp.path(),
        &binario,
        "linux-x86_64",
        &tmp.path().join("salida"),
    )
    .expect_err("sin templates no hay paquete");
    assert!(err.to_string().contains("templates"), "{err}");
}

#[test]
fn filtro_del_paquete() {
    let casos = [
        ("SKILL.md", true),
        ("LICENSE", true),
        ("README.md", true),
        ("adapters/demo/hook.js", true),
        (
            "adapters/claude/buzon-relay/.claude-plugin/plugin.json",
            true,
        ),
        (".claude-plugin/marketplace.json", true),
        ("references/guia.md", true),
        ("templates/PLANTILLA.md", true),
        ("schemas/demo.v1.json", true),
        ("adapters/demo/hook.test.js", false),
        ("adapters/demo/tests/t.js", false),
        ("adapters/demo/.oculto.js", false),
        ("crates/demo/src/lib.rs", false),
        ("src/main.rs", false),
        ("tests/demo.rs", false),
        (".agent-relay/proyecto.toml", false),
        ("Cargo.toml", false),
        ("scripts/demo.py", false),
        ("bin/relay", false),
        ("docs/MAQUINA.md", false),
    ];
    for (ruta, esperado) in casos {
        assert_eq!(paquete::es_de_paquete(ruta), esperado, "{ruta}");
    }
}

#[test]
fn nombre_del_paquete_y_manifiesto() {
    assert_eq!(
        paquete::nombre_paquete("macos-universal").expect("nombre"),
        "relay-macos-universal.tar.gz"
    );
    for mala in ["", "a/b", "../x", "Linux", "mac os"] {
        assert!(
            paquete::nombre_paquete(mala).is_err(),
            "plataforma inválida aceptada: {mala:?}"
        );
    }
    let version = relay_dist::build::Version {
        corta: "abc1234".to_string(),
        larga: "f".repeat(40),
    };
    let texto = paquete::manifiesto(
        &["SKILL.md".to_string(), "adapters/demo/hook.js".to_string()],
        &version,
        "linux-x86_64",
    );
    assert!(texto.starts_with("paquete: relay-linux-x86_64.tar.gz abc1234 (commit "));
    assert!(texto.contains("\n  bin/relay\n"));
    assert!(texto.contains("\n  adapters/demo/hook.js\n"));
}

#[test]
fn seco_valida_plataforma_entradas_y_binario() {
    // INSTALAR-UN-COMANDO point 8: `dist build --seco --binario` must
    // fail exactly where the real build fails — a dry run used to exit
    // 0 with `--plataforma Linux`, which the build rejects.
    let tmp = repo_demo();
    let binario = binario_demo(tmp.path());
    let rutas = paquete::listar(&relay_git::GitCli, tmp.path()).expect("listar");

    let err = paquete::validar_armado(&rutas, &binario, "Linux")
        .expect_err("uppercase platform must be rejected");
    assert!(err.to_string().contains("invalid platform name"), "{err}");

    let sin_templates: Vec<String> = rutas
        .into_iter()
        .filter(|r| !r.starts_with("templates"))
        .collect();
    let err = paquete::validar_armado(&sin_templates, &binario, "linux-x86_64")
        .expect_err("missing required entry must be rejected");
    assert!(err.to_string().contains("templates"), "{err}");

    let rutas = paquete::listar(&relay_git::GitCli, tmp.path()).expect("listar");
    let err = paquete::validar_armado(&rutas, &tmp.path().join("no-existe"), "linux-x86_64")
        .expect_err("missing binary must be rejected");
    assert!(err.to_string().contains("binary does not exist"), "{err}");

    assert_eq!(
        paquete::validar_armado(&rutas, &binario, "linux-x86_64").expect("valid"),
        "relay-linux-x86_64.tar.gz"
    );
}
