//! Production [`Forge`]: the `gh` CLI plus `curl` for the token fallback.
//!
//! Lives apart from [`super::forge`] so each file stays under the 400-line
//! cap; tests script [`super::forge::FakeForge`] instead of this.

use super::forge::{Descarga, Forge};
use std::path::Path;

/// The real forge: the `gh` CLI plus `curl` for the token fallback.
pub struct ForgeCli {
    /// Value of `PATH` (injected: no `std::env` in libraries).
    path: String,
}

impl ForgeCli {
    /// Production forge over an injected `PATH`.
    #[must_use]
    pub fn con_path(path: String) -> Self {
        Self { path }
    }

    fn es_ejecutable(ruta: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(ruta)
                .map(|m| m.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        }
        #[cfg(not(unix))]
        {
            ruta.is_file()
        }
    }

    fn correr(programa: &str, args: &[&str]) -> Result<String, String> {
        let salida = std::process::Command::new(programa)
            .args(args)
            .output()
            .map_err(|e| format!("no se encontró {programa} en el PATH ({e})"))?;
        if !salida.status.success() {
            return Err(String::from_utf8_lossy(&salida.stderr).trim().to_string());
        }
        Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
    }
}

impl Forge for ForgeCli {
    fn hay_gh(&self, gh: &str) -> bool {
        let candidato = Path::new(gh);
        if candidato.components().count() > 1 {
            return Self::es_ejecutable(candidato);
        }
        self.path
            .split(':')
            .map(|d| Path::new(d).join(gh))
            .any(|c| Self::es_ejecutable(&c))
    }

    fn tag_existe(&self, gh: &str, releases: &str, tag: &str) -> Result<bool, String> {
        let salida = std::process::Command::new(gh)
            .args(["release", "view", tag, "--repo", releases])
            .output()
            .map_err(|e| format!("no se encontró {gh} en el PATH ({e})"))?;
        Ok(salida.status.success())
    }

    fn ultimo_tag(&self, gh: &str, releases: &str) -> Result<String, String> {
        Self::correr(
            gh,
            &[
                "release", "view", "--repo", releases, "--json", "tagName", "-q", ".tagName",
            ],
        )
    }

    fn crear_release(
        &self,
        gh: &str,
        releases: &str,
        tag: &str,
        binario: &Path,
        sha: &Path,
        notas: &str,
    ) -> Result<(), String> {
        Self::correr(
            gh,
            &[
                "release",
                "create",
                tag,
                &binario.to_string_lossy(),
                &sha.to_string_lossy(),
                "--repo",
                releases,
                "--title",
                tag,
                "--notes",
                notas,
            ],
        )
        .map(|_| ())
    }

    fn descargar(
        &self,
        gh: &str,
        releases: &str,
        tag: &str,
        destino: &Path,
    ) -> Result<Descarga, String> {
        Self::correr(
            gh,
            &[
                "release",
                "download",
                tag,
                "--repo",
                releases,
                "--pattern",
                "relay.pyz",
                "--pattern",
                "*.sha256",
                "--dir",
                &destino.to_string_lossy(),
            ],
        )?;
        let pyz = destino.join("relay.pyz");
        let sha = std::fs::read_dir(destino)
            .map_err(|e| {
                format!("la descarga no trajo relay.pyz + .sha256 (tag {tag}); sin cambios ({e})")
            })?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().is_some_and(|x| x == "sha256")
                    && p.file_name().is_some_and(|n| n != "relay.pyz")
            })
            .min();
        match (pyz.is_file(), sha) {
            (true, Some(sha)) => Ok(Descarga { binario: pyz, sha }),
            _ => Err(format!(
                "la descarga no trajo relay.pyz + .sha256 (tag {tag}); sin cambios"
            )),
        }
    }

    fn http_get(&self, url: &str, token: Option<&str>, accept: &str) -> Result<Vec<u8>, String> {
        let primero = host_de(url).unwrap_or_default();
        let mut actual = url.to_string();
        for _ in 0..5 {
            let (codigo, destino, cuerpo) =
                salto(&actual, token, accept, conserva_auth(&primero, &actual));
            if [301, 302, 303, 307, 308].contains(&codigo) {
                if let Some(destino) = destino {
                    actual = resolver(&actual, &destino);
                    continue;
                }
            }
            if codigo == 200 {
                return Ok(cuerpo);
            }
            let detalle = if codigo == 0 {
                "sin curl".to_string()
            } else {
                format!("HTTP {codigo}")
            };
            return Err(format!("descarga con token falló ({detalle}); sin cambios"));
        }
        Err("descarga con token falló (redirecciones); sin cambios".to_string())
    }
}

/// Whether `Authorization` still rides along: only on the original host
/// (parity with `update._SinAuthEnRedirect`, which strips it on host
/// change for the signed-URL hop).
#[must_use]
pub fn conserva_auth(primero: &str, actual: &str) -> bool {
    host_de(actual).unwrap_or_default() == primero
}

fn host_de(url: &str) -> Option<String> {
    url.split("://")
        .nth(1)
        .and_then(|r| r.split('/').next())
        .map(str::to_string)
}

fn resolver(base: &str, destino: &str) -> String {
    if destino.contains("://") {
        return destino.to_string();
    }
    let esquema = base.split("://").next().unwrap_or("https");
    let host = base
        .split("://")
        .nth(1)
        .and_then(|r| r.split('/').next())
        .unwrap_or("");
    if destino.starts_with('/') {
        format!("{esquema}://{host}{destino}")
    } else {
        format!("{esquema}://{host}/{destino}")
    }
}

/// One `curl` hop without `--location`: the caller follows `Location`
/// itself, sending `Authorization` only on the original host (parity with
/// `update._SinAuthEnRedirect`). The body travels on stdout; the status,
/// redirect target and byte count ride a trailing write-out line, so no
/// temp file is needed. Returns status, redirect target and body.
fn salto(
    url: &str,
    token: Option<&str>,
    accept: &str,
    mismo_host: bool,
) -> (u16, Option<String>, Vec<u8>) {
    let mut args = vec![
        "-sS".to_string(),
        "-w".to_string(),
        "\n%{http_code} %{redirect_url} %{size_download}".to_string(),
        "--max-time".to_string(),
        "60".to_string(),
        "-H".to_string(),
        format!("Accept: {accept}"),
        "-H".to_string(),
        "X-GitHub-Api-Version: 2022-11-28".to_string(),
        "-H".to_string(),
        "User-Agent: agent-relay-update".to_string(),
    ];
    if mismo_host {
        if let Some(token) = token {
            args.push("-H".to_string());
            args.push(format!("Authorization: Bearer {token}"));
        }
    }
    args.push(url.to_string());
    let Ok(salida) = std::process::Command::new("curl").args(&args).output() else {
        return (0, None, Vec::new());
    };
    let crudo = salida.stdout;
    let corte = crudo.iter().rposition(|&b| b == b'\n').unwrap_or(0);
    let (cuerpo, cola) = crudo.split_at(corte);
    let cola = String::from_utf8_lossy(cola).trim().to_string();
    let mut partes = cola.splitn(3, ' ');
    let codigo = partes
        .next()
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    let destino = partes
        .next()
        .filter(|d| !d.is_empty() && *d != "-")
        .map(str::to_string);
    let tamano = partes
        .next()
        .and_then(|t| t.parse::<usize>().ok())
        .unwrap_or(usize::MAX);
    if cuerpo.len() != tamano {
        return (0, None, Vec::new());
    }
    if destino.is_some() {
        (codigo, destino, Vec::new())
    } else {
        (codigo, None, cuerpo.to_vec())
    }
}
