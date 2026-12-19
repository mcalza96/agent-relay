//! 15. Tokens per day and session class (METRICAS-TOKENS-CLAUDE).
//!
//! One [`UsageSource`] per harness answers the same [`UsageRead`] shape; this
//! module only sums by UTC day and class (main session vs sub-agent) and
//! never names a harness: the source says which one it reads. Unreadable
//! files say `sin dato` with their reason, they never abort the rest.

use super::fecha::Ts;
use super::{Medida, Ventana, SIN};
use relay_harness::fuente_tokens::{UsageMessage, UsageRead};
use std::collections::BTreeMap;

/// A harness usage reader: every message of its local store in a window.
pub trait UsageSource {
    /// Harness name, as data for the row label.
    fn harness(&self) -> &str;
    /// Messages inside `[start_s, end_s]` (epoch seconds).
    fn read(&self, start_s: f64, end_s: f64) -> UsageRead;
}

const NAME: &str = "15. Tokens por día y clase";

#[derive(Default)]
struct Sum {
    messages: usize,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
}

impl Sum {
    fn add(&mut self, m: &UsageMessage) {
        self.messages += 1;
        self.input += m.input;
        self.output += m.output;
        self.cache_read += m.cache_read;
        self.cache_write += m.cache_write;
    }
}

fn class(m: &UsageMessage) -> &'static str {
    if m.sidechain {
        "subagente"
    } else {
        "principal"
    }
}

/// One row per (UTC day, class) with data, plus one `sin dato` row naming
/// unreadable files; a window without a single message says `sin dato`.
pub fn m15_uso(source: &dyn UsageSource, v: &Ventana) -> Vec<Medida> {
    let read = source.read(v.inicio.utc as f64, v.fin.utc as f64);
    let harness = source.harness();
    let fuente = format!(
        "transcripciones locales de {harness} (proyecto {}), message.usage deduplicado por mensaje",
        if read.scope.is_empty() {
            SIN
        } else {
            read.scope.as_str()
        }
    );
    let mut sums: BTreeMap<(String, &'static str), Sum> = BTreeMap::new();
    for m in &read.messages {
        #[allow(clippy::cast_possible_truncation)]
        let day = Ts {
            utc: m.ts.floor() as i64,
            off: 0,
        }
        .fecha();
        sums.entry((day, class(m))).or_default().add(m);
    }
    let mut rows: Vec<Medida> = sums
        .iter()
        .map(|((day, class), s)| {
            Medida::nueva(
                &format!("{NAME} · {harness} {class} · {day}"),
                format!(
                    "entrada={} salida={} cache leída={} cache creada={}",
                    s.input, s.output, s.cache_read, s.cache_write
                ),
                fuente.clone(),
                format!("mensajes del asistente del día UTC (n={})", s.messages),
                v,
            )
        })
        .collect();
    if rows.is_empty() {
        rows.push(Medida::nueva(
            &format!("{NAME} · {harness}"),
            format!("{SIN}: sin mensajes con usage en la ventana"),
            fuente.clone(),
            "mensajes del asistente (n=0)".to_string(),
            v,
        ));
    }
    if !read.unread.is_empty() {
        rows.push(Medida::nueva(
            &format!("{NAME} · {harness} ilegibles"),
            format!(
                "{SIN}: {} archivo(s) sin lectura ({})",
                read.unread.len(),
                read.unread.join("; ")
            ),
            fuente,
            format!(
                "archivos de la ventana sin lectura (n={})",
                read.unread.len()
            ),
            v,
        ));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(UsageRead);

    impl UsageSource for Fixed {
        fn harness(&self) -> &str {
            "h"
        }
        fn read(&self, _start_s: f64, _end_s: f64) -> UsageRead {
            self.0.clone()
        }
    }

    fn msg(ts: f64, sidechain: bool, n: i64) -> UsageMessage {
        UsageMessage {
            ts,
            sidechain,
            input: n,
            output: 2 * n,
            cache_read: 3 * n,
            cache_write: 4 * n,
        }
    }

    fn ventana() -> Ventana {
        Ventana::nueva(7, Ts::parse("2026-12-19T12:00:00Z").expect("ts"))
    }

    /// Rows group by UTC day and class; unreadable files add a `sin dato`
    /// row naming them instead of aborting.
    #[test]
    fn rows_sum_by_day_and_class_and_name_unread_files() {
        let day = Ts::parse("2026-12-18T23:30:00Z").expect("ts").utc as f64;
        let read = UsageRead {
            messages: vec![
                msg(day, false, 1),
                msg(day + 60.0, false, 10),
                msg(day, true, 100),
                msg(day + 3_600.0, false, 1_000),
            ],
            unread: vec!["s.jsonl: permission denied".into()],
            scope: "proj".into(),
        };
        let rows = m15_uso(&Fixed(read), &ventana());
        let pares: Vec<(String, String, String)> = rows
            .iter()
            .map(|m| (m.nombre.clone(), m.valor.clone(), m.denominador.clone()))
            .collect();
        assert_eq!(
            pares,
            vec![
                (
                    "15. Tokens por día y clase · h principal · 2026-12-18".into(),
                    "entrada=11 salida=22 cache leída=33 cache creada=44".into(),
                    "mensajes del asistente del día UTC (n=2)".into(),
                ),
                (
                    "15. Tokens por día y clase · h subagente · 2026-12-18".into(),
                    "entrada=100 salida=200 cache leída=300 cache creada=400".into(),
                    "mensajes del asistente del día UTC (n=1)".into(),
                ),
                (
                    "15. Tokens por día y clase · h principal · 2026-12-19".into(),
                    "entrada=1000 salida=2000 cache leída=3000 cache creada=4000".into(),
                    "mensajes del asistente del día UTC (n=1)".into(),
                ),
                (
                    "15. Tokens por día y clase · h ilegibles".into(),
                    "sin dato: 1 archivo(s) sin lectura (s.jsonl: permission denied)".into(),
                    "archivos de la ventana sin lectura (n=1)".into(),
                ),
            ]
        );
        assert!(rows[0].fuente.contains("proyecto proj"));
    }

    #[test]
    fn an_empty_window_says_sin_dato() {
        let rows = m15_uso(&Fixed(UsageRead::default()), &ventana());
        assert_eq!(rows.len(), 1);
        assert!(rows[0].valor.starts_with("sin dato"));
    }
}
