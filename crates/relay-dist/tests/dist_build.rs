//! `dist build` parity with `scripts/dist/build.py` (RUST-92-DIST, part A).
//!
//! Replaces `test_estructura.py::Build::test_pyz_incluye_paquetes` (the pyz
//! packaging subject now lives here) plus the `corre_git`-mocked cases of
//! `test_dist_bin.py::DistBinPuro` (`prepara` over scripted git).

#![allow(clippy::expect_used)]

use relay_dist::build;
use relay_git::arbol::FalsoGit;
use std::path::{Path, PathBuf};

fn double(
    status: Result<&str, &str>,
    corto: Result<&str, &str>,
    largo: Result<&str, &str>,
    archivos: Result<&str, &str>,
) -> FalsoGit {
    FalsoGit::default()
        .con("status --porcelain --untracked-files=no", status)
        .con("rev-parse --short HEAD", corto)
        .con("rev-parse HEAD", largo)
        .con("ls-files", archivos)
}

fn repo() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn armar(dir: &Path) {
    // testkit::git::escribir does not mkdir parents: pre-create them.
    for d in [
        "scripts",
        "scripts/cli",
        "scripts/core",
        "scripts/core/__pycache__",
        "scripts/dw",
        "scripts/tests",
        "adapters",
        "adapters/lib",
        "adapters/a",
    ] {
        std::fs::create_dir_all(dir.join(d)).expect("mkdir");
    }
    let _ = relay_core::testkit::git::init(
        dir,
        "scripts/relay.py",
        "def main(argv=None):\n    return 0\n",
    )
    .expect("init");
    // Bug 1 (PY-REFS-RESIDUO): the checkout marker is the workspace manifest,
    // not the retired `scripts/relay.py`. Untracked: `prepara` ignores
    // untracked files, and `listar` only sees committed ones.
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    for (archivo, contenido) in [
        ("scripts/capas.py", "LAYERS = {}\n"),
        ("scripts/cli/relay.py", "MAIN = 1\n"),
        ("scripts/core/layout.py", "LAYERS = {'core': 0}\n"),
        ("scripts/dw/algo.py", "ALGO = 1\n"),
        ("scripts/tests/test_algo.py", "TEST = 1\n"),
        ("scripts/.oculto.py", "X = 1\n"),
        ("scripts/core/__pycache__/a.py", "X = 1\n"),
        ("adapters/lib/relay.js", "export default 1\n"),
        ("adapters/solo.py", "X = 1\n"),
        ("adapters/a/b.py", "B = 1\n"),
    ] {
        relay_core::testkit::git::cometer(dir, archivo, contenido, "suma").expect("cometer");
    }
}

#[test]
fn filtro_empaqueta_capaz_y_adapters() {
    let casos = [
        ("scripts/cli/relay.py", true),
        ("scripts/relay.py", true),
        ("scripts/capas.py", true),
        ("scripts/dw/algo.py", true),
        ("scripts/tests/test_x.py", false),
        ("scripts/.oculto.py", true), // top-level dotfiles pass (partes[1:] skips base)
        ("scripts/core/__pycache__/a.py", false),
        ("scripts/notas.md", false),
        ("adapters/lib/relay.js", false),
        ("adapters/lib/gestion.js", false),
        ("adapters/solo.py", false),
        ("adapters/a/b.py", true),
        ("adapters/a/.b.py", false),
        ("otro/x.py", false),
    ];
    for (ruta, esperado) in casos {
        assert_eq!(build::es_empaquetable(ruta), esperado, "{ruta}");
    }
}

#[test]
fn prepara_lee_la_version_del_commit() {
    let tmp = repo();
    armar(tmp.path());
    let git = relay_git::GitCli;
    let version = build::prepara(&git, tmp.path()).expect("prepara");
    assert_eq!(version.larga.len(), 40);
    assert!(version.larga.starts_with(&version.corta));
}

#[test]
fn prepara_rechaza_sin_checkout() {
    let tmp = repo();
    let git = relay_git::GitCli;
    let err = build::prepara(&git, tmp.path()).expect_err("sin checkout");
    assert!(err.to_string().contains("no es el checkout"), "{err}");
}

#[test]
fn prepara_rechaza_arbol_sucio() {
    let tmp = repo();
    armar(tmp.path());
    std::fs::write(tmp.path().join("scripts").join("relay.py"), "sucio\n").expect("ensucia");
    let git = relay_git::GitCli;
    let err = build::prepara(&git, tmp.path()).expect_err("sucio");
    assert!(err.to_string().contains("sucio"), "{err}");
}

