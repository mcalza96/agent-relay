//! Importador idempotente de recibos y firmas (RUST-21).
//!
//! Lee `.lanzar/*.json` y sus sufijos y `.sesiones/aprobaciones.jsonl` sin
//! modificarlos. Cada línea mapeada emite un evento con `origen =
//! ruta#línea` (UNIQUE en `eventos`): importar dos veces no duplica nada.
//! Lo que no mapea va al informe; nunca se adivina.
//!
//! Gate results are not imported any more (FUENTE-UNICA-S5): they are
//! recorded natively as `gate.finished` events, so there is no book file
//! left to import.
//!
//! La traducción `status`/sufijo ⇒ `Estado` es la de `relay_core::legacy`;
//! aquí solo se enriquece `pr`/`head` y se aplica la tabla pura en memoria
//! para dejar la proyección en el estado que deriva Python.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};

use relay_core::entorno::{Reloj, Sistema};
use relay_core::estado::{Estado, Pedido};
use relay_core::evento::{Actor, ApprovalSource, Evento, Instante};
use relay_core::ids::{NumeroPr, PedidoId, Sha};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::Value;

use crate::importar_chain::{cadena, campos, proyectar};
use crate::{proyeccion, Error, Origen};
use relay_core::json::texto_opt;

pub(crate) const EPOCA: &str = "1970-01-01T00:00:00Z";
const SUFIJOS: [&str; 5] = [
    ".json.discarded",
    ".json.blocked",
    ".json.claim",
    ".delivery",
    ".json",
];

/// Una línea que no mapea: se informa, no se inventa su significado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinMapear {
    pub origen: String,
    pub motivo: String,
}

/// Resultado de la importación (o de `--seco`, sin escribir).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Informe {
    pub lineas: usize,
    pub eventos: usize,
    pub pedidos: usize,
    pub sin_mapear: Vec<SinMapear>,
}

