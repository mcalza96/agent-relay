//! The Orca surface (ORCA-ADAPTER): hosts a harness process in a visible
//! terminal tab of the Orca UI (`orca terminal create|list|close`).
//!
//! Orca is a surface, never the control plane. Its daemon starts the tab, so
//! the hosted process does NOT inherit the launcher environment ([`Hospedar`]
//! carries a command line, and the caller embeds the dev environment in it as
//! `env K=V …`). Identity, life and stop stay with the internal harness.

#![forbid(unsafe_code)]

#[cfg(test)]
use crate::superficie::comando;
use crate::superficie::{Hospedar, Pestana, Superficie};
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};

/// The CLI this surface drives.
pub const BINARIO: &str = "orca";

/// The `orca` binary on `PATH`, or `None` when Orca is not installed here
/// (the caller then launches as always: fail open).
#[must_use]
pub fn binario() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(BINARIO))
        .find(|f| f.is_file())
        .map(|f| f.to_string_lossy().into_owned())
}

/// `orca terminal create --worktree path:<wt> --title <t> --command <cmd>`
#[must_use]
pub fn argv_crear(binario: &str, worktree: &Path, titulo: &str, comando: &str) -> Vec<String> {
    [
        binario,
        "terminal",
        "create",
        "--worktree",
        &format!("path:{}", worktree.display()),
        "--title",
        titulo,
        "--command",
        comando,
    ]
    .map(str::to_string)
    .to_vec()
}

/// `orca terminal list --json`
#[must_use]
pub fn argv_listar(binario: &str) -> Vec<String> {
    [binario, "terminal", "list", "--json"]
        .map(str::to_string)
        .to_vec()
}

/// `orca terminal close <id>`
#[must_use]
pub fn argv_cerrar(binario: &str, id: &str) -> Vec<String> {
    [binario, "terminal", "close", id]
        .map(str::to_string)
        .to_vec()
}

/// Tabs of one `terminal list --json` output. The exact envelope is not part
/// of the contract we rely on: a bare array or one nested under
/// `terminals`/`result` both read, and each item answers `id` + `title`
/// (missing titles read empty).
#[must_use]
pub fn pestanas_de(salida: &str) -> Vec<Pestana> {
    let Ok(v) = serde_json::from_str::<Value>(salida) else {
        return Vec::new();
    };
    let anidada = |v: &Value, clave: &str| -> Option<Vec<Value>> {
        v.get(clave)
            .and_then(|t| t.get("items").or(Some(t)))
            .and_then(Value::as_array)
            .cloned()
    };
    let items = v
        .as_array()
        .cloned()
        .or_else(|| anidada(&v, "terminals"))
        .or_else(|| v.get("result").and_then(|r| anidada(r, "terminals")))
        .or_else(|| v.get("result").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    items
        .iter()
        .filter_map(|i| {
            let id = ["id", "terminal_id", "terminalId"]
                .iter()
                .find_map(|k| i.get(*k).and_then(Value::as_str))?;
            let titulo = ["title", "titulo", "name"]
                .iter()
                .find_map(|k| i.get(*k).and_then(Value::as_str))
                .unwrap_or("");
            Some(Pestana {
                id: id.to_string(),
                titulo: titulo.to_string(),
            })
        })
        .collect()
}

/// The real Orca CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Orca {
    binario: String,
}

impl Orca {
    /// Orca on this machine, or `None` when its CLI is not on `PATH`.
    #[must_use]
    pub fn del_entorno() -> Option<Self> {
        binario().map(|b| Self { binario: b })
    }

    /// Orca driven by `binario` (tests pass a fake script).
    #[must_use]
    pub fn nuevo(binario: impl Into<String>) -> Self {
        Self {
            binario: binario.into(),
        }
    }

    fn correr(&self, argv: &[String]) -> Result<String, String> {
        let salida = Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{}: {e}", argv[0]))?;
        let texto = String::from_utf8_lossy(&salida.stdout).into_owned();
        if !salida.status.success() {
            let err = String::from_utf8_lossy(&salida.stderr);
            return Err(format!(
                "{} falló ({}): {}{}",
                argv.join(" "),
                salida.status,
                texto.trim(),
                err.trim()
            ));
        }
        Ok(texto)
    }
}

