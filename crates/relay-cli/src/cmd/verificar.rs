//! `relay verificar [proyecto]`: session gate. The commit hook calls the
//! binary straight. `Ok` exits 0; a rejection names the fix and exits 1;
//! misuse exits 2.
//!
//! - No auto-repair: a stale row is rejected and the session re-registers
//!   with `relay registrar --rol <rol>`.
//! - Identity comes from [`resolver_sesion`]: the explicit option, then
//!   `AGENT_RELAY_SESION`, then each adapter's declared session variables.
//! - The liveness probe is the archived mark plus the one owner,
//!   `relay_engine::reacciones::viveza_de` (through `sesion_viva_con`).

use crate::args::{posicional, tomar};
use relay_core::entorno::{Entorno, Sistema};
use std::path::{Path, PathBuf};

/// Management root of `proyecto`: the dev-marker route first (a worktree
/// answers with its owning gestion), else the declared gestion (env,
/// config or itself). An inconsistent marker rejects.
pub(crate) fn raiz_gestion(sistema: &impl Entorno, proyecto: &Path) -> Result<PathBuf, String> {
    let sin_env = sistema
        .var("AGENT_RELAY_GESTION")
        .is_none_or(|v| v.trim().is_empty())
        && sistema.var("GESTION").is_none_or(|v| v.trim().is_empty());
    if sin_env {
        match relay_engine::delivery::marker(proyecto) {
            Ok(Some(datos)) => {
                let ruta = datos
                    .get("gestion")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "marcador de worktree sin gestion".to_string())?;
                let ruta = Path::new(ruta);
                let ruta = if ruta.is_absolute() {
                    ruta.to_path_buf()
                } else {
                    proyecto.join(ruta)
                };
                return Ok(ruta);
            }
            Ok(None) => {}
            Err(motivo) => return Err(motivo),
        }
    }
    Ok(relay_config::gestion_declarada(proyecto))
}

/// The adapters that declare a session variable who may be calling:
/// the project's own first (a project-local declaration wins over the
/// checkout's by name), then the tool checkout's (`raiz_repo`), then the
/// installed skill's beside this binary. Union, deduplicated by name; a
/// missing folder simply contributes nothing.
pub(crate) fn adapters_de(proyecto: &Path) -> Vec<relay_engine_base::firmante::Adapter> {
    let mut dirs: Vec<PathBuf> = vec![proyecto.join("adapters")];
    if let Some(raiz) = relay_core::raiz::raiz_repo() {
        dirs.push(raiz.join("adapters"));
    }
    if let Some(skill) = relay_core::entorno::exe_real().and_then(|exe| {
        exe.parent()
            .and_then(|bin| bin.parent())
            .map(Path::to_path_buf)
    }) {
        dirs.push(skill.join("adapters"));
    }
    let mut salida: Vec<relay_engine_base::firmante::Adapter> = Vec::new();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for adapter in relay_engine_base::firmante::adapters(&dir) {
            if !salida.iter().any(|a| a.nombre == adapter.nombre) {
                salida.push(adapter);
            }
        }
    }
    salida
}

/// The session and harness of whoever calls: the explicit option first,
/// then `AGENT_RELAY_SESION`, then the `variables_sesion` each adapter in
/// `soportados` declares. The harness follows the same chain
/// (`--harness`, `AGENT_RELAY_HARNESS`, the adapter that declared the
/// session variable present). `None` when no session is recognizable:
/// callers never invent one. The single resolver behind `registrar`,
/// `verificar`, `quien` and `setup`.
pub(crate) fn resolver_sesion(
    sistema: &impl Entorno,
    explicita: Option<&str>,
    harness_explicito: Option<&str>,
    soportados: &[relay_engine_base::firmante::Adapter],
) -> Option<(String, Option<String>)> {
    let limpia = |valor: Option<String>| {
        valor
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
    };
    let del_adapter = soportados.iter().find_map(|adapter| {
        adapter.variables_sesion.iter().find_map(|variable| {
            limpia(sistema.var(variable)).map(|sid| (sid, adapter.nombre.clone()))
        })
    });
    let sesion = limpia(explicita.map(str::to_string))
        .or_else(|| limpia(sistema.var("AGENT_RELAY_SESION")))
        .or_else(|| del_adapter.as_ref().map(|(sid, _)| sid.clone()))?;
    let harness = limpia(harness_explicito.map(str::to_string))
        .or_else(|| limpia(sistema.var("AGENT_RELAY_HARNESS")))
        .or_else(|| del_adapter.map(|(_, nombre)| nombre));
    Some((sesion, harness))
}

