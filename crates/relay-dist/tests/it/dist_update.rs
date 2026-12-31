//! `relay update` whole-package (UPDATE-COMPLETO): the installed
//! folder (binary, skill, adapters) swaps in one move from a fake
//! public release (scripted forge, no network), the digest gates it,
//! a cut package leaves the previous tree working, rollback is
//! offline and schema-gated, and dev clones / non-package folders are
//! refused with the written route. Fixture names are invented.

#![allow(clippy::expect_used)]

use relay_dist::forge::FakeForge;
use relay_dist::paquete;
use relay_dist::update;
use std::path::{Path, PathBuf};

const API: &str = "https://api.test";
const RELEASES: &str = "prueba/releases";

fn sha_de(contenido: &[u8]) -> String {
    relay_dist::stored_zip::sha256_hex(contenido)
}

fn stub_relay(version: &str) -> Vec<u8> {
    format!("#!/bin/sh\necho \"relay {version}\"\n").into_bytes()
}

fn chmod_x(ruta: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(ruta, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
}

/// An installed skill tree at `dir` declaring `version`.
fn skill_instalada(dir: &Path, version: &str) {
    std::fs::create_dir_all(dir.join("bin")).expect("bin");
    std::fs::create_dir_all(dir.join("adapters")).expect("adapters");
    let binario = dir.join("bin").join("relay");
    std::fs::write(&binario, stub_relay(version)).expect("stub");
    chmod_x(&binario);
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: agent-relay\nmetadata:\n  version: {version}\n---\nskill {version}\n"),
    )
    .expect("SKILL.md");
    std::fs::write(dir.join("adapters/viejo.txt"), format!("viejo {version}\n")).expect("adapter");
}

/// Package bytes for a new tree declaring `version`.
fn paquete_de(version: &str) -> Vec<u8> {
    let archivos: Vec<(String, Vec<u8>, u32)> = vec![
        (
            "bin/relay".to_string(),
            stub_relay(version),
            paquete::MODO_BINARIO,
        ),
        (
            "SKILL.md".to_string(),
            format!(
                "---\nname: agent-relay\nmetadata:\n  version: {version}\n---\nskill {version}\n"
            )
            .into_bytes(),
            paquete::MODO_FICHERO,
        ),
        (
            "adapters/nuevo.txt".to_string(),
            b"nuevo\n".to_vec(),
            paquete::MODO_FICHERO,
        ),
        (
            "references/guia.md".to_string(),
            b"guia\n".to_vec(),
            paquete::MODO_FICHERO,
        ),
    ];
    paquete::gzip(&paquete::tarifa(&archivos).expect("tar"))
}

/// Fake forge serving `tag` + package bytes at the public API shape.
fn forge_con(tag: &str, paquete: &[u8], sha_ok: bool) -> FakeForge {
    let nombre = update::paquete_objetivo().expect("paquete");
    let sha_nombre = update::paquete_sha_objetivo().expect("sha");
    let digest = if sha_ok {
        sha_de(paquete)
    } else {
        "0".repeat(64)
    };
    let cuerpo = serde_json::json!({
        "tag_name": tag,
        "assets": [
            {"name": nombre, "url": "https://api.test/assets/pkg"},
            {"name": sha_nombre, "url": "https://api.test/assets/sha"},
        ],
    });
    FakeForge::default()
        .con_http(
            &format!("{API}/repos/{RELEASES}/releases/latest"),
            "application/vnd.github+json",
            &serde_json::to_vec(&cuerpo).expect("json"),
        )
        .con_http(
            "https://api.test/assets/pkg",
            "application/octet-stream",
            paquete,
        )
        .con_http(
            "https://api.test/assets/sha",
            "application/octet-stream",
            format!("{digest}  {nombre}\n").as_bytes(),
        )
}

fn arbol(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn visita(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entrada in std::fs::read_dir(dir).expect("read_dir") {
            let ruta = entrada.expect("entry").path();
            if ruta.is_dir() {
                visita(base, &ruta, out);
            } else {
                out.push((
                    ruta.strip_prefix(base)
                        .expect("bajo base")
                        .to_string_lossy()
                        .into_owned(),
                    std::fs::read(&ruta).expect("lee"),
                ));
            }
        }
    }
    let mut out = Vec::new();
    visita(dir, dir, &mut out);
    out.sort();
    out
}