impl Informe {
    /// Informe en texto, con una línea por fuente sin mapear.
    #[must_use]
    pub fn a_texto(&self) -> String {
        let mut texto = format!(
            "importar: {} líneas mapeadas, {} eventos, {} pedidos, {} sin mapear\n",
            self.lineas,
            self.eventos,
            self.pedidos,
            self.sin_mapear.len()
        );
        for fila in &self.sin_mapear {
            texto.push_str(&format!("  sin mapear {}: {}\n", fila.origen, fila.motivo));
        }
        texto
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Importada {
    pub(crate) origen: String,
    pub(crate) pedido: String,
    pub(crate) evento: Evento,
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub(crate) lineas: Vec<Importada>,
    pub(crate) proyecciones: Vec<(Pedido, String)>,
    pub(crate) informe: Informe,
    /// Receipt documents mirrored into the `recibos` table (FUENTE-UNICA-R1):
    /// every live `.delivery` plus every archived one, so table-only readers
    /// answer the same set as the file walk. Native projections always win
    /// (`INSERT OR IGNORE`); archived files never emit events (the live file
    /// or the native projection owns the chain).
    pub(crate) recibos_docs: Vec<ReciboDoc>,
    /// Session-registry rows backfilled into the `sesiones` table
    /// (FUENTE-UNICA-S6): the legacy file carries no timestamp, so the
    /// import time owns `ts`.
    pub(crate) sesiones: Vec<SesionImportada>,
}

/// One receipt document for the `recibos` table.
#[derive(Debug, Clone)]
pub(crate) struct ReciboDoc {
    pub(crate) id: String,
    /// Raw file text (the `huella` matches the file, so `verificar` stays quiet).
    pub(crate) texto: String,
    pub(crate) sufijo: &'static str,
    /// File mtime as `YYYY-MM-DDTHH:MM:SSZ`, the native `ts` shape.
    pub(crate) ts: String,
}

/// One session-registry row for the `sesiones` table (FUENTE-UNICA-S6).
#[derive(Debug, Clone)]
pub(crate) struct SesionImportada {
    pub(crate) sesion: String,
    pub(crate) rol: String,
    pub(crate) hash: Option<String>,
    pub(crate) buzon: Option<String>,
    pub(crate) harness: Option<String>,
}

/// File mtime as `YYYY-MM-DDTHH:MM:SSZ` (same civil-date algorithm as
/// `relay_core::entorno::Sistema::ahora`, which owns the canonical one).
pub(crate) fn iso_mtime(secs: u64) -> String {
    let (anyo_i, mes, dia) = relay_core::tiempo::civil_desde_dias((secs / 86_400) as i64);
    let anyo = anyo_i as u32;
    let resto = (secs % 86_400) as u32;
    format!(
        "{anyo:04}-{mes:02}-{dia:02}T{:02}:{:02}:{:02}Z",
        resto / 3_600,
        resto % 3_600 / 60,
        resto % 60,
    )
}

fn mtime_de(ruta: &Path) -> String {
    let secs = fs::metadata(ruta)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    iso_mtime(secs)
}

pub(crate) fn fallo(origen: &str, motivo: impl Display) -> Error {
    Error::Importacion {
        origen: origen.to_string(),
        motivo: motivo.to_string(),
    }
}

pub(crate) fn texto_o<'a>(datos: &'a Value, clave: &str, por_defecto: &'a str) -> &'a str {
    texto_opt(datos, clave).unwrap_or(por_defecto)
}

pub(crate) fn nuevo<T, E: Display>(
    origen: &str,
    valor: impl Into<String>,
    f: impl FnOnce(String) -> Result<T, E>,
) -> Result<T, Error> {
    f(valor.into()).map_err(|e| fallo(origen, e))
}

pub(crate) fn sha_de(datos: &Value, claves: &[&str]) -> Option<Sha> {
    claves
        .iter()
        .filter_map(|clave| texto_opt(datos, clave))
        .find_map(|valor| Sha::nuevo(valor.to_string()).ok())
}

pub(crate) fn sha_fijo() -> Result<Sha, Error> {
    nuevo("sha fijo", "0".repeat(40), Sha::nuevo)
}

pub(crate) fn actor_de(datos: &Value) -> Result<Actor, Error> {
    nuevo(
        "actor",
        texto_o(datos, "por", texto_o(datos, "from", "importado")),
        Actor::nuevo,
    )
}

pub(crate) fn instante_de(datos: &Value) -> Result<Instante, Error> {
    nuevo(
        "instante",
        texto_o(datos, "fecha", texto_o(datos, "created", EPOCA)),
        Instante::nuevo,
    )
}

pub(crate) fn pr_de(datos: &Value) -> Option<NumeroPr> {
    datos
        .get("pr")
        .and_then(Value::as_u64)
        .and_then(|n| NumeroPr::nuevo(n).ok())
}

/// One line of a `.jsonl` source, with its stable `ruta#línea` origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Linea {
    pub(crate) origen: String,
    pub(crate) numero: usize,
    pub(crate) fila: Value,
}

/// Reads a `.jsonl` without modifying it. Blank or unreadable lines are
/// skipped (they are not a result); non-object rows too. A missing file
/// reads as empty.
pub(crate) fn lineas(ruta: &Path, nombre: &str) -> Result<Vec<Linea>, Error> {
    let texto = match fs::read_to_string(ruta) {
        Ok(texto) => texto,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(Error::Io {
                ruta: ruta.display().to_string(),
                motivo: e.to_string(),
            })
        }
    };
    let mut out = Vec::new();
    for (n, texto_linea) in texto.lines().enumerate() {
        if texto_linea.trim().is_empty() {
            continue;
        }
        let Ok(fila) = serde_json::from_str::<Value>(texto_linea) else {
            continue;
        };
        if !fila.is_object() {
            continue;
        }
        out.push(Linea {
            origen: format!("{nombre}#{}", n + 1),
            numero: n + 1,
            fila,
        });
    }
    Ok(out)
}

