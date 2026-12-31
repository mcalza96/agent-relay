//! UPDATE-COMPLETO at the CLI: `relay update` against a fake release
//! served by a local HTTP double on 127.0.0.1 (never the network, never
//! the real HOME or service): whole folder swaps, registered projects
//! refresh through `relay install` (one failing project is named and
//! the rest still run), a merge in course stops everything untouched,
//! `--check` only compares, rollback is offline and schema-gated, and
//! a dev clone is refused.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn stub(version: &str) -> Vec<u8> {
    format!("#!/bin/sh\necho \"relay {version}\"\n").into_bytes()
}

fn chmod_x(ruta: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(ruta, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    #[cfg(not(unix))]
    {
        let _ = ruta;
    }
}

/// Old installed skill tree at `dir` declaring `version`.
fn skill_vieja(dir: &Path, version: &str) {
    std::fs::create_dir_all(dir.join("bin")).expect("bin");
    std::fs::create_dir_all(dir.join("adapters")).expect("adapters");
    let binario = dir.join("bin").join("relay");
    std::fs::write(&binario, stub(version)).expect("stub");
    chmod_x(&binario);
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: agent-relay\nmetadata:\n  version: {version}\n---\nskill {version}\n"),
    )
    .expect("SKILL.md");
    std::fs::write(dir.join("adapters/viejo.txt"), b"viejo\n").expect("adapter");
}

/// A `bin/relay` that records its own path, its arguments and
/// `RELAY_REPO` in `log`, writes the entry `install` would write
/// (failing when the repo is not a directory), and accepts `motor`.
fn stub_que_anota(log: &Path) -> Vec<u8> {
    format!(
        "#!/bin/sh\nprintf '%s|%s|RELAY_REPO=%s\\n' \"$0\" \"$*\" \"${{RELAY_REPO-}}\" >> '{}'\n\
         case \"$1\" in\n install) [ -d \"$3\" ] || exit 1; printf 'instalado\\n' > \"$3/AGENTS.md\" ;;\n esac\nexit 0\n",
        log.display()
    )
    .into_bytes()
}

/// Like [`stub_que_anota`], but `motor instalar` fails until the
/// `marca` file exists (the marker is the repaired motor).
fn stub_motor_que_falla(log: &Path, marca: &Path) -> Vec<u8> {
    format!(
        "#!/bin/sh\nprintf '%s|%s|RELAY_REPO=%s\\n' \"$0\" \"$*\" \"${{RELAY_REPO-}}\" >> '{}'\n\
         case \"$1\" in\n install) [ -d \"$3\" ] || exit 1; printf 'instalado\\n' > \"$3/AGENTS.md\" ;;\n \
         motor) [ -f '{}' ] || exit 1 ;;\n esac\nexit 0\n",
        log.display(),
        marca.display()
    )
    .into_bytes()
}

/// An installed motor service file under `home` (both unit layouts).
fn servicio_motor(home: &Path) {
    let unit = home.join(".config/systemd/user/relay-motor.service");
    std::fs::create_dir_all(unit.parent().expect("padre")).expect("systemd");
    std::fs::write(&unit, b"[Service]\n").expect("unit");
    let plist = home.join("Library/LaunchAgents/cl.jitdata.relay.motor.plist");
    std::fs::create_dir_all(plist.parent().expect("padre")).expect("launchagents");
    std::fs::write(&plist, b"<plist/>\n").expect("plist");
}

/// New package bytes (binary + skill + adapters in one tarball).
fn paquete_nuevo(version: &str) -> Vec<u8> {
    paquete_con_binario(version, stub(version))
}

fn paquete_con_binario(version: &str, binario: Vec<u8>) -> Vec<u8> {
    let archivos: Vec<(String, Vec<u8>, u32)> = vec![
        (
            "bin/relay".to_string(),
            binario,
            relay_dist::paquete::MODO_BINARIO,
        ),
        (
            "SKILL.md".to_string(),
            format!(
                "---\nname: agent-relay\nmetadata:\n  version: {version}\n---\nskill {version}\n"
            )
            .into_bytes(),
            relay_dist::paquete::MODO_FICHERO,
        ),
        (
            "adapters/nuevo.txt".to_string(),
            b"nuevo\n".to_vec(),
            relay_dist::paquete::MODO_FICHERO,
        ),
    ];
    relay_dist::paquete::gzip(&relay_dist::paquete::tarifa(&archivos).expect("tar"))
}