#[test]
fn sha_esperado_lee_el_hex() {
    let digest = sha_de(b"nuevo");
    let texto = format!("{digest}  relay-x.tar.gz\n");
    assert_eq!(update::digest_esperado(&texto).expect("hex"), digest);
    assert!(update::verifica_texto(b"nuevo", &texto).is_ok());
    assert!(update::verifica_texto(b"otro", &texto).is_err());
    assert!(update::digest_esperado("vacio\n").is_err());
    assert!(update::digest_esperado("zzzz  relay-x.tar.gz\n").is_err());
}

#[test]
fn versiones_comparan_por_segmentos() {
    use std::cmp::Ordering;
    assert_eq!(
        update::compara_versiones("0.10.0", "0.9.9"),
        Ordering::Greater
    );
    assert_eq!(update::compara_versiones("0.3.0", "0.3.0"), Ordering::Equal);
    assert_eq!(update::compara_versiones("0.3", "0.3.0"), Ordering::Equal);
    assert_eq!(update::version_de_tag("v0.3.0"), "0.3.0");
    assert_eq!(update::version_de_tag("0.3.0"), "0.3.0");
}

#[test]
fn anterior_lleva_el_sufijo_de_carpeta() {
    assert_eq!(
        update::anterior_de(Path::new("/home/x/.agents/skills/agent-relay")),
        PathBuf::from("/home/x/.agents/skills/agent-relay.anterior")
    );
}

#[cfg(unix)]
#[test]
fn update_instala_el_paquete_completo_y_guarda_el_anterior() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("skills/agent-relay");
    skill_instalada(&skill, "0.1.0");
    let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), true);
    let resultado = update::actualiza(&forge, RELEASES, API, &skill, Some(8)).expect("actualiza");
    let update::ResultadoActualizacion::Actualizado(informe) = resultado else {
        panic!("debio actualizar: {resultado:?}");
    };
    assert_eq!(informe.tag, "v0.3.0");
    assert_eq!(informe.version, "0.3.0");
    // The three pieces travel together: binary, skill, plugins/adapters.
    assert_eq!(
        std::fs::read(skill.join("bin/relay")).expect("binario"),
        stub_relay("0.3.0")
    );
    assert!(std::fs::read_to_string(skill.join("SKILL.md"))
        .expect("skill")
        .contains("0.3.0"));
    assert_eq!(
        std::fs::read(skill.join("adapters/nuevo.txt")).expect("adapter"),
        b"nuevo\n"
    );
    assert!(skill.join("references/guia.md").is_file());
    assert!(
        !skill.join("adapters/viejo.txt").exists(),
        "el árbol viejo no se mezcla"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            std::fs::metadata(skill.join("bin/relay"))
                .expect("meta")
                .permissions()
                .mode()
                & 0o111,
            0,
            "bin/relay queda ejecutable"
        );
    }
    let anterior = update::anterior_de(&skill);
    assert_eq!(informe.anterior, Some(anterior.clone()));
    assert_eq!(
        std::fs::read(anterior.join("bin/relay")).expect("anterior"),
        stub_relay("0.1.0")
    );
    assert_eq!(
        std::fs::read_to_string(anterior.join(update::ESQUEMA_MARCA)).expect("marca"),
        "8\n"
    );
    assert!(!tmp.path().join("skills/agent-relay.nuevo").exists());
}

#[cfg(unix)]
#[test]
fn suma_alterada_no_toca_nada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.1.0");
    let antes = arbol(&skill);
    let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), false);
    let err = update::actualiza(&forge, RELEASES, API, &skill, None).expect_err("sha distinto");
    assert!(err.contains("sha256"), "{err}");
    assert_eq!(arbol(&skill), antes);
    assert!(!update::anterior_de(&skill).exists());
    assert!(!tmp.path().join("agent-relay.nuevo").exists());
}

