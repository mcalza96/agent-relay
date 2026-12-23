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

const USO: &str = "uso: relay registrar --rol <rol> [--harness H] [--sesion ID] [cwd]";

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
                && (*i == 0 || !matches!(args[i - 1].as_str(), "--rol" | "--harness" | "--sesion"))
        })
        .map(|(_, a)| a.clone())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|d| d.display().to_string())
        })
        .or_else(|| sistema.var("PWD"))
        .unwrap_or_else(|| ".".to_string());
    let tope = super::quien::tope_git(&cwd).unwrap_or(cwd);
    let Some(arbol) = super::verificar::arbol_vigente(Path::new(&tope)) else {
        return crate::salida::falla(
            "relay registrar",
            "no `.agent-relay/` found; run `relay generar .` first",
        );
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
                gestion.display()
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
    let harness = harness_encontrado.unwrap_or_else(|| "unknown".to_string());
    // PO-BUZON-UNICO: the management's declaration wins over the checkout's
    // silence; the checkout keeps its own roles (a PM line, say) for the ones
    // the management does not name.
    let buzon = relay_config::buzon_de_rol_en_gestion(&arbol, &gestion, &rol);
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
    if let Some(token) = relay_core::identidad::token_de(sistema) {
        if let Err(e) = relay_log::sesiones::vincular_token(&base, &sesion, &rol, &token) {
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

    /// A project whose dev marker names `gestion`, with the three
    /// generated files (no `proyecto.toml`: the generated-tree hash is
    /// empty) and an inbox in the gestion.
    fn mundo(vars: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Falso) {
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
        for nombre in ["README.md", "ORG.md", "FLUJO.md"] {
            std::fs::write(arbol.join(nombre), "generado\n").expect("generado");
        }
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
}
