//! The «PR listo» notice of `registrar-pr` (RUST-66 B): ports
//! `register._avisar_pr_al_po`, `parte_candados`, `encargo_candados` and
//! `prefirma.aviso_sin_ui`. One `[encargo]` per signing mailbox, with the
//! presign mark; the PM gets one lock request per (PR, head). When a
//! current signature already covers the head, a one-line `[estado]`
//! replaces the signature encargo instead. Outside every protected
//! `[firma]` zone (no UI) no signature is required at all: the PO gets
//! an informative `[aviso]` instead of any `[encargo]`.

use crate::avisos_real::buzon_de_rol;
use crate::decisiones_entrega::{decisiones, ruta_reporte};
use crate::prefirma::{borrados_de_pr, globs_de};
use crate::prefirma_aplicar::{aplicar, marca, texto_con};
use relay_avisos::envio::{enviar, Entorno, Envio};
use relay_gate::candados::{resumen, Hallazgo};
use relay_git::arbol::Git;
use serde_json::Value;
use std::path::Path;

const ETIQUETA: &str = "[encargo] ";
const MARCA_CLASE: &str = " {clase:firma}";

fn campo<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The ready-made locks part of the signature notice.
pub fn parte_candados(pr: u64, head: &str, borrados: &[Hallazgo]) -> String {
    format!(
        "candados: {}; aprobar --pr {pr} --sha {head} --candados-ok \"<M-NNN>: <motivo>\"",
        resumen(borrados, 3)
    )
}

/// The PM's request to ask for the lock authorization before signing.
pub fn encargo_candados(entry: &Value, data: &Value, borrados: &[Hallazgo]) -> String {
    let ticket = Some(campo(entry, "ticket"))
        .filter(|t| !t.is_empty())
        .unwrap_or(campo(entry, "id"));
    let head = campo(data, "pr_head");
    let reemplazos: Vec<String> = borrados
        .iter()
        .map(|h| {
            format!(
                "--reemplazo {}::{}",
                h.ruta,
                h.linea.chars().take(60).collect::<String>()
            )
        })
        .collect();
    let comando = format!(
        "relay inbox send --pide candados-ok --ticket {ticket} --head {head} {} \"reemplazo declarado en el reporte de {ticket}\"",
        reemplazos.join(" ")
    );
    format!(
        "[encargo] PR #{} borra {}; antes de firmar pide la autorización con: {comando}",
        data.get("pr").and_then(Value::as_u64).unwrap_or(0),
        resumen(borrados, 3)
    )
}

/// Gate rows of the project's management (the recorded gate events).
fn filas_gates(project: &Path) -> Vec<Value> {
    relay_log::gate::rows_for(&relay_config::gestion_declarada(project))
}

fn alcance(root: &Path, entry: &Value) -> String {
    let linea = campo(entry, "linea");
    if !linea.is_empty() {
        let mut ids: Vec<String> = relay_log::receipts_with_path_at(root)
            .into_iter()
            .filter(|(_, _, d)| {
                campo(d, "linea") == linea
                    && !crate::avanzar::FINAL
                        .contains(&relay_log::consultas::normalizar(campo(d, "status")))
            })
            .map(|(_, _, d)| campo(&d, "id").to_string())
            .filter(|i| !i.is_empty())
            .collect();
        ids.sort();
        if !ids.is_empty() {
            return format!("(pedidos {})", ids.join(", "));
        }
    }
    format!("(pedido {},)", campo(entry, "id"))
}