// `update` refuses on Windows before it downloads anything.
#[cfg(unix)]
#[test]
fn paquete_cortado_deja_la_version_anterior() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.1.0");
    let antes = arbol(&skill);
    let completo = paquete_de("0.3.0");
    let cortado = &completo[..completo.len() / 2];
    let forge = forge_con("v0.3.0", cortado, true);
    let err = update::actualiza(&forge, RELEASES, API, &skill, None).expect_err("cortado");
    assert!(
        !err.contains("sha256"),
        "el corte se detecta fuera del sha: {err}"
    );
    assert_eq!(arbol(&skill), antes, "la versión anterior queda intacta");
    assert!(!update::anterior_de(&skill).exists());
    assert!(!tmp.path().join("agent-relay.nuevo").exists());
}

#[cfg(unix)]
#[test]
fn ya_al_dia_no_toca_nada_ni_descarga_el_paquete() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.3.0");
    let antes = arbol(&skill);
    // Sin las URLs del paquete en el doble: descargarlas fallaría.
    let nombre = update::paquete_objetivo().expect("paquete");
    let sha_nombre = update::paquete_sha_objetivo().expect("sha");
    let cuerpo = serde_json::json!({
        "tag_name": "v0.3.0",
        "assets": [
            {"name": nombre, "url": "https://api.test/assets/pkg"},
            {"name": sha_nombre, "url": "https://api.test/assets/sha"},
        ],
    });
    let forge = FakeForge::default().con_http(
        &format!("{API}/repos/{RELEASES}/releases/latest"),
        "application/vnd.github+json",
        &serde_json::to_vec(&cuerpo).expect("json"),
    );
    let resultado = update::actualiza(&forge, RELEASES, API, &skill, None).expect("al día");
    assert_eq!(
        resultado,
        update::ResultadoActualizacion::AlDia {
            version: "0.3.0".to_string()
        }
    );
    assert_eq!(arbol(&skill), antes);
    assert!(!update::anterior_de(&skill).exists());
}

#[test]
fn check_solo_compara_versiones() {
    let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), true);
    let viejo = update::comprueba(&forge, RELEASES, API, Some("0.1.0")).expect("check");
    assert!(!viejo.al_dia);
    assert_eq!(viejo.disponible, "0.3.0");
    assert_eq!(viejo.tag, "v0.3.0");
    let al = update::comprueba(&forge, RELEASES, API, Some("0.3.0")).expect("check");
    assert!(al.al_dia);
    let sin = update::comprueba(&forge, RELEASES, API, None).expect("check");
    assert!(!sin.al_dia);
    assert_eq!(sin.instalada, None);
}

#[cfg(unix)]
#[test]
fn clon_de_desarrollo_rechazado() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for (nombre, preparar) in [("con-git", 0), ("con-marca-dev", 1)] {
        let skill = tmp.path().join(nombre);
        skill_instalada(&skill, "0.1.0");
        if preparar == 0 {
            std::fs::create_dir_all(skill.join(".git")).expect("git");
        } else {
            std::fs::create_dir_all(skill.join("crates/relay-cli")).expect("marca");
        }
        let antes = arbol(&skill);
        let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), true);
        let err = update::actualiza(&forge, RELEASES, API, &skill, None).expect_err("clon");
        assert!(err.contains("skill_al_dia"), "{nombre}: {err}");
        assert_eq!(arbol(&skill), antes, "{nombre} intacto");
        assert!(!update::anterior_de(&skill).exists());
    }
}

#[cfg(unix)]
#[test]
fn carpeta_sin_paquete_dice_la_ruta_escrita() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    std::fs::create_dir_all(&skill).expect("dir");
    std::fs::write(skill.join("binario"), b"solo").expect("fichero");
    let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), true);
    let err = update::actualiza(&forge, RELEASES, API, &skill, None).expect_err("sin paquete");
    assert!(err.contains("install.sh"), "{err}");
    assert!(err.contains("v0.2.1"), "{err}");
    assert_eq!(std::fs::read(skill.join("binario")).expect("lee"), b"solo");
}