/// Numeric `pr` field of a row (or `None` when not a positive integer).
pub(crate) fn pr_numero(fila: &Value) -> Option<u64> {
    fila.get("pr").and_then(Value::as_u64).filter(|n| *n > 0)
}

/// A signature counts only when one of the roles Python accepted gave it:
/// `po` or `tecnica` in `por`. The `sha` enriches the event.
pub(crate) fn firma_valida(fila: &Value) -> bool {
    fila.get("por")
        .and_then(Value::as_str)
        .is_some_and(|rol| rol == "po" || rol == "tecnica")
}

/// Session-registry lines become `sesiones` rows, upserted by
/// (`sesion`, `rol`) like the live writer. A row without both keys is
/// reported, never guessed.
fn add_sesiones(plan: &mut Plan, registro: &[Linea]) -> Result<(), Error> {
    for linea in registro {
        let sesion = texto_opt(&linea.fila, "sesion")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let rol = texto_opt(&linea.fila, "rol")
            .map(str::trim)
            .filter(|r| !r.is_empty());
        let (Some(sesion), Some(rol)) = (sesion, rol) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "sesión sin sesion o rol".to_string(),
            });
            continue;
        };
        plan.sesiones.push(SesionImportada {
            sesion: sesion.to_string(),
            rol: rol.to_lowercase(),
            hash: texto_opt(&linea.fila, "hash").map(str::to_string),
            buzon: texto_opt(&linea.fila, "buzon").map(str::to_string),
            harness: texto_opt(&linea.fila, "harness").map(str::to_string),
        });
        plan.informe.lineas += 1;
    }
    Ok(())
}

/// Signature lines become `Approved` events (the supervisor's) over the receipt of their PR.
fn add_firmas(
    plan: &mut Plan,
    firmas: &[Linea],
    por_pr: &BTreeMap<u64, (String, Value)>,
) -> Result<(), Error> {
    for linea in firmas {
        let Some(pr) = pr_numero(&linea.fila) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "firma sin pr".to_string(),
            });
            continue;
        };
        if !firma_valida(&linea.fila) {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "firma de rol no aceptado".to_string(),
            });
            continue;
        }
        let Some((id, recibo)) = por_pr.get(&pr) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: format!("pr {pr} sin recibo"),
            });
            continue;
        };
        let Some(sha) = texto_opt(&linea.fila, "sha").and_then(|s| Sha::nuevo(s.to_string()).ok())
        else {
            plan.informe.sin_mapear.push(SinMapear {
                origen: linea.origen.clone(),
                motivo: "firma sin sha válido".to_string(),
            });
            continue;
        };
        // A signature file row always names its signer role (`por`).
        let evento = Evento::Approved {
            pedido: pedido_de(recibo, &linea.origen)?,
            head: sha,
            source: ApprovalSource::Supervisor,
            actor: actor_de(&linea.fila)?,
            en: instante_de(&linea.fila)?,
            harness: texto_opt(&linea.fila, "harness").map(str::to_string),
            sesion: texto_opt(&linea.fila, "sesion").map(str::to_string),
            nota: texto_opt(&linea.fila, "nota").map(str::to_string),
            sin_revisores: None,
        };
        plan.lineas.push(Importada {
            origen: linea.origen.clone(),
            pedido: id.clone(),
            evento,
        });
        plan.informe.lineas += 1;
    }
    Ok(())
}