/// The SHA of a current signature that already covers `head`, per
/// `juzgar` (exact row, or inherited via `misma_fusion`); an ancestor
/// SHA wins over an exact-head row. `None` when `juzgar` fails (still
/// missing a signature, a brake, ...) or when no used row carries a
/// SHA to name (no signature required): the encargo then goes out
/// exactly as before.
fn covering_signature_sha(
    root: &Path,
    gestion: &Path,
    project: &Path,
    pr: u64,
    head: &str,
    ui: bool,
    git: &dyn Git,
) -> Option<String> {
    let used = crate::firma_nativa::juzgar(&crate::firma_nativa::Juicio {
        project,
        root,
        gestion,
        pr,
        sha: head,
        ui: Some(ui),
        git,
    })
    .ok()?;
    let shas: Vec<&str> = used
        .iter()
        .filter_map(|u| {
            u.fila
                .get("sha")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .collect();
    shas.iter()
        .find(|s| **s != head)
        .or_else(|| shas.first())
        .map(|s| (*s).to_string())
}

/// Whether the `[estado]` line for (clase, objeto, head) already went out.
///
/// The consultable `estado` class keys its table by (clase, objeto, head),
/// so the mailbox token check in `avisar` cannot see it: this is the token
/// idempotence for it (FUENTE-UNICA-S7: no text scan of the retired file).
fn status_notice_sent(root: &Path, objeto: &str, head: &str) -> bool {
    relay_log::notice::state_notice_sent(root, "estado", objeto, head)
}

/// What `avisar` touched (the first mailbox row it wrote, if any).
pub struct Aviso<'a> {
    pub root: &'a Path,
    pub entry: &'a Value,
    pub data: &'a Value,
    pub git: &'a dyn Git,
    pub entorno: &'a dyn Entorno,
}

/// `_avisar_pr_al_po`: idempotent per `[pr:repo#N@head]` token; `None` when
/// already delivered or when the presign returned the PR to its PM.
pub fn avisar(a: &Aviso<'_>) -> Result<Option<String>, String> {
    let (entry, data) = (a.entry, a.data);
    let pr = data.get("pr").and_then(Value::as_u64).unwrap_or(0);
    let head = campo(data, "pr_head");
    let repo = campo(data, "pr_repo");
    let token = format!("[pr:{repo}#{pr}@{head}]");
    let po = buzon_de_rol(a.root, "po").unwrap_or_default();
    if relay_notify::mailbox::token_delivered(a.root, &po, &token, false).unwrap_or(false) {
        return Ok(None);
    }
    let Some(prefirma) = aplicar(a.root, entry, data, a.git, a.entorno)? else {
        return Ok(None);
    };
    let reporte = ruta_reporte(entry);
    let texto_reporte = reporte
        .as_ref()
        .and_then(|r| std::fs::read_to_string(r).ok());
    let (dec, _) = decisiones(texto_reporte.as_deref(), &[campo(data, "commit"), head]);
    let criterios = crate::delivery_check::tabla_criterios(texto_reporte.as_deref());
    let alcance = alcance(a.root, entry);
    let ui = crate::firma_nativa::ui_de_pr(a.root, pr, a.git)?;
    let project = Path::new(campo(entry, "project"));
    let cfg = relay_config::proyecto::leer(project).ok();
    // MAPA-FIRMA-PO: the duplicate block `entregar` already left in the
    // report (cut to `[mapa] max_chars`, or the motive line when absent);
    // copied into the signature encargo below without re-running mcview.
    let mapa = crate::mapa::bloque_del_reporte(
        texto_reporte.as_deref(),
        cfg.as_ref().and_then(|c| c.mapa.as_ref()),
    );
    let con_ui = ui != Some(false);
    let configuradas = cfg
        .as_ref()
        .filter(|c| con_ui && !c.merge_autoriza.is_empty())
        .map(|c| c.merge_autoriza.as_slice());
    // The judge's own zone predicate (APPROVALS-TO-PM): outside every
    // protected `[firma]` zone no signature is required without UI, so
    // the notice below stays informative and never pages for one.
    let zonas: &[String] = cfg
        .as_ref()
        .and_then(|c| c.firma.as_ref())
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    let toca = crate::firma_nativa::toca_zona_pr(project, head, zonas, a.git);
    let firmas = crate::firmar::politica_zonas(con_ui, toca, configuradas)?;
    let borrados = if campo(data, "candados_ok").trim().is_empty() {
        borrados_de_pr(
            a.git,
            project,
            campo(entry, "base"),
            head,
            &globs_de(project),
        )
    } else {
        Vec::new()
    };
    let candados = (!borrados.is_empty()).then(|| parte_candados(pr, head, &borrados));
    let mut por_buzon: Vec<(String, Vec<String>)> = Vec::new();
    for firma in &firmas {
        let buzon = buzon_de_rol(a.root, firma).unwrap_or_default();
        match por_buzon.iter_mut().find(|(b, _)| *b == buzon) {
            Some((_, fs)) => fs.push(firma.clone()),
            None => por_buzon.push((buzon, vec![firma.clone()])),
        }
    }
    let extra = marca(&prefirma).map_or(0, |m| " · ".chars().count() + m.chars().count());
    let margen = ETIQUETA.chars().count() + MARCA_CLASE.chars().count() + extra;
    let objeto = format!("{repo}#{pr}");
    let ticket = Some(campo(entry, "id")).filter(|t| !t.is_empty());
    let filas = filas_gates(project);
    // A current signature may already cover this head (the PR was
    // signed, then cleanly synced with main): asking again would be
    // noise. `juzgar` passing is that proof; the one-line `[estado]`
    // (consultable class: constancy for the PO hook, no mailbox wake)
    // replaces the signature encargo. The candados notice below is
    // untouched either way.
    let gestion = a.root.parent().unwrap_or(a.root);
    let covering = covering_signature_sha(a.root, gestion, project, pr, head, con_ui, a.git);
    let mut mid = None;
    if firmas.is_empty() {
        // Out-of-zone diff without UI: `juzgar` requires no signature
        // (the PM's `revisar ok` plus a green gate merge it), so the PO
        // gets this informative `[aviso]` — never a signature `[encargo]`.
        if !status_notice_sent(a.root, &objeto, head) {
            let texto = format!(
                "[aviso] PR #{pr} {alcance} head {}: entra con revisar ok + gate, sin firma tecnica \
                 (fuera de las zonas [firma]); para frenarla, encargo al PM antes del revisar ok. {token}",
                head.get(..12).unwrap_or(head)
            );
            let envio = Envio {
                clase: "estado",
                remitente: "registrar-pr",
                texto: &texto_con(&texto, &prefirma),
                ticket,
                pr: Some(pr),
                objeto: Some(&objeto),
                head: Some(head),
                ..Envio::default()
            };
            enviar(a.root, &envio, a.entorno)?;
        }
    } else if let Some(covering_sha) = &covering {
        if !status_notice_sent(a.root, &objeto, head) {
            let text = format!(
                "[estado] signature of {} covers {}: only combines main {token}",
                covering_sha.get(..12).unwrap_or(covering_sha),
                head.get(..12).unwrap_or(head)
            );
            let envio = Envio {
                clase: "estado",
                remitente: "registrar-pr",
                texto: &texto_con(&text, &prefirma),
                ticket,
                pr: Some(pr),
                objeto: Some(&objeto),
                head: Some(head),
                ..Envio::default()
            };
            enviar(a.root, &envio, a.entorno)?;
        }
    } else {
        for (buzon, pedidas) in &por_buzon {
            let cuerpo = linea_aviso(&LineaAviso {
                entry,
                data,
                firmas: &pedidas[..],
                reporte: reporte.as_ref().map(|r| r.display().to_string()).as_deref(),
                decisiones: dec.as_deref(),
                atrasada: None,
                token: &token,
                alcance: &alcance,
                mirar: None,
                filas: &filas,
                margen,
                candados: candados.as_deref(),
            });
            let mut texto = format!("{ETIQUETA}{cuerpo}\n\n{mapa}");
            // The report's criteria table travels with the signature
            // request, outside the one-line budget: the PO reviews
            // `fuera:` rows and cited tests first.
            if let Some(tabla) = &criterios {
                texto.push_str("\n\ncriterios: ");
                texto.push_str(tabla);
            }
            let texto = texto_con(&texto, &prefirma);
            let envio = Envio {
                clase: "firma",
                remitente: "registrar-pr",
                texto: &texto,
                ticket,
                pr: Some(pr),
                pm: Some(buzon),
                objeto: Some(&objeto),
                head: Some(head),
                hecho: None,
            };
            let enviado = enviar(a.root, &envio, a.entorno)?;
            if mid.is_none() {
                mid = enviado;
            }
        }
    }
    if !borrados.is_empty() {
        let texto = encargo_candados(entry, data, &borrados);
        let pm = Some(campo(entry, "pm")).filter(|p| !p.is_empty());
        let envio = Envio {
            clase: "tecnico",
            remitente: "registrar-pr",
            texto: &texto,
            ticket,
            pr: Some(pr),
            pm,
            objeto: Some(&objeto),
            head: Some(head),
            hecho: None,
        };
        enviar(a.root, &envio, a.entorno)?;
    }
    if covering.is_none()
        && !firmas.is_empty()
        && ui == Some(false)
        && !por_buzon.iter().any(|(b, _)| *b == po)
    {
        let texto = format!(
            "[aviso] PR #{pr} registrado sin UI {alcance} head {}): sin preview, el encargo fue a la \
             firma tecnica; sin acción requerida. {token}",
            head.get(..12).unwrap_or(head)
        );
        let envio = Envio {
            clase: "estado",
            remitente: "registrar-pr",
            texto: &texto_con(&texto, &prefirma),
            pr: Some(pr),
            objeto: Some(&objeto),
            head: Some(head),
            ..Envio::default()
        };
        enviar(a.root, &envio, a.entorno)?;
    }
    Ok(mid)
}

/// Inputs of [`linea_aviso`]: the launch `entry`, the delivered `data`, the
/// gathered gate rows and the already-rendered parts.
pub struct LineaAviso<'a> {
    pub entry: &'a Value,
    pub data: &'a Value,
    pub firmas: &'a [String],
    pub candados: Option<&'a str>,
    pub alcance: &'a str,
    pub reporte: Option<&'a str>,
    pub decisiones: Option<&'a str>,
    pub atrasada: Option<&'a str>,
    pub mirar: Option<&'a str>,
    pub filas: &'a [Value],
    pub margen: usize,
    pub token: &'a str,
}