#[test]
fn prepara_sucio_sale_del_git_doblado() {
    let tmp = repo();
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    let git = double(
        Ok("M scripts/relay.py"),
        Ok("abc1234"),
        Ok(&"a".repeat(40)),
        Ok(""),
    );
    let err = build::prepara(&git, tmp.path()).expect_err("sucio");
    assert!(err.to_string().contains("sucio"), "{err}");
}

#[test]
fn prepara_version_corta_sale_del_commit_doblado() {
    let tmp = repo();
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    let git = double(Ok(""), Ok("abc1234"), Ok(&"f".repeat(40)), Ok(""));
    let version = build::prepara(&git, tmp.path()).expect("prepara");
    assert_eq!(version.corta, "abc1234");
    assert_eq!(version.larga, "f".repeat(40));
}

#[test]
fn prepara_reconoce_los_marcadores_vivos_del_checkout() {
    // Bug 1 (PY-REFS-RESIDUO): `scripts/relay.py` no longer exists, so it
    // must not mark the checkout. The workspace manifest or the project
    // config does; a tree with neither is refused before git runs.
    let git_ok = || double(Ok(""), Ok("abc1234"), Ok(&"f".repeat(40)), Ok(""));
    let tmp = repo();
    std::fs::write(tmp.path().join("Cargo.toml"), "[workspace]\n").expect("manifiesto");
    let version = build::prepara(&git_ok(), tmp.path()).expect("el manifiesto marca checkout");
    assert_eq!(version.corta, "abc1234");
    let tmp = repo();
    let conf = tmp.path().join(".agent-relay");
    std::fs::create_dir_all(&conf).expect("dir de config");
    std::fs::write(conf.join("proyecto.toml"), "skill_min = \"0.10.0\"\n").expect("config");
    let version = build::prepara(&git_ok(), tmp.path()).expect("la config marca checkout");
    assert_eq!(version.corta, "abc1234");
    let tmp = repo();
    std::fs::create_dir_all(tmp.path().join("scripts")).expect("scripts");
    std::fs::write(tmp.path().join("scripts").join("relay.py"), "x\n").expect("viejo marcador");
    let err = build::prepara(&git_ok(), tmp.path()).expect_err("el viejo marcador ya no vale");
    assert!(err.to_string().contains("no es el checkout"), "{err}");
}

#[test]
fn listar_ordena_y_filtra() {
    let tmp = repo();
    armar(tmp.path());
    let git = relay_git::GitCli;
    let rutas = build::listar(&git, tmp.path()).expect("listar");
    let mut esperadas = vec![
        "adapters/a/b.py",
        "scripts/.oculto.py",
        "scripts/capas.py",
        "scripts/cli/relay.py",
        "scripts/core/layout.py",
        "scripts/dw/algo.py",
        "scripts/relay.py",
    ];
    esperadas.sort();
    assert_eq!(rutas, esperadas);
}

#[test]
fn rutas_fijas_solo_en_raiz_y_dw() {
    let archivos = vec![
        (
            "relay.py".to_string(),
            b"import os\nHOME=/Users/x\n".to_vec(),
        ),
        ("core/a.py".to_string(), b"/Users/x\n".to_vec()),
        ("dw/a.py".to_string(), b"a = '/home/x'\n".to_vec()),
        ("cli/b.py".to_string(), b"/home/x\n".to_vec()),
    ];
    assert_eq!(
        build::rutas_fijas(&archivos),
        vec!["dw/a.py".to_string(), "relay.py".to_string()]
    );
}

/// Names of the central directory of our own zip (no external reader).
fn nombres(zip: &[u8]) -> Vec<String> {
    let fin = zip.len().checked_sub(22).expect("zip minimo");
    assert_eq!(&zip[fin..fin + 4], b"PK\x05\x06", "fin de directorio");
    let total = u16::from_le_bytes([zip[fin + 10], zip[fin + 11]]) as usize;
    let inicio =
        u32::from_le_bytes([zip[fin + 16], zip[fin + 17], zip[fin + 18], zip[fin + 19]]) as usize;
    let mut nombres = Vec::new();
    let mut p = inicio;
    for _ in 0..total {
        assert_eq!(&zip[p..p + 4], b"PK\x01\x02", "cabecera central");
        let largo_nombre = u16::from_le_bytes([zip[p + 28], zip[p + 29]]) as usize;
        let largo_extra = u16::from_le_bytes([zip[p + 30], zip[p + 31]]) as usize;
        let largo_comentario = u16::from_le_bytes([zip[p + 32], zip[p + 33]]) as usize;
        let nombre =
            String::from_utf8(zip[p + 46..p + 46 + largo_nombre].to_vec()).expect("nombre");
        nombres.push(nombre);
        p += 46 + largo_nombre + largo_extra + largo_comentario;
    }
    nombres
}

