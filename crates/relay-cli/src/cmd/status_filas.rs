//! Native board row writes: `alta`, `depende`, `reasignar` and friends.
//!
//! File side of the row commands (`scripts/board/status.py`): guarded
//! appends, single-column rewrites and commit. Decisions stay in
//! `relay-board`; derivation facts come from [`super::status_eval`].
#![forbid(unsafe_code)]

use relay_board::archivo;
use relay_board::status;
use relay_core::entorno::Entorno;
use relay_git::Git;
use std::collections::BTreeMap;
use std::path::PathBuf;

use super::status_eval;
use super::status_sync;

/// `alta`: ticket file, class header, row, guarded append, commit.
#[allow(clippy::too_many_arguments)]
pub fn alta(
    git: &impl Git,
    entorno: &impl Entorno,
    reloj: &impl relay_core::entorno::Reloj,
    raiz: &str,
    ticket: &str,
    titulo: &str,
    pm: &str,
    depende: &str,
    hoy: Option<&str>,
) -> anyhow::Result<String> {
    let gestion = status_eval::gestion_de(raiz);
    let mut candidatas: Vec<PathBuf> = Vec::new();
    if let Ok(epicas) = std::fs::read_dir(&gestion) {
        for epica in epicas.filter_map(Result::ok) {
            if !epica.file_name().to_string_lossy().starts_with("epic-") {
                continue;
            }
            let ticket_md = epica.path().join("tickets").join(format!("{ticket}.md"));
            if ticket_md.is_file() {
                candidatas.push(ticket_md);
            }
        }
    }
    candidatas.sort();
    if candidatas.is_empty() {
        anyhow::bail!("{ticket}: sin archivo epic-*/tickets/{ticket}.md");
    }
    if candidatas.len() > 1 {
        let rutas: Vec<String> = candidatas.iter().map(|r| r.display().to_string()).collect();
        anyhow::bail!("{ticket}: ticket duplicado en {}", rutas.join(", "));
    }
    let ruta_ticket = &candidatas[0];
    let texto = archivo::leer(ruta_ticket).map_err(|e| anyhow::anyhow!("{e}"))?;
    let validos = status_sync::validos_de_rol(&gestion, entorno);
    let errores = status_sync::errores_cabecera(&texto, &validos);
    if !errores.is_empty() {
        anyhow::bail!(
            "{ticket}: cabecera de clase inválida ({}). Escribe en líneas propias tras el título:\n\n# {titulo}\n\nclase: bug\nclase-validada: {}",
            errores.join("; "),
            validos.first().map(String::as_str).unwrap_or("PO")
        );
    }
    let ahora = status_eval::ahora_fmt(reloj);
    let fecha_ahora = status_eval::fecha_de(&ahora);
    let hoy_msg = hoy.unwrap_or(&fecha_ahora);
    let rel = ruta_ticket
        .strip_prefix(&gestion)
        .map_or(ruta_ticket.display().to_string(), |r| {
            r.display().to_string()
        });
    let fila = status::fila_alta(ticket, titulo, pm, depende, hoy, &ahora, &rel)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let ruta = ruta_ticket
        .parent()
        .and_then(|p| p.parent())
        .map_or_else(|| gestion.join("STATUS.md"), |e| e.join("STATUS.md"));
    let epica = ruta
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("?")
        .to_string();
    archivo::crear_tablero(&ruta, &epica).map_err(|e| anyhow::anyhow!("{e}"))?;
    for _ in 0..8 {
        let antes = archivo::leer(&ruta).map_err(|e| anyhow::anyhow!("{e}"))?;
        if !archivo::hallar(&gestion, ticket, "STATUS.md")
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .is_empty()
        {
            anyhow::bail!(
                "{ticket}: ya tiene fila en un STATUS de {}",
                gestion.display()
            );
        }
        match archivo::anexar_fila(&ruta, &antes, &fila) {
            Ok(()) => {
                let rel = ruta
                    .strip_prefix(&gestion)
                    .map_or(ruta.display().to_string(), |r| r.display().to_string());
                super::status_sync::comprometer(
                    git,
                    &gestion,
                    &[rel],
                    &format!("gestion: status.py alta {ticket}"),
                )
                .map_err(|e| anyhow::anyhow!("{e}"))?;
                return Ok(format!(
                    "{ticket}: alta en {ruta} (pending {hoy_msg})",
                    ruta = ruta.display()
                ));
            }
            Err(relay_board::status::Error::Cambio) => continue,
            Err(relay_board::status::Error::Rechazo(m)) => {
                anyhow::bail!("{ticket}: no se pudo reemplazar {} ({m})", ruta.display());
            }
        }
    }
    anyhow::bail!(
        "{ticket}: no se escribió; otro proceso movió {}, reintenta",
        ruta.display()
    )
}