/// Fake release server on 127.0.0.1: latest-release JSON plus the
/// package and its `.sha256`, the same shape `curl` sees on GitHub.
/// Returns the API base URL.
fn sirve_release(tag: &str, paquete: &[u8]) -> String {
    sirve_release_con(tag, paquete, None)
}

/// Like [`sirve_release`], but taking (and holding) the merge lock
/// at `candado` when the package asset is requested: the lock
/// starts during the download, after the update's first check.
fn sirve_release_con_candado(tag: &str, paquete: &[u8], candado: &Path) -> String {
    sirve_release_con(tag, paquete, Some(candado.to_path_buf()))
}

fn sirve_release_con(tag: &str, paquete: &[u8], candado: Option<PathBuf>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let puerto = listener.local_addr().expect("addr").port();
    let nombre = relay_dist::update::paquete_objetivo().expect("paquete");
    let sha_nombre = relay_dist::update::paquete_sha_objetivo().expect("sha");
    let digest = relay_dist::stored_zip::sha256_hex(paquete);
    let cuerpo_json = format!(
        "{{\"tag_name\":\"{tag}\",\"assets\":[{{\"name\":\"{nombre}\",\
         \"url\":\"http://127.0.0.1:{puerto}/assets/{nombre}\"}},\
         {{\"name\":\"{sha_nombre}\",\"url\":\"http://127.0.0.1:{puerto}/assets/{sha_nombre}\"}}]}}"
    );
    let sha_texto = format!("{digest}  {nombre}\n");
    let paquete = paquete.to_vec();
    let nombre_pkg = nombre.clone();
    let nombre_sha = sha_nombre.clone();
    std::thread::spawn(move || {
        let mut candado_tomado: Option<std::fs::File> = None;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let peticion = String::from_utf8_lossy(&buf[..n]).into_owned();
            if candado_tomado.is_none()
                && peticion.contains(&format!("/assets/{nombre_pkg}"))
                && !peticion.contains(&nombre_sha)
            {
                if let Some(ruta) = &candado {
                    if let Ok(archivo) = std::fs::OpenOptions::new()
                        .create(true)
                        .write(true)
                        .truncate(false)
                        .open(ruta)
                    {
                        let _ = archivo.try_lock();
                        candado_tomado = Some(archivo);
                    }
                }
            }
            let cuerpo: Vec<u8> = if peticion.contains("releases/latest") {
                cuerpo_json.clone().into_bytes()
            } else if peticion.contains(&format!("/assets/{nombre_pkg}"))
                && !peticion.contains(&nombre_sha)
            {
                paquete.clone()
            } else if peticion.contains(&nombre_sha) {
                sha_texto.clone().into_bytes()
            } else {
                Vec::new()
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                cuerpo.len()
            );
            let _ = stream.write_all(&cuerpo);
        }
    });
    format!("http://127.0.0.1:{puerto}")
}

/// Hermetic relay run: temp HOME + casa, real PATH (curl serves the
/// fake release), API pin at the local double, no inherited session.
fn relay_en(home: &Path, casa: &Path, api: &str) -> Command {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.env_clear();
    cmd.current_dir(home);
    cmd.env("HOME", home);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("AGENT_RELAY_DIR", casa);
    cmd.env("AGENT_RELAY_SKILL", home.join("skill-inexistente"));
    cmd.env("AGENT_RELAY_RELEASES_API", api);
    cmd.env_remove("AGENT_RELAY_BUZON");
    cmd.env_remove("AGENT_RELAY_SESION");
    cmd.env_remove("RELAY_REPO");
    cmd
}