#[cfg(unix)]
#[test]
fn rollback_restaura_el_paquete_anterior_sin_red() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.1.0");
    let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), true);
    update::actualiza(&forge, RELEASES, API, &skill, Some(8)).expect("actualiza");
    update::restaura(&skill, Some(8)).expect("rollback");
    assert_eq!(
        std::fs::read(skill.join("bin/relay")).expect("binario"),
        stub_relay("0.1.0")
    );
    assert!(skill.join("adapters/viejo.txt").is_file());
    assert!(!skill.join("adapters/nuevo.txt").exists());
    let anterior = update::anterior_de(&skill);
    assert_eq!(
        std::fs::read(anterior.join("bin/relay")).expect("anterior"),
        stub_relay("0.3.0")
    );
    // La marca viaja con el árbol que quedó instalado: se puede volver.
    assert_eq!(
        std::fs::read_to_string(anterior.join(update::ESQUEMA_MARCA)).expect("marca"),
        "8\n"
    );
    update::restaura(&skill, Some(8)).expect("segundo rollback");
    assert_eq!(
        std::fs::read(skill.join("bin/relay")).expect("binario"),
        stub_relay("0.3.0")
    );
}

#[cfg(unix)]
#[test]
fn rollback_rechazado_si_la_base_ya_migro() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.1.0");
    let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), true);
    update::actualiza(&forge, RELEASES, API, &skill, Some(8)).expect("actualiza");
    let antes = arbol(&skill);
    let err = update::restaura(&skill, Some(9)).expect_err("base más nueva");
    assert!(err.to_string().contains("schema"), "{err}");
    assert!(err.to_string().contains("9"), "{err}");
    assert_eq!(arbol(&skill), antes, "nada cambió");
    assert_eq!(
        std::fs::read(update::anterior_de(&skill).join("bin/relay")).expect("anterior"),
        stub_relay("0.1.0")
    );
}

#[test]
fn rollback_sin_anterior_rechaza() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.1.0");
    let err = update::restaura(&skill, None).expect_err("sin anterior");
    assert!(err.to_string().contains("previous"), "{err}");
    assert_eq!(
        std::fs::read(skill.join("bin/relay")).expect("lee"),
        stub_relay("0.1.0")
    );
}

#[test]
fn rollback_sin_marca_con_base_presente_rechaza() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.3.0");
    let anterior = update::anterior_de(&skill);
    skill_instalada(&anterior, "0.1.0");
    let err = update::restaura(&skill, Some(8)).expect_err("sin marca");
    assert!(err.to_string().contains("schema record"), "{err}");
    assert_eq!(
        std::fs::read(skill.join("bin/relay")).expect("lee"),
        stub_relay("0.3.0")
    );
}

#[test]
fn restaura_rechaza_un_clon_de_desarrollo() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.3.0");
    skill_instalada(&update::anterior_de(&skill), "0.1.0");
    std::fs::create_dir_all(skill.join("crates/relay-cli")).expect("marca dev");
    let antes = arbol(&skill);
    let err = update::restaura(&skill, None).expect_err("clon en rollback");
    assert!(err.to_string().contains("skill_al_dia"), "{err}");
    assert_eq!(arbol(&skill), antes, "el clon intacto");
    assert_eq!(
        std::fs::read(update::anterior_de(&skill).join("bin/relay")).expect("anterior"),
        stub_relay("0.1.0")
    );
}

#[cfg(unix)]
#[test]
fn puerta_antes_del_swap_corta_sin_tocar_nada() {
    // El candado se toma durante la descarga: la puerta previa al
    // swap borra lo extraído y no cambia ni la carpeta ni el anterior.
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("agent-relay");
    skill_instalada(&skill, "0.1.0");
    let antes = arbol(&skill);
    let forge = forge_con("v0.3.0", &paquete_de("0.3.0"), true);
    let err = update::actualiza_con_puerta(&forge, RELEASES, API, &skill, Some(8), &|| {
        Err("a merge is in course; not interrupting it, nothing changed".to_string())
    })
    .expect_err("merge durante la descarga");
    assert!(err.contains("merge is in course"), "{err}");
    assert_eq!(arbol(&skill), antes, "nada cambió");
    assert!(!update::anterior_de(&skill).exists());
    assert!(
        !tmp.path().join("agent-relay.nuevo").exists(),
        "lo extraído borrado"
    );
}

