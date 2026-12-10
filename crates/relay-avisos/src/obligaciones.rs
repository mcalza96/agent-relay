//! Obligations with expiry: alarms and reminders as data (RUST-32).
//!
//! Polling the state on every pass decided notices by looking at it, so they
//! repeated, arrived late or went stale. Now a transition opens one obligation
//! row per (order, owner, nominal) and `drenar::pasar` escalates it once it is
//! due and still current. The escalation message itself is the state: sending
//! it through `relay-notify` makes a resend a no-op, so running the pass N
//! times still escalates exactly once.

use relay_core::estado::Fase;

/// One open obligation: someone owes something for an order by a deadline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obligacion {
    /// Order id, as stored in the log projection.
    pub pedido: String,
    /// Who owes it (`pm`, `po` or `pm-urgencias`).
    pub dueno: String,
    /// Nominal term (`revision_min`, `firma`, `arreglar_main`, `arreglar_pr`).
    pub nominal: String,
    /// Opening instant, epoch seconds.
    pub abierta_ts: i64,
}

/// Term in seconds for a nominal term, ported from `core/thresholds.py`
/// (`aviso_pm_sin_leer_min` for review/signature, `main_rojo_min` for main).
#[must_use]
pub fn plazo_secs(nominal: &str) -> i64 {
    match nominal {
        "revision_min" | "firma" => 30 * 60,
        "arreglar_main" => 10 * 60,
        _ => 30 * 60,
    }
}

/// Whether the obligation still binds: it lapses when the order leaves the
/// phase that opened it (mirrors the producers in `transicion.rs`). Unknown
/// pairs never bind (fail-closed: no escalation for what the table cannot
/// open).
#[must_use]
pub fn vigente(dueno: &str, nominal: &str, fase: Fase) -> bool {
    matches!(
        (dueno, nominal, fase),
        ("pm", "revision_min", Fase::EnRevision)
            | ("po", "firma", Fase::PrAbierta)
            | ("pm-urgencias", "arreglar_main", Fase::EnColaMerge)
            | ("pm", "arreglar_pr", Fase::Devuelto)
    )
}

/// Role a due obligation escalates to when a second term passes unanswered:
/// PM duties go to the technical role; the PO's signature does not escalate.
#[must_use]
pub fn escala_a(dueno: &str) -> Option<&'static str> {
    matches!(dueno, "pm" | "pm-urgencias").then_some("tecnica")
}

impl Obligacion {
    /// Deadline, epoch seconds.
    #[must_use]
    pub fn vence_ts(&self) -> i64 {
        self.abierta_ts.saturating_add(plazo_secs(&self.nominal))
    }

    /// Due at `ahora` (epoch seconds).
    #[must_use]
    pub fn vencida(&self, ahora: i64) -> bool {
        ahora >= self.vence_ts()
    }

    /// Unanswered for a second term after its deadline: time to escalate.
    #[must_use]
    pub fn escalada(&self, ahora: i64) -> bool {
        ahora >= self.vence_ts().saturating_add(plazo_secs(&self.nominal))
    }

    /// Idempotency key of the escalation: one row opens at most one
    /// obligation, so the key needs no timestamp.
    #[must_use]
    pub fn clave(&self) -> String {
        format!("obligacion:{}:{}:{}", self.pedido, self.dueno, self.nominal)
    }
}

/// Mailbox for a recipient role. `pm` resolves through the order branch
/// (`dev/<ticket>--<PM-line>...`); without a PM segment it falls back to
/// `PO`, the same fail-closed rule as the Python router (never drop a notice,
/// the owner sees it).
#[must_use]
pub fn buzon_para(rol: &str, rama: &str) -> String {
    match rol {
        "po" => "PO".to_string(),
        "pm-urgencias" => "PM-urgencias".to_string(),
        "pm" => buzon_pm_de_rama(rama).unwrap_or_else(|| "PO".to_string()),
        otro => otro.to_string(),
    }
}

/// `PM-<line>` from a branch segment, or `None` without one.
fn buzon_pm_de_rama(rama: &str) -> Option<String> {
    rama.split("--")
        .find_map(|seg| seg.strip_prefix("PM-").filter(|r| !r.is_empty()))
        .map(|r| format!("PM-{r}"))
}

