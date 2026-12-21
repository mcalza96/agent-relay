//! `relay verificar [proyecto]`: session gate. The commit hook calls the
//! binary straight. `Ok` exits 0; a rejection names the fix and exits 1;
//! misuse exits 2.
//!
//! - No auto-repair: a stale row is rejected and the session re-registers
//!   with `relay registrar --rol <rol>`.
//! - Identity comes from `AGENT_RELAY_SESION` only.
//! - The liveness probe is the archived mark plus the one owner,
//!   `relay_engine::reacciones::viveza_de` (through `sesion_viva_con`).

use relay_core::entorno::{Entorno, Sistema};
use std::path::{Path, PathBuf};

/// Management root of `proyecto`: the dev-marker route first (a worktree
/// answers with its owning gestion), else the declared gestion (env,
/// config or itself). An inconsistent marker rejects.
pub(crate) fn raiz_gestion(sistema: &impl Entorno, proyecto: &Path) -> Result<PathBuf, String> {
    let sin_env = sistema
        .var("SCRUM_GESTION")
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
    let real = std::fs::canonicalize(proyecto).unwrap_or_else(|_| proyecto.to_path_buf());
    let casa = sistema
        .var("AGENT_RELAY_DIR")
        .filter(|c| !c.trim().is_empty())
        .or_else(|| sistema.var("HOME"));
    let Some(casa) = casa else { return false };
    let filas = relay_engine::contexto::proyectos_registrados(Some(Path::new(&casa)));
    filas.iter().any(|(repo, gestion)| {
        let (Ok(r_repo), Ok(r_gestion)) =
            (std::fs::canonicalize(repo), std::fs::canonicalize(gestion))
        else {
            return false;
        };
        r_gestion == real && r_repo != real
    })
}

#[derive(Debug, Clone)]
pub(crate) struct Fila {
    pub(crate) sesion: Option<String>,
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
/// alive (unknown harness or store reads as alive).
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
    !relay_engine::efectos_motor::sesion_viva_con(&puerto, &datos)
}

/// Rejection with the context the hook needs.
fn rechazo(mensaje: &str) -> i32 {
    eprintln!("relay verificar: {mensaje}");
    1
}

/// Gate over `args`; `sistema` is injected for tests.
pub fn ejecutar(args: &[String], sistema: &impl Entorno) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        eprintln!("uso: relay verificar [proyecto]");
        return 2;
    }
    let partida = args
        .first()
        .filter(|a| !a.starts_with('-'))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let Some(arbol) = arbol_vigente(&partida) else {
        println!("OK: sesión registrada con `.agent-relay/` vigente");
        return 0;
    };
    if es_gestion_ajena(sistema, &arbol) {
        println!("OK: sesión registrada con `.agent-relay/` vigente");
        return 0;
    }
    let pasos = pasos(sistema);
    if let Some(motivo) = skill_vieja(sistema) {
        return rechazo(&motivo);
    }
    let actual = match relay_gate::arbol_generado::verificar(&arbol) {
        Ok(hash) => hash,
        Err(_) => return rechazo(&format!("sin `.agent-relay/` vigente: {pasos}")),
    };
    let raiz = match raiz_gestion(sistema, &arbol) {
        Ok(raiz) => raiz,
        Err(motivo) => return rechazo(&motivo),
    };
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
        println!("OK: sesión registrada con `.agent-relay/` vigente");
        return 0;
    }
    let sesion = sistema
        .var("AGENT_RELAY_SESION")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let Some(sesion) = sesion else {
        return rechazo(&format!(
            "no session detected (declare AGENT_RELAY_SESION): {pasos}"
        ));
    };
    let mias: Vec<&Fila> = filas
        .iter()
        .filter(|f| {
            f.sesion.as_deref() == Some(sesion.as_str()) && !muerta(sistema, &raiz, f, &muertas)
        })
        .collect();
    if mias.is_empty() {
        return rechazo(&format!(
            "sesión no registrada con esta versión de `.agent-relay/`: {pasos}"
        ));
    }
    if mias
        .iter()
        .any(|f| f.hash.as_deref() != Some(actual.as_str()))
    {
        return rechazo(&format!(
            "hash viejo de `.agent-relay/` (regenerado): {pasos}; \
             vuelve a registrarte con `relay registrar --rol <rol>` para seguir actuando"
        ));
    }
    let _ = actual;
    println!("OK: sesión registrada con `.agent-relay/` vigente");
    0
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
}
