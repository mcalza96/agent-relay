//! `relay registrar --rol <rol>`: register the calling session.
//!
//! Harness-agnostic: [`super::verificar::resolver_sesion`] resolves the
//! session and harness (explicit option, `AGENT_RELAY_SESION`, then each
//! adapter's declared session variables); with no recognizable session it
//! fails instead of inventing one. It demands the current hash of
//! `.agent-relay/` (as FLUJO says)
//! and writes the same session row `wake` and the engine read, through the
//! single writer `relay_log::sesiones::registrar`.

use crate::args::tomar;
use relay_core::entorno::{Entorno, Sistema};
use std::path::Path;

const USO: &str =
    "uso: relay registrar --rol <rol> [--harness H] [--sesion ID] [--reemplazar ID] [cwd]";

/// DESPIERTA-SESION-REGISTRADA 4: why this session may not take a mailbox
/// (checked before any write, so a dev/reviewer's own row survives): it is
/// already registered as a dev or reviewer, or `tope` is a dev worktree.
fn veto_toma_buzon(
    gestion: &Path,
    tope: &str,
    buzon: &str,
    sesion: &str,
    token: Option<&str>,
) -> Option<String> {
    let es_dev_o_revisor = |rol: &str| {
        let rol = rol.trim().to_lowercase();
        rol == "dev" || rol == "revisor" || rol.starts_with("revisor-")
    };
    let fila = super::verificar::registrados(gestion)
        .into_iter()
        .find(|f| {
            f.rol.as_deref().is_some_and(es_dev_o_revisor)
                && (f.sesion.as_deref() == Some(sesion)
                    || token.is_some_and(|t| f.token.as_deref() == Some(t)))
        });
    if let Some(f) = fila {
        let rol = f.rol.as_deref().unwrap_or_default();
        return Some(format!(
            "session {sesion} is already registered as {rol}: a dev or reviewer \
             session cannot take mailbox {buzon}"
        ));
    }
    // The marker of `tope` itself (not an ancestor's): a plain checkout
    // nested under some other tree is not a dev worktree.
    match relay_engine::delivery::marker(Path::new(tope)) {
        Ok(Some(_)) | Err(_) => {
            return Some(format!(
                "a dev worktree cannot take mailbox {buzon}: register it from the \
                 main checkout"
            ));
        }
        Ok(None) => {}
    }
    None
}

/// The refusal when no generated tree is found: from a gestion-looking cwd
/// (it holds `inbox/`, itself or through an ancestor) `relay generar .` is
/// useless — registration only works from the application checkout, naming
/// this gestion — so the message carries that exact command instead.
fn mensaje_sin_arbol(cwd: &Path, rol: &str) -> String {
    let mut nivel = Some(cwd);
    while let Some(dir) = nivel {
        if dir.join("inbox").is_dir() {
            let gestion = dir.display();
            let gestion_citada = relay_core::citar(&gestion.to_string());
            return format!(
                "no `.agent-relay/` found; {gestion} looks like a management \
                 directory (it holds `inbox/`): register from the application \
                 checkout with `cd <application checkout> && \
                 AGENT_RELAY_GESTION={gestion_citada} relay registrar --rol {rol}`, or \
                 passing the checkout as the positional: \
                 `AGENT_RELAY_GESTION={gestion_citada} relay registrar --rol {rol} \
                 <application checkout>`"
            );
        }
        nivel = dir.parent();
    }
    "no `.agent-relay/` found; run `relay generar .` first".to_string()
}