#[test]
fn hay_gh_busca_en_el_path_inyectado() {
    use relay_dist::forge::Forge;
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let gh = relay_core::testkit::bin::write_double(&bin, "gh", "#!/bin/sh\n", "@echo off\r\n");
    let forge = relay_dist::forge_cli::ForgeCli::con_path(bin.to_string_lossy().into_owned());
    assert!(forge.hay_gh("gh"), "gh ejecutable en el PATH inyectado");
    assert!(!forge.hay_gh("programa-que-no-existe"));
    assert!(forge.hay_gh(gh.to_string_lossy().as_ref()), "ruta directa");
    let vacio = tmp.path().join("vacio");
    std::fs::create_dir_all(&vacio).expect("vacio");
    let segundo = tmp.path().join("segundo");
    std::fs::create_dir_all(&segundo).expect("segundo");
    relay_core::testkit::bin::write_double(&segundo, "gh", "#!/bin/sh\n", "@echo off\r\n");
    let path_doble =
        std::env::join_paths([vacio.as_path(), segundo.as_path()]).expect("join_paths");
    let forge_doble =
        relay_dist::forge_cli::ForgeCli::con_path(path_doble.to_string_lossy().into_owned());
    assert!(
        forge_doble.hay_gh("gh"),
        "gh en la segunda carpeta del PATH inyectado"
    );
    let falso = FakeForge {
        con_gh: true,
        ..Default::default()
    };
    assert!(falso.hay_gh("gh"));
}

#[test]
fn extraccion_rechaza_rutas_que_escapan() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let destino = tmp.path().join("fuera");
    let archivos = vec![
        (
            "../evil.txt".to_string(),
            b"malo".to_vec(),
            paquete::MODO_FICHERO,
        ),
        (
            "bin/relay".to_string(),
            stub_relay("0.3.0"),
            paquete::MODO_BINARIO,
        ),
    ];
    let paquete = paquete::gzip(&paquete::tarifa(&archivos).expect("tar"));
    let err = relay_dist::extraccion::extrae(&paquete, &destino).expect_err("escape");
    assert!(err.contains("unsafe path"), "{err}");
    assert!(!tmp.path().join("evil.txt").exists());
}

#[test]
fn ultimo_sin_assets_falla_claro() {
    let err = relay_dist::forge::ultimo_de(b"{}", RELEASES).expect_err("sin assets");
    assert!(
        err.to_string()
            .contains(&update::paquete_objetivo().expect("paquete")),
        "{err}"
    );
    let err = relay_dist::forge::ultimo_de(b"no-json", RELEASES).expect_err("roto");
    assert!(err.to_string().contains(RELEASES), "{err}");
}

#[test]
fn auth_no_viaja_al_cambiar_de_host() {
    assert!(relay_dist::forge_cli::conserva_auth(
        "api.github.com",
        "https://api.github.com/otra-ruta"
    ));
    assert!(!relay_dist::forge_cli::conserva_auth(
        "api.github.com",
        "https://objects.githubusercontent.com/firmado?x=1"
    ));
}

#[test]
fn tabla_macos_siempre_universal() {
    assert_eq!(
        update::activo_para("macos", "aarch64"),
        Some("relay-macos-universal")
    );
    assert_eq!(
        update::paquete_para("macos", "aarch64").as_deref(),
        Some("relay-macos-universal.tar.gz")
    );
}

#[test]
fn tabla_linux_solo_x86_64() {
    assert_eq!(
        update::activo_para("linux", "x86_64"),
        Some("relay-linux-x86_64")
    );
    assert_eq!(
        update::paquete_para("linux", "x86_64").as_deref(),
        Some("relay-linux-x86_64.tar.gz")
    );
    assert_eq!(update::activo_para("linux", "aarch64"), None);
}

#[test]
fn tabla_windows_solo_x86_64() {
    assert_eq!(
        update::activo_para("windows", "x86_64"),
        Some("relay-windows-x86_64")
    );
    assert_eq!(
        update::paquete_para("windows", "x86_64").as_deref(),
        Some("relay-windows-x86_64.tar.gz")
    );
    assert_eq!(update::activo_para("windows", "aarch64"), None);
    assert_eq!(update::activo_para("windows", "arm"), None);
    assert_eq!(update::paquete_para("windows", "aarch64"), None);
}