/// Days from civil (Hinnant): inverse of the civil-from-days used to print.
fn dias_desde_civil(anyo: i64, mes: i64, dia: i64) -> i64 {
    let y = if mes <= 2 { anyo - 1 } else { anyo };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (mes + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dia - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Epoch seconds for an `Instante` (`YYYY-MM-DDTHH:MM:SSZ`) or a Python `FMT`
/// stamp (`YYYY-MM-DD HH:MM +ZZZZ`); `None` when it does not parse.
#[must_use]
pub fn epoch_of(texto: &str) -> Option<i64> {
    let b = texto.as_bytes();
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let sep = b.get(10)?;
    if !matches!(sep, b'T' | b' ') {
        return None;
    }
    let anyo = texto.get(0..4)?.parse::<i64>().ok()?;
    let mes = texto.get(5..7)?.parse::<i64>().ok()?;
    let dia = texto.get(8..10)?.parse::<i64>().ok()?;
    let hora = texto.get(11..13)?.parse::<i64>().ok()?;
    let min = texto.get(14..16)?.parse::<i64>().ok()?;
    let mut seg = 0i64;
    let mut desfase = 0i64;
    let resto = texto.get(16..).unwrap_or("");
    if *sep == b'T' {
        // `HH:MM:SSZ` (what `relay-core::Sistema` prints) or `HH:MM:SS±HH:MM`
        // (the launch log's local RFC 3339 stamp).
        let seg_txt = resto.strip_prefix(':')?.get(0..2)?;
        seg = seg_txt.parse::<i64>().ok()?;
        let zona = resto.get(3..)?;
        if zona != "Z" {
            let b = zona.as_bytes();
            if b.len() != 6 || !matches!(b[0], b'+' | b'-') || b[3] != b':' {
                return None;
            }
            let signo = if b[0] == b'-' { -1 } else { 1 };
            let zh = zona.get(1..3)?.parse::<i64>().ok()?;
            let zm = zona.get(4..6)?.parse::<i64>().ok()?;
            desfase = signo * (zh * 3600 + zm * 60);
        }
    } else {
        // Python `FMT`: `HH:MM +ZZZZ`.
        let zona = resto.strip_prefix(' ')?;
        if zona.len() == 5 && (zona.starts_with('+') || zona.starts_with('-')) {
            let signo = if zona.starts_with('-') { -1 } else { 1 };
            let zh = zona.get(1..3)?.parse::<i64>().ok()?;
            let zm = zona.get(3..5)?.parse::<i64>().ok()?;
            desfase = signo * (zh * 3600 + zm * 60);
        } else if !zona.is_empty() {
            return None;
        }
    }
    if !(1..=12).contains(&mes) || !(1..=31).contains(&dia) {
        return None;
    }
    if hora > 23 || min > 59 || seg > 60 {
        return None;
    }
    let dias = dias_desde_civil(anyo, mes, dia);
    Some(dias * 86400 + hora * 3600 + min * 60 + seg - desfase)
}

/// Civil date from days since epoch (Hinnant), inverse of `dias_desde_civil`.
fn civil_desde_dias(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Python `FMT` stamp (`YYYY-MM-DD HH:MM +0000`) for the `Sent` cell.
#[must_use]
pub fn fmt_cuando(epoch: i64) -> String {
    let dias = epoch.div_euclid(86400);
    let resto = epoch.rem_euclid(86400);
    let (anyo, mes, dia) = civil_desde_dias(dias);
    format!(
        "{anyo:04}-{mes:02}-{dia:02} {:02}:{:02} +0000",
        resto / 3600,
        resto % 3600 / 60,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pruebas {
    use super::*;

    #[test]
    fn epoch_roundtrip_fmt() {
        let texto = "2026-12-01 12:00 +0000";
        let epoch = epoch_of(texto).unwrap();
        assert_eq!(fmt_cuando(epoch), texto);
    }

    #[test]
    fn epoch_rfc3339_utc() {
        assert_eq!(epoch_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            epoch_of("2026-12-01T12:00:00Z"),
            epoch_of("2026-12-01 12:00 +0000")
        );
    }

    #[test]
    fn epoch_rejects_garbage() {
        assert_eq!(
            epoch_of("2026-12-09T15:33:03-03:00"),
            epoch_of("2026-12-09T18:33:03Z")
        );
        assert_eq!(epoch_of("2026-12-09T15:33:03-0300"), None);
        assert_eq!(epoch_of("ayer"), None);
        assert_eq!(epoch_of("2026-13-01T00:00:00Z"), None);
        assert_eq!(epoch_of(""), None);
    }

    #[test]
    fn pm_branch_resolves_pm_mailbox() {
        assert_eq!(
            buzon_para("pm", "dev/RUST-32-x--PM-rust--20261204-1"),
            "PM-rust"
        );
        assert_eq!(buzon_para("po", "dev/whatever"), "PO");
        assert_eq!(buzon_para("pm-urgencias", "dev/whatever"), "PM-urgencias");
        assert_eq!(buzon_para("pm", "dev/sem"), "PO");
    }
}
