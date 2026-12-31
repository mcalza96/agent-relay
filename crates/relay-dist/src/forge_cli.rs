//! Production [`Forge`]: `curl` for the package download.
//!
//! Lives apart from [`super::forge`] so each file stays under the 400-line
//! cap; tests script [`super::forge::FakeForge`] instead of this.

use super::forge::Forge;

/// The real forge: `curl` (the public package download of `update`, no
/// token) plus the PATH probe.
pub struct ForgeCli {
    /// Value of `PATH` (injected: no `std::env` in libraries).
    path: String,
}

impl ForgeCli {
    /// Production forge over an injected `PATH`, kept for `hay_gh`:
    /// the one PATH lookup SETUP-GUIADO reuses for any program name.
    #[must_use]
    pub fn con_path(path: String) -> Self {
        Self { path }
    }
}

impl Forge for ForgeCli {
    fn hay_gh(&self, gh: &str) -> bool {
        relay_core::fs::resolve_program_in(gh, std::ffi::OsStr::new(&self.path)).is_some()
    }

    fn http_get(&self, url: &str, token: Option<&str>, accept: &str) -> Result<Vec<u8>, String> {
        let primero = host_de(url).unwrap_or_default();
        let mut actual = url.to_string();
        for _ in 0..5 {
            let (codigo, destino, cuerpo) =
                salto(&actual, token, accept, conserva_auth(&primero, &actual))?;
            if [301, 302, 303, 307, 308].contains(&codigo) {
                if let Some(destino) = destino {
                    actual = resolver(&actual, &destino);
                    continue;
                }
            }
            if codigo == 200 {
                return Ok(cuerpo);
            }
            return Err(format!("download failed (HTTP {codigo}); nothing changed"));
        }
        Err("download failed (too many redirects); nothing changed".to_string())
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
///
/// The limit is on a stalled transfer, never on its total length: a slow
/// link that keeps moving finishes. A `curl` that ends in error is an
/// error here even with status 200, because the body it leaves is partial
/// and would surface later as a checksum mismatch.
fn salto(
    url: &str,
    token: Option<&str>,
    accept: &str,
    mismo_host: bool,
) -> Result<(u16, Option<String>, Vec<u8>), String> {
    let mut args = vec![
        "-sS".to_string(),
        "-w".to_string(),
        "\n%{http_code} %{redirect_url} %{size_download}".to_string(),
        "--connect-timeout".to_string(),
        "30".to_string(),
        "--speed-limit".to_string(),
        "1".to_string(),
        "--speed-time".to_string(),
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
    let salida = std::process::Command::new("curl")
        .args(&args)
        .output()
        .map_err(|e| format!("cannot run curl ({e}); nothing changed"))?;
    if !salida.status.success() {
        let motivo = String::from_utf8_lossy(&salida.stderr);
        return Err(format!(
            "download did not complete ({}); nothing changed: check the connection and run it again",
            motivo.trim()
        ));
    }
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
        return Err("download did not complete (size mismatch); nothing changed".to_string());
    }
    if destino.is_some() {
        Ok((codigo, destino, Vec::new()))
    } else {
        Ok((codigo, None, cuerpo.to_vec()))
    }
}
