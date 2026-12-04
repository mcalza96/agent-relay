//! `relay notice --payload-json` (RUST-31): bridge mode.
//!
//! Receives the Python bridge payload and returns the resulting dict on
//! stdout. Pure decisions only (routing table, authorization, identity,
//! owner predicates, resolved references); mailbox, receipt and network
//! reads stay in the Python bridges.

use relay_avisos::{autorizacion, dueno, identidad, resuelto, ruteo};
use serde_json::{json, Value};

fn usage() -> i32 {
    eprintln!(
        "usage: relay notice --payload-json \
         {{\"op\":OP, ...}}"
    );
    2
}

fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_string)
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn answer(output: Value) -> i32 {
    println!(
        "{}",
        serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
    );
    0
}

fn fail(reason: String) -> i32 {
    eprintln!("relay notice: {reason}");
    1
}

/// Serves one bridge operation; the resulting JSON goes to stdout.
pub fn run(args: &[String]) -> i32 {
    let Some(index) = args.iter().position(|a| a == "--payload-json") else {
        return usage();
    };
    let Some(raw) = args.get(index + 1) else {
        return usage();
    };
    let payload: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(e) => {
            eprintln!("relay notice: --payload-json is not JSON ({e})");
            return 1;
        }
    };
    let op = payload.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "ruteo.tabla" => {
            let rows: Vec<Value> = ruteo::Clase::todas()
                .iter()
                .map(|c| json!({"clase": c.nombre(), "rol": c.rol(), "modo": c.modo().nombre()}))
                .collect();
            answer(json!({"filas": rows}))
        }
        "ruteo.validar" => {
            let clase = text(payload.get("clase")).unwrap_or_default();
            match ruteo::validar_clase(&clase) {
                Ok(c) => {
                    answer(json!({"clase": c.nombre(), "rol": c.rol(), "modo": c.modo().nombre()}))
                }
                Err(e) => answer(json!({"error": e.to_string()})),
            }
        }
        "ruteo.modo" => match ruteo::modo_de(&text(payload.get("clase")).unwrap_or_default()) {
            Ok(m) => answer(json!({"modo": m.nombre()})),
            Err(e) => answer(json!({"error": e.to_string()})),
        },
        "ruteo.despierta" => {
            let clase = text(payload.get("clase"));
            answer(json!({"despierta": ruteo::despierta_por_modo(clase.as_deref())}))
        }
        "ruteo.clase_de" => {
            let texto = text(payload.get("texto")).unwrap_or_default();
            answer(json!({"clase": ruteo::clase_de(&texto)}))
        }
        "autorizacion.tipos" => {
            let tipos: Vec<&str> = autorizacion::Tipo::todos()
                .iter()
                .map(autorizacion::Tipo::nombre)
                .collect();
            answer(json!({"tipos": tipos}))
        }
        "autorizacion.validar" => {
            let tipo = text(payload.get("tipo")).unwrap_or_default();
            let ticket = text(payload.get("ticket"));
            let motivo = text(payload.get("motivo"));
            match autorizacion::validar(&tipo, ticket.as_deref(), motivo.as_deref()) {
                Ok((tipo, ticket, motivo)) => {
                    answer(json!({"tipo": tipo.nombre(), "ticket": ticket, "motivo": motivo}))
                }
                Err(denegado) => answer(json!({"denegado": denegado.receta()})),
            }
        }
        "autorizacion.destino" => {
            let tipo = text(payload.get("tipo")).unwrap_or_default();
            let Ok(tipo) = tipo.parse::<autorizacion::Tipo>() else {
                return fail(format!("unknown authorization type: {tipo}"));
            };
            let reemplazos = strings(payload.get("reemplazos"));
            let buzones = strings(payload.get("buzones"));
            let refs: Vec<&str> = reemplazos.iter().map(String::as_str).collect();
            answer(json!({"destino": autorizacion::destino(tipo, &refs, &buzones)}))
        }
        "autorizacion.parse" => {
            let texto = text(payload.get("texto")).unwrap_or_default();
            match autorizacion::parse_marca(&texto) {
                Some(marca) => answer(json!({"marca": {
                    "tipo": marca.tipo.nombre(),
                    "ticket": marca.ticket,
                    "head": marca.head,
                    "pm": marca.pm,
                    "motivo": marca.motivo,
                }})),
                None => answer(json!({"marca": Value::Null})),
            }
        }
        "autorizacion.cita" => {
            let filas: Vec<(String, String, String, String)> = match serde_json::from_value(
                payload.get("filas").cloned().unwrap_or(Value::Null),
            ) {
                Ok(filas) => filas,
                Err(e) => return fail(format!("filas: {e}")),
            };
            let tipo = text(payload.get("tipo")).unwrap_or_default();
            let Ok(tipo) = tipo.parse::<autorizacion::Tipo>() else {
                return fail(format!("unknown authorization type: {tipo}"));
            };
            let ticket = text(payload.get("ticket"));
            let motivo = text(payload.get("motivo")).unwrap_or_default();
            let autorizados = strings(payload.get("autorizados"));
            let (estado, mid) =
                autorizacion::cita(&filas, tipo, ticket.as_deref(), &motivo, &autorizados);
            answer(json!({"estado": estado, "mid": mid}))
        }
        "autorizacion.rutas" => {
            let motivo = text(payload.get("motivo")).unwrap_or_default();
            answer(json!({"rutas": autorizacion::rutas(&motivo)}))
        }
        "identidad.desde_sesion" => {
            let sesion = text(payload.get("sesion")).unwrap_or_default();
            let reclamos = strings(payload.get("reclamos"));
            let mapa: std::collections::HashMap<String, Value> = match serde_json::from_value(
                payload.get("registro").cloned().unwrap_or(Value::Null),
            ) {
                Ok(mapa) => mapa,
                Err(e) => return fail(format!("registro: {e}")),
            };
            let mut entradas = std::collections::HashMap::new();
            for (buzon, entrada) in mapa {
                entradas.insert(
                    buzon,
                    identidad::Entrada {
                        id: entrada
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        creando: entrada
                            .get("creating")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    },
                );
            }
            let registro = identidad::Registro::desde_mapa(entradas);
            match identidad::desde_sesion(&sesion, &reclamos, &registro) {
                identidad::Resolucion::Vigente { buzon, sesion } => {
                    answer(json!({"estado": "vigente", "buzon": buzon, "sesion": sesion}))
                }
                identidad::Resolucion::Relevada { buzon, vigente } => {
                    answer(json!({"estado": "relevada", "buzon": buzon, "vigente": vigente}))
                }
                identidad::Resolucion::Ajena => answer(json!({"estado": "ajena"})),
            }
        }
        "identidad.plain" => {
            let nombre = text(payload.get("nombre")).unwrap_or_default();
            answer(json!({"plano": identidad::plain(&nombre)}))
        }
        "identidad.destinatario" => {
            let prompt = text(payload.get("prompt")).unwrap_or_default();
            answer(json!({"buzon": identidad::destinatario_de(&prompt)}))
        }
        "dueno.etiqueta" => {
            let texto = text(payload.get("texto")).unwrap_or_default();
            answer(json!({"etiqueta": dueno::etiqueta_dueno(&texto).map(|e| e.clase())}))
        }
        "dueno.clase" => {
            let etiqueta = match text(payload.get("etiqueta"))
                .map(|e| e.to_lowercase())
                .as_deref()
            {
                Some("decisión") | Some("decision") => Some(dueno::EtiquetaDueno::Decision),
                Some("bloqueo") => Some(dueno::EtiquetaDueno::Bloqueo),
                _ => None,
            };
            answer(json!({"clase": dueno::clase_dueno(etiqueta)}))
        }
        "dueno.es_pregunta" => {
            let texto = text(payload.get("texto"));
            answer(json!({"pregunta": dueno::es_pregunta(texto.as_deref())}))
        }
        "dueno.exige" => {
            let etiqueta = match text(payload.get("etiqueta"))
                .map(|e| e.to_lowercase())
                .as_deref()
            {
                Some("decisión") | Some("decision") => Some(dueno::EtiquetaDueno::Decision),
                Some("bloqueo") => Some(dueno::EtiquetaDueno::Bloqueo),
                _ => None,
            };
            let escribe = payload
                .get("escribe_asistente")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            answer(json!({"etiqueta": dueno::exige(etiqueta, escribe).map(|e| e.clase())}))
        }
        "dueno.exigente" => {
            let etiqueta = match text(payload.get("etiqueta"))
                .map(|e| e.to_lowercase())
                .as_deref()
            {
                Some("decisión") | Some("decision") => Some(dueno::EtiquetaDueno::Decision),
                Some("bloqueo") => Some(dueno::EtiquetaDueno::Bloqueo),
                _ => None,
            };
            let remitente = text(payload.get("remitente")).unwrap_or_default();
            let texto = text(payload.get("texto")).unwrap_or_default();
            let ctx = payload.get("ctx").cloned().unwrap_or(Value::Null);
            let buzon_po = text(ctx.get("buzon_po")).unwrap_or_else(|| "PO".to_string());
            let asistente = ctx
                .get("asistente")
                .and_then(Value::as_str)
                .map(str::to_string);
            let flag = |clave: &str| ctx.get(clave).and_then(Value::as_bool).unwrap_or(false);
            let ctx = dueno::ContextoExigencia {
                asistente: asistente.as_deref(),
                buzon_po: &buzon_po,
                es_sistema: flag("es_sistema"),
                responde: flag("responde"),
                remitente_es_pm: flag("remitente_es_pm"),
                buzon_es_pm: flag("buzon_es_pm"),
                cita_mergeada: flag("cita_mergeada"),
                cerrados_mencionados: flag("cerrados_mencionados"),
            };
            answer(json!({"exigente": dueno::exigente(etiqueta, &remitente, &texto, &ctx)}))
        }
        "dueno.instruccion" => {
            let asistente = text(payload.get("asistente")).unwrap_or_default();
            let pm = text(payload.get("pm")).unwrap_or_default();
            let noleidos: Vec<(String, String)> = match serde_json::from_value(
                payload.get("noleidos").cloned().unwrap_or(Value::Null),
            ) {
                Ok(noleidos) => noleidos,
                Err(e) => return fail(format!("noleidos: {e}")),
            };
            answer(json!({"texto": dueno::instruccion(&asistente, &pm, &noleidos)}))
        }
        "dueno.es_al_dueno" => {
            let texto = text(payload.get("texto")).unwrap_or_default();
            answer(json!({"al_dueno": dueno::es_al_dueno(&texto)}))
        }
        "resuelto.referencia" => {
            let texto = text(payload.get("texto"));
            match resuelto::referencia_de(texto.as_deref()) {
                Some(resuelto::Referencia::Pr { repo, num, sha }) => {
                    answer(json!({"referencia": {"pr": {"repo": repo, "num": num, "sha": sha}}}))
                }
                Some(resuelto::Referencia::Sha { sha }) => {
                    answer(json!({"referencia": {"sha": sha}}))
                }
                Some(resuelto::Referencia::Ticket { ticket }) => {
                    answer(json!({"referencia": {"ticket": ticket}}))
                }
                None => answer(json!({"referencia": Value::Null})),
            }
        }
        "resuelto.evidencia_pr" => {
            let repo = text(payload.get("repo")).unwrap_or_default();
            let num = payload.get("num").and_then(Value::as_u64).unwrap_or(0);
            let sha = text(payload.get("sha"));
            let estado = text(payload.get("estado")).unwrap_or_default();
            answer(
                json!({"evidencia": resuelto::evidencia_pr(&repo, num, sha.as_deref(), &estado)
                .map(|e| e.0)}),
            )
        }
        "resuelto.evidencia_ticket" => {
            let ticket = text(payload.get("ticket")).unwrap_or_default();
            let estado = text(payload.get("estado")).unwrap_or_default();
            answer(json!({"evidencia": resuelto::evidencia_ticket(&ticket, &estado).map(|e| e.0)}))
        }
        "resuelto.clave_curso" => {
            let referencia = referencia_de(&payload);
            match resuelto::clave_en_curso(referencia.as_ref()) {
                Some(clave) => answer(json!({"clave": {"repo": clave.repo, "num": clave.num,
                    "sha": clave.sha}})),
                None => answer(json!({"clave": Value::Null})),
            }
        }
        "resuelto.hecho_curso" => {
            let referencia = referencia_de(&payload);
            let posteriores: Vec<(String, String, String)> = match serde_json::from_value(
                payload.get("posteriores").cloned().unwrap_or(Value::Null),
            ) {
                Ok(posteriores) => posteriores,
                Err(e) => return fail(format!("posteriores: {e}")),
            };
            let mids: Vec<(String, String)> =
                match serde_json::from_value(payload.get("mids").cloned().unwrap_or(Value::Null)) {
                    Ok(mids) => mids,
                    Err(e) => return fail(format!("mids: {e}")),
                };
            let devoluciones: Vec<(String, String, bool)> = match serde_json::from_value(
                payload.get("devoluciones").cloned().unwrap_or(Value::Null),
            ) {
                Ok(devoluciones) => devoluciones,
                Err(e) => return fail(format!("devoluciones: {e}")),
            };
            answer(json!({"evidencia": resuelto::hecho_en_curso(
                    referencia.as_ref(), &posteriores, &mids, &devoluciones,
                ).map(|e| e.0)}))
        }
        "resuelto.revisar" => {
            let pares: Vec<resuelto::Par> = match serde_json::from_value(
                payload.get("pares").cloned().unwrap_or(Value::Null),
            ) {
                Ok(pares) => pares,
                Err(e) => return fail(format!("pares: {e}")),
            };
            let consultas: std::collections::HashMap<String, Option<String>> =
                match serde_json::from_value(
                    payload.get("consultas").cloned().unwrap_or(Value::Null),
                ) {
                    Ok(consultas) => consultas,
                    Err(e) => return fail(format!("consultas: {e}")),
                };
            let cursos: std::collections::HashMap<String, Option<String>> =
                match serde_json::from_value(payload.get("cursos").cloned().unwrap_or(Value::Null))
                {
                    Ok(cursos) => cursos,
                    Err(e) => return fail(format!("cursos: {e}")),
                };
            let (vigentes, resueltos) = resuelto::revisar(
                &pares,
                |referencia| {
                    let clave = clave_json(referencia);
                    consultas
                        .get(&clave)
                        .cloned()
                        .flatten()
                        .map(resuelto::Evidencia)
                },
                |referencia| {
                    let clave = clave_json(referencia);
                    cursos
                        .get(&clave)
                        .cloned()
                        .flatten()
                        .map(resuelto::Evidencia)
                },
            );
            let vigentes: Vec<String> = vigentes.iter().map(|p| p.id.clone()).collect();
            let resueltos: std::collections::HashMap<String, String> =
                resueltos.into_iter().map(|(p, e)| (p.id, e.0)).collect();
            answer(json!({"vigentes": vigentes, "resueltos": resueltos}))
        }
        _ => fail(format!("unknown op: {op}")),
    }
}

