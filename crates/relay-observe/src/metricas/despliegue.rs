//! Measures 4–6: cost per PR (no data yet), deployment and owner decisions.

use super::fuentes::Fuentes;
use super::mensajes::{AL_DUENO, DECISION};
use super::{Medida, Ventana, SIN};
use std::collections::BTreeMap;
use std::path::Path;

const RELEASES_REPO: &str = "mcalza96/agent-relay-releases";

/// 4. Cost per PR: stays `sin dato` until the token record is complete.
pub fn m4_costo(f: &Fuentes, v: &Ventana) -> Medida {
    let n = f.merges.iter().filter(|m| v.dentro(m.ts)).count();
    Medida::nueva(
        "4. Costo por PR",
        format!("{SIN}: tokens y US$/PR — TOKENS-SIN-HUECO aún no está en main; se agrega cuando ese ticket mergee"),
        "observabilidad/GASTO-TOKENS.md (cobertura parcial 24→27-11)",
        format!("merges de la ventana (n={n}), sin registro de tokens completo"),
        v,
    )
}

/// 5a internal and 5b external deployment.
pub fn m5_despliegue(f: &Fuentes, v: &Ventana, skill_root: Option<&Path>) -> Vec<Medida> {
    let dentro: Vec<_> = f
        .merges
        .iter()
        .filter(|m| v.dentro(m.ts))
        .filter_map(|m| m.ts)
        .collect();
    let mut por_dia: BTreeMap<String, usize> = BTreeMap::new();
    for t in &dentro {
        *por_dia.entry(t.fecha()).or_insert(0) += 1;
    }
    let cal = v.calendario();
    let head12 = f
        .head
        .as_deref()
        .filter(|h| !h.is_empty())
        .map(|h| h.chars().take(12).collect::<String>());
    let skill = match (skill_root, &head12) {
        (Some(r), Some(h)) if r.join(h).exists() => format!("sí ({h})"),
        _ => format!("{SIN}: marca de SKILL-SIGUE-MAIN en el head de main"),
    };
    let dias: Vec<String> = por_dia.iter().map(|(d, n)| format!("{d}={n}")).collect();
    let interno = Medida::nueva(
        "5a. Despliegue interno (main)",
        format!(
            "{:.1}/día merges (n={}; por día {}) · skill local en head: {skill}",
            dentro.len() as f64 / cal as f64,
            dentro.len(),
            if dias.is_empty() {
                "0".into()
            } else {
                dias.join(", ")
            }
        ),
        "git log --merges repo + ~/.agent-relay/skill/<head12>",
        format!("fechas calendario que toca la ventana (n={cal})"),
        v,
    );
    let mut valor = match &f.releases {
        None => format!("{SIN}: releases externas (gh release list sin respuesta)"),
        Some(r) if r.is_empty() => "0 releases: sin despliegue externo".to_string(),
        Some(r) => {
            let rec: Vec<String> = r
                .iter()
                .filter(|x| v.dentro(x.get("publishedAt").and_then(super::fecha::Ts::de_valor)))
                .map(|x| super::fuentes::texto_de(x.get("tagName")))
                .collect();
            format!(
                "{} releases en la ventana · lead time commit→release {}",
                rec.len(),
                if rec.is_empty() {
                    format!("{SIN}: fecha de commit del tag")
                } else {
                    rec.join(", ")
                }
            )
        }
    };
    if f.rollback > 0 {
        valor += &format!(" · rollback: {} registro(s)", f.rollback);
    } else {
        valor += &format!(" · rollback: {SIN}: registro de relay update --rollback");
    }
    let externo = Medida::nueva(
        "5b. Despliegue a usuarios externos",
        valor,
        format!("gh release list -R {RELEASES_REPO} (solo lectura) + logs de rollback"),
        format!(
            "releases publicadas en la ventana (n={} de {})",
            f.releases.as_ref().map_or(0, Vec::len),
            if f.releases.is_none() {
                "sin dato"
            } else {
                "gh"
            }
        ),
        v,
    );
    vec![interno, externo]
}

/// 6. Owner decisions per calendar day.
pub fn m6_decisiones(f: &Fuentes, v: &Ventana) -> Medida {
    let mut por_dia: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    for m in f.mensajes.iter().filter(|m| v.dentro(Some(m.ts))) {
        let c = &mut por_dia.entry(m.ts.fecha()).or_default()[usize::from(m.clase == DECISION)];
        *c += 1;
    }
    let total = |i: usize| por_dia.values().map(|c| c[i]).sum::<usize>() as f64;
    let cal = v.calendario();
    let dias = if cal > 0 {
        cal
    } else {
        por_dia.len().max(1) as i64
    };
    let detalle: Vec<String> = por_dia
        .iter()
        .map(|(d, c)| format!("{d}:{{'{AL_DUENO}': {}, '{DECISION}': {}}}", c[0], c[1]))
        .collect();
    let valor = format!(
        "a dueño {:.2}/día · decisión dueño {:.2}/día · por día {}",
        total(0) / dias as f64,
        total(1) / dias as f64,
        if detalle.is_empty() {
            format!("{SIN}: mensajes con fecha en la ventana")
        } else {
            detalle.join(", ")
        }
    );
    Medida::nueva(
        "6. Decisiones del dueño",
        valor,
        "inbox/*.md + avisos de estado en eventos.db (fecha del mensaje, no mtime; un aviso difundido cuenta una vez)",
        format!("fechas calendario de la ventana (n={cal}; con mensajes {})", por_dia.len()),
        v,
    )
}