fn correr(cmd: &mut Command) -> (i32, String, String) {
    let out = cmd.output().expect("el binario relay corre");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

struct Escena {
    home: PathBuf,
    casa: PathBuf,
    skill: PathBuf,
    gestion: PathBuf,
    repo1: PathBuf,
    repo2: PathBuf,
}

/// Temp HOME with an old package install and a registry naming two
/// projects; `repo2_es_fichero` makes the second refresh fail.
fn escena(tmp: &Path, repo2_es_fichero: bool) -> Escena {
    let home = tmp.join("home");
    let casa = home.join(".agent-relay");
    let skill = home.join(".agents/skills/agent-relay");
    let gestion = tmp.join("gestion");
    let repo1 = tmp.join("repo1");
    let repo2 = tmp.join("repo2");
    std::fs::create_dir_all(&casa).expect("casa");
    std::fs::create_dir_all(&gestion).expect("gestion");
    std::fs::create_dir_all(&repo1).expect("repo1");
    if repo2_es_fichero {
        std::fs::write(&repo2, b"no es un directorio\n").expect("repo2 fichero");
    } else {
        std::fs::create_dir_all(&repo2).expect("repo2");
    }
    skill_vieja(&skill, "0.1.0");
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = {:?}\ngestion = {:?}\n[[proyecto]]\nrepo = {:?}\ngestion = {:?}\n",
            repo1.to_string_lossy(),
            gestion.to_string_lossy(),
            repo2.to_string_lossy(),
            gestion.to_string_lossy()
        ),
    )
    .expect("registro");
    Escena {
        home,
        casa,
        skill,
        gestion,
        repo1,
        repo2,
    }
}

fn args_update(esc: &Escena, extra: &[&str]) -> Vec<String> {
    let mut args = vec![
        "dist".to_string(),
        "update".to_string(),
        "--destino".to_string(),
        esc.skill.to_string_lossy().into_owned(),
        "--releases".to_string(),
        "prueba/releases".to_string(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    args
}

#[cfg(unix)]
#[test]
fn update_actualiza_el_paquete_refresca_entradas_y_nombra_el_fallo() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), true);
    servicio_motor(&esc.home);
    let log = tmp.path().join("llamadas.log");
    let bin_nuevo = stub_que_anota(&log);
    let api = sirve_release("v0.3.0", &paquete_con_binario("0.3.0", bin_nuevo.clone()));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.env("RELAY_REPO", "/ruta/vieja");
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "repo2 falla: sale distinto de 0\n{out}{err}");
    assert!(out.contains("is now v0.3.0"), "{out}");
    assert!(
        out.contains("plugin:"),
        "el resumen del paquete incluye la línea del plugin: {out}"
    );
    assert!(out.contains("PENDING"), "{out}");
    assert!(
        out.contains(&format!("--repo {}", esc.repo2.display())),
        "nombra el proyecto que falló con su comando: {out}"
    );
    // Tras el swap corrió el binario INSTALADO como hijo (su ruta y
    // sus argumentos en el registro), nunca el proceso viejo ni el
    // árbol `.anterior`, y sin `RELAY_REPO` heredado.
    let llamadas = std::fs::read_to_string(&log).expect("registro de llamadas");
    let instalado = esc.skill.join("bin/relay");
    assert!(
        llamadas.contains(&format!(
            "{}|install --repo {}|RELAY_REPO=\n",
            instalado.display(),
            esc.repo1.display()
        )),
        "{llamadas}"
    );
    assert!(
        llamadas.contains(&format!(
            "{}|install --repo {}|RELAY_REPO=\n",
            instalado.display(),
            esc.repo2.display()
        )),
        "{llamadas}"
    );
    assert!(
        llamadas.contains(&format!(
            "{}|motor instalar|RELAY_REPO=\n",
            instalado.display()
        )),
        "el motor se recarga con el binario instalado: {llamadas}"
    );
    assert!(!llamadas.contains(".anterior"), "{llamadas}");
    // Paquete completo: las tres piezas nuevas, la anterior guardada.
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        bin_nuevo
    );
    assert!(std::fs::read_to_string(esc.skill.join("SKILL.md"))
        .expect("skill")
        .contains("0.3.0"));
    assert!(esc.skill.join("adapters/nuevo.txt").is_file());
    assert!(!esc.skill.join("adapters/viejo.txt").exists());
    let anterior = relay_dist::update::anterior_de(&esc.skill);
    assert_eq!(
        std::fs::read(anterior.join("bin/relay")).expect("anterior"),
        stub("0.1.0")
    );
    // El proyecto sano quedó refrescado por el mismo camino de install.
    assert!(
        esc.repo1.join("AGENTS.md").is_file(),
        "entradas de repo1 escritas"
    );
    // Con servicio instalado, el motor se recargó vía el hijo (arriba).
    assert!(!out.contains("skipping restart"), "{out}");
}