/// Mismo árbol de decisión que `state_store.estado` sobre las fuentes dadas.
fn estado_legacy<'a>(datos: &'a Value, firmas: &[Linea], en_log: bool, sufijo: &str) -> &'a str {
    if sufijo != ".delivery" {
        return if sufijo.ends_with(".discarded") {
            "descartado"
        } else if sufijo.ends_with(".blocked") {
            "bloqueado"
        } else if en_log {
            "lanzado"
        } else {
            "encolado"
        };
    }
    let sit = texto_opt(datos, "status").unwrap_or("");
    match sit {
        "encolado" | "bloqueado" | "lanzado" | "en_gate" | "sin_entrega" => sit,
        "closed" => "cerrado",
        "descartado" | "superseded" | "dropped" => sit,
        _ if datos.get("excepcion").is_some() => "excepcion",
        _ if datos.get("merged_at").is_some() => "mergeado",
        _ => {
            let pr = pr_de(datos);
            let firmado = pr.is_some_and(|pr| {
                firmas.iter().any(|linea| {
                    pr_numero(&linea.fila) == Some(pr.get()) && firma_valida(&linea.fila)
                })
            });
            if firmado {
                "firmado"
            } else if datos.get("linea_integrada").is_some() {
                "integrado"
            } else if pr.is_some() {
                "registrado"
            } else {
                "entregado"
            }
        }
    }
}

/// Usa el traductor común y enriquece lo que solo el recibo sabe.
fn destino(estado_py: &str, sufijo: &str, datos: &Value, origen: &str) -> Result<Estado, Error> {
    let estado_legacy_py = if estado_py == "cerrado" {
        "closed"
    } else {
        estado_py
    };
    let base = if estado_py == "integrado" {
        Estado::Mergeado
    } else {
        Estado::desde_legacy(estado_legacy_py, sufijo).map_err(|e| fallo(origen, e))?
    };
    Ok(match base {
        Estado::PrAbierta { .. } => Estado::PrAbierta {
            pr: pr_de(datos),
            head: sha_de(datos, &["pr_head", "commit"]),
        },
        Estado::Approved { .. } => Estado::Approved {
            head: sha_de(datos, &["pr_head", "commit", "base"]),
        },
        otro => otro,
    })
}

/// Cadena que lleva del génesis al destino; la tabla pura la valida.
pub(crate) fn pedido_de(datos: &Value, nombre: &str) -> Result<PedidoId, Error> {
    let crudo = texto_opt(datos, "id").ok_or_else(|| fallo(nombre, "sin id"))?;
    nuevo(nombre, crudo, PedidoId::nuevo)
}

fn ids_en_log(ruta: &Path) -> BTreeSet<String> {
    let Ok(contenido) = fs::read_to_string(ruta) else {
        return BTreeSet::new();
    };
    contenido
        .lines()
        .filter_map(|linea| serde_json::from_str::<Value>(linea).ok())
        .filter_map(|fila| texto_opt(&fila, "id").map(str::to_string))
        .collect()
}

fn sufijo_de(nombre: &str) -> Option<&'static str> {
    SUFIJOS.iter().find(|s| nombre.ends_with(**s)).copied()
}

