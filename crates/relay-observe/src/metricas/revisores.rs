//! Measure 13: the reviewer lenses against the human returns
//! (REVISORES-MEDIDOS).
//!
//! The event log is the only source. A human voice is a `Devuelto` whose
//! actor is a PM line or the PO, placed on the order's current head (its
//! last `PrAbierta` before the return), or a `RevisionPm` `ok` over its
//! head. A lens voice is a `Revisado` or a `RevisionCaida`. Every measure
//! runs over the last N comparable heads (a lens fact and a human voice on
//! the same head), per lens and combined, and names its denominator. The
//! exit thresholds come from `[revisores.criterio]` and only print
//! `cumple`/`no cumple`: nothing here decides.

use super::fecha::Ts;
use super::{p50_p90, porcentaje, Medida, Unidad, SIN};
use relay_config::proyecto::{CriterioRevisoresCfg, RevisoresCfg};
use relay_config::ProyectoConfig;
use relay_core::evento::Confidence;
use relay_log::consultas::ReviewFactKind;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Comparable heads measured when `[revisores] ventana` is absent.
pub const DEFAULT_WINDOW: usize = 50;

const SOURCE: &str =
    "eventos.db: Revisado/RevisionCaida vs Devuelto (PM/PO) y RevisionPm sobre el mismo head";

/// Whose human voice a fact carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Voice {
    Pm,
    Po,
}

/// One fact of the log with its instant parsed and its actor classified.
#[derive(Debug, Clone)]
pub struct Fact {
    pub pedido: String,
    pub ts: Option<Ts>,
    /// `Some` when the actor is a PM line or the PO.
    pub voice: Option<Voice>,
    pub kind: ReviewFactKind,
}

/// Everything measure 13 reads.
#[derive(Debug, Clone, Default)]
pub struct Fuente {
    pub facts: Vec<Fact>,
    /// `[revisores]` of the project, when declared.
    pub cfg: Option<RevisoresCfg>,
    /// Whether `inbox/.relay/eventos.db` exists.
    pub db: bool,
}

/// Whose voice an actor carries, with the effective roles of a management:
/// the PO and the technical role are the PO; a PM line is a PM.
#[derive(Debug, Clone)]
pub struct Voces {
    po: BTreeSet<String>,
    proyecto: ProyectoConfig,
}

impl Voces {
    /// The roles of `gestion` with the project config of `repo`.
    pub fn leer(gestion: &Path, repo: Option<&Path>) -> Voces {
        let proyecto = repo
            .and_then(|r| relay_config::proyecto::leer(r).ok())
            .unwrap_or_else(ProyectoConfig::vacia);
        let roles = relay_config::roles_efectivos_en(&proyecto, gestion);
        let po = ["po", "tecnica"]
            .iter()
            .filter_map(|rol| relay_config::roles::buzon_de_rol(&roles, rol))
            .map(str::to_string)
            .collect();
        Voces { po, proyecto }
    }

    /// The voice of `actor`, `None` for a tool or a machine.
    #[must_use]
    pub fn de(&self, actor: &str) -> Option<Voice> {
        if relay_config::es_nombre_po(actor) || self.po.contains(actor) {
            Some(Voice::Po)
        } else if relay_config::roles::es_pm(actor, &self.proyecto) {
            Some(Voice::Pm)
        } else {
            None
        }
    }

    /// The `[revisores]` of the project, when declared.
    #[must_use]
    pub fn revisores(&self) -> Option<&RevisoresCfg> {
        self.proyecto.revisores.as_ref()
    }
}

impl Fuente {
    /// Reads the facts of `gestion` and the `[revisores]` of `repo`, each
    /// actor classified by [`Voces`].
    pub fn leer(gestion: &Path, repo: Option<&Path>) -> Fuente {
        let voces = Voces::leer(gestion, repo);
        let inbox = gestion.join("inbox");
        let base = relay_log::connect_if_present(&relay_log::ruta_db(&inbox));
        let facts = base
            .as_ref()
            .map(relay_log::consultas::review_facts)
            .unwrap_or_default()
            .into_iter()
            .map(|f| Fact {
                voice: voces.de(&f.actor),
                ts: Ts::parse(&f.ts),
                pedido: f.pedido,
                kind: f.kind,
            })
            .collect();
        Fuente {
            facts,
            cfg: voces.revisores().cloned(),
            db: base.is_some(),
        }
    }
}