/// The three generated files, like `arbol_generado::ARCHIVOS_GENERADOS`.
const GENERADOS: [&str; 3] = ["README.md", "ORG.md", "FLUJO.md"];

fn pasos(sistema: &impl Entorno) -> String {
    let min = sistema
        .var("RELAY_SKILL_MIN")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| relay_gate::arbol_fuente::SKILL_MIN.to_string());
    format!(
        "1) carga la skill (versión mínima {min}), \
         2) regístrate (`relay registrar --rol <rol>`), \
         3) lee `.agent-relay/ORG.md` y `.agent-relay/FLUJO.md`"
    )
}

/// `.agent-relay/` of `partida` or the closest parent that has the three
/// generated files.
pub(crate) fn arbol_vigente(partida: &Path) -> Option<PathBuf> {
    let mut nivel = if partida.is_file() {
        partida
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    } else {
        partida.to_path_buf()
    };
    loop {
        let base = nivel.join(".agent-relay");
        if GENERADOS.iter().all(|n| base.join(n).is_file()) {
            return Some(nivel);
        }
        match nivel.parent() {
            Some(padre) if padre != nivel => nivel = padre.to_path_buf(),
            _ => return None,
        }
    }
}

/// Another repo's management dir (M-4329, M-6495): the generated tree there
/// belongs to someone else, so there is nothing to demand here.
fn es_gestion_ajena(sistema: &impl Entorno, proyecto: &Path) -> bool {
    let real = relay_core::fs::canonical(proyecto).unwrap_or_else(|_| proyecto.to_path_buf());
    let casa = sistema
        .var("AGENT_RELAY_DIR")
        .filter(|c| !c.trim().is_empty())
        .or_else(|| sistema.var("HOME"));
    let Some(casa) = casa else { return false };
    let filas = relay_engine_base::contexto::proyectos_registrados(Some(Path::new(&casa)));
    filas.iter().any(|(repo, gestion)| {
        let (Ok(r_repo), Ok(r_gestion)) = (
            relay_core::fs::canonical(Path::new(repo)),
            relay_core::fs::canonical(Path::new(gestion)),
        ) else {
            return false;
        };
        r_gestion == real && r_repo != real
    })
}

#[derive(Debug, Clone)]
pub(crate) struct Fila {
    pub(crate) sesion: Option<String>,
    pub(crate) rol: Option<String>,
    pub(crate) hash: Option<String>,
    pub(crate) buzon: Option<String>,
    pub(crate) harness: Option<String>,
    /// Agent token that owns the row (IDENTIDAD-AGENTE); `None` is legacy.
    pub(crate) token: Option<String>,
}

/// Private registry rows: the `sesiones` table plus the frozen
/// `registro.jsonl` rows, deduped ([`relay_log::sesiones_todas`]); a
/// broken line is skipped.
pub(crate) fn registrados(raiz_gestion: &Path) -> Vec<Fila> {
    relay_log::sesiones_todas(
        relay_log::connect_if_present(&relay_log::ruta_db(&raiz_gestion.join("inbox"))).as_ref(),
        raiz_gestion,
    )
    .iter()
    .filter(|v| v.is_object())
    .map(|v| Fila {
        sesion: v
            .get("sesion")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        rol: v
            .get("rol")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        buzon: v
            .get("buzon")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        hash: v
            .get("hash")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        harness: v
            .get("harness")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        token: v
            .get("token")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
    })
    .collect()
}