pub fn ejecutar(args: &[String], sistema: &impl Entorno) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return crate::salida::uso(USO);
    }
    let Some(rol) = tomar(args, "--rol").map(|r| r.to_lowercase()) else {
        return crate::salida::uso(USO);
    };
    let cwd = args
        .iter()
        .enumerate()
        .find(|(i, a)| {
            !a.starts_with('-')
                && (*i == 0
                    || !matches!(
                        args[i - 1].as_str(),
                        "--rol" | "--harness" | "--sesion" | "--reemplazar"
                    ))
        })
        .map(|(_, a)| a.clone())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|d| d.display().to_string())
        })
        .or_else(|| sistema.var("PWD"))
        .unwrap_or_else(|| ".".to_string());
    let tope = super::quien::tope_git(&cwd).unwrap_or_else(|| cwd.clone());
    let Some(arbol) = super::verificar::arbol_vigente(Path::new(&tope)) else {
        return crate::salida::falla("relay registrar", &mensaje_sin_arbol(Path::new(&cwd), &rol));
    };
    let hash = match relay_gate::arbol_generado::verificar(&arbol) {
        Ok(h) => h,
        Err(e) => {
            return crate::salida::falla("relay registrar", &format!("stale `.agent-relay/`: {e}"))
        }
    };
    let gestion = match super::verificar::raiz_gestion(sistema, &arbol) {
        Ok(g) => g,
        Err(e) => return crate::salida::falla("relay registrar", &e),
    };
    let inbox = gestion.join("inbox");
    if !inbox.is_dir() {
        return crate::salida::falla(
            "relay registrar",
            &format!(
                "no inbox at {}; run `relay init {}`",
                inbox.display(),
                relay_core::citar(&gestion.display().to_string())
            ),
        );
    }
    let soportados = super::verificar::adapters_de(Path::new(&tope));
    let Some((sesion, harness_encontrado)) = super::verificar::resolver_sesion(
        sistema,
        tomar(args, "--sesion").as_deref(),
        tomar(args, "--harness").as_deref(),
        &soportados,
    ) else {
        let variables: Vec<&str> = soportados
            .iter()
            .flat_map(|a| a.variables_sesion.iter().map(String::as_str))
            .collect();
        let dentro = if variables.is_empty() {
            String::new()
        } else {
            format!(
                " (recognized inside an agent session: {})",
                variables.join(", ")
            )
        };
        return crate::salida::falla(
            "relay registrar",
            &format!(
                "no session detected{dentro}: pass --sesion <ID>, set \
                 AGENT_RELAY_SESION=<ID>, or run inside your agent session"
            ),
        );
    };
    // Recognized means a supported adapter, not any explicit string: a
    // bogus `--harness` would leave a mailbox entry no signer or wake
    // can ever match (the INSTALACION-LIMPIA simulated `h` registration).
    let harness_reconocido = harness_encontrado
        .as_ref()
        .is_some_and(|h| soportados.iter().any(|a| a.nombre == *h));
    let harness = harness_encontrado.unwrap_or_else(|| "unknown".to_string());
    // PO-BUZON-UNICO: the management's declaration wins over the checkout's
    // silence; the checkout keeps its own roles (a PM line, say) for the ones
    // the management does not name.
    let buzon = relay_config::buzon_de_rol_en_gestion(&arbol, &gestion, &rol);
    let token = relay_core::identidad::token_de(sistema);
    // DESPIERTA-SESION-REGISTRADA 1, 3 y 4: taking the role's mailbox (only
    // with a recognized harness) happens before the session row is written,
    // so a refusal — a dev/reviewer session, a dev worktree, or a mailbox
    // held by another session — writes nothing at all.
    if let Some(nombre) = buzon.as_deref() {
        if let Some(motivo) = veto_toma_buzon(&gestion, &tope, nombre, &sesion, token.as_deref()) {
            return crate::salida::falla("relay registrar", &motivo);
        }
        if harness_reconocido {
            let reemplazar = tomar(args, "--reemplazar");
            match relay_avisos::identidad::asignar_buzon(
                &inbox,
                nombre,
                &sesion,
                token.as_deref(),
                &harness,
                reemplazar.as_deref(),
            ) {
                Ok(relay_avisos::identidad::Asignacion::Asignada { .. }) => {}
                Ok(relay_avisos::identidad::Asignacion::Ocupada { buzon, vigente }) => {
                    let tope_citado = relay_core::citar(&tope);
                    return crate::salida::falla(
                        "relay registrar",
                        &format!(
                            "mailbox {buzon} is held by session {vigente}; nothing was \
                             written. To replace it run: relay registrar --rol {rol} \
                             --reemplazar {vigente} {tope_citado}"
                        ),
                    );
                }
                Err(e) => {
                    return crate::salida::falla(
                        "relay registrar",
                        &format!("cannot assign mailbox {nombre}: {e}"),
                    );
                }
            }
        }
    }
    let base = match relay_log::conectar(&relay_log::ruta_db(&inbox)) {
        Ok(b) => b,
        Err(e) => return crate::salida::falla("relay registrar", &format!("event store: {e}")),
    };
    let ts = relay_core::tiempo::ahora_iso();
    if let Err(e) =
        relay_log::sesiones::registrar(&base, &rol, &hash, buzon.as_deref(), &harness, &sesion, &ts)
    {
        return crate::salida::falla("relay registrar", &format!("cannot register: {e}"));
    }
    // IDENTIDAD-AGENTE: el token del proceso queda en la fila; el id del
    // proveedor es un atributo que `/clear` puede cambiar.
    if let Some(token) = token.as_deref() {
        if let Err(e) = relay_log::sesiones::vincular_token(&base, &sesion, &rol, token) {
            return crate::salida::falla("relay registrar", &format!("cannot bind token: {e}"));
        }
    }
    println!("registered {sesion} as {rol} ({harness}); export AGENT_RELAY_SESION={sesion}");
    0
}