fn cuerpo(zip: &[u8], nombre: &str) -> Vec<u8> {
    let marca = nombre.to_string().into_bytes();
    let mut p = 0;
    while p + 30 < zip.len() {
        if &zip[p..p + 4] != b"PK\x03\x04" {
            break;
        }
        let largo_nombre = u16::from_le_bytes([zip[p + 26], zip[p + 27]]) as usize;
        let largo_extra = u16::from_le_bytes([zip[p + 28], zip[p + 29]]) as usize;
        let tamano =
            u32::from_le_bytes([zip[p + 18], zip[p + 19], zip[p + 20], zip[p + 21]]) as usize;
        let nombra = &zip[p + 30..p + 30 + largo_nombre];
        let inicio = p + 30 + largo_nombre + largo_extra;
        if nombra == marca.as_slice() {
            return zip[inicio..inicio + tamano].to_vec();
        }
        p = inicio + tamano;
    }
    panic!("{nombre} no esta en el zip");
}

#[test]
fn construye_empaqueta_como_el_python() {
    let tmp = repo();
    armar(tmp.path());
    let salida = tmp.path().join("dist");
    let git = relay_git::GitCli;
    let hecho = build::construye(&git, tmp.path(), &salida, None).expect("construye");
    assert_eq!(
        hecho.sha.file_name().expect("nombre").to_string_lossy(),
        format!("relay-{}-macos.sha256", hecho.version)
    );
    let pyz = std::fs::read(&hecho.pyz).expect("pyz");
    let mut esperados = vec![
        ".oculto.py".to_string(),
        "__main__.py".to_string(),
        "adapters/a/b.py".to_string(),
        "capas.py".to_string(),
        "cli/relay.py".to_string(),
        "core/layout.py".to_string(),
        "dw/algo.py".to_string(),
        "relay.py".to_string(),
    ];
    let mut actuales = nombres(&pyz);
    actuales.sort();
    esperados.sort();
    assert_eq!(actuales, esperados);
    assert_eq!(cuerpo(&pyz, "__main__.py"), build::MAIN_SHIM.as_bytes());
    assert_eq!(
        cuerpo(&pyz, "relay.py"),
        b"def main(argv=None):\n    return 0\n"
    );
    assert!(cuerpo(&pyz, "core/layout.py").starts_with(b"LAYERS"));
    let sha_txt = std::fs::read_to_string(&hecho.sha).expect("sha");
    assert_eq!(
        sha_txt,
        format!("{}  relay.pyz\n", relay_dist::stored_zip::sha256_hex(&pyz))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            std::fs::metadata(&hecho.pyz)
                .expect("meta")
                .permissions()
                .mode()
                & 0o111,
            0,
            "el pyz queda ejecutable"
        );
    }
}

fn normaliza(texto: &str) -> String {
    let mut texto = texto.to_string();
    let mut hex = String::new();
    for palabra in texto.split_whitespace() {
        let limpio: String = palabra.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if limpio.len() == 40 {
            hex = limpio;
            break;
        }
    }
    if !hex.is_empty() {
        texto = texto.replace(&hex, "<sha>");
        texto = texto.replace(&hex[..7], "<version>");
    }
    texto
}

#[test]
fn informe_y_manifiesto_fijan_la_paridad() {
    let tmp = repo();
    armar(tmp.path());
    let git = relay_git::GitCli;
    let version = build::prepara(&git, tmp.path()).expect("prepara");
    let archivos = build::listar(&git, tmp.path()).expect("listar");
    let salida = build::Salida {
        pyz: PathBuf::from("/salida/relay.pyz"),
        sha: PathBuf::from("/salida/relay-abc1234-macos.sha256"),
        version: "abc1234".to_string(),
        head: "a".repeat(40),
    };
    insta::assert_snapshot!(normaliza(&build::informe(&salida)));
    insta::assert_snapshot!(normaliza(&build::manifiesto(&archivos, &version)));
}

#[test]
fn puente_manifiesto_responde_json() {
    let tmp = repo();
    armar(tmp.path());
    let carga = serde_json::json!({"op": "dist.manifiesto", "repo": tmp.path()});
    let respuesta = build::atender(&carga).expect("atiende");
    assert_eq!(
        respuesta
            .get("version")
            .and_then(|v| v.as_str())
            .expect("version")
            .len(),
        7
    );
    let manifiesto = respuesta
        .get("manifiesto")
        .and_then(|v| v.as_str())
        .expect("manifiesto");
    assert!(manifiesto.contains("cli/relay.py"), "{manifiesto}");
}

#[test]
fn puente_op_desconocida_falla_claro() {
    let carga = serde_json::json!({"op": "dist.nada"});
    let err = build::atender(&carga).expect_err("desconocida");
    assert!(err.contains("dist.nada"), "{err}");
}
