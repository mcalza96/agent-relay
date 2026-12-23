//! `relay quien [cwd] [--sesion SID]`: session mailbox, natively.
//!
//! The Claude `buzon-relay` plugin resolves `{inbox, buzon}` through this
//! command, so the JSON shape is fixed (`buzon` is null when no mailbox
//! resolves). `Ok` prints the JSON and exits 0; an unresolvable session
//! exits 1; misuse exits 2. The mailbox comes from the registry rows,
//! `AGENT_RELAY_BUZON` or `.pm-sessions.json`, in that order; when the
//! session row carries a role, the mailbox the config declares for that
//! role wins (QUIEN-BUZON-DEL-ROL).

use crate::args::tomar;
use relay_core::entorno::{Entorno, Sistema};
use serde_json::json;
use std::path::Path;

/// Git top level of `cwd`; `None` when it is not a repo checkout.
pub(crate) fn tope_git(cwd: &str) -> Option<String> {
    let salida = relay_core::entorno::entorno_git()
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !salida.status.success() {
        return None;
    }
    let tope = String::from_utf8(salida.stdout).ok()?.trim().to_string();
    if tope.is_empty() {
        return None;
    }
    Some(tope)
}

/// Gate over `args`; `sistema` is injected for tests.
pub fn ejecutar(args: &[String], sistema: &impl Entorno) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return crate::salida::uso("uso: relay quien [cwd] [--sesion SID]");
    }
    let cwd = args
        .first()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .or_else(|| sistema.var("PWD"))
        .unwrap_or_else(|| ".".to_string());
    let Some(tope) = tope_git(&cwd) else {
        return crate::salida::falla(
            "relay quien",
            &format!("{cwd} no está en un repositorio con gestión"),
        );
    };
    let soportados = super::verificar::adapters_de(Path::new(&tope));
    let sesion = super::verificar::resolver_sesion(
        sistema,
        tomar(args, "--sesion").as_deref(),
        None,
        &soportados,
    )
    .map(|(sesion, _)| sesion);
    let raiz = match super::verificar::raiz_gestion(sistema, Path::new(&tope)) {
        Ok(raiz) => raiz.join("inbox"),
        Err(motivo) => return crate::salida::falla("relay quien", &motivo),
    };
    if !raiz.is_dir() {
        return crate::salida::falla(
            "relay quien",
            &format!("no existe la carpeta de buzones {}", raiz.display()),
        );
    }
    // IDENTIDAD-AGENTE: el token manda sobre el id del proveedor.
    let token = relay_core::identidad::token_de(sistema);
    // Primera fuente: las filas del registro por sesión. Con token, una fila
    // de otro token no resuelve: el id es un atributo, no la identidad.
    let fila = super::verificar::registrados(raiz.parent().unwrap_or(raiz.as_path()))
        .into_iter()
        .filter(|f| {
            sesion
                .as_deref()
                .is_some_and(|s| f.sesion.as_deref() == Some(s))
        })
        .find(|f| match (token.as_deref(), f.token.as_deref()) {
            (Some(token), Some(dueño)) => token == dueño,
            _ => true,
        });
    let registrado = fila.as_ref().and_then(|f| f.buzon.clone());
    let rol_fila = fila
        .as_ref()
        .and_then(|f| f.rol.clone())
        .filter(|r| !r.trim().is_empty());
    let mut buzon = registrado.clone();
    // Si la sesión cambió (`/clear`), se anota la sucesora en el linaje del
    // registro. El hook de inicio reporta token + id del proveedor: se anota en
    // la fila de la sesión (idempotente, nunca pisa otro token) para que un
    // relanzamiento lo encuentre.
    if let (Some(token), Some(sesion)) = (token.as_deref(), sesion.as_deref()) {
        if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&raiz)) {
            let _ = relay_log::sesiones::vincular_token_sesion(&base, sesion, token);
        }
    }
    if buzon.is_none() {
        if let Some(token) = token.as_deref() {
            if let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&raiz)) {
                buzon = relay_log::sesiones::por_token(&base, token)
                    .ok()
                    .and_then(|filas| {
                        filas.iter().rev().find_map(|f| {
                            f.get("buzon")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string)
                        })
                    });
            }
        }
    }
    let mut vetado = false;
    if buzon.is_none() {
        if let (Some(token), Some(sesion)) = (token.as_deref(), sesion.as_deref()) {
            let mut reclamos: Vec<String> = Vec::new();
            if let Some(env) = sistema.var("AGENT_RELAY_BUZON") {
                let env = relay_avisos::identidad::plain(env.trim());
                if !env.is_empty() {
                    reclamos.push(env);
                }
            }
            match relay_avisos::identidad::resolver_y_anotar(&raiz, sesion, Some(token), &reclamos)
            {
                Ok(relay_avisos::identidad::Resolucion::Vigente { buzon: b, .. }) => {
                    buzon = Some(b);
                }
                // Un token ajeno o desconocido no adopta el buzón: no se cae
                // al entorno ni al id del registro, igual que `inbox relevada`
                // (que lee un error del registro como ajena).
                Ok(relay_avisos::identidad::Resolucion::Relevada { .. })
                | Ok(relay_avisos::identidad::Resolucion::Ajena)
                | Err(_) => vetado = true,
            }
        }
    }
    if buzon.is_none() && !vetado {
        buzon = sistema
            .var("AGENT_RELAY_BUZON")
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());
    }
    if buzon.is_none() && !vetado {
        if let Ok(mapa) = relay_engine::destinatario::registro(&raiz) {
            buzon = sesion.as_deref().and_then(|s| {
                mapa.iter()
                    .find(|(_, id)| id == &s)
                    .map(|(buzon, _)| buzon.clone())
            });
        }
    }
    // QUIEN-BUZON-DEL-ROL: con rol en la fila, responde el buzón que la
    // config declara para ese rol (el mismo resolver que usa el motor para
    // escribir). Si el registrado difiere, avisa una línea por stderr con
    // los dos nombres; el JSON no cambia de forma. Sin rol en la fila, o
    // con un rol sin buzón declarado, queda el resultado de arriba.
    if let Some(rol) = rol_fila.as_deref() {
        let gestion = raiz.parent().unwrap_or(raiz.as_path());
        if let Some(declarado) =
            relay_config::buzon_de_rol_en_gestion(Path::new(&tope), gestion, rol)
        {
            if let Some(reg) = registrado.as_deref() {
                if reg != declarado {
                    eprintln!(
                        "relay quien: el buzón registrado {reg} difiere del \
                         declarado para el rol {rol} ({declarado}); \
                         se responde el declarado"
                    );
                }
            }
            buzon = Some(declarado);
        }
    }
    println!(
        "{}",
        json!({"inbox": raiz.to_string_lossy(), "buzon": buzon})
    );
    0
}

/// CLI entry: the real environment.
pub fn run(args: &[String]) -> i32 {
    ejecutar(args, &Sistema)
}