/// `depende`: parse, existence, single-column rewrite, commit.
pub fn depende(git: &impl Git, raiz: &str, ticket: &str, deps: &str) -> anyhow::Result<String> {
    let gestion = status_eval::gestion_de(raiz);
    let hallazgo = super::status_native::fila_unica(&gestion, ticket)?;
    let ids = status::deps_de_argumento(ticket, deps).map_err(|e| anyhow::anyhow!("{e}"))?;
    for dep in &ids {
        let hay =
            archivo::hallar(&gestion, dep, "STATUS.md").map_err(|e| anyhow::anyhow!("{e}"))?;
        let hay_archivo = archivo::hallar(&gestion, dep, "STATUS-archivo.md")
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        if hay.is_empty() && hay_archivo.is_empty() {
            anyhow::bail!("{ticket}: dependencia inexistente {dep}");
        }
    }
    let valor = if ids.is_empty() {
        "—".to_string()
    } else {
        ids.join(",")
    };
    let contenido = archivo::leer(&hallazgo.ruta).map_err(|e| anyhow::anyhow!("{e}"))?;
    let nuevo = status::escribir_columna(&contenido, ticket, 2, &valor)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let lineas: Vec<String> = nuevo.split('\n').map(str::to_string).collect();
    archivo::guardar(&hallazgo.ruta, &contenido, &lineas).map_err(|e| match e {
        relay_board::status::Error::Cambio => anyhow::anyhow!(
            "{ticket}: no se escribió; otro proceso movió {ruta}, reintenta",
            ruta = hallazgo.ruta.display()
        ),
        relay_board::status::Error::Rechazo(m) => anyhow::anyhow!("{m}"),
    })?;
    let rel = hallazgo
        .ruta
        .strip_prefix(&gestion)
        .map_or(hallazgo.ruta.display().to_string(), |r| {
            r.display().to_string()
        });
    super::status_sync::comprometer(
        git,
        &gestion,
        &[rel],
        &format!("gestion: status.py depende {ticket}"),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(format!(
        "{ticket}: Depende «{}» → «{valor}» en {ruta}",
        hallazgo.celdas.get(2).map(String::as_str).unwrap_or(""),
        ruta = hallazgo.ruta.display()
    ))
}

/// `reasignar`: lane rewrite and commit.
pub fn reasignar(git: &impl Git, raiz: &str, ticket: &str, pm: &str) -> anyhow::Result<String> {
    let pm = pm.trim();
    status::validar_pm(ticket, pm).map_err(|e| anyhow::anyhow!("{e}"))?;
    let gestion = status_eval::gestion_de(raiz);
    let hallazgo = super::status_native::fila_unica(&gestion, ticket)?;
    let contenido = archivo::leer(&hallazgo.ruta).map_err(|e| anyhow::anyhow!("{e}"))?;
    let nuevo =
        status::escribir_columna(&contenido, ticket, 1, pm).map_err(|e| anyhow::anyhow!("{e}"))?;
    let lineas: Vec<String> = nuevo.split('\n').map(str::to_string).collect();
    archivo::guardar(&hallazgo.ruta, &contenido, &lineas).map_err(|e| match e {
        relay_board::status::Error::Cambio => anyhow::anyhow!(
            "{ticket}: no se escribió; otro proceso movió {ruta}, reintenta",
            ruta = hallazgo.ruta.display()
        ),
        relay_board::status::Error::Rechazo(m) => anyhow::anyhow!("{m}"),
    })?;
    let rel = hallazgo
        .ruta
        .strip_prefix(&gestion)
        .map_or(hallazgo.ruta.display().to_string(), |r| {
            r.display().to_string()
        });
    super::status_sync::comprometer(
        git,
        &gestion,
        &[rel],
        &format!("gestion: status.py reasignar {ticket}"),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(format!(
        "{ticket}: Lane «{}» → «{pm}» en {ruta}",
        hallazgo.celdas.get(1).map(String::as_str).unwrap_or(""),
        ruta = hallazgo.ruta.display()
    ))
}

/// `revisar`: flags of rows with an unrecognized state.
pub fn revisar(raiz: &str, _entorno: &dyn Entorno) -> Vec<String> {
    let gestion = status_eval::gestion_de(raiz);
    let mut flags = Vec::new();
    for ruta in archivo::tableros(&gestion) {
        let Ok(contenido) = archivo::leer(&ruta) else {
            continue;
        };
        flags.extend(status::revisar(&ruta.display().to_string(), &contenido));
    }
    flags
}

/// `migrar`: lagging rows with their reason.
pub fn migrar(
    git: &impl Git,
    raiz: &str,
    entorno: &impl Entorno,
    forja: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<String>> {
    let gestion = status_eval::gestion_de(raiz);
    let diff = super::status_sync::diferencias(git, &gestion, entorno, forja)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(diff.iter().map(super::status_sync::linea_migrar).collect())
}
