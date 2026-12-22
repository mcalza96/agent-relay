#![forbid(unsafe_code)]
//! Engine test doubles: a single [`FakeWorld`] for the rules.
//!
//! Each test overrides only the field it looks at
//! (`FakeWorld { red: true, ..Default::default() }`); defaults are neutral,
//! so a freshly created world triggers no rule.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use relay_engine::avanzar::Falla;
use relay_engine::reglas::Mundo;

/// Fake world for the rules: one answer per field.
pub struct FakeWorld {
    /// argv prefix → `relay` answer (no match, `Ok("")`).
    pub responses: Vec<(String, Result<String, Falla>)>,
    /// Calls made by the rules, in order.
    pub calls: Vec<String>,
    /// Answer of `sesion_viva`.
    pub alive: bool,
    /// Answer of `dev_ocioso`; `None` when the dev is not alive.
    pub idle: Option<bool>,
    /// Stop timeout, seconds.
    pub stop_timeout_s: f64,
    /// Gate timeout, seconds.
    pub gate_timeout_s: f64,
    /// Close-after-delivery timeout, seconds.
    pub close_timeout_s: f64,
    /// Quiet-PR timeout, seconds; `None` leaves the trait's.
    pub quiet_timeout_s: Option<f64>,
    /// Answer of `existe`.
    pub exists: bool,
    /// Ticket cell in STATUS.
    pub row: Option<String>,
    /// PR conversation; `None` rejects it.
    pub conversation: Option<(Value, Value)>,
    /// How many times the conversation was asked for.
    pub reads: Cell<u32>,
    /// Whether the PR is open; `None` when the forge does not know.
    pub open: Option<bool>,
    /// Single listing of the project's open PRs; `None` leaves the default.
    pub open_prs: Option<BTreeSet<u64>>,
    /// How many times the single listing was asked for.
    pub listings: Cell<usize>,
    /// Real PR head.
    pub head: Option<String>,
    /// Signature rows.
    pub signatures: Vec<Value>,
    /// Gate book rows; `None` like an unreadable book.
    pub gates: Option<Vec<Value>>,
    /// Merge tree with main.
    pub tree: Option<String>,
    /// Scripted answer of `commit_contained_in`; unscripted reads as
    /// contained, which (like every default here) triggers no push.
    pub contained: Option<Result<bool, Falla>>,
    /// `(pr, sha)` of `asegurar`.
    pub secured: Option<(u64, String)>,
    /// Comments written on the PR.
    pub comments: Vec<String>,
    /// Closed PRs.
    pub closed: Vec<u64>,
    /// Stops requested from `detener_dev`.
    pub stopped: Cell<u32>,
    /// The forge rejects the close.
    pub close_fails: bool,
    /// PRs the forge had already merged when closing.
    pub merged: BTreeSet<u64>,
    /// Authorization granted; `None` blows up if a rule asks for it.
    pub granted: Option<Option<String>>,
    /// Answer of `trabajo_en_disco`.
    pub work: bool,
    /// Answer of `recent_activity`.
    pub activity: bool,
    /// Answer of `reintentos_auto` (deaths already spent for the cause).
    pub auto_retries: u32,
    /// Answer of `gate_rojo`.
    pub red: bool,
    /// Answer of `gate_verde`.
    pub green: bool,
    /// Answer of `firmado_pr`.
    pub signed: bool,
    /// Answer of `merge_en_cola`.
    pub queued: bool,
    /// Answer of `espera_firma` (the head's lens round); `None` reads as no
    /// round to wait for.
    pub espera: Option<relay_engine::revisores::EsperaPr>,
    /// Heads whose diff with main is empty; `None` leaves `diff_vacio` at `None`.
    pub empty_diff: Option<BTreeSet<String>>,
    /// Was the session consulted? (a test proves it is not)
    pub session_checked: Cell<bool>,
}