/// The last verdict (or fall) of one lens over one head.
#[derive(Debug, Clone)]
struct LensRun {
    verdict: Option<String>,
    confidence: Confidence,
    at: Option<Ts>,
}

/// What the log says about one head of one order.
#[derive(Debug, Clone, Default)]
struct Head {
    order: usize,
    registered: Option<Ts>,
    lenses: BTreeMap<String, LensRun>,
    returned_by: BTreeSet<Voice>,
    human_ok: bool,
    merged: bool,
    red_after_ok: bool,
}

impl Head {
    fn comparable(&self) -> bool {
        !self.lenses.is_empty() && (self.human_ok || !self.returned_by.is_empty())
    }

    /// A human `ok` that merged without a red after it, and no human return.
    fn clean_ok(&self) -> bool {
        self.human_ok && self.returned_by.is_empty() && self.merged && !self.red_after_ok
    }

    /// The verdicts of `lens` (`None`: every lens) that exist.
    fn verdicts<'a>(&'a self, lens: Option<&'a str>) -> Vec<&'a str> {
        self.runs(lens)
            .filter_map(|r| r.verdict.as_deref())
            .collect()
    }

    fn runs<'a>(&'a self, lens: Option<&'a str>) -> Box<dyn Iterator<Item = &'a LensRun> + 'a> {
        match lens {
            None => Box::new(self.lenses.values()),
            Some(l) => Box::new(self.lenses.get(l).into_iter()),
        }
    }
}

/// `part/total` of one ratio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ratio {
    pub part: usize,
    pub total: usize,
}

impl Ratio {
    fn add(&mut self, hit: bool) {
        self.total += 1;
        self.part += usize::from(hit);
    }

    /// The fraction, `None` without a denominator.
    #[must_use]
    pub fn fraction(self) -> Option<f64> {
        (self.total > 0).then(|| self.part as f64 / self.total as f64)
    }

    fn percent(self) -> String {
        porcentaje(Some(self.part as i64), self.total as i64)
    }
}

/// The measured lenses over the window.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// Comparable heads in the whole log.
    pub comparable: usize,
    /// Window size asked for.
    pub window: usize,
    /// Lenses measured: the configured ones first, then any other seen.
    pub lenses: Vec<String>,
    heads: Vec<Head>,
    expected: Vec<String>,
}