pub fn run(args: &[String]) -> i32 {
    ejecutar(args, &Sistema)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;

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

    /// A main-checkout project declaring `gestion` in its `local.toml`
    /// (no `proyecto.toml`: the generated-tree hash stays unmeasured),
    /// with the three generated files and an inbox in the gestion. A dev
    /// worktree cannot take a mailbox (DESPIERTA-SESION-REGISTRADA 4), so
    /// the marker is opt-in ([`mundo_en_worktree_dev`]).
    fn mundo(vars: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Falso) {
        mundo_interno(vars, false)
    }

    /// El mismo mundo con la ficha de un worktree de dev en su gitdir.
    fn mundo_en_worktree_dev(
        vars: &[(&str, &str)],
    ) -> (tempfile::TempDir, tempfile::TempDir, Falso) {
        mundo_interno(vars, true)
    }

    fn mundo_interno(
        vars: &[(&str, &str)],
        marca_dev: bool,
    ) -> (tempfile::TempDir, tempfile::TempDir, Falso) {
        let proyecto = tempfile::tempdir().expect("proyecto");
        let gestion = tempfile::tempdir().expect("gestion");
        let gitdir = proyecto.path().join(".gitdir");
        std::fs::create_dir_all(&gitdir).expect("gitdir");
        std::fs::write(
            proyecto.path().join(".git"),
            format!("gitdir: {}\n", gitdir.display()),
        )
        .expect("git");
        if marca_dev {
            std::fs::write(
                gitdir.join("relay-dev.json"),
                serde_json::json!({
                    "id": "T-prueba",
                    "directory": proyecto.path().to_str().expect("utf8"),
                    "gestion": gestion.path().to_str().expect("utf8"),
                })
                .to_string(),
            )
            .expect("marca");
        }
        let arbol = proyecto.path().join(".agent-relay");
        std::fs::create_dir_all(&arbol).expect("arbol");
        for nombre in ["README.md", "ORG.md", "FLUJO.md"] {
            std::fs::write(arbol.join(nombre), "generado\n").expect("generado");
        }
        let gestion_toml = gestion
            .path()
            .to_str()
            .expect("utf8")
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        std::fs::write(
            arbol.join("local.toml"),
            format!("gestion = \"{gestion_toml}\"\n"),
        )
        .expect("local.toml");
        std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox");
        (proyecto, gestion, falso(vars))
    }

    fn argumentos(proyecto: &Path) -> Vec<String> {
        vec![
            "--rol".to_string(),
            "po".to_string(),
            proyecto.to_string_lossy().into_owned(),
        ]
    }

    /// PUE-3 (issue #2566 falla 6): from a gestion-looking cwd the refusal
    /// names the exact registration command instead of `relay generar .`;
    /// from anywhere else the generar hint stays.
    #[test]
    fn sin_arbol_desde_una_gestion_nombra_el_registro_exacto() {
        let gestion = tempfile::tempdir().expect("gestion");
        std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox");
        let mensaje = mensaje_sin_arbol(gestion.path(), "po");
        assert!(
            mensaje.contains(&format!(
                "AGENT_RELAY_GESTION={}",
                relay_core::citar(&gestion.path().display().to_string())
            )),
            "{mensaje}"
        );
        assert!(mensaje.contains("relay registrar --rol po"), "{mensaje}");
        assert!(mensaje.contains("cd <application checkout>"), "{mensaje}");
        assert!(!mensaje.contains("relay generar"), "{mensaje}");

        let pelado = tempfile::tempdir().expect("pelado");
        let mensaje = mensaje_sin_arbol(pelado.path(), "po");
        assert_eq!(
            mensaje,
            "no `.agent-relay/` found; run `relay generar .` first"
        );
    }

    /// COMANDOS-COPIABLES 1: la ruta de la gestion dentro de los comandos
    /// sugeridos va citada para la shell (espacio y apóstrofo); fuera de
    /// ellos queda tal cual.
    #[test]
    fn sin_arbol_cita_la_gestion_dentro_del_comando_sugerido() {
        let gestion = tempfile::Builder::new()
            .prefix("gestion de D'Paolo ")
            .tempdir()
            .expect("gestion");
        std::fs::create_dir_all(gestion.path().join("inbox")).expect("inbox");
        let mensaje = mensaje_sin_arbol(gestion.path(), "po");
        let cruda = gestion.path().display().to_string();
        let citada = format!("'{}'", cruda.replace('\'', "'\\''"));
        assert!(
            mensaje.contains(&format!(
                "AGENT_RELAY_GESTION={citada} relay registrar --rol po"
            )),
            "la gestion debe ir citada en el comando: {mensaje}"
        );
        assert!(
            mensaje.contains(&format!("{cruda} looks like a management")),
            "fuera del comando la ruta va tal cual: {mensaje}"
        );
    }

    /// SESION-PO-SE-DETECTA 1: only the adapter's session variable set,
    /// registering twice leaves the one session (and its adapter as
    /// harness), whichever adapter declares the variable.
    #[test]
    fn registrar_dos_veces_con_la_variable_de_cada_adapter_deja_una_sesion() {
        for (variable, harness) in [
            ("CLAUDE_CODE_SESSION_ID", "claude"),
            ("OPENCODE_SESSION_ID", "opencode"),
            ("GROK_SESSION_ID", "grok"),
            ("FICTICIO_SESSION_ID", "ficticio"),
        ] {
            let (proyecto, gestion, env) = mundo(&[(variable, "ses_adapter")]);
            let args = argumentos(proyecto.path());
            assert_eq!(ejecutar(&args, &env), 0, "{variable} primero");
            assert_eq!(ejecutar(&args, &env), 0, "{variable} segundo");
            let filas = crate::verificar::registrados(gestion.path());
            assert_eq!(filas.len(), 1, "{variable}: {filas:?}");
            assert_eq!(
                filas[0].sesion.as_deref(),
                Some("ses_adapter"),
                "{variable}: {filas:?}"
            );
            assert_eq!(filas[0].harness.as_deref(), Some(harness), "{variable}");
        }
    }

    /// SESION-PO-SE-DETECTA 2: with no recognizable session, registrar
    /// fails and writes no rows (it invents none).
    #[test]
    fn registrar_sin_sesion_reconocible_falla_y_no_escribe_filas() {
        let (proyecto, gestion, env) = mundo(&[]);
        assert_eq!(ejecutar(&argumentos(proyecto.path()), &env), 1);
        assert!(crate::verificar::registrados(gestion.path()).is_empty());
        assert_eq!(
            std::fs::read_dir(gestion.path().join("inbox"))
                .expect("inbox")
                .count(),
            0
        );
    }

    fn entrada_pm(gestion: &Path, buzon: &str) -> Option<relay_avisos::identidad::Entrada> {
        relay_avisos::identidad::Registro::leer(&gestion.join("inbox"))
            .expect("registro")
            .entrada(buzon)
            .cloned()
    }

    fn ruta_pm(gestion: &Path) -> std::path::PathBuf {
        gestion.join("inbox").join(".pm-sessions.json")
    }

    /// DESPIERTA-SESION-REGISTRADA 1: `registrar --rol po` assigns the PO
    /// mailbox to the calling session, with its token and harness, so the
    /// registry readers (`despertar`, `borde`) find it.
    #[test]
    fn registrar_asigna_el_buzon_del_rol_con_token_y_harness() {
        let (proyecto, gestion, env) = mundo(&[
            ("OPENCODE_SESSION_ID", "ses_po"),
            ("AGENT_RELAY_AGENTE", "tok-po"),
        ]);
        assert_eq!(ejecutar(&argumentos(proyecto.path()), &env), 0);
        let entrada = entrada_pm(gestion.path(), "PO");
        assert_eq!(entrada.as_ref().map(|e| e.id.as_str()), Some("ses_po"));
        assert_eq!(
            entrada.as_ref().and_then(|e| e.token.as_deref()),
            Some("tok-po")
        );
        let valor: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(ruta_pm(gestion.path())).expect("read"))
                .expect("json");
        assert_eq!(valor["PO"]["harness"], "opencode");
        let filas = crate::verificar::registrados(gestion.path());
        assert_eq!(filas.len(), 1);
        assert_eq!(filas[0].buzon.as_deref(), Some("PO"));
    }

    /// DESPIERTA-SESION-REGISTRADA 1: without a recognized harness the row
    /// is written as before, but no mailbox is assigned.
    #[test]
    fn registrar_sin_harness_reconocido_no_asigna_el_buzon() {
        let (proyecto, gestion, env) = mundo(&[("AGENT_RELAY_SESION", "ses_suelta")]);
        assert_eq!(ejecutar(&argumentos(proyecto.path()), &env), 0);
        assert_eq!(crate::verificar::registrados(gestion.path()).len(), 1);
        assert!(entrada_pm(gestion.path(), "PO").is_none());
    }

    /// An explicit harness naming no supported adapter is not recognized:
    /// the row is written as before, but no mailbox is assigned that no
    /// signer could ever match.
    #[test]
    fn registrar_harness_explicito_sin_adapter_no_asigna_el_buzon() {
        let (proyecto, gestion, env) = mundo(&[]);
        let mut args = argumentos(proyecto.path());
        args.insert(2, "--sesion".to_string());
        args.insert(3, "s-falsa".to_string());
        args.insert(4, "--harness".to_string());
        args.insert(5, "h".to_string());
        assert_eq!(ejecutar(&args, &env), 0);
        assert_eq!(crate::verificar::registrados(gestion.path()).len(), 1);
        assert!(entrada_pm(gestion.path(), "PO").is_none());
    }

    /// DESPIERTA-SESION-REGISTRADA 3: another session registering the same
    /// role fails writing nothing (table and registry file unchanged);
    /// `--reemplazar` only enters with the current id.
    #[test]
    fn registrar_buzon_ocupado_falla_sin_escribir_y_reemplazar_exige_el_id_actual() {
        let (proyecto, gestion, env_a) = mundo(&[("OPENCODE_SESSION_ID", "ses_a")]);
        let args_a = argumentos(proyecto.path());
        assert_eq!(ejecutar(&args_a, &env_a), 0);
        let texto = std::fs::read_to_string(ruta_pm(gestion.path())).expect("read");
        let filas_antes = crate::verificar::registrados(gestion.path());
        let env_b = falso(&[("OPENCODE_SESSION_ID", "ses_b")]);
        assert_eq!(ejecutar(&args_a, &env_b), 1, "sin reemplazar no entra");
        assert_eq!(
            std::fs::read_to_string(ruta_pm(gestion.path())).expect("read"),
            texto
        );
        assert_eq!(
            crate::verificar::registrados(gestion.path()).len(),
            filas_antes.len()
        );
        assert_eq!(
            entrada_pm(gestion.path(), "PO").map(|e| e.id),
            Some("ses_a".to_string())
        );
        // Con otro id de reemplazo, tampoco.
        let mut args_mal = args_a.clone();
        args_mal.insert(3, "--reemplazar".to_string());
        args_mal.insert(4, "ses_otra".to_string());
        assert_eq!(ejecutar(&args_mal, &env_b), 1);
        assert_eq!(
            std::fs::read_to_string(ruta_pm(gestion.path())).expect("read"),
            texto
        );
        // Con el id actual, entra.
        let mut args_bien = args_a.clone();
        args_bien.insert(3, "--reemplazar".to_string());
        args_bien.insert(4, "ses_a".to_string());
        assert_eq!(ejecutar(&args_bien, &env_b), 0);
        assert_eq!(
            entrada_pm(gestion.path(), "PO").map(|e| e.id),
            Some("ses_b".to_string())
        );
    }

    /// DESPIERTA-SESION-REGISTRADA 2: the same token under a new provider id
    /// keeps the mailbox entry, its lineage and `proceso`.
    #[test]
    fn registrar_mismo_token_con_id_nuevo_conserva_linaje_y_proceso() {
        let (proyecto, gestion, env) = mundo(&[
            ("OPENCODE_SESSION_ID", "ses_2"),
            ("AGENT_RELAY_AGENTE", "tok-1"),
        ]);
        std::fs::write(
            ruta_pm(gestion.path()),
            r#"{"PO": {"id": "ses_1", "harness": "opencode", "token": "tok-1",
                 "proceso": {"pid": 4242, "inicio": "x"}}}"#,
        )
        .expect("registro previo");
        assert_eq!(ejecutar(&argumentos(proyecto.path()), &env), 0);
        let entrada = entrada_pm(gestion.path(), "PO");
        assert_eq!(entrada.as_ref().map(|e| e.id.as_str()), Some("ses_2"));
        assert_eq!(
            entrada.as_ref().map(|e| e.sesiones().to_vec()),
            Some(vec!["ses_1".to_string(), "ses_2".to_string()])
        );
        let valor: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(ruta_pm(gestion.path())).expect("read"))
                .expect("json");
        assert_eq!(valor["PO"]["proceso"]["pid"], 4242);
    }

    /// DESPIERTA-SESION-REGISTRADA (Cómo probar): repeating `registrar`
    /// leaves the registry file unchanged.
    #[test]
    fn repetir_registrar_no_cambia_el_archivo() {
        let (proyecto, gestion, env) = mundo(&[("OPENCODE_SESSION_ID", "ses_po")]);
        let args = argumentos(proyecto.path());
        assert_eq!(ejecutar(&args, &env), 0);
        let texto = std::fs::read_to_string(ruta_pm(gestion.path())).expect("read");
        assert_eq!(ejecutar(&args, &env), 0);
        assert_eq!(
            std::fs::read_to_string(ruta_pm(gestion.path())).expect("read"),
            texto
        );
    }

    /// DESPIERTA-SESION-REGISTRADA 4: a dev (or reviewer) session cannot
    /// take a mailbox; rejected, and its dev row remains.
    #[test]
    fn una_sesion_de_dev_o_revisor_no_puede_tomar_un_buzon() {
        for (sesion, rol_previo) in [("ses_dev", "dev"), ("ses_rev", "revisor-T-1")] {
            let (proyecto, gestion, env) = mundo(&[("OPENCODE_SESSION_ID", sesion)]);
            let args_dev = vec![
                "--rol".to_string(),
                rol_previo.to_string(),
                proyecto.path().to_string_lossy().into_owned(),
            ];
            assert_eq!(ejecutar(&args_dev, &env), 0, "{rol_previo} se registra");
            assert_eq!(
                ejecutar(&argumentos(proyecto.path()), &env),
                1,
                "{rol_previo} no toma PO"
            );
            let filas = crate::verificar::registrados(gestion.path());
            assert_eq!(filas.len(), 1, "{rol_previo}: {filas:?}");
            assert_eq!(filas[0].sesion.as_deref(), Some(sesion));
            assert_eq!(
                filas[0].rol.as_deref(),
                Some(rol_previo.to_lowercase().as_str())
            );
            assert!(entrada_pm(gestion.path(), "PO").is_none(), "{rol_previo}");
        }
    }

    /// DESPIERTA-SESION-REGISTRADA 4: a dev worktree cannot take a mailbox.
    #[test]
    fn un_worktree_de_dev_no_puede_tomar_un_buzon() {
        let (proyecto, gestion, env) =
            mundo_en_worktree_dev(&[("OPENCODE_SESSION_ID", "ses_intrusa")]);
        assert_eq!(ejecutar(&argumentos(proyecto.path()), &env), 1);
        assert!(crate::verificar::registrados(gestion.path()).is_empty());
        assert!(entrada_pm(gestion.path(), "PO").is_none());
    }
}
