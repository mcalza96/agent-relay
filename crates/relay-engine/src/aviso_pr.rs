//! The «PR listo» notice of `registrar-pr` (RUST-66 B): ports
//! `register._avisar_pr_al_po` and `prefirma.aviso_sin_ui`.
//! One `[encargo]` per signing mailbox, with the
//! presign mark. When a
//! current signature already covers the head, a one-line `[estado]`
//! replaces the signature encargo instead. Outside every protected
//! `[firma]` zone (no UI) no signature is required at all: the PO gets
//! no `[encargo]`.
//!
//! CANDADOS-POR-LENTE: the lock authorization is no longer asked here. The
//! reviewers' inverse lens classifies the deleted assertions and the motor
//! seals or escalates; only an escalation goes back to the technical role.

use crate::decisiones_entrega::{decisiones, ruta_reporte};
use crate::prefirma_aplicar::{aplicar, marca};
use relay_avisos::envio::{enviar, Entorno, Envio};
use relay_config::buzon_de_rol_en;
use relay_core::merge_decision::{
    merge_decision, Approval, Candados, Decision, MergeFacts, Precheck,
};
use relay_git::arbol::Git;
use serde_json::Value;
use std::path::Path;

const ETIQUETA: &str = "[encargo] ";
const MARCA_CLASE: &str = " {clase:firma}";

fn campo<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Gate rows of the project's management (the recorded gate events).
fn filas_gates(project: &Path) -> Vec<Value> {
    relay_log::gate::rows_for(&relay_config::gestion_declarada(project))
}

fn alcance(entry: &Value) -> String {
    format!("(pedido {},)", campo(entry, "id"))
}

/// What `avisar` touched (the first mailbox row it wrote, if any).
pub struct Aviso<'a> {
    pub root: &'a Path,
    pub entry: &'a Value,
    pub data: &'a Value,
    pub git: &'a dyn Git,
    pub entorno: &'a dyn Entorno,
    /// Presign mark already applied at registration: with it the presign is
    /// not run again (the delayed signature request).
    pub prefirma: Option<&'a str>,
}