#[test]
fn update_on_windows_fails_before_writing_and_names_install_ps1() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("skill");
    skill_instalada(&skill, "0.1.0");
    let antes = arbol(tmp.path());
    let forge = FakeForge::default();
    let err =
        update::actualiza_con_puerta_en("windows", &forge, RELEASES, API, &skill, None, &|| Ok(()))
            .expect_err("an update on Windows must fail");
    assert!(err.contains("install.ps1"), "{err}");
    assert_eq!(arbol(tmp.path()), antes, "no file was written");
    assert!(update::actualizacion_rechazada_para("windows").is_some());
    assert_eq!(update::actualizacion_rechazada_para("linux"), None);
    assert_eq!(update::actualizacion_rechazada_para("macos"), None);
}

// `update` refuses on Windows before it looks at the published release.
#[cfg(unix)]
#[test]
fn update_keeps_installed_when_latest_has_no_package_for_this_system() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let skill = tmp.path().join("skill");
    skill_instalada(&skill, "0.1.0");
    let antes = arbol(&skill);
    // The latest release exists (newer tag) but carries no package for
    // this system: only other-platform/invented assets are scripted, so
    // any package download attempt would fail the fake forge.
    let cuerpo = serde_json::json!({
        "tag_name": "v9.9.9",
        "assets": [
            {"name": "relay-otra-plataforma.tar.gz", "url": "https://api.test/assets/otra"},
        ],
    });
    let forge = FakeForge::default().con_http(
        &format!("{API}/repos/{RELEASES}/releases/latest"),
        "application/vnd.github+json",
        &serde_json::to_vec(&cuerpo).expect("json"),
    );
    let resultado = update::actualiza(&forge, RELEASES, API, &skill, None);
    assert_eq!(
        resultado,
        Ok(update::ResultadoActualizacion::SinPaqueteEnUltima {
            tag: "v9.9.9".to_string(),
            version: "9.9.9".to_string(),
        }),
        "sin paquete en la última conserva lo instalado, sin error de descarga"
    );
    assert_eq!(arbol(&skill), antes, "la carpeta instalada queda intacta");
    assert!(!tmp.path().join("skill.anterior").exists());
    assert!(!tmp.path().join("skill.nuevo").exists());
}

#[test]
fn tabla_resto_sin_binario() {
    assert_eq!(update::activo_para("freebsd", "x86_64"), None);
    assert_eq!(update::activo_para("linux", "arm"), None);
}

/// One local HTTP answer: announces `anunciado` bytes, sends `cuerpo` and
/// closes. Returns the URL.
fn sirve_una_vez(anunciado: usize, cuerpo: &'static [u8]) -> std::io::Result<String> {
    use std::io::{Read, Write};
    let oyente = std::net::TcpListener::bind("127.0.0.1:0")?;
    let puerto = oyente.local_addr()?.port();
    std::thread::spawn(move || {
        let Ok((mut conexion, _)) = oyente.accept() else {
            return;
        };
        let mut pedido = Vec::new();
        let mut bloque = [0_u8; 1024];
        while !pedido.windows(4).any(|v| v == b"\r\n\r\n") {
            match conexion.read(&mut bloque) {
                Ok(n) if n > 0 => pedido.extend_from_slice(&bloque[..n]),
                _ => break,
            }
        }
        let cabecera =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {anunciado}\r\nConnection: close\r\n\r\n");
        let _ = conexion.write_all(cabecera.as_bytes());
        let _ = conexion.write_all(cuerpo);
        let _ = conexion.flush();
    });
    Ok(format!("http://127.0.0.1:{puerto}/package"))
}

/// A transfer cut halfway answers 200 with a partial body: it is reported
/// as an incomplete download, never handed on to fail as a bad checksum.
#[test]
fn a_cut_download_is_an_incomplete_download_not_a_body() {
    use relay_dist::forge::Forge;
    let forge = relay_dist::forge_cli::ForgeCli::con_path(String::new());
    let error = forge
        .http_get(&sirve_una_vez(1000, b"partial").unwrap(), None, "*/*")
        .unwrap_err();
    assert!(error.contains("download did not complete"), "{error}");
    assert!(error.contains("nothing changed"), "{error}");
    let entero = forge
        .http_get(&sirve_una_vez(5, b"whole").unwrap(), None, "*/*")
        .unwrap();
    assert_eq!(entero, b"whole");
}