#[cfg(unix)]
#[test]
fn check_solo_compara_y_no_toca_nada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let api = sirve_release("v0.3.0", &paquete_nuevo("0.3.0"));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &["--check"]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(codigo, 0, "{out}{err}");
    assert!(out.contains("update available"), "{out}");
    assert!(out.contains("0.3.0"), "{out}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.1.0")
    );
    assert!(!relay_dist::update::anterior_de(&esc.skill).exists());
}

#[cfg(unix)]
#[test]
fn merge_en_curso_no_toca_nada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let candado_dir = esc.gestion.join(".lanzar");
    std::fs::create_dir_all(&candado_dir).expect("lanzar");
    let candado = std::fs::File::create(candado_dir.join(".merge.lock")).expect("candado");
    candado.try_lock().expect("tomar el candado");
    let api = sirve_release("v0.3.0", &paquete_nuevo("0.3.0"));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("merge is in course"), "{err}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.1.0")
    );
    assert!(!relay_dist::update::anterior_de(&esc.skill).exists());
}

#[cfg(unix)]
#[test]
fn rollback_cli_respeta_el_esquema_y_vuelve_sin_red() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let api = sirve_release("v0.3.0", &paquete_nuevo("0.3.0"));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(codigo, 0, "{out}{err}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.3.0")
    );

    // Una base ya migrada más allá del paquete anterior: rollback fuera.
    let inbox = esc.gestion.join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    let db = relay_log::ruta_db(&inbox);
    {
        let base = relay_log::conectar(&db).expect("db");
        base.execute_batch("PRAGMA user_version = 99;")
            .expect("pragma");
    }
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &["--rollback"]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("schema"), "{err}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.3.0")
    );

    // Con la base en el esquema del paquete anterior, vuelve sin red.
    {
        let base = relay_log::conectar(&db).expect("db");
        base.execute_batch(&format!(
            "PRAGMA user_version = {};",
            relay_log::esquema::VERSION_ESQUEMA
        ))
        .expect("pragma");
    }
    let mut cmd = relay_en(&esc.home, &esc.casa, "http://127.0.0.1:1");
    cmd.args(args_update(&esc, &["--rollback"]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(codigo, 0, "{out}{err}");
    assert!(out.contains("rollback"), "{out}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.1.0")
    );
    assert!(esc.skill.join("adapters/viejo.txt").is_file());
}

#[cfg(unix)]
#[test]
fn clon_de_desarrollo_rechazado_por_la_cli() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let clon = tmp.path().join("clon");
    skill_vieja(&clon, "0.1.0");
    std::fs::create_dir_all(clon.join("crates/relay-cli")).expect("marca dev");
    let api = sirve_release("v0.3.0", &paquete_nuevo("0.3.0"));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args([
        "dist",
        "update",
        "--destino",
        &clon.to_string_lossy(),
        "--releases",
        "prueba/releases",
    ]);
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("skill_al_dia"), "{err}");
    assert_eq!(
        std::fs::read(clon.join("bin/relay")).expect("binario"),
        stub("0.1.0")
    );
}

#[cfg(unix)]
#[test]
fn merge_tomado_durante_la_descarga_no_cambia_nada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let candado_dir = esc.gestion.join(".lanzar");
    std::fs::create_dir_all(&candado_dir).expect("lanzar");
    let candado = candado_dir.join(".merge.lock");
    let api = sirve_release_con_candado("v0.3.0", &paquete_nuevo("0.3.0"), &candado);
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("merge is in course"), "{err}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.1.0"),
        "el candado de durante la descarga frena el swap"
    );
    assert!(!relay_dist::update::anterior_de(&esc.skill).exists());
    assert!(
        !Path::new(&format!("{}.nuevo", esc.skill.display())).exists(),
        "lo extraído se borra"
    );
}

