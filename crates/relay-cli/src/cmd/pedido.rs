//! `relay pedido transicionar|ver` (RUST-20): cliente del registro.
//!
//! `transicionar --id ID --a EVENTO [--datos JSON] [--esperado JSON]`
//! construye el `Evento`, lo registra y muestra la proyeccion nueva.
//! `--esperado` conserva la semantica de `_esperado` de Python: si la
//! proyeccion cambio, falla con el mismo mensaje sin escribir nada.

use relay_core::entorno::{Entorno, Reloj, Sistema};
use relay_core::estado::Pedido;
use relay_core::evento::{Actor, Evento, Instante};
use relay_core::ids::{ArbolId, IntentoId, NumeroPr, PedidoId, SesionId, Sha, Ticket};
use std::path::PathBuf;

fn mostrar_uso() -> i32 {
    eprintln!(
        "uso: relay pedido transicionar --id ID --a EVENTO [--datos JSON] \
         [--esperado JSON] [--actor NOMBRE] [--origen CLAVE] [--inbox DIR]"
    );
    2
}

fn inbox_raiz(args: &[String]) -> PathBuf {
    let mut bandera: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--inbox" && i + 1 < args.len() {
            bandera = Some(&args[i + 1]);
        }
        i += 1;
    }
    if let Some(dir) = bandera {
        return PathBuf::from(dir);
    }
    let sistema = Sistema;
    if let Some(dir) = sistema.var("RELAY_INBOX") {
        return PathBuf::from(dir);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn texto(
    datos: &serde_json::Map<String, serde_json::Value>,
    campo: &str,
) -> Result<String, String> {
    datos
        .get(campo)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("--datos no trae {campo:?} (evento {campo} requerido)"))
}

fn convertir<T>(
    texto: &str,
    campo: &str,
    f: impl Fn(String) -> Result<T, String>,
) -> Result<T, String> {
    f(texto.to_string()).map_err(|e| format!("{campo} invalido: {e}"))
}