impl Default for FakeWorld {
    fn default() -> Self {
        Self {
            responses: Vec::new(),
            calls: Vec::new(),
            alive: false,
            idle: None,
            stop_timeout_s: 1800.0,
            gate_timeout_s: 900.0,
            close_timeout_s: relay_config::topes::Topes::default().cierre_entrega_s,
            quiet_timeout_s: None,
            exists: true,
            row: None,
            conversation: None,
            reads: Cell::new(0),
            open: None,
            open_prs: None,
            listings: Cell::new(0),
            head: None,
            signatures: Vec::new(),
            gates: None,
            tree: None,
            contained: None,
            secured: None,
            comments: Vec::new(),
            closed: Vec::new(),
            stopped: Cell::new(0),
            close_fails: false,
            merged: BTreeSet::new(),
            granted: None,
            work: false,
            activity: false,
            auto_retries: 0,
            red: false,
            green: false,
            signed: false,
            queued: false,
            espera: None,
            empty_diff: None,
            session_checked: Cell::new(false),
        }
    }
}

impl Mundo for FakeWorld {
    fn relay(&mut self, args: &[&str]) -> Result<String, Falla> {
        let line = args.join(" ");
        self.calls.push(line.clone());
        self.responses
            .iter()
            .find(|(p, _)| line.starts_with(p.as_str()))
            .map_or(Ok(String::new()), |(_, r)| r.clone())
    }
    fn sesion_viva(&self, _data: &Value) -> bool {
        self.session_checked.set(true);
        self.alive
    }
    fn dev_ocioso(&self, _data: &Value) -> Option<bool> {
        self.idle
    }
    fn tope_detenido_s(&self, _p: &str) -> f64 {
        self.stop_timeout_s
    }
    fn tope_gate_s(&self, _p: &str) -> f64 {
        self.gate_timeout_s
    }
    fn tope_cierre_s(&self, _p: &str) -> f64 {
        self.close_timeout_s
    }
    fn detener_dev(&self, _id: &str, _data: &Value) -> Result<(), String> {
        self.stopped.set(self.stopped.get() + 1);
        Ok(())
    }
    fn tope_quieta_s(&self, _p: &str) -> f64 {
        self.quiet_timeout_s.unwrap_or_else(|| {
            relay_engine_base::pr_quieta::tope_s(relay_engine_base::pr_quieta::DEFAULT_QUIETA_MIN)
        })
    }
    fn existe(&self, _d: &str) -> bool {
        self.exists
    }
    fn estado_fila(&self, _e: &Value) -> Option<String> {
        self.row.clone()
    }
    fn conversacion(&self, _p: &str, _n: &str, _pr: u64) -> Result<(Value, Value), Falla> {
        self.reads.set(self.reads.get() + 1);
        self.conversation
            .clone()
            .ok_or_else(|| Falla::Error("no data".into()))
    }
    fn pr_abierta(&self, _p: &str, _pr: u64) -> Option<bool> {
        self.open
    }
    fn prs_abiertas(&self, _p: &str) -> Option<BTreeSet<u64>> {
        self.listings.set(self.listings.get() + 1);
        self.open_prs.clone()
    }
    fn head_real(&self, _p: &str, _pr: u64) -> Result<String, Falla> {
        self.head
            .clone()
            .ok_or_else(|| Falla::Error("no head".into()))
    }
    fn firmas(&self) -> Vec<Value> {
        self.signatures.clone()
    }
    fn filas_gate(&self, _p: &str) -> Option<Vec<Value>> {
        self.gates.clone()
    }
    fn arbol_de_main(&self, _p: &str, _h: &str) -> Option<String> {
        self.tree.clone()
    }
    fn commit_contained_in(&self, _p: &str, _commit: &str, _head: &str) -> Result<bool, Falla> {
        self.contained.clone().unwrap_or(Ok(true))
    }
    fn asegurar(&mut self, name: &str, _r: &[(String, Value)]) -> Result<(u64, String), Falla> {
        self.calls.push(format!("asegurar {name}"));
        self.secured
            .clone()
            .ok_or_else(|| Falla::Error("no PR".into()))
    }
    fn comentar(&mut self, _p: &str, _pr: u64, text: &str) -> Result<(), Falla> {
        self.comments.push(text.into());
        Ok(())
    }
    fn cerrar_pr(&mut self, _p: &str, pr: u64, comment: &str) -> Result<(), String> {
        self.closed.push(pr);
        self.comments.push(comment.into());
        if self.close_fails {
            return Err("gh: red caída".into());
        }
        Ok(())
    }
    fn retirar_pr(&mut self, p: &str, pr: u64, comment: &str) -> Result<bool, String> {
        if self.merged.contains(&pr) {
            return Ok(false);
        }
        self.cerrar_pr(p, pr, comment).map(|()| true)
    }
    fn trabajo_en_disco(&self, _entry: &Value, _data: &Value) -> bool {
        self.work
    }
    fn recent_activity(&self, _entry: &Value, _data: &Value) -> bool {
        self.activity
    }
    fn reintentos_auto(&self, _ticket: &str, _causa: &str) -> u32 {
        self.auto_retries
    }
    fn gate_rojo(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.red
    }
    fn merge_en_cola(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.queued
    }
    fn espera_firma(
        &self,
        _p: &str,
        _pr: u64,
        _head: &str,
        _ahora: f64,
    ) -> Option<relay_engine::revisores::EsperaPr> {
        self.espera.clone()
    }
    fn gate_verde(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.green
    }
    fn firmado_pr(&self, _pr: u64, _head: &str) -> bool {
        self.signed
    }
    fn diff_vacio(&self, _p: &str, head: &str) -> Option<bool> {
        self.empty_diff.as_ref().map(|heads| heads.contains(head))
    }
    fn autorizacion_concedida(
        &mut self,
        _inbox: &Path,
        kind: &str,
        head: &str,
        _pr: Option<u64>,
    ) -> Option<String> {
        self.calls
            .push(format!("autorizacion_concedida {kind} {head}"));
        match &self.granted {
            Some(granted) => granted.clone(),
            None => panic!("authorization not scripted: set granted on FakeWorld"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FakeWorld;
    use relay_engine::reglas::Mundo;

    /// A freshly created world triggers no rule: every query that turns an
    /// answer on stays neutral (false or `None`).
    #[test]
    fn default_world_triggers_no_rule() {
        let m = FakeWorld::default();
        let data = serde_json::json!({});
        assert!(!m.sesion_viva(&data));
        assert_eq!(m.dev_ocioso(&data), None);
        assert_eq!(m.stopped.get(), 0);
        assert!(m.existe("/any"));
        assert_eq!(m.estado_fila(&data), None);
        assert_eq!(m.pr_abierta("/p", 1), None);
        assert_eq!(m.prs_abiertas("/p"), None);
        assert_eq!(m.filas_gate("/p"), None);
        assert_eq!(m.arbol_de_main("/p", "h"), None);
        assert_eq!(m.commit_contained_in("/p", "c", "h"), Ok(true));
        assert_eq!(m.diff_vacio("/p", "h"), None);
        assert!(!m.gate_rojo("/p", 1, "h"));
        assert!(!m.gate_verde("/p", 1, "h"));
        assert!(!m.firmado_pr(1, "h"));
        assert!(!m.merge_en_cola("/p", 1, "h"));
        assert!(!m.trabajo_en_disco(&data, &data));
        assert!(!m.recent_activity(&data, &data));
        assert_eq!(m.tope_detenido_s("/p"), 1800.0);
        assert_eq!(m.tope_gate_s("/p"), 900.0);
        assert!(m.firmas().is_empty());
        assert_eq!(m.reads.get(), 0);
    }
}
