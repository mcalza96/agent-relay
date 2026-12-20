//! Measure 12: wake latency from mail send to wake delivery.
//!
//! Pairs every `aviso.despertado` fact with the `mensaje.enviado` instant of
//! the same message (both in `eventos.db`) and renders the nearest-rank
//! p50/p90 in minutes, overall and per delivery day. A delivery whose send
//! fact was retired is counted apart, never estimated.

use super::fuentes::Fuentes;
use super::{Medida, Ventana, SIN};
use std::collections::BTreeMap;

/// `p50 · p90 · n` of minute samples (nearest rank, like `p50_p90`).
pub(super) fn resumen(valores: &[f64]) -> String {
    if valores.is_empty() {
        return SIN.to_string();
    }
    let mut o = valores.to_vec();
    o.sort_by(f64::total_cmp);
    let q = |q: f64| o[((q * o.len() as f64).ceil() as usize).saturating_sub(1)];
    format!(
        "p50 {:.1} min · p90 {:.1} min · n={}",
        q(0.5),
        q(0.9),
        o.len()
    )
}

/// 12. Send → delivery latency of the wake, per day.
pub fn m11_latencia_despertar(f: &Fuentes, v: &Ventana) -> Medida {
    let mut por_dia: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut sin_envio = 0usize;
    for d in &f.despertares {
        if !v.dentro(Some(d.entregado)) {
            continue;
        }
        let Some(enviado) = d.enviado else {
            sin_envio += 1;
            continue;
        };
        let minutos = (d.entregado.utc - enviado.utc) as f64 / 60.0;
        if minutos < 0.0 {
            continue;
        }
        por_dia
            .entry(d.entregado.fecha())
            .or_default()
            .push(minutos);
    }
    let todos: Vec<f64> = por_dia.values().flatten().copied().collect();
    let extra = if sin_envio > 0 {
        format!("; {sin_envio} sin envío registrado")
    } else {
        String::new()
    };
    let valor = if todos.is_empty() {
        format!("{SIN}: latencia envío→entrega del despertar (sin pares en la ventana{extra})")
    } else {
        let dias: Vec<String> = por_dia
            .iter()
            .rev()
            .map(|(dia, valores)| format!("{dia} {}", resumen(valores)))
            .collect();
        format!("{}; por día: {}{extra}", resumen(&todos), dias.join("; "))
    };
    Medida::nueva(
        "12. Latencia del despertar envío→entrega",
        valor,
        "eventos.db (mensaje.enviado → aviso.despertado)",
        format!(
            "despertares entregados en la ventana con envío registrado (n={} de {})",
            todos.len(),
            f.despertares.len()
        ),
        v,
    )
}

#[cfg(test)]
mod tests {
    use super::super::fuentes::Despertar;
    use super::*;
    use crate::metricas::fecha::Ts;

    fn despertar(enviado: Option<&str>, entregado: &str) -> Despertar {
        Despertar {
            buzon: "PM-x".to_string(),
            id: "M-1".to_string(),
            enviado: enviado.and_then(Ts::parse),
            entregado: Ts::parse(entregado).expect("fecha"),
        }
    }

    #[test]
    fn percentiles_are_nearest_rank_in_minutes() {
        assert_eq!(
            resumen(&[1.0, 2.0, 3.0, 4.0, 5.0]),
            "p50 3.0 min · p90 5.0 min · n=5"
        );
        assert_eq!(resumen(&[7.0]), "p50 7.0 min · p90 7.0 min · n=1");
        assert_eq!(resumen(&[]), SIN);
    }

    #[test]
    fn a_delivery_pairs_with_its_send_and_a_missing_send_is_counted_apart() {
        let f = Fuentes {
            despertares: vec![
                despertar(Some("2026-12-19 10:00 +0000"), "2026-12-19 10:05 +0000"),
                despertar(Some("2026-12-19 11:00 +0000"), "2026-12-19 11:30 +0000"),
                despertar(None, "2026-12-19 12:00 +0000"),
            ],
            ..Fuentes::default()
        };
        let v = Ventana::nueva(1, Ts::parse("2026-12-19T23:00:00Z").expect("ahora"));
        let m = m11_latencia_despertar(&f, &v);
        assert!(m.nombre.starts_with("12."));
        assert!(
            m.valor.starts_with("p50 5.0 min · p90 30.0 min · n=2"),
            "{}",
            m.valor
        );
        assert!(m.valor.contains("2026-12-19 p50 5.0 min"), "{}", m.valor);
        assert!(m.valor.contains("1 sin envío registrado"), "{}", m.valor);
        assert!(m.denominador.contains("n=2 de 3"));
    }
}