impl Superficie for Orca {
    fn nombre(&self) -> &'static str {
        BINARIO
    }

    fn crear(&self, h: &Hospedar<'_>) -> Result<(), String> {
        self.correr(&argv_crear(
            &self.binario,
            h.directorio,
            h.titulo,
            h.comando,
        ))
        .map(|_| ())
    }

    fn pestanas(&self) -> Result<Vec<Pestana>, String> {
        self.correr(&argv_listar(&self.binario))
            .map(|t| pestanas_de(&t))
    }

    fn cerrar_id(&self, id: &str) -> Result<(), String> {
        self.correr(&argv_cerrar(&self.binario, id)).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;

    #[test]
    fn el_comando_lleva_entorno_argv_y_prompt_citados() {
        let env = vec![
            (
                "AGENT_RELAY_BUZON".to_string(),
                "dev-ORCA-ADAPTER".to_string(),
            ),
            ("HOME".to_string(), "/home/a b".to_string()),
        ];
        let argv = vec!["env".to_string(), "X=1".to_string(), "opencode".to_string()];
        let c = comando(&env, &argv, "TO: dev\n\nhola 'mundo'");
        assert_eq!(
            c,
            "env AGENT_RELAY_BUZON=dev-ORCA-ADAPTER 'HOME=/home/a b' env X=1 opencode \
             'TO: dev\n\nhola '\\''mundo'\\'''"
        );
    }

    #[test]
    fn crear_arma_la_pestana_con_worktree_y_titulo() {
        let argv = argv_crear("orca", Path::new("/w/t"), "dev T-1", "opencode run");
        assert_eq!(
            argv,
            vec![
                "orca",
                "terminal",
                "create",
                "--worktree",
                "path:/w/t",
                "--title",
                "dev T-1",
                "--command",
                "opencode run"
            ]
        );
    }

    #[test]
    fn lista_lee_la_forma_anidada_y_la_plana() {
        let anidada = r#"{"terminals":[{"id":"t1","title":"dev T-1"},{"terminal_id":"t2"}]}"#;
        assert_eq!(
            pestanas_de(anidada),
            vec![
                Pestana {
                    id: "t1".into(),
                    titulo: "dev T-1".into()
                },
                Pestana {
                    id: "t2".into(),
                    titulo: String::new()
                },
            ]
        );
        let plana = r#"[{"id":"t3","title":"vista PM-x"}]"#;
        assert_eq!(
            pestanas_de(plana),
            vec![Pestana {
                id: "t3".into(),
                titulo: "vista PM-x".into()
            }]
        );
        assert!(pestanas_de("no json").is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn abrir_es_idempotente_por_titulo_y_crear_siempre_crea() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let registro = tmp.path().join("argv.log");
        let falso = tmp.path().join("orca");
        std::fs::write(
            &falso,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\ncase \"$1 $2\" in\n  'terminal list') echo '{{\"terminals\":[{{\"id\":\"t1\",\"title\":\"vista PM-x\"}}]}}' ;;\nesac\nexit 0\n",
                registro.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&falso, std::fs::Permissions::from_mode(0o755)).unwrap();
        let o = Orca::nuevo(falso.to_string_lossy().into_owned());
        let h = Hospedar {
            directorio: Path::new("/w/t"),
            titulo: "vista PM-x",
            comando: "opencode -s ses_1",
        };
        assert!(!o.abrir(&h).unwrap(), "ya abierta: no se crea otra");
        assert!(!std::fs::read_to_string(&registro)
            .unwrap()
            .contains("terminal create"));
        let otra = Hospedar {
            titulo: "vista PM-y",
            ..h.clone()
        };
        assert!(o.abrir(&otra).unwrap());
        let log = std::fs::read_to_string(&registro).unwrap();
        assert!(log.contains(
            "terminal create --worktree path:/w/t --title vista PM-y --command opencode -s ses_1"
        ));
        o.crear(&h).unwrap();
        let log = std::fs::read_to_string(&registro).unwrap();
        assert_eq!(log.matches("terminal create").count(), 2);
    }

    #[test]
    #[cfg(unix)]
    fn cerrar_busca_por_titulo_y_cierra_por_id() {
        let tmp = tempfile::tempdir().unwrap();
        let registro = tmp.path().join("argv.log");
        let falso = tmp.path().join("orca");
        std::fs::write(
            &falso,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\ncase \"$1 $2\" in\n  'terminal list') echo '{{\"terminals\":[{{\"id\":\"t9\",\"title\":\"vista PM-x\"}}]}}' ;;\nesac\nexit 0\n",
                registro.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&falso, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let o = Orca::nuevo(falso.to_string_lossy().into_owned());
        assert!(o.cerrar("vista PM-x").unwrap());
        assert!(!o.cerrar("no existe").unwrap());
        let log = std::fs::read_to_string(&registro).unwrap();
        assert!(log.contains("terminal list --json"));
        assert!(log.contains("terminal close t9"));
    }
}