/// Archived session ids (`.sesiones/YYYY-MM/*.jsonl.gz` on disk).
fn archivadas(raiz_gestion: &Path) -> Vec<String> {
    let base = raiz_gestion.join(".sesiones");
    let meses = std::fs::read_dir(&base);
    let mut ids = Vec::new();
    let Ok(meses) = meses else { return ids };
    for mes in meses.flatten() {
        let nombre = mes.file_name().to_string_lossy().into_owned();
        let es_mes = nombre.len() == 7
            && nombre.as_bytes()[4] == b'-'
            && nombre[..4].chars().all(|c| c.is_ascii_digit())
            && nombre[5..].chars().all(|c| c.is_ascii_digit());
        if !es_mes || !mes.path().is_dir() {
            continue;
        }
        for archivo in std::fs::read_dir(mes.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let n = archivo.file_name().to_string_lossy().into_owned();
            if let Some(id) = n.strip_suffix(".jsonl.gz") {
                ids.push(id.to_string());
            }
        }
    }
    ids
}

/// Dead by the archived mark or the liveness owner; unreadable counts as
/// alive (unknown harness or store reads as alive). An idle store row with
/// no recorded dev process is a supervisor at rest (PM/PO sit between
/// turns): the registration gate accepts it. `viveza_de` keeps reading
/// `Inactiva` without a process as `Muerta` for the dev lifecycle
/// (VIVEZA-INACTIVA-NO-ES-MUERTA); that rule stays in `reacciones.rs`.
fn muerta(sistema: &impl Entorno, raiz: &Path, fila: &Fila, archivadas: &[String]) -> bool {
    let sesion_viva = fila.sesion.as_deref().unwrap_or("");
    if sesion_viva.is_empty() || archivadas.iter().any(|a| a == sesion_viva) {
        return !sesion_viva.is_empty();
    }
    let puerto = relay_engine::lanzador::encolar::PuertoHarness::new(
        raiz,
        relay_harness::sesion::Opencode::del_entorno(sistema),
    );
    let datos = serde_json::json!({"session": sesion_viva, "harness": fila.harness.as_deref()});
    if relay_engine::efectos_motor::sesion_viva_con(&puerto, &datos) {
        return false;
    }
    // No dev process is passed here: an `inactiva` store row is alive.
    use relay_engine::lanzador::encolar::Puerto as _;
    puerto.estado(sesion_viva) != Some("inactiva")
}

/// Whether a rejection cause is about this session (no session detected,
/// not registered, or a stale registration hash) — the only causes the
/// caller fixes by registering again. `relay setup` reuses this exact
/// classification for its own first-fix line.
pub(crate) fn es_causa_de_sesion(mensaje: &str) -> bool {
    mensaje.contains("no registrada")
        || mensaje.contains("no session detected")
        || mensaje.contains("hash viejo")
}

/// The printed rejection: a cause unrelated to the session is not fixed
/// by registering, so it remits to `relay setup --check` — the first
/// pending row there names the actual fix.
fn mensaje_rechazo(mensaje: &str) -> String {
    if es_causa_de_sesion(mensaje) {
        mensaje.to_string()
    } else {
        format!(
            "{mensaje}; this is not a session problem: run `relay setup --check` \
             and fix its first pending row"
        )
    }
}

/// Rejection with the context the hook needs.
fn rechazo(mensaje: &str) -> i32 {
    eprintln!("relay verificar: {}", mensaje_rechazo(mensaje));
    1
}

/// Gate over `args`; `sistema` is injected for tests.
pub fn ejecutar(args: &[String], sistema: &impl Entorno) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        eprintln!("uso: relay verificar [proyecto] [--sesion SID]");
        return 2;
    }
    match evaluar(args, sistema) {
        Ok(()) => 0,
        Err(mensaje) => rechazo(&mensaje),
    }
}

/// The gate evaluation without printing the rejection: `Err` carries the
/// exact message [`ejecutar`] prints, so a composing caller (`relay
/// setup`) can name the first fix verificar itself named. The `Ok` paths
/// print their OK line here, as before.
pub(crate) fn evaluar(args: &[String], sistema: &impl Entorno) -> Result<(), String> {
    evaluar_con(args, sistema, true)
}

/// [`evaluar`] without its OK lines: the read-only `relay setup --check`
/// reuses this exact evaluation for its PO-session row, and its own
/// output (text or JSON) must stay clean.
pub(crate) fn evaluar_silencioso(args: &[String], sistema: &impl Entorno) -> Result<(), String> {
    evaluar_con(args, sistema, false)
}