/// `_avisar_pr_al_po`: idempotent per `[pr:repo#N@head]` token; `None` when
/// already delivered, when the presign returned the PR to its PM, or while
/// the head's review round still runs and its wait has not expired
/// (REVISION-ANTES-DE-FIRMA).
pub fn avisar(a: &Aviso<'_>) -> Result<Option<String>, String> {
    let (entry, data) = (a.entry, a.data);
    let pr = data.get("pr").and_then(Value::as_u64).unwrap_or(0);
    let head = campo(data, "pr_head");
    let repo = campo(data, "pr_repo");
    let token = format!("[pr:{repo}#{pr}@{head}]");
    let po = buzon_de_rol_en(a.root, "po").unwrap_or_default();
    if relay_notify::mailbox::token_delivered(a.root, &po, &token, false).unwrap_or(false) {
        return Ok(None);
    }
    let prefirma = match a.prefirma {
        Some(_) => None,
        None => match aplicar(a.root, entry, data, a.git, a.entorno)? {
            Some(p) => Some(p),
            None => return Ok(None),
        },
    };
    let reporte = ruta_reporte(entry);
    let texto_reporte = reporte
        .as_ref()
        .and_then(|r| std::fs::read_to_string(r).ok());
    let (dec, _) = decisiones(texto_reporte.as_deref(), &[campo(data, "commit"), head]);
    let criterios = crate::delivery_check::tabla_criterios(texto_reporte.as_deref());
    let alcance = alcance(entry);
    let ui = crate::firma_nativa::ui_de_pr(a.root, pr, a.git)?;
    let project = Path::new(campo(entry, "project"));
    let cfg = relay_config::proyecto::leer(project).ok();
    // The notice asks what the merge decides (PUNTO-UNICO-MERGE): an
    // approval in force over this head leaves nothing to sign. The coverage
    // is the one reader the queue uses and the policy is `merge_decision`'s,
    // never a second copy here.
    let juicio = crate::firma_nativa::Juicio {
        project,
        root: a.root,
        pr,
        sha: head,
        git: a.git,
    };
    // A read failure is not coverage: the encargo goes out as before.
    let cobertura = crate::firma_nativa::firma_que_cubre(&juicio).ok().flatten();
    let zonas: &[String] = cfg
        .as_ref()
        .and_then(|c| c.firma.as_ref())
        .map(|f| f.zonas.as_slice())
        .unwrap_or(&[]);
    let facts = MergeFacts {
        head: (!head.is_empty()).then(|| head.to_string()),
        approval: cobertura.map(|c| Approval {
            head: c.head,
            source: c.source,
        }),
        in_zone: crate::firma_nativa::toca_zona_pr(project, head, zonas, a.git),
        precheck: Precheck::Passed,
        // The notice asks for a signature, not for the locks: with the
        // precheck passed the seal changes nothing here.
        candados: Candados::SinSello,
    };
    if merge_decision(&facts) == Decision::Enqueue {
        return Ok(None);
    }
    // REVISION-ANTES-DE-FIRMA: the request waits for the round of every order
    // of this PR at this head, or for `[revisores] espera_max_min` to run out.
    // The clock, the lens selection and the PR's orders are the round's own
    // reader ([`crate::revisores::espera_de_pr`]), never a copy here.
    let espera = cfg.as_ref().and_then(|c| c.revisores.as_ref()).map(|r| {
        crate::revisores::espera_de_pr(
            &crate::revisores::EsperaPrHead {
                root: a.root,
                project,
                pr,
                head,
                cfg: r,
                zonas,
                git: a.git,
            },
            relay_core::entorno::epoch_now(),
        )
    });
    if espera.as_ref().is_some_and(|e| !e.debida) {
        return Ok(None);
    }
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
    // The judge's own policy (REVISION-UNICA-PO): every PR needs the PO's
    // signature, so the notice always asks for it.
    let firmas = crate::firmar::politica(con_ui, configuradas)?;
    let mut por_buzon: Vec<(String, Vec<String>)> = Vec::new();
    for firma in &firmas {
        let buzon = buzon_de_rol_en(a.root, firma).unwrap_or_default();
        match por_buzon.iter_mut().find(|(b, _)| *b == buzon) {
            Some((_, fs)) => fs.push(firma.clone()),
            None => por_buzon.push((buzon, vec![firma.clone()])),
        }
    }
    let marca_previa = a
        .prefirma
        .map(str::to_string)
        .or_else(|| prefirma.as_ref().and_then(marca));
    let extra = marca_previa
        .as_ref()
        .map_or(0, |m| " · ".chars().count() + m.chars().count());
    let margen = ETIQUETA.chars().count() + MARCA_CLASE.chars().count() + extra;
    let objeto = format!("{repo}#{pr}");
    let ticket = Some(campo(entry, "id")).filter(|t| !t.is_empty());
    let filas = filas_gates(project);
    let mut mid = None;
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
        });
        let mut texto = format!("{ETIQUETA}{cuerpo}\n\n{mapa}");
        // The report's criteria table travels with the signature
        // request, outside the one-line budget: the PO reviews
        // `fuera:` rows and cited tests first.
        if let Some(tabla) = &criterios {
            texto.push_str("\n\ncriterios: ");
            texto.push_str(tabla);
        }
        // Each lens's verdict and blocking findings, and the lenses that did
        // not answer: the signer reads them before deciding. One block per
        // order of the PR, as the wait read them.
        if let Some(e) = &espera {
            for (pedido, ronda) in &e.esperas {
                texto.push_str("\n\n");
                texto.push_str(&crate::revisores::resumen_firma(
                    a.root, pedido, head, ronda,
                ));
            }
        }
        let texto = match &marca_previa {
            Some(m) => format!("{} · {m}", texto.trim()),
            None => texto,
        };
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
    Ok(mid)
}

/// Inputs of [`linea_aviso`]: the launch `entry`, the delivered `data`, the
/// gathered gate rows and the already-rendered parts.
pub struct LineaAviso<'a> {
    pub entry: &'a Value,
    pub data: &'a Value,
    pub firmas: &'a [String],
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
/// report path and head.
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
    let mut partes = vec![
        format!("PR #{pr}"),
        head12.clone(),
        base_ticket,
        resumen_gate(a.filas, entry, data),
        format!("firma {}", firmas.join("+")),
    ];
    if !pm.is_empty() {
        partes.insert(3, format!("PM {pm}"));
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
        let cola_corta = format!("{url} {token}");
        cuerpo = format!(
            "{} {cola_corta}",
            cortar(&cuerpo, tope.saturating_sub(cola_corta.len() + 1)).trim_end()
        );
    }
    cortar(&cuerpo, tope).to_string()
}

/// `s` cut to at most `n` bytes, on a char boundary.
fn cortar(s: &str, n: usize) -> &str {
    let mut fin = n.min(s.len());
    while fin > 0 && !s.is_char_boundary(fin) {
        fin -= 1;
    }
    &s[..fin]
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
