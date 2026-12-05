//! Bridge ops (RUST-50): the JSON surface the Python bridges call.
//!
//! One entry point, [`atender`], mapping `{"op": …}` payloads to JSON
//! answers. Every op is pure over the payload except `json.cola` (which
//! receives file text) and `aviso.linea` (which receives the gate rows):
//! effects stay in the Python caller, decisions live here.

use serde_json::{json, Value};
use std::path::Path;

use relay_core::reloj as reloj_nucleo;

use crate::plazos::{adquirir, decidir, renovar, Arriendo, Causa, Decision};
use crate::pr_vigia;
use crate::reposo_macos;

/// Reads an optional lease from the payload.
fn arriendo_de(payload: &Value) -> Option<Arriendo> {
    let mapa = payload.get("arriendo")?.as_object()?;
    Some(Arriendo {
        pid: mapa.get("pid")?.as_i64()? as i32,
        fin: mapa.get("fin")?.as_f64()?,
    })
}

/// Reads `[[start, end], …]` pairs from the payload.
fn pares_de(valor: Option<&Value>) -> Vec<(f64, f64)> {
    valor
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|par| {
                    let b = par.as_array()?;
                    Some((b.first()?.as_f64()?, b.get(1)?.as_f64()?))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Serves one bridge call; `Err` is a usage error for the caller log.
pub fn atender(payload: &Value) -> Result<Value, String> {
    let op = payload
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "motor: la carga trae {\"op\": …}".to_string())?;
    match op {
        "reloj.minutos" => {
            let desde = payload.get("desde").and_then(Value::as_f64).unwrap_or(0.0);
            let hasta = payload.get("hasta").and_then(Value::as_f64).unwrap_or(0.0);
            let pares = pares_de(payload.get("pares"));
            let minutos = reloj_nucleo::minutos_despiertos(desde, hasta, &pares);
            Ok(json!({"minutos": minutos}))
        }
        "reloj.intervalos" => {
            let desde = payload.get("desde").and_then(Value::as_f64).unwrap_or(0.0);
            let hasta = payload.get("hasta").and_then(Value::as_f64).unwrap_or(0.0);
            let pares = reloj_nucleo::recortar(&pares_de(payload.get("pares")), desde, hasta);
            Ok(json!({"pares": pares}))
        }
        "reloj.despertar" => {
            let desde = payload.get("desde").and_then(Value::as_f64).unwrap_or(0.0);
            let hasta = payload.get("hasta").and_then(Value::as_f64).unwrap_or(0.0);
            let pares = pares_de(payload.get("pares"));
            let fin = reloj_nucleo::despertar_entre(desde, hasta, &pares);
            Ok(json!({"despertar": fin}))
        }
        "plazo.decidir" => {
            let arriendo = arriendo_de(payload);
            let ahora = payload.get("ahora").and_then(Value::as_f64).unwrap_or(0.0);
            let vivo = payload
                .get("vivo")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (decision, causa) = match decidir(arriendo.as_ref(), ahora, vivo) {
                Decision::SinArriendo => ("sin", None),
                Decision::Vigente => ("vigente", None),
                Decision::Relevo(Causa::Vencido) => ("relevo", Some("plazo vencido")),
                Decision::Relevo(Causa::DuenoMuerto) => ("relevo", Some("dueño muerto")),
            };
            Ok(json!({"decision": decision, "causa": causa}))
        }
        "plazo.adquirir" => {
            let arriendo = arriendo_de(payload);
            let ahora = payload.get("ahora").and_then(Value::as_f64).unwrap_or(0.0);
            let vivo = payload
                .get("vivo")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let plazo_s = payload
                .get("plazo_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            Ok(json!({"fin": adquirir(arriendo.as_ref(), ahora, vivo, plazo_s)}))
        }
        "plazo.renovar" => {
            let arriendo = arriendo_de(payload);
            let yo = payload.get("yo").and_then(Value::as_i64).unwrap_or(0) as i32;
            let fin = payload.get("fin").and_then(Value::as_f64).unwrap_or(0.0);
            let ahora = payload.get("ahora").and_then(Value::as_f64).unwrap_or(0.0);
            let plazo_s = payload
                .get("plazo_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            Ok(json!({"nuevo": renovar(arriendo.as_ref(), yo, fin, ahora, plazo_s)}))
        }
        "reposo.parse" => {
            let texto = payload.get("texto").and_then(Value::as_str).unwrap_or("");
            Ok(json!({"pares": reposo_macos::parse_log(texto)}))
        }
        "reposo.seleccionar" => {
            let ahora = payload.get("ahora").and_then(Value::as_f64).unwrap_or(0.0);
            let pares = pares_de(payload.get("pares"));
            let guardado = payload.get("guardado").and_then(|g| {
                let m = g.as_object()?;
                Some((
                    m.get("waketime")?.as_str()?.to_string(),
                    pares_de(Some(m.get("intervalos")?)),
                ))
            });
            let actual = payload.get("waketime").and_then(Value::as_str);
            let (salida, refrescar) = reposo_macos::seleccionar(actual, guardado, pares, ahora);
            Ok(json!({"pares": salida, "refrescar": refrescar}))
        }
        "json.acotado" => {
            let texto = payload.get("texto").and_then(Value::as_str).unwrap_or("");
            let tope = payload.get("tope").and_then(Value::as_u64).unwrap_or(0) as usize;
            Ok(json!({"valor": acotado(texto, tope)}))
        }
        "json.cola" => {
            let texto = payload.get("texto").and_then(Value::as_str).unwrap_or("");
            let tope = payload.get("tope").and_then(Value::as_u64).unwrap_or(0) as usize;
            Ok(json!({"filas": cola(texto, tope)}))
        }
        "aviso.linea" => Ok(json!({"texto": linea_aviso(payload)})),
        "pr.mergeada" => Ok(op_mergeada(payload)),
        "pr.lista_mergeadas" => op_lista_mergeadas(payload),
        "pr.identidad" => crate::pr_sondeo::op_identidad(payload),
        "pr.abiertas" => crate::pr_sondeo::op_abiertas(payload),
        "pr.cierres" => crate::pr_sondeo::op_cierres(payload),
        "pr.vigilar" => crate::pr_sondeo::op_vigilar(payload),
        "argv.relay" => Ok(json!({"argv": argv_relay(payload)})),
        op if op.starts_with("plan.") || op.starts_with("cola.") => {
            crate::puente_plan::atender_plan(op, payload)
        }
        _ => crate::supervisor::ops(op, payload),
    }
}

/// Veredicto de PR mergeada para los puentes Python (`merged_pr.ya_mergeada`).
///
/// La vista llega tal como la trae `gh pr view` (`state`, `headRefOid`,
/// `mergeCommit.oid`) y las cabezas como lista de shas; la decisión es la
/// misma que la del vigía ([`pr_vigia::veredicto`]), fail-closed. El `fetch`
/// y el ancestro siguen en el llamador Python, como la sonda en `origin.py`.
fn op_mergeada(payload: &Value) -> Value {
    let vista = payload.get("vista");
    let cabezas: Vec<relay_core::ids::Sha> = payload
        .get("cabezas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter_map(|s| relay_core::ids::Sha::nuevo(s.to_string()).ok())
                .collect()
        })
        .unwrap_or_default();
    let veredicto = vista
        .and_then(pr_vigia::VistaPr::de_json)
        .and_then(|v| pr_vigia::veredicto(&v, &cabezas));
    match veredicto {
        Some(sha) => json!({"mergeada": true, "oid": sha.as_str(), "motivo": ""}),
        None => json!({"mergeada": false, "oid": Value::Null, "motivo": motivo_no_mergeada(vista)}),
    }
}

/// Porqué no hay merge: la misma duda que ve el vigía, en palabras.
fn motivo_no_mergeada(vista: Option<&Value>) -> String {
    let Some(v) = vista.and_then(pr_vigia::VistaPr::de_json) else {
        return "vista ilegible".to_string();
    };
    if v.estado != pr_vigia::EstadoPr::Mergeada {
        return "no mergeada".to_string();
    }
    if relay_core::ids::Sha::nuevo(v.cabeza.clone()).is_err() {
        return "head ilegible".to_string();
    }
    match v
        .fusion
        .clone()
        .and_then(|f| relay_core::ids::Sha::nuevo(f).ok())
    {
        Some(_) => "head desconocido".to_string(),
        None => "sin oid de merge".to_string(),
    }
}

/// Validación de `gh pr list --state merged` para `pr_watch.merged_prs`.
///
/// La respuesta llega ya parseada; cada entrada debe ser un objeto (la misma
/// exigencia del Python de hoy). Devuelve la lista intacta: el cierre por
/// título (`board/pr_close.py`) lee `number`, `title` y `mergeCommit.oid`.
fn op_lista_mergeadas(payload: &Value) -> Result<Value, String> {
    let respuesta = payload
        .get("respuesta")
        .ok_or_else(|| "pr.lista_mergeadas: la carga trae {\"respuesta\": [...]}".to_string())?;
    let lista = respuesta
        .as_array()
        .ok_or_else(|| "pr.lista_mergeadas: respuesta no es lista".to_string())?;
    if lista.iter().any(|p| !p.is_object()) {
        return Err("pr.lista_mergeadas: entrada no es objeto".to_string());
    }
    Ok(json!({"prs": lista}))
}

/// Parses JSON only when it fits the cap; `None` without parsing.
fn acotado(texto: &str, tope: usize) -> Option<Value> {
    if texto.len() > tope {
        return None;
    }
    serde_json::from_str(texto).ok()
}

/// Last log entries, reading at most the tail of `tope` bytes.
///
/// Only recent sessions matter (the notice sentinel dedups by sid), so
/// cutting at the tail loses nothing operational and bounds the parse loop
/// that fed the incident. A split first line drops; an overlong line skips.
fn cola(texto: &str, tope: usize) -> Vec<Value> {
    let bytes = texto.as_bytes();
    let crudo: &[u8] = if bytes.len() > tope {
        let corte = bytes.len() - tope;
        let inicio = bytes[corte..]
            .iter()
            .position(|b| *b == b'\n')
            .map(|p| corte + p + 1)
            .unwrap_or(bytes.len());
        &bytes[inicio.min(bytes.len())..]
    } else {
        bytes
    };
    let texto = String::from_utf8_lossy(crudo);
    texto
        .split('\n')
        .filter_map(|linea| {
            let linea = linea.trim();
            if linea.is_empty() || linea.len() > tope {
                return None;
            }
            let valor: Value = serde_json::from_str(linea).ok()?;
            if valor.is_object() {
                Some(valor)
            } else {
                None
            }
        })
        .collect()
}

/// One-line notice body; the caller adds the `[encargo]` tag.
///
/// Same truncation ladder as Python, step by step: scope, report path,
/// decisions, head; with locks the summary and command survive whole.
fn linea_aviso(payload: &Value) -> String {
    const TOPE: usize = 300;
    let texto = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    let margen = payload.get("margen").and_then(Value::as_u64).unwrap_or(0) as usize;
    let tope = TOPE.saturating_sub(margen);
    let entry = payload.get("entrada").cloned().unwrap_or(Value::Null);
    let data = payload.get("datos").cloned().unwrap_or(Value::Null);
    let firmas: Vec<String> = payload
        .get("firmas")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let pr = data.get("pr").and_then(Value::as_u64).unwrap_or(0);
    let url = format!(
        "https://github.com/{}/pull/{pr}",
        texto(data.get("pr_repo"))
    );
    let head = texto(data.get("pr_head"));
    let head12 = head.get(..12).unwrap_or(&head).to_string();
    let head7 = head.get(..7).unwrap_or(&head).to_string();
    let ticket = texto(entry.get("ticket"));
    let id = texto(entry.get("id"));
    let base_ticket = if ticket.is_empty() {
        id.split("--").next().unwrap_or("").to_string()
    } else {
        ticket
    };
    let pm = texto(entry.get("pm"));
    let pm = if pm.is_empty() { "?".to_string() } else { pm };
    let mut partes = vec![
        format!("PR #{pr}"),
        head12.clone(),
        base_ticket,
        format!("PM {pm}"),
        resumen_gate(payload, &entry, &data),
        format!("firma {}", firmas.join("+")),
    ];
    let candados = texto(payload.get("candados"));
    if !candados.is_empty() {
        partes.push(candados.clone());
    }
    let alcance = texto(payload.get("alcance"));
    let reporte = texto(payload.get("reporte"));
    let reporte_corto = Path::new(&reporte)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(if reporte.is_empty() { "?" } else { &reporte })
        .to_string();
    let reporte_largo = if reporte.is_empty() {
        "?".to_string()
    } else {
        reporte.clone()
    };
    let mirar = texto(payload.get("mirar"));
    let decisiones = payload.get("decisiones").and_then(Value::as_str);
    let atrasada = payload.get("atrasada").and_then(Value::as_str);
    let token = texto(payload.get("token"));
    partes.push(alcance.clone());
    partes.push(format!("ver reporte {reporte_largo}"));
    partes.push(url.clone());
    if let Some(dec) = decisiones {
        partes.push(format!(
            "{}: {dec}",
            if mirar.is_empty() {
                "decisiones"
            } else {
                "Decisiones fuera del ticket"
            }
        ));
    }
    if let Some(atr) = atrasada {
        if !atr.is_empty() {
            partes.push(atr.to_string());
        }
    }
    if !mirar.is_empty() {
        partes.insert(0, "PR listo para revisión:".to_string());
        partes.push(format!("Qué mirar con sesión: {mirar}"));
        if !texto(payload.get("root")).is_empty() {
            partes.push(format!(
                "Preview: python3 {} preview {} --pr {pr}",
                texto(payload.get("barrido")),
                texto(payload.get("root")),
            ));
        }
        partes.push(token.clone());
        return partes.join(" ");
    }
    partes.push(token.clone());
    let mut cuerpo = partes.join(" ");
    if cuerpo.len() > tope {
        cuerpo = cuerpo.replacen(&format!(" {alcance}"), "", 1);
    }
    if cuerpo.len() > tope {
        cuerpo = cuerpo.replacen(&reporte_largo, &reporte_corto, 1);
    }
    if cuerpo.len() > tope {
        if let Some(dec) = decisiones {
            cuerpo = cuerpo.replacen(&format!(" decisiones: {dec}"), "", 1);
        }
    }
    if cuerpo.len() > tope {
        cuerpo = cuerpo.replacen(&head12, &head7, 1);
    }
    if cuerpo.len() > tope {
        if !candados.is_empty() {
            let mut cola_corta = format!("{candados} {url} {token}");
            if cola_corta.len() > tope {
                cola_corta = format!("{candados} {token}");
            }
            let cabecera = cuerpo
                .split_once(&format!(" {candados} "))
                .map(|(antes, _)| antes)
                .unwrap_or(&cuerpo);
            cuerpo = format!(
                "{} {cola_corta}",
                cabecera[..cabecera
                    .len()
                    .saturating_sub(cola_corta.len() + 1)
                    .min(cabecera.len())]
                    .trim_end()
            );
        } else {
            let cola_corta = format!("{url} {token}");
            cuerpo = format!(
                "{} {cola_corta}",
                cuerpo[..cuerpo
                    .len()
                    .saturating_sub(cola_corta.len() + 1)
                    .min(cuerpo.len())]
                    .trim_end()
            );
        }
    }
    cuerpo.get(..tope).unwrap_or(&cuerpo).to_string()
}

/// `gate <resultado> <corridos>/<fallidos>/<errores>` of the head row.
///
/// No readable row, `gate sin fila`: the notice never invents a result.
fn resumen_gate(payload: &Value, entry: &Value, data: &Value) -> String {
    let texto = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    let filas: Vec<&Value> = payload
        .get("filas")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let proyecto = texto(entry.get("project"));
    let nombre = proyecto.rsplit('/').next().unwrap_or(&proyecto);
    let pr = data.get("pr").and_then(Value::as_u64).unwrap_or(0);
    let head = texto(data.get("pr_head"));
    let fila = filas.iter().rev().find(|f| {
        f.get("proyecto").and_then(Value::as_str) == Some(nombre)
            && f.get("pr").and_then(Value::as_u64) == Some(pr)
            && f.get("sha")
                .and_then(Value::as_str)
                .or_else(|| f.get("head").and_then(Value::as_str))
                == Some(head.as_str())
            && f.get("junit")
                .or_else(|| f.get("tests"))
                .and_then(Value::as_object)
                .is_some()
    });
    let Some(fila) = fila else {
        return "gate sin fila".to_string();
    };
    let tests = fila
        .get("junit")
        .or_else(|| fila.get("tests"))
        .cloned()
        .unwrap_or(Value::Null);
    let num = |v: Option<&Value>| v.and_then(Value::as_u64).unwrap_or(0);
    format!(
        "gate {} {}/{}/{}",
        texto(fila.get("resultado")),
        num(tests.get("tests").or_else(|| tests.get("corridos"))),
        num(tests.get("fallidos")),
        num(tests.get("errores")),
    )
}

/// Canonical argv to invoke a submodule through this same relay.
///
/// The caller resolves liveness (dev worktree guards); here only the shape.
fn argv_relay(payload: &Value) -> Option<Vec<String>> {
    if payload
        .get("negado")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    let ruta = payload.get("ruta")?.as_str()?;
    let modulo = payload.get("modulo")?.as_str()?;
    let mut argv = vec!["python3".to_string(), ruta.to_string(), modulo.to_string()];
    if let Some(args) = payload.get("args").and_then(Value::as_array) {
        argv.extend(args.iter().filter_map(Value::as_str).map(str::to_string));
    }
    Some(argv)
}