/// One-line notice body; the caller adds the `[encargo]` tag.
///
/// Same truncation ladder as the Python original, step by step: scope,
/// report path, decisions, head; with locks the summary and command
/// survive whole.
pub fn linea_aviso(a: &LineaAviso) -> String {
    const TOPE: usize = 300;
    let texto = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    let tope = TOPE.saturating_sub(a.margen);
    let entry = a.entry;
    let data = a.data;
    let firmas = a.firmas;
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
        resumen_gate(a.filas, entry, data),
        format!("firma {}", firmas.join("+")),
    ];
    let candados = a.candados.unwrap_or("");
    if !candados.is_empty() {
        partes.push(candados.to_string());
    }
    let alcance = a.alcance;
    let reporte = a.reporte.unwrap_or("");
    let reporte_corto = Path::new(reporte)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(if reporte.is_empty() { "?" } else { reporte })
        .to_string();
    let reporte_largo = if reporte.is_empty() {
        "?".to_string()
    } else {
        reporte.to_string()
    };
    let mirar = a.mirar.unwrap_or("");
    let decisiones = a.decisiones;
    let token = a.token;
    partes.push(alcance.to_string());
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
    if let Some(atr) = a.atrasada {
        if !atr.is_empty() {
            partes.push(atr.to_string());
        }
    }
    if !mirar.is_empty() {
        partes.insert(0, "PR listo para revisión:".to_string());
        partes.push(format!("Qué mirar con sesión: {mirar}"));
        partes.push(token.to_string());
        return partes.join(" ");
    }
    partes.push(token.to_string());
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
fn resumen_gate(filas: &[Value], entry: &Value, data: &Value) -> String {
    let texto = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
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