fn evaluar_con(args: &[String], sistema: &impl Entorno, anunciar: bool) -> Result<(), String> {
    let partida = posicional(args, &["--sesion"]).map_or_else(|| PathBuf::from("."), PathBuf::from);
    let Some(arbol) = arbol_vigente(&partida) else {
        if anunciar {
            println!("OK: sesión registrada con `.agent-relay/` vigente");
        }
        return Ok(());
    };
    if es_gestion_ajena(sistema, &arbol) {
        if anunciar {
            println!("OK: sesión registrada con `.agent-relay/` vigente");
        }
        return Ok(());
    }
    let pasos = pasos(sistema);
    if let Some(motivo) = skill_vieja(sistema) {
        return Err(motivo);
    }
    let actual = match relay_gate::arbol_generado::verificar(&arbol) {
        Ok(hash) => hash,
        Err(motivo) => return Err(format!("sin `.agent-relay/` vigente: {motivo}; {pasos}")),
    };
    let raiz = raiz_gestion(sistema, &arbol)?;
    let muertas = archivadas(&raiz);
    let filas: Vec<Fila> = registrados(&raiz)
        .into_iter()
        .filter(|f| {
            f.sesion
                .as_deref()
                .is_some_and(|s| !muertas.iter().any(|a| a == s))
        })
        .collect();
    if filas.is_empty() {
        if anunciar {
            println!("OK: sesión registrada con `.agent-relay/` vigente");
        }
        return Ok(());
    }
    let soportados = adapters_de(&arbol);
    let sesion = resolver_sesion(
        sistema,
        tomar(args, "--sesion").as_deref(),
        None,
        &soportados,
    )
    .map(|(sesion, _)| sesion);
    let Some(sesion) = sesion else {
        return Err(format!(
            "no session detected (declare AGENT_RELAY_SESION or run inside your agent session): {pasos}"
        ));
    };
    let mias: Vec<&Fila> = filas
        .iter()
        .filter(|f| {
            f.sesion.as_deref() == Some(sesion.as_str()) && !muerta(sistema, &raiz, f, &muertas)
        })
        .collect();
    if mias.is_empty() {
        return Err(format!(
            "sesión no registrada con esta versión de `.agent-relay/`: {pasos}"
        ));
    }
    if mias
        .iter()
        .any(|f| f.hash.as_deref() != Some(actual.as_str()))
    {
        return Err(format!(
            "hash viejo de `.agent-relay/` (regenerado): {pasos}; \
             vuelve a registrarte con `relay registrar --rol <rol>` para seguir actuando"
        ));
    }
    let _ = actual;
    if anunciar {
        println!("OK: sesión registrada con `.agent-relay/` vigente");
    }
    Ok(())
}

/// CLI entry: the real environment.
pub fn run(args: &[String]) -> i32 {
    ejecutar(args, &Sistema)
}

