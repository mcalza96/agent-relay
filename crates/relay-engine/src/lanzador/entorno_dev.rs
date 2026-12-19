//! Dev child environment (DEV-SIN-CREDENCIALES): the launcher passes an
//! explicit allowlist, never its whole environment.
//!
//! The allowlist is the base names below plus what the harness declares in
//! its own `adapter.toml` (`variables_sesion` and `llave_modelo`); project
//! `[entorno_dev]` keys still pass (TARGET-COMPARTIDO). Credentials
//! (`GH_TOKEN`, `GITHUB_TOKEN`, `SSH_AUTH_SOCK`) and foreign model keys
//! never pass, even when the parent or the project declares them. The dev
//! env, and only the dev env, empties the git credential-helper list at use
//! time (`GIT_CONFIG_COUNT=1`, `GIT_CONFIG_KEY_0=credential.helper`,
//! `GIT_CONFIG_VALUE_0=`): `git` then finds no helper instead of the
//! system/global one (M-4017, the gap since #1831 re-reads the system
//! config). Raw `git config --get-all` still lists the file values by
//! design; the lock below is on use, not on listing.
//!
//! Known limit: `~/.ssh` stays visible. Without a real sandbox the child
//! can still read the user's keys; this module only removes variables.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Base names every dev child inherits from the launcher.
pub const BASE: &[&str] = &["PATH", "HOME", "LANG", "TERM"];

/// Credentials that never reach a dev child, even when the parent or the
/// project declares them.
pub const DENIED: &[&str] = &["GH_TOKEN", "GITHUB_TOKEN", "SSH_AUTH_SOCK"];

/// Model keys known across adapters when no adapter dir is readable
/// (fail-open default for [`Declaracion::known_keys`]).
pub const KNOWN_MODEL_KEYS: &[&str] = &[
    "OPENCODE_API_KEY",
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "FICTICIO_API_KEY",
];

/// Empties the git credential-helper list at use time, dev only (M-4017).
pub const GIT_EMPTY_HELPER: [(&str, &str); 3] = [
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "credential.helper"),
    ("GIT_CONFIG_VALUE_0", ""),
];

/// What one adapter declares for its dev children.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declaracion {
    /// `variables_sesion` plus `llave_modelo` of this adapter's
    /// `adapter.toml`.
    pub extra: Vec<String>,
    /// `llave_modelo` of this adapter, when declared.
    pub model_key: Option<String>,
    /// Every adapter's `llave_modelo`: foreign ones never pass.
    pub known_keys: Vec<String>,
}