/// Lee todo y produce el plan, sin tocar la base ni las fuentes.
fn planificar(raiz_inbox: &Path) -> Result<Plan, Error> {
    let lanzar = raiz_inbox.join(".lanzar");
    let gestion = raiz_inbox.parent().unwrap_or(raiz_inbox);
    let sesiones = gestion.join(".sesiones");
    let firmas = lineas(
        &sesiones.join("aprobaciones.jsonl"),
        ".sesiones/aprobaciones.jsonl",
    )?;
    let registro = lineas(&sesiones.join("registro.jsonl"), ".sesiones/registro.jsonl")?;
    let en_log = ids_en_log(&lanzar.join("log"));
    let mut plan = Plan::default();
    let mut recibos: BTreeMap<String, (Value, String)> = BTreeMap::new();
    let mut por_pr: BTreeMap<u64, (String, Value)> = BTreeMap::new();

    let mut rutas: Vec<PathBuf> = match fs::read_dir(&lanzar) {
        Ok(entradas) => entradas.filter_map(Result::ok).map(|e| e.path()).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(fallo(&lanzar.display().to_string(), e)),
    };
    rutas.sort();

    for ruta in rutas {
        let Some(nombre) = ruta.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        let Some(sufijo) = sufijo_de(&nombre) else {
            continue;
        };
        let origen = format!(".lanzar/{nombre}#1");
        let contenido = match fs::read_to_string(&ruta) {
            Ok(texto) => texto,
            Err(e) => {
                plan.informe.sin_mapear.push(SinMapear {
                    origen,
                    motivo: e.to_string(),
                });
                continue;
            }
        };
        let Ok(datos) = serde_json::from_str::<Value>(&contenido) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen,
                motivo: "JSON ilegible".to_string(),
            });
            continue;
        };
        if !datos.is_object() {
            continue;
        }
        let id = match pedido_de(&datos, &origen) {
            Ok(id) => id,
            Err(Error::Importacion { motivo, .. }) => {
                plan.informe.sin_mapear.push(SinMapear { origen, motivo });
                continue;
            }
            Err(e) => return Err(e),
        };
        if sufijo == ".delivery" {
            recibos.insert(id.as_str().to_string(), (datos.clone(), origen.clone()));
            if let Some(pr) = pr_de(&datos) {
                por_pr.insert(pr.get(), (id.as_str().to_string(), datos.clone()));
            }
            plan.recibos_docs.push(ReciboDoc {
                id: id.as_str().to_string(),
                texto: contenido.clone(),
                sufijo: ".delivery",
                ts: mtime_de(&ruta),
            });
        }
        let estado_py = estado_legacy(&datos, &firmas, en_log.contains(id.as_str()), sufijo);
        let destino_estado = match destino(estado_py, sufijo, &datos, &origen) {
            Ok(estado) => estado,
            Err(Error::Importacion { motivo, .. }) => {
                plan.informe.sin_mapear.push(SinMapear { origen, motivo });
                continue;
            }
            Err(e) => return Err(e),
        };
        match proyectar(&id, &datos, &destino_estado, &origen) {
            Ok((pedido, ts)) => {
                let mut eventos = cadena(&id, &datos, &destino_estado, &origen)?;
                let evento = eventos
                    .pop()
                    .ok_or_else(|| fallo(&origen, "cadena vacía"))?;
                plan.lineas.push(Importada {
                    origen,
                    pedido: id.as_str().to_string(),
                    evento,
                });
                plan.proyecciones.push((pedido, ts));
                plan.informe.lineas += 1;
            }
            Err(Error::Importacion { motivo, .. }) => {
                plan.informe.sin_mapear.push(SinMapear { origen, motivo });
            }
            Err(e) => return Err(e),
        }
    }

    add_firmas(&mut plan, &firmas, &por_pr)?;
    add_sesiones(&mut plan, &registro)?;

    // Archived receipts: documents only, never events (FUENTE-UNICA-R1).
    // The walk is recursive; the origin names the archive path so reruns
    // stay idempotent.
    let mut pila = vec![lanzar.join("archivo")];
    let mut archivados: Vec<PathBuf> = Vec::new();
    while let Some(dir) = pila.pop() {
        let Ok(entradas) = fs::read_dir(&dir) else {
            continue;
        };
        for entrada in entradas.flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                pila.push(ruta);
            } else if ruta.extension().is_some_and(|x| x == "delivery") {
                archivados.push(ruta);
            }
        }
    }
    archivados.sort();
    for ruta in archivados {
        let rel = ruta
            .strip_prefix(&lanzar)
            .map(|r| r.display().to_string())
            .unwrap_or_else(|_| ruta.display().to_string());
        let origen = format!(".lanzar/{rel}#1");
        let contenido = match fs::read_to_string(&ruta) {
            Ok(texto) => texto,
            Err(e) => {
                plan.informe.sin_mapear.push(SinMapear {
                    origen,
                    motivo: e.to_string(),
                });
                continue;
            }
        };
        let Ok(datos) = serde_json::from_str::<Value>(&contenido) else {
            plan.informe.sin_mapear.push(SinMapear {
                origen,
                motivo: "JSON ilegible".to_string(),
            });
            continue;
        };
        if !datos.is_object() {
            continue;
        }
        let id = match pedido_de(&datos, &origen) {
            Ok(id) => id,
            Err(Error::Importacion { motivo, .. }) => {
                plan.informe.sin_mapear.push(SinMapear { origen, motivo });
                continue;
            }
            Err(e) => return Err(e),
        };
        plan.recibos_docs.push(ReciboDoc {
            id: id.as_str().to_string(),
            texto: contenido,
            sufijo: ".delivery",
            ts: mtime_de(&ruta),
        });
    }

    plan.informe.pedidos = plan
        .proyecciones
        .iter()
        .map(|(pedido, _)| pedido.id().as_str())
        .collect::<BTreeSet<_>>()
        .len();
    Ok(plan)
}