impl Report {
    /// Builds the report from the log facts. `expected` are the lenses a
    /// complete round runs (empty: those seen in the window).
    #[must_use]
    pub fn build(facts: &[Fact], expected: &[String], window: usize) -> Report {
        let mut heads: BTreeMap<(String, String), Head> = BTreeMap::new();
        let mut current: BTreeMap<String, String> = BTreeMap::new();
        fn slot<'a>(
            heads: &'a mut BTreeMap<(String, String), Head>,
            pedido: &str,
            sha: &str,
        ) -> &'a mut Head {
            let order = heads.len();
            heads
                .entry((pedido.to_string(), sha.to_string()))
                .or_insert_with(|| Head {
                    order,
                    ..Head::default()
                })
        }
        for fact in facts {
            match &fact.kind {
                ReviewFactKind::Head(sha) => {
                    current.insert(fact.pedido.clone(), sha.clone());
                    let h = slot(&mut heads, &fact.pedido, sha);
                    h.registered = h.registered.or(fact.ts);
                }
                ReviewFactKind::Lens(r) => {
                    slot(&mut heads, &fact.pedido, &r.head).lenses.insert(
                        r.lente.clone(),
                        LensRun {
                            verdict: r.veredicto.clone(),
                            confidence: r.confidence,
                            at: fact.ts,
                        },
                    );
                }
                ReviewFactKind::HumanOk(sha) => slot(&mut heads, &fact.pedido, sha).human_ok = true,
                ReviewFactKind::Returned => {
                    if let (Some(v), Some(sha)) = (fact.voice, current.get(&fact.pedido)) {
                        let sha = sha.clone();
                        slot(&mut heads, &fact.pedido, &sha).returned_by.insert(v);
                    }
                }
                ReviewFactKind::Gate { head: sha, green } => {
                    let h = slot(&mut heads, &fact.pedido, sha);
                    h.red_after_ok |= h.human_ok && !*green;
                }
                ReviewFactKind::Merged => {
                    if let Some(sha) = current.get(&fact.pedido).cloned() {
                        slot(&mut heads, &fact.pedido, &sha).merged = true;
                    }
                }
            }
        }
        let mut comparables: Vec<Head> = heads.into_values().filter(Head::comparable).collect();
        comparables.sort_by_key(|h| h.order);
        let comparable = comparables.len();
        let heads: Vec<Head> = comparables
            .into_iter()
            .skip(comparable.saturating_sub(window))
            .collect();
        let mut lenses: Vec<String> = expected.to_vec();
        let seen: BTreeSet<&String> = heads.iter().flat_map(|h| h.lenses.keys()).collect();
        lenses.extend(seen.into_iter().filter(|l| !expected.contains(l)).cloned());
        let expected = if expected.is_empty() {
            lenses.clone()
        } else {
            expected.to_vec()
        };
        Report {
            comparable,
            window,
            lenses,
            heads,
            expected,
        }
    }

    /// Heads in the window.
    #[must_use]
    pub fn measured(&self) -> usize {
        self.heads.len()
    }

    /// Human returns (by `voice`, `None`: PM or PO) that `lens` (`None`: any
    /// lens) also returned. Only heads where the lens gave a verdict count:
    /// a fallen lens enters the fall rate, never the recall.
    #[must_use]
    pub fn recall(&self, voice: Option<Voice>, lens: Option<&str>) -> Ratio {
        let mut r = Ratio::default();
        for h in &self.heads {
            let returned = match voice {
                None => !h.returned_by.is_empty(),
                Some(v) => h.returned_by.contains(&v),
            };
            let verdicts = h.verdicts(lens);
            if returned && !verdicts.is_empty() {
                r.add(verdicts.contains(&"devuelve"));
            }
        }
        r
    }

    /// Lens returns over a head a human approved and that merged without a
    /// red after the approval.
    #[must_use]
    pub fn false_returns(&self, lens: Option<&str>) -> Ratio {
        let mut r = Ratio::default();
        for h in &self.heads {
            if h.verdicts(lens).contains(&"devuelve") {
                r.add(h.clean_ok());
            }
        }
        r
    }

    /// Lens runs that fell without a verdict.
    #[must_use]
    pub fn falls(&self, lens: Option<&str>) -> Ratio {
        let mut r = Ratio::default();
        for h in &self.heads {
            for run in h.runs(lens) {
                r.add(run.verdict.is_none());
            }
        }
        r
    }

    /// Share of the expected lenses that wrote a verdict, over the measured
    /// heads: each head counts its expected lenses, written or not. `lens`
    /// narrows it to one lens; `None` is the combined figure.
    #[must_use]
    pub fn written(&self, lens: Option<&str>) -> Ratio {
        let mut r = Ratio::default();
        for h in &self.heads {
            for l in self
                .expected
                .iter()
                .filter(|l| lens.is_none_or(|x| x == l.as_str()))
            {
                r.add(
                    h.lenses
                        .get(l.as_str())
                        .is_some_and(|run| run.verdict.is_some()),
                );
            }
        }
        r
    }

    /// Heads of the window where every expected lens wrote a verdict.
    #[must_use]
    pub fn complete_heads(&self) -> Ratio {
        let mut r = Ratio::default();
        for h in &self.heads {
            if self.expected.is_empty() {
                continue;
            }
            r.add(
                self.expected
                    .iter()
                    .all(|l| h.lenses.get(l).is_some_and(|run| run.verdict.is_some())),
            );
        }
        r
    }

    /// Confidence of the verdicts of `lens` (`None`: every lens).
    #[must_use]
    pub fn confidence(&self, lens: Option<&str>) -> BTreeMap<Confidence, usize> {
        let mut out = BTreeMap::new();
        for h in &self.heads {
            for run in h.runs(lens).filter(|r| r.verdict.is_some()) {
                *out.entry(run.confidence).or_insert(0) += 1;
            }
        }
        out
    }

    /// Minutes from the head's `PrAbierta` to the fact of `lens`, or to the
    /// last fact of a complete round (`None`: every expected lens has one).
    #[must_use]
    pub fn latency(&self, lens: Option<&str>) -> Vec<f64> {
        let mut out = Vec::new();
        for h in &self.heads {
            let Some(start) = h.registered else {
                continue;
            };
            let end = match lens {
                Some(l) => h.lenses.get(l).and_then(|r| r.at),
                None => {
                    let ats: Option<Vec<Ts>> = self
                        .expected
                        .iter()
                        .map(|l| h.lenses.get(l).and_then(|r| r.at))
                        .collect();
                    ats.and_then(|a| a.into_iter().map(|t| t.utc).max())
                        .map(|utc| Ts { utc, off: 0 })
                }
            };
            if let Some(end) = end {
                let minutes = (end.utc - start.utc) as f64 / 60.0;
                if minutes >= 0.0 {
                    out.push(minutes);
                }
            }
        }
        out
    }

    /// Oldest registration in the window.
    fn since(&self) -> String {
        self.heads
            .iter()
            .filter_map(|h| h.registered)
            .min_by_key(|t| t.utc)
            .map_or_else(|| SIN.to_string(), Ts::fecha)
    }

    /// `combinado X · <lens> Y · …` of one per-lens text.
    fn per_lens(&self, f: impl Fn(Option<&str>) -> String) -> String {
        let mut parts = vec![format!("combinado {}", f(None))];
        parts.extend(self.lenses.iter().map(|l| format!("{l} {}", f(Some(l)))));
        parts.join(" · ")
    }

    /// The exit criterion over the combined numbers: `cumple` only when
    /// every declared threshold has data and holds.
    #[must_use]
    pub fn criterion(&self, c: &CriterioRevisoresCfg) -> String {
        let mut checks: Vec<(String, bool)> = Vec::new();
        if let Some(min) = c.heads_min {
            let n = self.measured();
            checks.push((format!("heads {n} ≥ {min}"), n >= min));
        }
        let mut frac = |name: &str, r: Ratio, limit: Option<f64>, at_least: bool| {
            let Some(limit) = limit else {
                return;
            };
            let sign = if at_least { "≥" } else { "≤" };
            let goal = format!("{sign} {:.1} %", 100.0 * limit);
            match r.fraction() {
                Some(v) => {
                    let ok = if at_least { v >= limit } else { v <= limit };
                    checks.push((format!("{name} {:.1} % {goal}", 100.0 * v), ok));
                }
                None => checks.push((format!("{name} {SIN} {goal}"), false)),
            }
        };
        frac("caídas", self.falls(None), c.caidas_max, false);
        frac("recall", self.recall(None, None), c.recall_min, true);
        frac("falsas", self.false_returns(None), c.falsas_max, false);
        if checks.is_empty() {
            return format!("{SIN}: [revisores.criterio] sin umbrales");
        }
        let all = checks.iter().all(|(_, ok)| *ok);
        let detail: Vec<String> = checks
            .iter()
            .map(|(t, ok)| format!("{t} {}", if *ok { "cumple" } else { "no cumple" }))
            .collect();
        format!(
            "{} ({})",
            if all { "cumple" } else { "no cumple" },
            detail.join(" · ")
        )
    }
}