#[cfg(unix)]
#[test]
fn rollback_refresca_con_el_binario_restaurado_y_nombra_el_fallo() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), true);
    let log = tmp.path().join("llamadas-rollback.log");
    let bin_viejo = stub_que_anota(&log);
    std::fs::write(esc.skill.join("bin/relay"), &bin_viejo).expect("bin viejo que anota");
    chmod_x(&esc.skill.join("bin/relay"));
    let api = sirve_release("v0.3.0", &paquete_nuevo("0.3.0"));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(
        codigo, 0,
        "el update swappea (el stub nuevo no falla)\n{out}{err}"
    );
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.3.0")
    );
    servicio_motor(&esc.home);
    let _ = std::fs::remove_file(&log);
    let mut cmd = relay_en(&esc.home, &esc.casa, "http://127.0.0.1:1");
    cmd.args(args_update(&esc, &["--rollback"]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "repo2 nombra el fallo del rollback\n{out}{err}");
    assert!(
        out.contains("plugin:"),
        "el rollback cierra con el mismo resumen, plugin incluido: {out}"
    );
    assert!(out.contains("PENDING"), "{out}");
    assert!(
        out.contains(&format!("--repo {}", esc.repo2.display())),
        "nombra el proyecto que falló con su comando: {out}"
    );
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario restaurado"),
        bin_viejo
    );
    let llamadas = std::fs::read_to_string(&log).expect("registro de llamadas");
    let restaurado = esc.skill.join("bin/relay");
    assert!(
        llamadas.contains(&format!(
            "{}|install --repo {}|RELAY_REPO=\n",
            restaurado.display(),
            esc.repo1.display()
        )),
        "refresca con el restaurado: {llamadas}"
    );
    assert!(
        llamadas.contains(&format!(
            "{}|install --repo {}|RELAY_REPO=\n",
            restaurado.display(),
            esc.repo2.display()
        )),
        "{llamadas}"
    );
    assert!(
        llamadas.contains(&format!(
            "{}|motor instalar|RELAY_REPO=\n",
            restaurado.display()
        )),
        "{llamadas}"
    );
    assert!(!llamadas.contains(".anterior"), "{llamadas}");
}

#[cfg(unix)]
#[test]
fn registro_ilegible_rechazado_antes_de_tocar_nada() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    std::fs::write(esc.casa.join("proyectos.toml"), b"esto no es [[toml\n").expect("registro roto");
    let api = sirve_release("v0.3.0", &paquete_nuevo("0.3.0"));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("proyectos.toml"), "nombra el archivo: {err}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.1.0"),
        "nada se tocó"
    );
    assert!(!relay_dist::update::anterior_de(&esc.skill).exists());
}

#[cfg(unix)]
#[test]
fn rollback_con_registro_o_base_ilegibles_se_niega_nombrando_el_archivo() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let api = sirve_release("v0.3.0", &paquete_nuevo("0.3.0"));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(codigo, 0, "{out}{err}");

    // Registro ilegible: el rollback no restaura nada.
    std::fs::write(esc.casa.join("proyectos.toml"), b"esto no es [[toml\n").expect("registro roto");
    let mut cmd = relay_en(&esc.home, &esc.casa, "http://127.0.0.1:1");
    cmd.args(args_update(&esc, &["--rollback"]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("proyectos.toml"), "nombra el registro: {err}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.3.0")
    );

    // Registro válido de nuevo, pero una eventos.db que existe y no
    // se puede leer: tampoco cuenta como «sin base».
    std::fs::write(
        esc.casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = {:?}\ngestion = {:?}\n[[proyecto]]\nrepo = {:?}\ngestion = {:?}\n",
            esc.repo1.to_string_lossy(),
            esc.gestion.to_string_lossy(),
            esc.repo2.to_string_lossy(),
            esc.gestion.to_string_lossy()
        ),
    )
    .expect("registro valido");
    let inbox = esc.gestion.join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    let db = relay_log::ruta_db(&inbox);
    std::fs::create_dir_all(db.parent().expect("padre de la base")).expect("carpeta de la base");
    std::fs::write(&db, b"esto no es una base sqlite").expect("base rota");
    let mut cmd = relay_en(&esc.home, &esc.casa, "http://127.0.0.1:1");
    cmd.args(args_update(&esc, &["--rollback"]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("eventos.db"), "nombra la base: {err}");
    assert!(err.contains(&db.to_string_lossy().into_owned()), "{err}");
    assert_eq!(
        std::fs::read(esc.skill.join("bin/relay")).expect("binario"),
        stub("0.3.0"),
        "nada se restauró"
    );
}