/// Construye el `Evento` desde `--a` (nombre de variante) y `--datos`.
fn construir_evento(
    nombre: &str,
    id: &PedidoId,
    datos: &serde_json::Map<String, serde_json::Value>,
    actor: &Actor,
    en: &Instante,
) -> Result<Evento, String> {
    let pedido = id.clone();
    let actor = actor.clone();
    let en = en.clone();
    match nombre {
        "Lanzado" => Ok(Evento::Lanzado {
            pedido,
            intento: convertir(texto(datos, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            base: convertir(texto(datos, "base")?.as_str(), "base", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            rama: texto(datos, "rama")?,
            actor,
            en,
        }),
        "Arrancado" => Ok(Evento::Arrancado {
            pedido,
            intento: convertir(texto(datos, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            sesion: convertir(texto(datos, "sesion")?.as_str(), "sesion", |v| {
                SesionId::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en,
        }),
        "Entregado" => Ok(Evento::Entregado {
            pedido,
            intento: convertir(texto(datos, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            head: convertir(texto(datos, "head")?.as_str(), "head", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en,
        }),
        "ARevision" => Ok(Evento::ARevision {
            pedido,
            arbol: convertir(texto(datos, "arbol")?.as_str(), "arbol", |v| {
                ArbolId::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en,
        }),
        "PrAbierta" => {
            let crudo = datos
                .get("pr")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "--datos no trae \"pr\" numerica".to_string())?;
            Ok(Evento::PrAbierta {
                pedido,
                pr: NumeroPr::nuevo(crudo).map_err(|e| format!("pr invalida: {e}"))?,
                head: convertir(texto(datos, "head")?.as_str(), "head", |v| {
                    Sha::nuevo(v).map_err(|e| e.to_string())
                })?,
                actor,
                en,
            })
        }
        "Firmada" => Ok(Evento::Firmada {
            pedido,
            head: convertir(texto(datos, "head")?.as_str(), "head", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en,
        }),
        "EncoladaMerge" => Ok(Evento::EncoladaMerge { pedido, actor, en }),
        "Mergeada" => Ok(Evento::Mergeada { pedido, actor, en }),
        "Cerrado" => Ok(Evento::Cerrado { pedido, actor, en }),
        "Detenido" => Ok(Evento::Detenido {
            pedido,
            motivo: texto(datos, "motivo")?,
            actor,
            en,
        }),
        "Caido" => Ok(Evento::Caido {
            pedido,
            intento: convertir(texto(datos, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            motivo: texto(datos, "motivo")?,
            actor,
            en,
        }),
        "Devuelto" => Ok(Evento::Devuelto {
            pedido,
            motivo: texto(datos, "motivo")?,
            actor,
            en,
        }),
        "Descartado" => Ok(Evento::Descartado {
            pedido,
            motivo: texto(datos, "motivo")?,
            actor,
            en,
        }),
        "Reintentado" => Ok(Evento::Reintentado {
            pedido,
            intento: convertir(texto(datos, "intento")?.as_str(), "intento", |v| {
                IntentoId::nuevo(v).map_err(|e| e.to_string())
            })?,
            base: convertir(texto(datos, "base")?.as_str(), "base", |v| {
                Sha::nuevo(v).map_err(|e| e.to_string())
            })?,
            actor,
            en,
        }),
        otro => Err(format!(
            "evento desconocido: {otro:?} (Lanzado, Arrancado, Entregado, ARevision, \
             PrAbierta, Firmada, EncoladaMerge, Mergeada, Cerrado, Detenido, Caido, \
             Devuelto, Descartado, Reintentado)"
        )),
    }
}

fn tomar(flag: &str, args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag && i + 1 < args.len() {
            return Some(args[i + 1].clone());
        }
        i += 1;
    }
    None
}

/// `relay pedido transicionar ...`: 0 si registra, 1 si falla, 2 si mal uso.
pub fn transicionar(args: &[String]) -> i32 {
    let Some(id_crudo) = tomar("--id", args) else {
        return mostrar_uso();
    };
    let Some(nombre) = tomar("--a", args) else {
        return mostrar_uso();
    };
    let id = match PedidoId::nuevo(id_crudo) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay pedido transicionar: id invalido ({e})");
            return 1;
        }
    };
    let datos: serde_json::Value = match tomar("--datos", args) {
        None => serde_json::Value::Object(Default::default()),
        Some(texto) => match serde_json::from_str(&texto) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("relay pedido transicionar: --datos no es JSON ({e})");
                return 1;
            }
        },
    };
    let mapa = match datos.as_object() {
        Some(mapa) => mapa.clone(),
        None => {
            eprintln!("relay pedido transicionar: --datos debe ser un objeto JSON");
            return 1;
        }
    };
    let esperado: Option<Pedido> = match tomar("--esperado", args) {
        None => None,
        Some(texto) => match serde_json::from_str(&texto) {
            Ok(pedido) => Some(pedido),
            Err(e) => {
                eprintln!("relay pedido transicionar: --esperado no es un pedido ({e})");
                return 1;
            }
        },
    };
    let sistema = Sistema;
    let actor = match Actor::nuevo(
        tomar("--actor", args)
            .or_else(|| sistema.var("RELAY_ACTOR"))
            .unwrap_or_else(|| "relay-cli".to_string()),
    ) {
        Ok(actor) => actor,
        Err(e) => {
            eprintln!("relay pedido transicionar: actor invalido ({e})");
            return 1;
        }
    };
    let en = sistema.ahora();
    let evento = match construir_evento(&nombre, &id, &mapa, &actor, &en) {
        Ok(evento) => evento,
        Err(e) => {
            eprintln!("relay pedido transicionar: {e}");
            return 1;
        }
    };
    let ruta = relay_log::ruta_db(&inbox_raiz(args));
    let mut base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay pedido transicionar: sin base ({e})");
            return 1;
        }
    };
    // Genesis: sin proyeccion, el primer evento `Lanzado` la siembra con el
    // ticket de `--datos` (o el id si vale como ticket).
    match relay_log::leer(&base, &id) {
        Ok(Some(_)) => {}
        Ok(None) => {
            if !matches!(evento, Evento::Lanzado { .. }) {
                eprintln!(
                    "relay pedido transicionar: pedido desconocido {}",
                    id.as_str()
                );
                return 1;
            }
            let ticket_crudo = mapa
                .get("ticket")
                .and_then(|v| v.as_str())
                .unwrap_or(id.as_str())
                .to_string();
            let ticket = match Ticket::nuevo(ticket_crudo) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("relay pedido transicionar: ticket invalido ({e})");
                    return 1;
                }
            };
            let rama = match &evento {
                Evento::Lanzado { rama, .. } => rama.clone(),
                _ => return mostrar_uso(),
            };
            let semilla = Pedido::nuevo(id.clone(), ticket, rama);
            let tx = match base.transaction() {
                Ok(tx) => tx,
                Err(e) => {
                    eprintln!("relay pedido transicionar: sin base ({e})");
                    return 1;
                }
            };
            if let Err(e) = relay_log::sembrar(&tx, &semilla, en.as_str()) {
                eprintln!("relay pedido transicionar: sin base ({e})");
                return 1;
            }
            if let Err(e) = tx.commit() {
                eprintln!("relay pedido transicionar: sin base ({e})");
                return 1;
            }
        }
        Err(e) => {
            eprintln!("relay pedido transicionar: sin base ({e})");
            return 1;
        }
    }
    let origen = tomar("--origen", args).unwrap_or_else(|| {
        let siguiente: i64 = base
            .query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM eventos", [], |f| {
                f.get(0)
            })
            .unwrap_or(1);
        format!("relay-cli-{siguiente}")
    });
    match relay_log::registrar(&mut base, &evento, &origen, esperado.as_ref()) {
        Ok(transicion) => match serde_json::to_string(transicion.nuevo_pedido()) {
            Ok(texto) => {
                println!("{texto}");
                0
            }
            Err(e) => {
                eprintln!("relay pedido transicionar: no serializa ({e})");
                1
            }
        },
        Err(e) => {
            eprintln!("relay pedido transicionar: {e}");
            1
        }
    }
}

/// `relay pedido ver --id ID [--json] [--inbox DIR]`: muestra la proyeccion.
pub fn ver(args: &[String]) -> i32 {
    let Some(id_crudo) = tomar("--id", args) else {
        eprintln!("uso: relay pedido ver --id ID [--json] [--inbox DIR]");
        return 2;
    };
    let id = match PedidoId::nuevo(id_crudo) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("relay pedido ver: id invalido ({e})");
            return 1;
        }
    };
    let ruta = relay_log::ruta_db(&inbox_raiz(args));
    let base = match relay_log::conectar(&ruta) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("relay pedido ver: sin base ({e})");
            return 1;
        }
    };
    match relay_log::leer(&base, &id) {
        Ok(Some(pedido)) => {
            if args.iter().any(|a| a == "--json") {
                match serde_json::to_string(&pedido) {
                    Ok(texto) => println!("{texto}"),
                    Err(e) => {
                        eprintln!("relay pedido ver: no serializa ({e})");
                        return 1;
                    }
                }
            } else {
                println!("{} {}", pedido.id().as_str(), pedido.estado().nombre());
            }
            0
        }
        Ok(None) => {
            eprintln!("relay pedido ver: pedido desconocido {}", id.as_str());
            1
        }
        Err(e) => {
            eprintln!("relay pedido ver: sin base ({e})");
            1
        }
    }
}