fn lista(t: &toml::Table, clave: &str) -> Vec<String> {
    t.get(clave)
        .and_then(toml::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn llave(t: &toml::Table) -> Option<String> {
    t.get("llave_modelo")
        .and_then(toml::Value::as_str)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
}

/// What the adapters of `dir` declare for dev children of `harness`.
///
/// No hardcoded paths: `dir` arrives resolved (from the relay binary, see
/// [`adapters_dir`] and `firmante::dir_adapters`). An unreadable dir or a
/// harness without a mark fails open to the base allowlist with every
/// known model key treated as foreign.
#[must_use]
pub fn leer_declaracion(dir: &Path, harness: &str) -> Declaracion {
    let mut known: BTreeSet<String> = BTreeSet::new();
    let mut extra = Vec::new();
    let mut model_key = None;
    let Ok(nombres) = std::fs::read_dir(dir) else {
        return Declaracion {
            known_keys: KNOWN_MODEL_KEYS.iter().map(|s| (*s).to_string()).collect(),
            ..Declaracion::default()
        };
    };
    let mut nombres: Vec<String> = nombres
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| relay_core::names::adapter_name_valid(n))
        .collect();
    nombres.sort();
    for nombre in nombres {
        let Ok(texto) = std::fs::read_to_string(dir.join(&nombre).join("adapter.toml")) else {
            continue;
        };
        let Ok(t) = texto.parse::<toml::Table>() else {
            continue;
        };
        if let Some(k) = llave(&t) {
            known.insert(k.clone());
            if nombre == harness {
                model_key = Some(k.clone());
                extra.push(k);
            }
        }
        if nombre == harness {
            extra.extend(lista(&t, "variables_sesion"));
        }
    }
    if known.is_empty() {
        known.extend(KNOWN_MODEL_KEYS.iter().map(|s| (*s).to_string()));
    }
    extra.sort();
    extra.dedup();
    Declaracion {
        extra,
        model_key,
        known_keys: known.into_iter().collect(),
    }
}

/// The adapters dir next to the installed skill holding `relay`, if known.
#[must_use]
pub fn adapters_dir(relay: Option<&Path>) -> Option<PathBuf> {
    let skill = relay?.parent()?.parent()?;
    Some(crate::firmante::dir_adapters(skill))
}

/// Adds the agent token of the launch (`AGENT_RELAY_AGENTE`) to a dev
/// environment (IDENTIDAD-AGENTE). It is not part of the inherited
/// allowlist: the launcher injects it, so a relaunch of the same request
/// reuses the token stored in its entry while the provider id may change.
pub fn con_agente(entorno: &mut Vec<(String, String)>, token: Option<&str>) {
    let Some(token) = token.map(str::trim).filter(|t| !t.is_empty()) else {
        return;
    };
    let clave = relay_core::identidad::VARIABLE;
    entorno.retain(|(k, _)| k != clave);
    entorno.push((clave.to_string(), token.to_string()));
}

fn is_foreign(nombre: &str, decl: &Declaracion) -> bool {
    decl.known_keys.iter().any(|k| k == nombre) && decl.model_key.as_deref() != Some(nombre)
}

/// Dev child environment from the launcher (`padre`) under the project
/// declaration (`declarado`): the allowlist, nothing else.
///
/// A launcher value wins when non-empty (same rule as the seeded
/// `.cargo/config.toml`); otherwise the project value applies. Denied
/// credentials and foreign model keys never pass, from either side, and any
/// inherited `GIT_CONFIG_*` gives way to [`GIT_EMPTY_HELPER`], which the
/// dev pins last together with the non-interactive editor.
#[must_use]
pub fn entorno_hijo(
    padre: &BTreeMap<String, String>,
    declarado: &BTreeMap<String, String>,
    decl: &Declaracion,
) -> Vec<(String, String)> {
    let mut permitidas: BTreeSet<&str> = BASE.iter().copied().collect();
    for k in &decl.extra {
        permitidas.insert(k.as_str());
    }
    for k in declarado.keys() {
        permitidas.insert(k.as_str());
    }
    let mut fuera: Vec<(String, String)> = permitidas
        .into_iter()
        .filter(|k| !DENIED.contains(k))
        .filter(|k| !k.starts_with("GIT_CONFIG_"))
        .filter(|k| !is_foreign(k, decl))
        .filter_map(|k| {
            padre
                .get(k)
                .filter(|v| !v.is_empty())
                .or_else(|| declarado.get(k))
                .filter(|v| !v.is_empty())
                .map(|v| (k.to_string(), v.clone()))
        })
        .collect();
    relay_core::entorno::pin_no_editor(&mut fuera);
    for (k, v) in GIT_EMPTY_HELPER {
        if let Some(ent) = fuera.iter_mut().find(|(e, _)| e == k) {
            ent.1 = v.to_string();
        } else {
            fuera.push((k.to_string(), v.to_string()));
        }
    }
    fuera
}

/// Dev child environment for `harness`: the project declaration filtered
/// through the adapter's allowlist against the live launcher environment.
#[must_use]
pub fn entorno_dev_para(
    harness: &str,
    relay: Option<&Path>,
    declarado: BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let padre: BTreeMap<String, String> = std::env::vars().collect();
    let decl = adapters_dir(relay)
        .map(|dir| leer_declaracion(&dir, harness))
        .unwrap_or(Declaracion {
            extra: Vec::new(),
            model_key: None,
            known_keys: KNOWN_MODEL_KEYS.iter().map(|s| (*s).to_string()).collect(),
        });
    entorno_hijo(&padre, &declarado, &decl)
}

/// The core-resolved `[resources]` env (`relay_config::proyecto::cache_env`:
/// the heavy-command shim first on PATH, the cache store) over the dev
/// child env. It wins over the launcher's own value: the shim PATH is that
/// value with the shim dir in front. Without it no dev build takes a
/// machine slot (`scripts/harness.py` merged it until RUST-94 cut it).
pub fn con_recursos(entorno: &mut Vec<(String, String)>, recursos: BTreeMap<String, String>) {
    for (k, v) in recursos {
        match entorno.iter_mut().find(|(e, _)| *e == k) {
            Some(ent) => ent.1 = v,
            None => entorno.push((k, v)),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use std::collections::BTreeMap;

    fn decl_opencode() -> Declaracion {
        Declaracion {
            extra: vec![
                "OPENCODE_API_KEY".to_string(),
                "OPENCODE_SESSION_ID".to_string(),
            ],
            model_key: Some("OPENCODE_API_KEY".to_string()),
            known_keys: KNOWN_MODEL_KEYS.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn padre() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("PATH".to_string(), "/usr/bin:/bin".to_string()),
            ("HOME".to_string(), "/hogar".to_string()),
            ("LANG".to_string(), "C".to_string()),
            ("TERM".to_string(), "xterm".to_string()),
            ("GH_TOKEN".to_string(), "secreto".to_string()),
            ("GITHUB_TOKEN".to_string(), "secreto".to_string()),
            ("SSH_AUTH_SOCK".to_string(), "/x/sock".to_string()),
            ("OPENCODE_SESSION_ID".to_string(), "ses_padre".to_string()),
            ("OPENCODE_API_KEY".to_string(), "clave-propia".to_string()),
            ("ANTHROPIC_API_KEY".to_string(), "clave-ajena".to_string()),
            ("GIT_EDITOR".to_string(), "vi".to_string()),
        ])
    }

    #[test]
    fn the_resources_path_replaces_the_launcher_path() {
        let mut entorno = entorno_hijo(&padre(), &BTreeMap::new(), &decl_opencode());
        con_recursos(
            &mut entorno,
            BTreeMap::from([("PATH".to_string(), "/shims:/usr/bin:/bin".to_string())]),
        );
        let paths: Vec<&str> = entorno
            .iter()
            .filter(|(k, _)| k == "PATH")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(paths, ["/shims:/usr/bin:/bin"]);
    }

    #[test]
    fn the_dev_child_drops_credentials_even_when_the_parent_has_them() {
        let declarado = BTreeMap::from([
            ("RELAY_PROYECTO_X".to_string(), "compartida".to_string()),
            ("GH_TOKEN".to_string(), "colado".to_string()),
        ]);
        let entorno = entorno_hijo(&padre(), &declarado, &decl_opencode());
        let mapa: BTreeMap<&str, &str> = entorno
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        for k in DENIED {
            assert!(!mapa.contains_key(*k), "dev child leaks {k}");
        }
        assert!(
            !mapa.contains_key("ANTHROPIC_API_KEY"),
            "a foreign model key never passes"
        );
        assert_eq!(mapa["OPENCODE_API_KEY"], "clave-propia");
        assert_eq!(mapa["RELAY_PROYECTO_X"], "compartida");
        for k in BASE {
            assert!(mapa.contains_key(*k), "base {k} passes");
        }
    }

    #[test]
    fn the_dev_child_pins_the_editor_and_empties_the_credential_helper() {
        let entorno = entorno_hijo(&padre(), &BTreeMap::new(), &decl_opencode());
        let mapa: BTreeMap<&str, &str> = entorno
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        for (k, v) in relay_core::entorno::SESSION_NO_EDITOR {
            assert_eq!(mapa[k], v, "dev child pins {k}={v}");
        }
        for (k, v) in GIT_EMPTY_HELPER {
            assert_eq!(mapa[k], v, "dev child pins {k}={v:?}");
        }
    }

    #[test]
    fn a_declared_git_override_gives_way_to_the_dev_triple() {
        let declarado = BTreeMap::from([
            ("GIT_CONFIG_COUNT".to_string(), "99".to_string()),
            ("GIT_CONFIG_KEY_0".to_string(), "otra".to_string()),
        ]);
        let entorno = entorno_hijo(&padre(), &declarado, &decl_opencode());
        let mapa: BTreeMap<&str, &str> = entorno
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        for (k, v) in GIT_EMPTY_HELPER {
            assert_eq!(mapa[k], v, "the dev triple wins over {k}");
        }
        assert!(
            !mapa.contains_key("GIT_CONFIG_KEY_1"),
            "no extra git override passes"
        );
    }

    #[test]
    fn the_launcher_value_wins_over_the_project_one() {
        let declarado = BTreeMap::from([("LANG".to_string(), "proyecto".to_string())]);
        let entorno = entorno_hijo(&padre(), &declarado, &decl_opencode());
        let mapa: BTreeMap<&str, &str> = entorno
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(mapa["LANG"], "C");
    }

    /// IDENTIDAD-AGENTE (b): el token del lanzamiento llega al hijo, y un
    /// relanzamiento del mismo pedido lo reusa (el id del proveedor cambia).
    #[test]
    fn the_agent_token_reaches_the_dev_child_and_is_not_duplicated() {
        let mut entorno = entorno_hijo(&padre(), &BTreeMap::new(), &decl_opencode());
        con_agente(&mut entorno, Some("tok-1"));
        con_agente(&mut entorno, Some("tok-1"));
        let tokens: Vec<&str> = entorno
            .iter()
            .filter(|(k, _)| k == relay_core::identidad::VARIABLE)
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(tokens, ["tok-1"]);
        // Sin token (o vacío) el entorno queda como estaba.
        let mut sin = entorno_hijo(&padre(), &BTreeMap::new(), &decl_opencode());
        let antes = sin.clone();
        con_agente(&mut sin, None);
        con_agente(&mut sin, Some("  "));
        assert_eq!(sin, antes);
    }

    #[test]
    fn the_declaration_comes_from_the_adapter_mark() {
        let dir = tempfile::tempdir().expect("tempdir");
        let opencode = dir.path().join("opencode");
        std::fs::create_dir(&opencode).expect("adapter dir");
        std::fs::write(
            opencode.join("adapter.toml"),
            "variables_sesion = [\"OPENCODE_SESSION_ID\"]\nllave_modelo = \"OPENCODE_API_KEY\"\n",
        )
        .expect("mark");
        let codex = dir.path().join("codex");
        std::fs::create_dir(&codex).expect("adapter dir");
        std::fs::write(
            codex.join("adapter.toml"),
            "llave_modelo = \"OPENAI_API_KEY\"\n",
        )
        .expect("mark");
        let decl = leer_declaracion(dir.path(), "opencode");
        assert_eq!(decl.model_key.as_deref(), Some("OPENCODE_API_KEY"));
        assert!(decl.extra.contains(&"OPENCODE_SESSION_ID".to_string()));
        assert!(decl.extra.contains(&"OPENCODE_API_KEY".to_string()));
        assert!(decl.known_keys.contains(&"OPENAI_API_KEY".to_string()));
        let entorno = entorno_hijo(
            &BTreeMap::from([
                ("OPENAI_API_KEY".to_string(), "ajena".to_string()),
                ("OPENCODE_API_KEY".to_string(), "propia".to_string()),
            ]),
            &BTreeMap::new(),
            &decl,
        );
        let mapa: BTreeMap<&str, &str> = entorno
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(mapa.get("OPENCODE_API_KEY"), Some(&"propia"));
        assert!(!mapa.contains_key("OPENAI_API_KEY"));
    }
}