#[cfg(unix)]
#[test]
fn paquete_repite_ya_al_dia_y_completa_el_reinicio_que_fallo() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    servicio_motor(&esc.home);
    let log = tmp.path().join("llamadas-motor.log");
    let marca = tmp.path().join("motor-arreglado");
    let bin_nuevo = stub_motor_que_falla(&log, &marca);
    let api = sirve_release("v0.3.0", &paquete_con_binario("0.3.0", bin_nuevo.clone()));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(
        codigo, 0,
        "el reinicio fallido sale distinto de 0\n{out}{err}"
    );
    assert!(out.contains("is now v0.3.0"), "{out}");
    assert!(
        out.contains("plugin:"),
        "el resumen del paquete incluye la línea del plugin: {out}"
    );
    assert!(out.contains("NOT restarted"), "{out}");
    assert!(
        out.contains("PENDING") && out.contains("relay motor instalar"),
        "nombra el comando que lo arregla: {out}"
    );
    // El paquete ya quedó actualizado; al quedar el motor reparable,
    // repetir ya al día corre el mismo cierre y sale 0.
    std::fs::write(&marca, b"ok\n").expect("marca");
    let _ = std::fs::remove_file(&log);
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(codigo, 0, "{out}{err}");
    assert!(out.contains("already up to date (0.3.0)"), "{out}");
    assert!(out.contains("plugin:"), "{out}");
    assert!(!out.contains("PENDING"), "{out}");
    let llamadas = std::fs::read_to_string(&log).expect("registro de llamadas");
    assert!(
        llamadas.contains("motor instalar"),
        "ya al día también reinicia el motor: {llamadas}"
    );
}

#[cfg(unix)]
#[test]
fn un_repo_registrado_que_no_existe_no_se_crea_y_el_resumen_lo_nombra() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    std::fs::remove_dir(&esc.repo2).expect("repo2 borrado");
    let log = tmp.path().join("llamadas-ausente.log");
    let bin_nuevo = stub_que_anota(&log);
    let api = sirve_release("v0.3.0", &paquete_con_binario("0.3.0", bin_nuevo.clone()));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(codigo, 0, "un repo ausente no cambia la salida\n{out}{err}");
    assert!(!esc.repo2.exists(), "la carpeta borrada no se recrea");
    assert!(
        out.contains(&esc.repo2.to_string_lossy().into_owned()),
        "el resumen lo nombra: {out}"
    );
    assert!(
        out.contains("proyectos.toml"),
        "el resumen dice que se quite del registro: {out}"
    );
    assert!(!out.contains("PENDING"), "{out}");
    assert!(out.contains("plugin:"), "{out}");
    let llamadas = std::fs::read_to_string(&log).expect("registro de llamadas");
    assert!(
        llamadas.contains(&format!("install --repo {}", esc.repo1.display())),
        "el repo que existe sí se refresca: {llamadas}"
    );
    assert!(
        !llamadas.contains(&format!("install --repo {}", esc.repo2.display())),
        "el repo ausente ni se intenta: {llamadas}"
    );
}

#[cfg(unix)]
#[test]
fn con_merge_en_curso_repetir_ya_al_dia_no_reinicia_el_motor() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    servicio_motor(&esc.home);
    let log = tmp.path().join("llamadas-merge.log");
    let bin_nuevo = stub_que_anota(&log);
    let api = sirve_release("v0.3.0", &paquete_con_binario("0.3.0", bin_nuevo.clone()));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_eq!(codigo, 0, "{out}{err}");

    let candado_dir = esc.gestion.join(".lanzar");
    std::fs::create_dir_all(&candado_dir).expect("lanzar");
    let candado = std::fs::File::create(candado_dir.join(".merge.lock")).expect("candado");
    candado.try_lock().expect("tomar el candado");
    let _ = std::fs::remove_file(&log);
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.args(args_update(&esc, &[]));
    let (codigo, out, err) = correr(&mut cmd);
    assert_ne!(codigo, 0, "{out}{err}");
    assert!(err.contains("merge is in course"), "{err}");
    let llamadas = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        !llamadas.contains("motor instalar"),
        "con un merge en curso no reinicia el motor: {llamadas}"
    );
    drop(candado);
}