fn referencia_de(payload: &Value) -> Option<resuelto::Referencia> {
    let referencia = payload.get("referencia")?;
    if let Some(pr) = referencia.get("pr") {
        return Some(resuelto::Referencia::Pr {
            repo: pr
                .get("repo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            num: pr.get("num").and_then(Value::as_u64).unwrap_or(0),
            sha: pr.get("sha").and_then(Value::as_str).map(str::to_string),
        });
    }
    if let Some(sha) = referencia.get("sha").and_then(Value::as_str) {
        return Some(resuelto::Referencia::Sha {
            sha: sha.to_string(),
        });
    }
    if let Some(ticket) = referencia.get("ticket").and_then(Value::as_str) {
        return Some(resuelto::Referencia::Ticket {
            ticket: ticket.to_string(),
        });
    }
    None
}

fn clave_json(referencia: Option<&resuelto::Referencia>) -> String {
    match referencia {
        Some(resuelto::Referencia::Pr { repo, num, sha }) => {
            format!("pr:{repo}#{num}@{}", sha.clone().unwrap_or_default())
        }
        Some(resuelto::Referencia::Sha { sha }) => format!("sha:{sha}"),
        Some(resuelto::Referencia::Ticket { ticket }) => format!("ticket:{ticket}"),
        None => "nula".to_string(),
    }
}
