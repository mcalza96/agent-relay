//! Record brake over two materialized trees (`sin_retroceso`).
//!
//! Rust half of `sin_retroceso` (`scripts/board/status.py`): no live session
//! observation, derivation runs in materialized children, verdicts stay in
//! `relay-board`. A missing git repo or an old main reads as omit, exactly
//! like the Python path.
#![forbid(unsafe_code)]

use relay_board::archivo;
use relay_board::reunir;
use relay_board::status::{self, Error as TableroError};
use relay_core::entorno::Entorno;
use relay_git::Git;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One side of the record brake: a classified failure (`_lado`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LadoFreno {
    /// Timeout, fallen `git archive` or `OSError`: the queue retries.
    pub pasajero: bool,
    /// Last line of the error: the cause, not the whole traceback.
    pub mensaje: String,
}

/// Last line of an error: the cause, not the whole traceback (`_causa`).
fn causa(texto: &str) -> String {
    texto
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("sin stderr")
        .to_string()
}

/// Tickets of the board without a live order and no manual state
/// (`_tickets_sin_pedido_vivo`): a changing order never fakes a red.
pub fn tickets_sin_pedido_vivo(gestion: &Path, root: &Path) -> Result<Vec<String>, TableroError> {
    let recibos = reunir::recibos(root);
    let lanzamientos = reunir::lanzamientos(root);
    let procesados = reunir::procesados(root);
    let mut vivos: BTreeSet<String> = BTreeSet::new();
    for e in &lanzamientos {
        let ticket = match e.get("ticket").and_then(|v| v.as_str()) {
            Some(t) => t,
            None => continue,
        };
        let pid = e.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let recibo = recibos.get(pid).map(|r| &r.datos);
        let sid = e.get("session").and_then(|v| v.as_str());
        let estado = if recibo.is_some_and(|d| {
            !(sid.is_some_and(|s| !s.is_empty())
                && d.get("status").and_then(|v| v.as_str()) == Some("lanzado"))
        }) {
            reunir::estado_visible(recibo, None, true, sid, &procesados)
        } else {
            let sufijo = reunir::sufijo_cola(root, pid);
            reunir::estado_visible(recibo, sufijo.as_deref(), true, sid, &procesados)
        };
        if estado == "lanzado" || estado == "en_gate" {
            vivos.insert(ticket.to_string());
        }
    }
    let mut tickets: BTreeSet<String> = BTreeSet::new();
    for ruta in archivo::tableros(gestion) {
        let contenido = archivo::leer(&ruta)?;
        for (_, celdas) in archivo::filas_de(&contenido, None) {
            if celdas[0] == "Ticket"
                || celdas[0].is_empty()
                || celdas.iter().all(|c| {
                    let t = c.trim();
                    !t.is_empty() && t.chars().all(|ch| ch == '-')
                })
            {
                continue;
            }
            let ticket = celdas[0].split(' ').next().unwrap_or("").to_string();
            let estado = status::estado_de(celdas.get(3).map(String::as_str).unwrap_or(""));
            if vivos.contains(&ticket)
                || estado.is_some_and(|e| ["deferred", "dropped", "returned"].contains(&e.as_str()))
            {
                continue;
            }
            tickets.insert(ticket);
        }
    }
    Ok(tickets.into_iter().collect())
}

/// Whether the materialized tree can derive (`_tiene_comando`, adapted: the
/// new trees expose `estado_derivado`, the derivation the children run).
pub fn tiene_derivacion(codigo: &Path) -> bool {
    std::fs::read_to_string(codigo.join("board").join("status.py"))
        .is_ok_and(|fuente| fuente.contains("def estado_derivado("))
}

/// Materialize a full tree (`_codigo_ref`): `git archive` to a tarball, then
/// the system `tar` extracts it. A fallen archive reads as transient, like
/// `CalledProcessError` in the Python path.
fn materializar(
    git: &impl Git,
    project: &Path,
    rev: &str,
    destino: &Path,
) -> Result<(), LadoFreno> {
    let tarball = destino.join("arbol.tar");
    git.correr(
        project,
        &[
            "archive",
            "--format=tar",
            "-o",
            &tarball.display().to_string(),
            rev,
        ],
    )
    .map_err(|e| LadoFreno {
        pasajero: true,
        mensaje: causa(&e.to_string()),
    })?;
    let salida = std::process::Command::new("tar")
        .arg("-xf")
        .arg(&tarball)
        .arg("-C")
        .arg(destino)
        .output()
        .map_err(|e| LadoFreno {
            pasajero: true,
            mensaje: causa(&e.to_string()),
        })?;
    if !salida.status.success() {
        return Err(LadoFreno {
            pasajero: true,
            mensaje: causa(&String::from_utf8_lossy(&salida.stderr)),
        });
    }
    Ok(())
}

/// Child derivation with the materialized code (`_derivar_en`).
fn derivar_en(
    codigo: &Path,
    gestion: &Path,
    root: &Path,
    tickets: &[String],
    entorno: &dyn Entorno,
) -> Result<BTreeMap<String, String>, LadoFreno> {
    let exe = std::env::current_exe().map_err(|e| LadoFreno {
        pasajero: true,
        mensaje: causa(&e.to_string()),
    })?;
    let destino = codigo
        .parent()
        .map_or_else(|| codigo.join("target"), Path::to_path_buf)
        .join("target")
        .join("debug")
        .join("relay");
    if !destino.is_file() {
        if let Some(padre) = destino.parent() {
            let _ = std::fs::create_dir_all(padre);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let _ = symlink(&exe, &destino);
        }
    }
    let mut hijo = std::process::Command::new("python3");
    hijo.arg("-c").arg(HIJO_DERIVAR);
    hijo.arg(gestion).arg(root);
    hijo.current_dir(codigo.parent().unwrap_or(codigo));
    let mut python_path = codigo.display().to_string();
    if let Some(previo) = entorno.var("PYTHONPATH") {
        if !previo.is_empty() {
            python_path.push(':');
            python_path.push_str(&previo);
        }
    }
    hijo.env("PYTHONPATH", python_path);
    hijo.env("SCRUM_GESTION", gestion);
    hijo.env_remove("SCRUM_TEST_REPO");
    hijo.env_remove("SCRUM_TEST_GESTION_DIR");
    let entrada = serde_json::to_string(tickets).unwrap_or_else(|_| "[]".to_string());
    use std::io::Write;
    let mut proceso = hijo
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| LadoFreno {
            pasajero: true,
            mensaje: causa(&e.to_string()),
        })?;
    if let Some(mut stdin) = proceso.stdin.take() {
        let _ = stdin.write_all(entrada.as_bytes());
    }
    let inicio = std::time::Instant::now();
    loop {
        match proceso.try_wait() {
            Ok(Some(estado)) => {
                let mut resto = String::new();
                use std::io::Read;
                if let Some(mut salida) = proceso.stdout.take() {
                    let _ = salida.read_to_string(&mut resto);
                }
                let mut error = String::new();
                if let Some(mut salida) = proceso.stderr.take() {
                    let _ = salida.read_to_string(&mut error);
                }
                if !estado.success() {
                    return Err(LadoFreno {
                        pasajero: false,
                        mensaje: causa(&error),
                    });
                }
                let mapa: BTreeMap<String, String> =
                    serde_json::from_str(&resto).map_err(|e| LadoFreno {
                        pasajero: false,
                        mensaje: causa(&e.to_string()),
                    })?;
                return Ok(mapa);
            }
            Ok(None) => {
                if inicio.elapsed() > std::time::Duration::from_secs(120) {
                    proceso.kill().ok();
                    return Err(LadoFreno {
                        pasajero: true,
                        mensaje: "timeout derivando".to_string(),
                    });
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(e) => {
                return Err(LadoFreno {
                    pasajero: true,
                    mensaje: causa(&e.to_string()),
                });
            }
        }
    }
}

/// The child program: derive every ticket on stdin (`_HIJO_DERIVAR`).
const HIJO_DERIVAR: &str = concat!(
    "import json, sys\n",
    "from board import status\n",
    "tickets = json.load(sys.stdin)\n",
    "print(json.dumps({t: status.estado_derivado(t, sys.argv[1], sys.argv[2])",
    " for t in tickets}))\n",
);

/// Compare both derivations over the same snapshot (`sin_retroceso`).
#[allow(clippy::too_many_arguments)]
pub fn frenar(
    git: &impl Git,
    entorno: &dyn Entorno,
    project: &str,
    head: &str,
    root: &str,
    main_ref: &str,
    estado_ok: Option<&str>,
) -> anyhow::Result<(String, String, Vec<String>)> {
    let base = PathBuf::from(root);
    let (gestion, inbox) = if base.file_name().and_then(|n| n.to_str()) == Some("inbox") {
        (base.parent().map_or(base.clone(), Path::to_path_buf), base)
    } else {
        (base.clone(), base.join("inbox"))
    };
    let estado_ok = estado_ok.unwrap_or("").trim().to_string();
    let tickets = tickets_sin_pedido_vivo(&gestion, &inbox).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut comparados = tickets.len();
    let mut omitido: Option<String> = None;
    let mut error_main: Option<LadoFreno> = None;
    let mut error_head: Option<LadoFreno> = None;
    let mut estados_main: BTreeMap<String, String> = BTreeMap::new();
    let mut estados_head: BTreeMap<String, String> = BTreeMap::new();
    if !tickets.is_empty() {
        if !Path::new(project).join(".git").exists() {
            comparados = 0;
            omitido = Some(format!("{project} no es repo git; se omite"));
        } else {
            let tmp = tempfile::Builder::new()
                .prefix("status-sin-retroceso-")
                .tempdir()
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let codigo_main = tmp.path().join("main");
            let codigo_head = tmp.path().join("head");
            std::fs::create_dir_all(&codigo_main).map_err(|e| anyhow::anyhow!("{e}"))?;
            match materializar(git, Path::new(project), main_ref, &codigo_main) {
                Ok(()) => {}
                Err(lado) => error_main = Some(lado),
            }
            if error_main.is_some() {
                std::fs::create_dir_all(&codigo_head).map_err(|e| anyhow::anyhow!("{e}"))?;
                match materializar(git, Path::new(project), head, &codigo_head).and_then(|()| {
                    derivar_en(
                        &codigo_head.join("scripts"),
                        &gestion,
                        &inbox,
                        &tickets,
                        entorno,
                    )
                    .map(|m| {
                        estados_head = m;
                    })
                }) {
                    Ok(()) => {}
                    Err(lado) => error_head = Some(lado),
                }
            } else if !tiene_derivacion(&codigo_main.join("scripts")) {
                comparados = 0;
                omitido = Some(format!(
                    "{main_ref} no trae status.py sin-retroceso (primera vez)"
                ));
            } else {
                match derivar_en(
                    &codigo_main.join("scripts"),
                    &gestion,
                    &inbox,
                    &tickets,
                    entorno,
                ) {
                    Ok(m) => estados_main = m,
                    Err(lado) => error_main = Some(lado),
                }
                std::fs::create_dir_all(&codigo_head).map_err(|e| anyhow::anyhow!("{e}"))?;
                match materializar(git, Path::new(project), head, &codigo_head) {
                    Ok(()) => {}
                    Err(lado) => error_head = Some(lado),
                }
                if error_head.is_none() {
                    match derivar_en(
                        &codigo_head.join("scripts"),
                        &gestion,
                        &inbox,
                        &tickets,
                        entorno,
                    ) {
                        Ok(m) => estados_head = m,
                        Err(lado) => error_head = Some(lado),
                    }
                }
            }
        }
    }
    let retrocedidos: Vec<String> = if error_main.is_none() && error_head.is_none() {
        tickets
            .iter()
            .filter(|t| {
                estados_main.get(*t).is_some_and(|e| e == "closed")
                    && estados_head.get(*t).is_some_and(|e| e != "closed")
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let nota_base =
        status::nota_revision(comparados, omitido.as_deref(), &retrocedidos, &estado_ok);
    let lado_main = error_main.map(|e| status::FalloLado {
        pasajero: e.pasajero,
        mensaje: e.mensaje,
    });
    let lado_head = error_head.map(|e| status::FalloLado {
        pasajero: e.pasajero,
        mensaje: e.mensaje,
    });
    let (estado, nota) = status::veredicto(
        lado_main.as_ref(),
        lado_head.as_ref(),
        &nota_base,
        &retrocedidos,
        &estado_ok,
    );
    Ok((estado, nota, retrocedidos))
}