/// Like [`stub_que_anota`], but `generar` runs the real program under
/// test: what the close leaves in the project is what `relay generar`
/// really writes.
#[cfg(unix)]
fn stub_with_real_generar(log: &Path) -> Vec<u8> {
    let real = relay_core::testkit::bin::relay!();
    format!(
        "#!/bin/sh\nprintf '%s|%s|RELAY_REPO=%s\\n' \"$0\" \"$*\" \"${{RELAY_REPO-}}\" >> '{}'\n\
         case \"$1\" in\n install) [ -d \"$3\" ] || exit 1; printf 'instalado\\n' > \"$3/AGENTS.md\" ;;\n \
         generar) exec '{}' \"$@\" ;;\n esac\nexit 0\n",
        log.display(),
        Path::new(real.get_program()).display()
    )
    .into_bytes()
}

/// A git project whose committed `.agent-relay/README.md` comes from an
/// older template, plus a committed file of the person's own.
#[cfg(unix)]
fn project_with_old_template(repo: &Path) -> String {
    let tree = repo.join(".agent-relay");
    std::fs::create_dir_all(&tree).expect("tree");
    std::fs::write(tree.join("proyecto.toml"), "gate = \"true\"\n").expect("config");
    relay_gate::arbol_generado::escribir_vigente(repo).expect("generated tree");
    std::fs::write(tree.join("README.md"), "text of an older template\n").expect("old readme");
    relay_gate::arbol_generado::verificar(repo).expect_err("the old template is stale");
    relay_core::testkit::git::init(repo, "notes.txt", "mine\n").expect("git")
}

/// Registers `repos`, each with its own management folder; the ones in
/// `paused` are paused.
#[cfg(unix)]
fn register(esc: &Escena, repos: &[&Path], paused: &[&Path]) {
    let gestion = |repo: &Path| format!("{}-gestion", repo.display());
    let mut text = String::new();
    for repo in repos {
        text.push_str(&format!(
            "[[proyecto]]\nrepo = {:?}\ngestion = {:?}\n",
            repo.to_string_lossy(),
            gestion(repo)
        ));
    }
    for repo in paused {
        text.push_str(&format!("[[pausado]]\ngestion = {:?}\n", gestion(repo)));
    }
    std::fs::write(esc.casa.join("proyectos.toml"), text).expect("registry");
}

/// One update to a package whose program is `program`, cut off from any
/// git repository above the temp dir.
#[cfg(unix)]
fn update_to(tmp: &Path, esc: &Escena, program: Vec<u8>) -> (i32, String, String) {
    let api = sirve_release("v0.3.0", &paquete_con_binario("0.3.0", program));
    let mut cmd = relay_en(&esc.home, &esc.casa, &api);
    cmd.env("GIT_CEILING_DIRECTORIES", tmp);
    cmd.args(args_update(esc, &[]));
    correr(&mut cmd)
}

/// The summary line that lists what `repo` has to commit.
#[cfg(unix)]
fn commit_line<'a>(out: &'a str, repo: &Path) -> Option<&'a str> {
    out.lines()
        .find(|l| l.starts_with("  commit:") && l.contains(&*repo.to_string_lossy()))
}