fn confidence_text(counts: &BTreeMap<Confidence, usize>) -> String {
    [Confidence::High, Confidence::Medium, Confidence::Low]
        .iter()
        .map(|c| format!("{} {}", c.as_str(), counts.get(c).copied().unwrap_or(0)))
        .collect::<Vec<_>>()
        .join("/")
}

/// The rows of measure 13, each with its source and denominator.
#[must_use]
pub fn measures(f: &Fuente) -> Vec<Medida> {
    let row = |nombre: &str, valor: String, denominador: String, desde: String| Medida {
        nombre: nombre.to_string(),
        valor,
        fuente: SOURCE.to_string(),
        denominador,
        desde,
    };
    if !f.db {
        return vec![row(
            "13. Revisores",
            format!("{SIN}: sin inbox/.relay/eventos.db"),
            SIN.to_string(),
            SIN.to_string(),
        )];
    }
    let expected = f
        .cfg
        .as_ref()
        .map(RevisoresCfg::vigentes)
        .unwrap_or_default();
    let window = f
        .cfg
        .as_ref()
        .and_then(|c| c.ventana)
        .unwrap_or(DEFAULT_WINDOW);
    let r = Report::build(&f.facts, &expected, window);
    let since = r.since();
    let returns = "devoluciones humanas del head con veredicto de la lente \
                   (una caída no cuenta; combinado: alguna lente con veredicto)";
    let mut rows = vec![
        row(
            "13a. Revisores: heads comparables",
            format!("{} medidos de {} comparables", r.measured(), r.comparable),
            format!(
                "últimos {window} heads con un hecho de lente y una voz humana \
                 (Devuelto de PM/PO o RevisionPm) sobre el mismo head"
            ),
            since.clone(),
        ),
        row(
            "13b. Revisores: recall (PM+PO)",
            r.per_lens(|l| r.recall(None, l).percent()),
            returns.to_string(),
            since.clone(),
        ),
        row(
            "13c. Revisores: recall PM",
            r.per_lens(|l| r.recall(Some(Voice::Pm), l).percent()),
            format!("{returns}; solo Devuelto de un PM"),
            since.clone(),
        ),
        row(
            "13d. Revisores: recall PO",
            r.per_lens(|l| r.recall(Some(Voice::Po), l).percent()),
            format!("{returns}; solo Devuelto del PO"),
            since.clone(),
        ),
        row(
            "13e. Revisores: devoluciones falsas",
            r.per_lens(|l| r.false_returns(l).percent()),
            "devuelve de la lente; falsa: RevisionPm sin Devuelto humano, Mergeada y sin \
             gate rojo tras el ok"
                .to_string(),
            since.clone(),
        ),
        row(
            "13f. Revisores: caídas",
            r.per_lens(|l| r.falls(l).percent()),
            "corridas de lente (Revisado + RevisionCaida) en los heads medidos".to_string(),
            since.clone(),
        ),
        row(
            "13g. Revisores: confianza",
            r.per_lens(|l| confidence_text(&r.confidence(l))),
            "veredictos (Revisado) en los heads medidos; sin confianza cuenta low".to_string(),
            since.clone(),
        ),
        row(
            "13h. Revisores: latencia registro → ronda",
            r.per_lens(|l| p50_p90(&r.latency(l), Unidad::Minutos)),
            "PrAbierta del head → hecho de la lente; combinado: ronda completa (todas las \
             lentes de [revisores])"
                .to_string(),
            since.clone(),
        ),
        row(
            "13j. Revisores: veredicto escrito por head",
            format!(
                "{} · heads completos {}",
                r.per_lens(|l| r.written(l).percent()),
                r.complete_heads().percent()
            ),
            "pares esperados (head medido, lente de [revisores]), con Revisado o sin él; \
             completo: heads medidos, con veredicto de todas sus lentes o sin él"
                .to_string(),
            since.clone(),
        ),
    ];
    let criterion = match f.cfg.as_ref().and_then(|c| c.criterio.as_ref()) {
        Some(c) => r.criterion(c),
        None => format!("{SIN}: [revisores.criterio] no declarado"),
    };
    rows.push(row(
        "13i. Revisores: criterio de salida",
        criterion,
        "umbrales de [revisores.criterio] sobre los números combinados (recall PM+PO)".to_string(),
        since,
    ));
    rows
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use relay_log::consultas::Revision;

    fn at(minute: i64) -> Option<Ts> {
        Some(Ts {
            utc: 1_800_000_000 + minute * 60,
            off: 0,
        })
    }

    fn fact(pedido: &str, voice: Option<Voice>, minute: i64, kind: ReviewFactKind) -> Fact {
        Fact {
            pedido: pedido.to_string(),
            ts: at(minute),
            voice,
            kind,
        }
    }

    fn opened(pedido: &str, head: &str) -> Fact {
        fact(pedido, None, 0, ReviewFactKind::Head(head.into()))
    }

    fn lens(pedido: &str, head: &str, name: &str, verdict: Option<&str>, minute: i64) -> Fact {
        fact(
            pedido,
            None,
            minute,
            ReviewFactKind::Lens(Revision {
                pedido: pedido.into(),
                head: head.into(),
                lente: name.into(),
                veredicto: verdict.map(str::to_string),
                n_hallazgos: 0,
                motivo: verdict.is_none().then(|| "timeout".to_string()),
                confidence: Confidence::High,
                n_blocking: 0,
                ts: "2026-12-19T00:00:00Z".into(),
            }),
        )
    }

    fn returned(pedido: &str, voice: Voice) -> Fact {
        fact(pedido, Some(voice), 30, ReviewFactKind::Returned)
    }

    fn human_ok(pedido: &str, head: &str) -> Fact {
        fact(
            pedido,
            Some(Voice::Pm),
            30,
            ReviewFactKind::HumanOk(head.into()),
        )
    }

    fn lenses() -> Vec<String> {
        vec!["inverso".into(), "comportamiento".into()]
    }

    // (a) Three heads: the humans return two, the lenses return one of
    // those two → recall 0.5.
    #[test]
    fn recall_counts_human_returns_some_lens_also_returned() {
        let facts = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", Some("devuelve"), 5),
            returned("A", Voice::Pm),
            opened("B", "b1"),
            lens("B", "b1", "inverso", Some("ok"), 5),
            returned("B", Voice::Pm),
            opened("C", "c1"),
            lens("C", "c1", "inverso", Some("ok"), 5),
            human_ok("C", "c1"),
        ];
        let r = Report::build(&facts, &lenses(), 50);
        assert_eq!(r.measured(), 3);
        assert_eq!(r.recall(None, None), Ratio { part: 1, total: 2 });
        assert_eq!(r.recall(None, None).fraction(), Some(0.5));
        assert_eq!(r.recall(None, Some("inverso")), Ratio { part: 1, total: 2 });
    }

    // (b) A lens `devuelve` over a head the human approved and that merged
    // green counts as a false return; a red after the ok does not.
    #[test]
    fn a_lens_return_over_a_clean_human_ok_is_false() {
        let mut facts = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", Some("devuelve"), 5),
            human_ok("A", "a1"),
            fact(
                "A",
                None,
                40,
                ReviewFactKind::Gate {
                    head: "a1".into(),
                    green: true,
                },
            ),
            fact("A", None, 41, ReviewFactKind::Merged),
        ];
        let r = Report::build(&facts, &lenses(), 50);
        assert_eq!(r.false_returns(None), Ratio { part: 1, total: 1 });
        assert_eq!(
            r.false_returns(Some("inverso")),
            Ratio { part: 1, total: 1 }
        );
        facts.insert(
            3,
            fact(
                "A",
                None,
                35,
                ReviewFactKind::Gate {
                    head: "a1".into(),
                    green: false,
                },
            ),
        );
        let r = Report::build(&facts, &lenses(), 50);
        assert_eq!(r.false_returns(None), Ratio { part: 0, total: 1 });
    }

    // (c) A fallen lens enters the fall rate and not the recall.
    #[test]
    fn a_fallen_lens_counts_in_falls_not_in_recall() {
        let facts = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", Some("devuelve"), 5),
            lens("A", "a1", "comportamiento", None, 6),
            returned("A", Voice::Po),
        ];
        let r = Report::build(&facts, &lenses(), 50);
        assert_eq!(r.falls(Some("comportamiento")), Ratio { part: 1, total: 1 });
        assert_eq!(r.falls(None), Ratio { part: 1, total: 2 });
        assert_eq!(r.recall(None, Some("comportamiento")), Ratio::default());
        assert_eq!(r.recall(None, None), Ratio { part: 1, total: 1 });
    }

    // (d) The PO's `Devuelto` and the PM's are counted apart; a `Devuelto`
    // without a human voice (the launcher, the motor) is no human return.
    #[test]
    fn po_and_pm_returns_are_counted_apart() {
        let facts = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", Some("devuelve"), 5),
            returned("A", Voice::Pm),
            opened("B", "b1"),
            lens("B", "b1", "inverso", Some("ok"), 5),
            returned("B", Voice::Po),
            opened("C", "c1"),
            lens("C", "c1", "inverso", Some("ok"), 5),
            fact("C", None, 30, ReviewFactKind::Returned),
        ];
        let r = Report::build(&facts, &lenses(), 50);
        assert_eq!(r.recall(Some(Voice::Pm), None), Ratio { part: 1, total: 1 });
        assert_eq!(r.recall(Some(Voice::Po), None), Ratio { part: 0, total: 1 });
        assert_eq!(r.recall(None, None), Ratio { part: 1, total: 2 });
        assert_eq!(r.measured(), 2, "a machine return is not comparable");
    }

    // The window keeps the last N comparable heads, the return lands on the
    // head current when it was recorded, and the latency of a round waits
    // for every configured lens.
    #[test]
    fn window_head_placement_and_round_latency() {
        let facts = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", Some("ok"), 5),
            lens("A", "a1", "comportamiento", Some("ok"), 9),
            opened("A", "a2"),
            lens("A", "a2", "inverso", Some("devuelve"), 4),
            returned("A", Voice::Pm),
            human_ok("A", "a1"),
        ];
        let r = Report::build(&facts, &lenses(), 50);
        assert_eq!(r.measured(), 2);
        assert_eq!(r.recall(None, None), Ratio { part: 1, total: 1 });
        assert_eq!(r.latency(None), vec![9.0], "a2 has no complete round");
        assert_eq!(r.latency(Some("inverso")), vec![5.0, 4.0]);
        let r = Report::build(&facts, &lenses(), 1);
        assert_eq!((r.measured(), r.comparable), (1, 2));
        assert_eq!(r.recall(None, None), Ratio { part: 1, total: 1 });
    }

    #[test]
    fn the_criterion_reads_its_thresholds_and_needs_data() {
        let facts = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", Some("devuelve"), 5),
            returned("A", Voice::Pm),
        ];
        let r = Report::build(&facts, &lenses(), 50);
        let c = CriterioRevisoresCfg {
            heads_min: Some(1),
            caidas_max: Some(0.05),
            recall_min: Some(0.9),
            falsas_max: None,
        };
        assert!(r.criterion(&c).starts_with("cumple"), "{}", r.criterion(&c));
        let c = CriterioRevisoresCfg {
            heads_min: Some(50),
            falsas_max: Some(0.2),
            ..c
        };
        let texto = r.criterion(&c);
        assert!(texto.starts_with("no cumple"), "{texto}");
        assert!(texto.contains("heads 1 ≥ 50 no cumple"), "{texto}");
        assert!(texto.contains("falsas 0.0 % ≤ 20.0 % cumple"), "{texto}");
        // A threshold without data never holds.
        let caida = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", None, 5),
            returned("A", Voice::Pm),
        ];
        let texto = Report::build(&caida, &lenses(), 50).criterion(&c);
        assert!(
            texto.contains(&format!("recall {SIN} ≥ 90.0 % no cumple")),
            "{texto}"
        );
    }

    #[test]
    fn rows_name_source_and_denominator() {
        let f = Fuente {
            facts: vec![
                opened("A", "a1"),
                lens("A", "a1", "inverso", Some("devuelve"), 5),
                returned("A", Voice::Pm),
            ],
            cfg: Some(RevisoresCfg {
                n: 2,
                lentes: lenses(),
                ..RevisoresCfg::default()
            }),
            db: true,
        };
        let rows = measures(&f);
        assert_eq!(rows.len(), 10);
        assert!(rows
            .iter()
            .all(|m| !m.fuente.is_empty() && !m.denominador.is_empty()));
        assert!(
            rows[1].valor.starts_with("combinado 100.0 % (1/1)"),
            "{}",
            rows[1].valor
        );
        assert!(rows[8].valor.contains("50.0 % (1/2)"), "{}", rows[8].valor);
        assert!(rows[9].valor.contains("no declarado"), "{}", rows[9].valor);
        let vacia = measures(&Fuente::default());
        assert_eq!(vacia.len(), 1);
    }

    // The verdict-written share counts every expected lens of each measured
    // head, written or not, and the heads where all of them wrote.
    #[test]
    fn written_share_counts_expected_lenses_per_head() {
        let facts = vec![
            opened("A", "a1"),
            lens("A", "a1", "inverso", Some("ok"), 5),
            lens("A", "a1", "comportamiento", Some("devuelve"), 6),
            human_ok("A", "a1"),
            opened("B", "b1"),
            lens("B", "b1", "inverso", None, 5),
            human_ok("B", "b1"),
        ];
        let r = Report::build(&facts, &lenses(), 50);
        assert_eq!(r.measured(), 2);
        assert_eq!(r.written(None), Ratio { part: 2, total: 4 });
        assert_eq!(r.written(Some("inverso")), Ratio { part: 1, total: 2 });
        assert_eq!(r.complete_heads(), Ratio { part: 1, total: 2 });
    }
}