/// `--seco`: lee, mapea e informa sin escribir nada.
pub fn importar_seco(raiz_inbox: &Path) -> Result<Informe, Error> {
    let mut informe = planificar(raiz_inbox)?.informe;
    informe.eventos = informe.lineas;
    Ok(informe)
}

/// History-only single-receipt import (CONS-MAQUINA R2): seeds one legacy
/// order from its receipt document through the shortest-path derivation in
/// `importar_derivar` (the importer's fill-in values live there). The live
/// write path is `registrar_recibo` (exactly one transition); this entry
/// point exists for history reconstruction — a legacy order with a receipt
/// but no stored projection — and must never serve a live command.
pub fn importar_recibo(
    base: &mut Connection,
    raiz: &Path,
    id: &PedidoId,
    datos: &Value,
    ts: &str,
    actor: &str,
    origen: impl Into<Origen>,
) -> Result<Value, Error> {
    crate::registrar::registrar_recibo_historial(base, raiz, id, datos, ts, actor, origen)
}

/// Importa de forma idempotente. `origen` es UNIQUE: repetir no duplica.
pub fn importar(base: &mut Connection, raiz_inbox: &Path) -> Result<Informe, Error> {
    let plan = planificar(raiz_inbox)?;
    let tx = base.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut nuevos = BTreeSet::new();
    let mut eventos = 0usize;
    for linea in &plan.lineas {
        let (intento, datos, actor, ts) = campos(&linea.evento, &linea.origen)?;
        let antes = tx.total_changes();
        tx.execute(
            "INSERT OR IGNORE INTO eventos(pedido, intento, tipo, datos, actor, ts, origen)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                linea.pedido,
                intento,
                linea.evento.nombre(),
                datos,
                actor,
                ts,
                linea.origen,
            ],
        )?;
        if tx.total_changes() > antes {
            eventos += 1;
            nuevos.insert(linea.pedido.as_str());
        }
    }
    for (pedido, ts) in &plan.proyecciones {
        if nuevos.contains(pedido.id().as_str()) {
            proyeccion::guardar(&tx, pedido, ts)?;
        }
    }
    // Mirror every receipt document into the table (FUENTE-UNICA-R1):
    // `INSERT OR IGNORE` keeps native projections (and earlier imports)
    // untouched, so reruns add nothing.
    for doc in &plan.recibos_docs {
        let huella = crate::proyectar_recibo::huella(doc.texto.as_bytes());
        tx.execute(
            "INSERT OR IGNORE INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![doc.id, doc.texto, huella, doc.sufijo, doc.ts],
        )?;
    }
    // Backfill the session registry (FUENTE-UNICA-S6): the legacy file
    // carries no timestamp, so the import owns `ts`; the writer upserts by
    // (`sesion`, `rol`), so reruns converge.
    let ahora = Sistema.ahora().as_str().to_string();
    for sesion in &plan.sesiones {
        crate::sesiones::registrar(
            &tx,
            &sesion.rol,
            sesion.hash.as_deref().unwrap_or(""),
            sesion.buzon.as_deref(),
            sesion.harness.as_deref().unwrap_or(""),
            &sesion.sesion,
            &ahora,
        )?;
    }
    tx.commit()?;
    let mut informe = plan.informe;
    informe.eventos = eventos;
    Ok(informe)
}