/// ACTUALIZAR-REGENERA: the template moved with the new version, so the
/// update regenerates the project and names what is left to commit. The
/// person's own change is not on the list and nothing is committed.
#[cfg(unix)]
#[test]
fn the_update_regenerates_a_stale_project_and_names_the_files_to_commit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let project = tmp.path().join("proyecto ñandú");
    let head = project_with_old_template(&project);
    std::fs::write(project.join("notes.txt"), "mine, edited\n").expect("own change");
    register(&esc, &[&project], &[]);
    let log = tmp.path().join("calls.log");
    let (code, out, err) = update_to(tmp.path(), &esc, stub_with_real_generar(&log));

    assert_eq!(code, 0, "files to commit are a notice: {out}{err}");
    relay_gate::arbol_generado::verificar(&project).expect("the generated tree is current");
    let line = commit_line(&out, &project).unwrap_or_else(|| panic!("no commit line: {out}"));
    assert!(line.contains(".agent-relay/README.md"), "{line}");
    assert!(line.contains("AGENTS.md"), "written by install: {line}");
    assert!(line.contains("push them to main"), "{line}");
    assert!(!line.contains("ORG.md"), "unchanged file: {line}");
    assert!(!out.contains("notes.txt"), "the person's own file: {out}");
    assert!(!out.contains("PENDING"), "{out}");
    assert_eq!(
        relay_core::testkit::git::run(&project, &["rev-parse", "HEAD"]),
        head,
        "the update never commits"
    );
    let calls = std::fs::read_to_string(&log).expect("calls");
    let installed = esc.skill.join("bin/relay");
    let install = calls.find(&format!(
        "{}|install --repo {}",
        installed.display(),
        project.display()
    ));
    let generar = calls.find(&format!(
        "{}|generar {}|RELAY_REPO=\n",
        installed.display(),
        project.display()
    ));
    assert!(
        install.is_some() && install < generar,
        "the installed program regenerates after install: {calls}"
    );

    // Once committed there is nothing left to say.
    relay_core::testkit::git::run(&project, &["add", "-A"]);
    relay_core::testkit::git::run(&project, &["commit", "-qm", "relay files"]);
    let (code, out, err) = update_to(tmp.path(), &esc, stub_with_real_generar(&log));
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(commit_line(&out, &project), None, "{out}");
}

/// A project that never declared a generated tree does not get one, and a
/// folder that is not a git repository has nothing to commit.
#[cfg(unix)]
#[test]
fn a_project_without_config_is_not_generated() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let log = tmp.path().join("calls.log");
    let (code, out, err) = update_to(tmp.path(), &esc, stub_with_real_generar(&log));
    assert_eq!(code, 0, "{out}{err}");
    assert!(!esc.repo1.join(".agent-relay").exists());
    let calls = std::fs::read_to_string(&log).expect("calls");
    assert!(!calls.contains("generar"), "{calls}");
    assert!(esc.repo1.join("AGENTS.md").is_file(), "still refreshed");
    assert!(!out.contains("  commit:"), "not a git repository: {out}");
}

/// A broken `proyecto.toml` stays pending with its command; the project
/// after it, paused, is still brought up to date.
#[cfg(unix)]
#[test]
fn a_broken_config_is_pending_and_a_paused_project_is_still_regenerated() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let broken = tmp.path().join("a-broken");
    let paused = tmp.path().join("b-paused");
    project_with_old_template(&broken);
    project_with_old_template(&paused);
    std::fs::write(broken.join(".agent-relay/proyecto.toml"), "gate = [[\n").expect("broken");
    register(&esc, &[&broken, &paused], &[&paused]);
    let log = tmp.path().join("calls.log");
    let (code, out, err) = update_to(tmp.path(), &esc, stub_with_real_generar(&log));
    assert_eq!(code, 1, "{out}{err}");
    let pending: Vec<&str> = out.lines().filter(|l| l.contains("PENDING")).collect();
    assert_eq!(pending.len(), 1, "{out}");
    assert!(
        pending[0].ends_with(&format!("relay generar {}", broken.display())),
        "{out}"
    );
    relay_gate::arbol_generado::verificar(&paused).expect("the paused project is current");
    assert!(commit_line(&out, &paused).is_some(), "{out}");
}

/// A registered path that cannot be read is not a missing project: it is
/// left pending, never advised for removal, and nothing runs on it.
#[cfg(unix)]
#[test]
fn a_repo_that_cannot_be_read_is_pending_and_never_called_missing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let esc = escena(tmp.path(), false);
    let looped = tmp.path().join("loop");
    std::os::unix::fs::symlink(&looped, &looped).expect("symlink loop");
    register(&esc, &[&looped, &esc.repo1], &[]);
    let log = tmp.path().join("calls.log");
    let (code, out, err) = update_to(tmp.path(), &esc, stub_que_anota(&log));
    assert_eq!(code, 1, "{out}{err}");
    assert!(!out.contains("  missing:"), "{out}");
    assert!(
        out.lines()
            .any(|l| l.contains("PENDING") && l.contains(&*looped.to_string_lossy())),
        "{out}"
    );
    let calls = std::fs::read_to_string(&log).expect("calls");
    assert!(!calls.contains(&*looped.to_string_lossy()), "{calls}");
    assert!(
        calls.contains(&format!("install --repo {}", esc.repo1.display())),
        "the other project is still refreshed: {calls}"
    );
}