/// Parse `a.b.c` into comparable parts; non-numeric tails count as 0.
fn partes(version: &str) -> Vec<u64> {
    version
        .trim()
        .split('.')
        .map(|p| {
            p.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

/// `metadata.version` from a SKILL.md frontmatter.
pub(crate) fn version_de_skill(texto: &str) -> Option<String> {
    let cuerpo = texto.strip_prefix("---")?;
    let cabecera = cuerpo.split("\n---").next()?;
    cabecera.lines().find_map(|l| {
        l.trim()
            .strip_prefix("version:")
            .map(|v| v.trim().trim_matches('"').to_string())
    })
}

/// The installed skill version: `RELAY_SKILL_VERSION` (test seam), else the
/// `SKILL.md` beside `<skill>/bin/relay`. `None` when neither exists (dev
/// builds), so a checkout never fails this gate.
fn version_instalada(sistema: &impl Entorno) -> Option<String> {
    if let Some(v) = sistema
        .var("RELAY_SKILL_VERSION")
        .filter(|v| !v.trim().is_empty())
    {
        return Some(v.trim().to_string());
    }
    let exe = relay_core::entorno::exe_real()?;
    let skill = exe.parent()?.parent()?.join("SKILL.md");
    version_de_skill(&std::fs::read_to_string(skill).ok()?)
}

/// Rejection text when the installed skill is older than `skill_min`.
fn skill_vieja(sistema: &impl Entorno) -> Option<String> {
    let min = sistema
        .var("RELAY_SKILL_MIN")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| relay_gate::arbol_fuente::SKILL_MIN.to_string());
    let tengo = version_instalada(sistema)?;
    (partes(&tengo) < partes(&min)).then(|| {
        format!(
            "skill {tengo} is older than skill_min {min} (binary {}): \
             update with `relay update`, then re-run `relay registrar --rol <rol>`",
            env!("CARGO_PKG_VERSION")
        )
    })
}
#[cfg(test)]
mod pruebas {
    use super::*;
    use std::collections::HashMap;

    struct Falso {
        vars: HashMap<String, String>,
    }

    impl Entorno for Falso {
        fn var(&self, nombre: &str) -> Option<String> {
            self.vars.get(nombre).cloned()
        }
    }

    fn falso(vars: &[(&str, &str)]) -> Falso {
        Falso {
            vars: vars
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        }
    }

    #[test]
    fn sin_arbol_pasa() {
        // `arbol_vigente` walks upward. This harness's TMPDIR lives inside
        // the checkout (`target/relay-tmp`), so a tempdir there inherits
        // the project's own tree and never reaches the "no tree" case: use
        // a base outside it when that happens (Unix `/tmp`; elsewhere the
        // system temp has no checkout above it).
        let base = std::env::temp_dir();
        let base = if base.ancestors().any(|p| p.join(".agent-relay").is_dir())
            && Path::new("/tmp").is_dir()
        {
            PathBuf::from("/tmp")
        } else {
            base
        };
        let tmp = tempfile::Builder::new()
            .prefix("sav-verificar-")
            .tempdir_in(&base)
            .expect("tempdir");
        let env = falso(&[("HOME", tmp.path().to_str().expect("utf8"))]);
        let arg = tmp.path().to_string_lossy().into_owned();
        assert_eq!(ejecutar(&[arg], &env), 0);
    }

    #[test]
    fn ayuda_es_mal_uso() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let env = falso(&[("HOME", tmp.path().to_str().expect("utf8"))]);
        assert_eq!(ejecutar(&["--help".to_string()], &env), 2);
    }

    /// A project whose dev marker names `gestion`, with the three generated
    /// files (no `proyecto.toml`: the generated-tree hash is empty), one
    /// registry row for `registrada` and an idle store row for `en_tienda`.
    fn mundo(registrada: &str, en_tienda: &str) -> (tempfile::TempDir, tempfile::TempDir, PathBuf) {
        let proyecto = tempfile::tempdir().expect("proyecto");
        let gestion = tempfile::tempdir().expect("gestion");
        let gitdir = proyecto.path().join(".gitdir");
        std::fs::create_dir_all(&gitdir).expect("gitdir");
        std::fs::write(
            proyecto.path().join(".git"),
            format!("gitdir: {}\n", gitdir.display()),
        )
        .expect("git");
        std::fs::write(
            gitdir.join("relay-dev.json"),
            serde_json::json!({
                "directory": proyecto.path().to_str().expect("utf8"),
                "gestion": gestion.path().to_str().expect("utf8"),
            })
            .to_string(),
        )
        .expect("marca");
        let arbol = proyecto.path().join(".agent-relay");
        std::fs::create_dir_all(&arbol).expect("arbol");
        for nombre in GENERADOS {
            std::fs::write(arbol.join(nombre), "generado\n").expect("generado");
        }
        std::fs::create_dir_all(gestion.path().join(".sesiones")).expect("sesiones");
        std::fs::write(
            gestion.path().join(".sesiones/registro.jsonl"),
            serde_json::json!({"sesion": registrada, "hash": "", "harness": "opencode"})
                .to_string()
                + "\n",
        )
        .expect("registro");
        let db = gestion.path().join("opencode.db");
        crate::despertar_fixture::sembrar_sesion_ociosa(&db, en_tienda);
        (proyecto, gestion, db)
    }

    fn entorno(db: &Path, sesion: &str) -> Falso {
        falso(&[
            ("AGENT_RELAY_SESION", sesion),
            ("OPENCODE_DB", db.to_str().expect("utf8")),
        ])
    }

    /// ONBOARDING-AGENTE point 4: a rejection unrelated to the session
    /// remits to `relay setup --check`; a session cause does not.
    #[test]
    fn rechazo_ajeno_a_la_sesion_remite_a_setup_check() {
        let ajeno = mensaje_rechazo("sin `.agent-relay/` vigente: hazlo");
        assert!(ajeno.contains("relay setup --check"), "{ajeno}");
        let skill = mensaje_rechazo("skill 0.0.1 is older than skill_min 9.0.0");
        assert!(skill.contains("relay setup --check"), "{skill}");
        let sesion = mensaje_rechazo("sesión no registrada: hazlo");
        assert!(!sesion.contains("relay setup --check"), "{sesion}");
        assert_eq!(sesion, "sesión no registrada: hazlo");
    }

    /// ACTUALIZAR-REGENERA: with a stale generated tree the rejection says
    /// which file differs and the command that fixes it.
    #[test]
    fn a_stale_tree_is_rejected_naming_the_file_and_relay_generar() {
        let (proyecto, _gestion, db) = mundo("ses_ociosa", "ses_ociosa");
        std::fs::write(
            proyecto.path().join(".agent-relay/proyecto.toml"),
            "gate = \"true\"\n",
        )
        .expect("config");
        relay_gate::arbol_generado::escribir_vigente(proyecto.path()).expect("tree");
        std::fs::write(proyecto.path().join(".agent-relay/README.md"), "old\n").expect("old");
        let env = entorno(&db, "ses_ociosa");
        let arg = proyecto.path().to_string_lossy().into_owned();
        let mensaje = evaluar_silencioso(&[arg], &env).expect_err("stale tree");
        assert!(mensaje.contains("relay generar"), "{mensaje}");
        assert!(mensaje.contains("README.md)"), "{mensaje}");
        assert!(!es_causa_de_sesion(&mensaje), "{mensaje}");
    }

    /// A supervisor at rest: the row is registered, the store keeps it
    /// `inactiva` and no dev process was recorded. `viveza_de` reads that as
    /// Muerta for devs; `verificar` must accept it (it did before 346d23cf).
    #[test]
    fn una_sesion_registrada_inactiva_sin_proceso_pasa() {
        let (proyecto, _gestion, db) = mundo("ses_ociosa", "ses_ociosa");
        let env = entorno(&db, "ses_ociosa");
        let arg = proyecto.path().to_string_lossy().into_owned();
        assert_eq!(ejecutar(&[arg], &env), 0);
    }

    /// SESION-PO-SE-DETECTA 1: with only an adapter's own session
    /// variable set (no `AGENT_RELAY_SESION`), verificar recognizes the
    /// registered session, whichever adapter declares the variable.
    #[test]
    fn verificar_reconoce_la_sesion_de_cada_adapter_sin_agent_relay_sesion() {
        for variable in [
            "CLAUDE_CODE_SESSION_ID",
            "OPENCODE_SESSION_ID",
            "GROK_SESSION_ID",
            "FICTICIO_SESSION_ID",
        ] {
            let (proyecto, _gestion, db) = mundo("ses_ociosa", "ses_ociosa");
            let env = falso(&[
                (variable, "ses_ociosa"),
                ("OPENCODE_DB", db.to_str().expect("utf8")),
            ]);
            let arg = proyecto.path().to_string_lossy().into_owned();
            assert_eq!(ejecutar(&[arg], &env), 0, "{variable}");
        }
    }

    /// The exception is only for an idle row that exists: a session the
    /// store does not know stays dead.
    #[test]
    fn una_sesion_ausente_de_la_tienda_sigue_muerta() {
        let (proyecto, _gestion, db) = mundo("ses_ociosa", "ses_otra");
        let env = entorno(&db, "ses_ociosa");
        let fila = Fila {
            sesion: Some("ses_ociosa".to_string()),
            rol: None,
            hash: Some(String::new()),
            buzon: None,
            harness: Some("opencode".to_string()),
            token: None,
        };
        assert!(muerta(&env, proyecto.path(), &fila, &[]));
    }
}
