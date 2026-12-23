//! Which waiting merge rows may share a batch (MERGE-EN-LOTE): the ones the
//! single path would merge on their own turn.
//!
//! The single path asks for no signature at the turn: the approval was
//! decided when the row was queued, and it stands while the orders stay in
//! `EnColaMerge`. This reads that same fact
//! ([`relay_engine_entrega::merge_encolar::todos_encolados`]) and the same
//! veto, so a signature, the reviewers' approval and the PO's away row count
//! alike. Doubt never joins: an unreadable fact leaves the row out of the
//! batch, with its own turn intact.
#![forbid(unsafe_code)]

use relay_engine_entrega::merge_encolar::{es_away, todos_encolados};
use relay_engine_motor::cola_puertas::{anotar_ci, decidir_ci, root_of, Place};
use relay_gate::cola::{head_de, Entrada};
use relay_gate::{cola_reintento, delivery};
use relay_git::arbol::{Git, GitCli};
use serde_json::Value;
use std::path::Path;

/// What every row of one batch is checked against.
pub(crate) struct Admission<'a> {
    pub(crate) place: &'a Place,
    /// The main the batch is built from.
    pub(crate) base: &'a str,
    pub(crate) forge: &'a dyn relay_core::GitHub,
    /// Epoch seconds of the turn.
    pub(crate) now: f64,
}

impl Admission<'_> {
    /// Whether `fila` may join: due, approved, not vetoed, its gate keys
    /// under its own seal, and its PR still open at the row's head. The
    /// forge is asked last, only for a row that passed everything local.
    pub(crate) fn admits(&self, fila: &Entrada) -> bool {
        let (Some(pr), Some(head)) = (fila.pr, head_de(fila).filter(|h| !h.is_empty())) else {
            return false;
        };
        // One veto, one close and one verdict store serve the whole batch.
        root_of(fila).as_deref() == Some(self.place.root.as_path())
            && cola_reintento::debida(fila, self.now)
            && self.approved(fila, pr, head)
            && self.place.veto(pr, &fila.id).is_none()
            && self.gate_keys_allowed(fila, head)
            && self.open_at(pr, head)
            && self.ci_pasa(fila, head)
    }

    /// The approval the row was queued on. An away row stands on the owner's
    /// window, so the window must still be open; it may name no order.
    fn approved(&self, fila: &Entrada, pr: u64, head: &str) -> bool {
        let root = &self.place.root;
        if !es_away(fila.resto.get("origen")) {
            return todos_encolados(root, pr, head);
        }
        crate::away::ventana_hasta(&root.to_string_lossy(), self.now as i64).is_some()
            && (todos_encolados(root, pr, head) || no_orders(root, pr))
    }

    /// The lock rule over what this PR changes, under the row's own seal. A
    /// head git cannot resolve is refused first: its config would read as
    /// the checkout's, that is, as unchanged.
    fn gate_keys_allowed(&self, fila: &Entrada, head: &str) -> bool {
        let project = &self.place.project;
        let seal = fila.resto.get("candados_ok").and_then(Value::as_str);
        GitCli
            .correr(
                project,
                &["rev-parse", "--verify", &format!("{head}^{{commit}}")],
            )
            .is_ok()
            && matches!(
                delivery::rechazo_candado_pr(&GitCli, project, self.base, head, seal),
                Ok(None)
            )
    }

    /// The one forge-check decision (MERGE-ESPERA-CI), asked last like the
    /// forge itself: a waiting or red row never joins the batch (its own
    /// turn decides it in the single path); green, inherited red and an
    /// expired wait join, with the motive recorded on the row.
    fn ci_pasa(&self, fila: &Entrada, head: &str) -> bool {
        let desde = fila.resto.get("ci_espera_desde").and_then(Value::as_f64);
        let decision = decidir_ci(
            self.forge,
            &self.place.project,
            head,
            self.base,
            desde,
            self.now,
        );
        anotar_ci(self.place, fila, &decision, self.now);
        decision.sigue()
    }

    fn open_at(&self, pr: u64, head: &str) -> bool {
        self.place.project.to_str().is_some_and(|repo| {
            relay_git::github::pulls::vista(self.forge, repo, pr)
                .is_ok_and(|v| v.abierta && v.head.as_str() == head)
        })
    }
}

/// Whether the log itself says PR `pr` has no order; a failed read is not that.
fn no_orders(root: &Path, pr: u64) -> bool {
    let Ok(pr) = i64::try_from(pr) else {
        return false;
    };
    relay_log::connect_if_present(&relay_log::ruta_db(root))
        .is_some_and(|base| relay_log::pedidos_de_pr(&base, pr).is_ok_and(|ids| ids.is_empty()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use relay_core::evento::{ApprovalSource, Evento};
    use relay_core::ids::{NumeroPr, PedidoId, Sha};
    use relay_core::testkit::{git, github::FakeGitHub};
    use relay_engine_entrega::cohorte_eventos::{aprobar_por_ventana, registrar_pedidos};
    use relay_gate::cola;
    use serde_json::json;

    const EN: &str = "2026-12-22T00:00:00Z";
    const NOW: f64 = 1_798_000_000.0;
    const CONFIG: &str = ".agent-relay/proyecto.toml";

    /// A project with real commits, an inbox with real events and a scripted
    /// forge.
    struct World {
        _tmp: tempfile::TempDir,
        place: Place,
        base: String,
        forge: FakeGitHub,
        filas: Vec<Entrada>,
    }

    impl World {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let project = tmp.path().join("app");
            let gestion = tmp.path().join("gestion");
            let root = gestion.join("inbox");
            std::fs::create_dir_all(root.join(".lanzar")).unwrap();
            git::init(&project, "f.txt", "base\n").unwrap();
            std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
            let base = git::commit_file(&project, CONFIG, "gate = [\"true\"]\n", "config").unwrap();
            relay_log::conectar(&relay_log::ruta_db(&root)).unwrap();
            World {
                place: Place {
                    project,
                    gestion,
                    root,
                    tool: tmp.path().to_path_buf(),
                    disco: relay_gate::tree::Disco::default(),
                },
                _tmp: tmp,
                base,
                forge: FakeGitHub::default()
                    .with("repo visto", Ok("o/a"))
                    .with("repo view", Ok("o/a")),
                filas: Vec::new(),
            }
        }

        fn forge_says(&mut self, pr: u64, state: &str, head: &str) {
            let view = json!({"state": state, "merged": false, "head": {"sha": head}});
            self.forge
                .responses
                .insert(format!("api repos/o/a/pulls/{pr}"), Ok(view.to_string()));
        }

        /// A PR that changes `file`, open on the forge; returns its head.
        fn pr(&mut self, pr: u64, file: &str, content: &str) -> String {
            let project = self.place.project.clone();
            git::branch(&project, &format!("pr-{pr}")).unwrap();
            let head = git::commit_file(&project, file, content, "change").unwrap();
            git::checkout(&project, "main").unwrap();
            self.forge_says(pr, "open", &head);
            head
        }

        /// The waiting merge row of `pr` at `head`.
        fn row(&mut self, pr: u64, head: &str, extra: Value) -> String {
            let mut fila = json!({
                "id": format!("G-{pr}"), "seq": pr, "tipo": "merge", "pr": pr, "head": head,
                "estado": "encolado", "encolado_ts": pr as f64,
                "project": self.place.project, "root": self.place.root,
            });
            fila.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            self.filas.push(serde_json::from_value(fila).unwrap());
            cola_io_write(&self.place.gestion, &self.filas);
            format!("G-{pr}")
        }

        /// The delivered order `id` of `pr`, open at `head`.
        fn order(&self, id: &str, pr: u64, head: &str) {
            let root = &self.place.root;
            let mut base = relay_log::conectar(&relay_log::ruta_db(root)).unwrap();
            let pid = PedidoId::nuevo(id).unwrap();
            let doc = json!({"id": id, "pr": pr, "status": "delivered", "commit": head});
            relay_log::importar_recibo(
                &mut base,
                root,
                &pid,
                &doc,
                EN,
                "test",
                relay_log::Origen::numerado(format!("t/{id}")),
            )
            .unwrap();
            drop(base);
            self.record(id, |pedido, actor, en| Evento::PrAbierta {
                pedido,
                pr: NumeroPr::nuevo(pr).unwrap(),
                head: Sha::nuevo(head).unwrap(),
                actor,
                en,
            });
        }

        fn record(
            &self,
            id: &str,
            fact: impl Fn(PedidoId, relay_core::evento::Actor, relay_core::evento::Instante) -> Evento,
        ) {
            registrar_pedidos(&self.place.root, &[id.to_string()], "PO", EN, fact).unwrap();
        }

        fn approve(&self, id: &str, head: &str, source: ApprovalSource) {
            self.record(id, |pedido, actor, en| Evento::Approved {
                pedido,
                head: Sha::nuevo(head).unwrap(),
                source,
                actor,
                en,
                harness: None,
                sesion: None,
                nota: None,
                sin_revisores: None,
            });
        }

        fn enqueue(&self, id: &str) {
            self.record(id, |pedido, actor, en| Evento::EncoladaMerge {
                pedido,
                actor,
                en,
            });
        }

        /// A PR approved by `source` and queued, like `mergear` leaves it.
        fn approved_pr(&mut self, pr: u64, source: ApprovalSource) -> String {
            let head = self.pr(pr, &format!("{pr}.txt"), "x\n");
            let id = format!("T-{pr}");
            self.order(&id, pr, &head);
            self.approve(&id, &head, source);
            self.enqueue(&id);
            self.row(pr, &head, json!({"origen": {"request_id": id, "pr": pr}}))
        }

        /// The PO's own PR, queued by `relay away merge`.
        fn away_pr(&mut self, pr: u64) -> String {
            let head = self.pr(pr, &format!("{pr}.txt"), "x\n");
            let id = format!("PO-{pr}");
            self.order(&id, pr, &head);
            aprobar_por_ventana(&self.place.root, pr, &head, "PO", EN).unwrap();
            self.enqueue(&id);
            self.row(pr, &head, json!({"origen": {"away": true, "pr": pr}}))
        }

        fn open_window(&self) {
            crate::away::abrir_ventana(
                &self.place.root.to_string_lossy(),
                "23:59",
                &crate::away::Reloj {
                    epoch: NOW as i64,
                    offset: 0,
                },
            )
            .unwrap();
        }

        /// Declare `[merge_ci]` requiring `demo-ci` on a new base commit.
        fn activar_ci(&mut self) {
            let project = self.place.project.clone();
            self.base = git::commit_file(
                &project,
                CONFIG,
                "gate = [\"true\"]\n[merge_ci]\nchecks = [\"demo-ci\"]\n",
                "ci",
            )
            .unwrap();
        }

        /// The forge reports one `demo-ci` run on `sha`.
        fn forge_ci(&mut self, sha: &str, estado: &str, conclusion: Option<&str>) {
            let runs = json!([{
                "name": "demo-ci", "status": estado, "conclusion": conclusion,
                "html_url": "https://forge.example/runs/demo-ci",
                "started_at": "2026-12-23T00:00:00Z",
            }]);
            self.forge.responses.insert(
                format!("api repos/o/a/commits/{sha}/check-runs?per_page=100"),
                Ok(json!({"check_runs": runs}).to_string()),
            );
        }

        fn fila_en_cola(&self, id: &str) -> Entrada {
            relay_gate::cola_io::leer(&self.place.gestion)
                .unwrap()
                .into_iter()
                .find(|f| f.id == id)
                .unwrap()
        }

        /// The batch the row `lider` leads, `later` seconds after [`NOW`].
        fn batch(&self, lider: &str, later: f64) -> Vec<String> {
            let admission = Admission {
                place: &self.place,
                base: &self.base,
                forge: &self.forge,
                now: NOW + later,
            };
            cola::lote_candidatos(&self.filas, lider, &|f| admission.admits(f), 4)
        }
    }

    fn cola_io_write(gestion: &Path, filas: &[Entrada]) {
        relay_gate::cola_io::con_bloqueo(gestion, || relay_gate::cola_io::escribir(gestion, filas))
            .unwrap();
    }

    /// Signed, reviewers-approved and the PO's own away PR: one batch. With
    /// the window closed only the away row stays out.
    #[test]
    fn signed_away_and_lens_approved_rows_share_one_batch() {
        let mut w = World::new();
        let signed = w.approved_pr(1, ApprovalSource::Supervisor);
        let away = w.away_pr(2);
        let lenses = w.approved_pr(3, ApprovalSource::Reviewers);
        assert_eq!(
            w.batch(&signed, 0.0),
            [signed.clone(), lenses.clone()],
            "no window was ever opened"
        );
        w.open_window();
        assert_eq!(
            w.batch(&signed, 0.0),
            [signed.clone(), away.clone(), lenses.clone()]
        );
        assert_eq!(w.batch(&signed, 90_000.0), [signed, lenses]);
        assert!(
            w.batch(&away, 90_000.0).is_empty(),
            "an away leader past its window leads no batch"
        );
    }

    /// An away row over a PR without any order stands on the window alone.
    #[test]
    fn an_away_row_without_orders_joins_only_with_the_window_open() {
        let mut w = World::new();
        let signed = w.approved_pr(1, ApprovalSource::Supervisor);
        let head = w.pr(2, "2.txt", "x\n");
        let away = w.row(2, &head, json!({"origen": {"away": true, "pr": 2}}));
        assert_eq!(w.batch(&signed, 0.0), std::slice::from_ref(&signed));
        w.open_window();
        assert_eq!(w.batch(&signed, 0.0), [signed, away]);
    }

    #[test]
    fn a_row_without_a_standing_approval_stays_out() {
        let mut w = World::new();
        let signed = w.approved_pr(1, ApprovalSource::Supervisor);
        // No order at all, and an order still open without an approval.
        let bare = w.pr(2, "2.txt", "x\n");
        w.row(2, &bare, json!({}));
        let open = w.pr(3, "3.txt", "x\n");
        w.order("T-3", 3, &open);
        w.row(3, &open, json!({"origen": {"request_id": "T-3", "pr": 3}}));
        // Approved and queued, then returned.
        w.approved_pr(4, ApprovalSource::Supervisor);
        w.record("T-4", |pedido, actor, en| Evento::Devuelto {
            pedido,
            motivo: "again".to_string(),
            actor,
            en,
            cause: None,
        });
        // Queued at a head nobody approved.
        w.approved_pr(5, ApprovalSource::Supervisor);
        let other = w.pr(50, "50.txt", "x\n");
        w.forge_says(5, "open", &other);
        w.filas.last_mut().unwrap().head = Some(other);
        let good = w.approved_pr(6, ApprovalSource::Reviewers);
        assert_eq!(w.batch(&signed, 0.0), [signed, good]);
    }

    /// The gate-key lock is per PR: another row's seal covers nothing.
    #[test]
    fn an_unsealed_gate_change_stays_out() {
        let mut w = World::new();
        let sealed = w.approved_pr(1, ApprovalSource::Supervisor);
        w.filas[0]
            .resto
            .insert("candados_ok".into(), json!("owner OK"));
        let head = w.pr(2, CONFIG, "gate = [\"false\"]\n");
        w.order("T-2", 2, &head);
        w.approve("T-2", &head, ApprovalSource::Supervisor);
        w.enqueue("T-2");
        let gate = w.row(2, &head, json!({"origen": {"request_id": "T-2", "pr": 2}}));
        let good = w.approved_pr(3, ApprovalSource::Reviewers);
        assert_eq!(w.batch(&sealed, 0.0), [sealed.clone(), good.clone()]);
        w.filas[1]
            .resto
            .insert("candados_ok".into(), json!("owner OK"));
        assert_eq!(w.batch(&sealed, 0.0), [sealed, gate, good]);
    }

    /// A moved head, a closed PR, a silent forge and a pending retry wait
    /// each leave only their own row out.
    #[test]
    fn a_doubtful_row_stays_out_alone() {
        let mut w = World::new();
        let signed = w.approved_pr(1, ApprovalSource::Supervisor);
        w.approved_pr(2, ApprovalSource::Supervisor);
        w.forge_says(2, "open", &"a".repeat(40));
        w.approved_pr(3, ApprovalSource::Supervisor);
        let head = w.filas[2].head.clone().unwrap();
        w.forge_says(3, "closed", &head);
        w.approved_pr(4, ApprovalSource::Supervisor);
        w.forge.responses.remove("api repos/o/a/pulls/4");
        let waiting = w.approved_pr(5, ApprovalSource::Supervisor);
        w.filas[4]
            .resto
            .insert(cola_reintento::NO_ANTES_DE.into(), json!(NOW + 60.0));
        let good = w.approved_pr(6, ApprovalSource::Supervisor);
        assert_eq!(w.batch(&signed, 0.0), [signed.clone(), good.clone()]);
        assert_eq!(w.batch(&signed, 61.0), [signed, waiting, good]);
    }

    /// A row whose check is still running stays out of the batch and the
    /// next green row joins instead; the wait is stamped on its row.
    #[test]
    fn una_fila_que_espera_ci_queda_fuera_y_la_siguiente_entra() {
        let mut w = World::new();
        w.activar_ci();
        let lider = w.approved_pr(1, ApprovalSource::Supervisor);
        let h1 = w.filas[0].head.clone().unwrap();
        let espera = w.approved_pr(2, ApprovalSource::Supervisor);
        let h2 = w.filas[1].head.clone().unwrap();
        let sigue = w.approved_pr(3, ApprovalSource::Supervisor);
        let h3 = w.filas[2].head.clone().unwrap();
        w.forge_ci(&h1, "completed", Some("success"));
        w.forge_ci(&h2, "in_progress", None);
        w.forge_ci(&h3, "completed", Some("success"));
        assert_eq!(w.batch(&lider, 0.0), [lider.clone(), sigue]);
        let fila = w.fila_en_cola(&espera);
        assert_eq!(
            fila.resto.get("ci_espera").and_then(Value::as_str),
            Some("demo-ci")
        );
        assert_eq!(
            fila.resto.get("ci_espera_desde").and_then(Value::as_f64),
            Some(NOW)
        );
        assert!(
            w.batch(&espera, 0.0).is_empty(),
            "el que espera no encabeza lote"
        );
    }

    /// A red check never joins the batch; the same red on `main` is
    /// inherited and the row joins with the motive recorded.
    #[test]
    fn un_rojo_queda_fuera_y_el_heredado_entra() {
        let mut w = World::new();
        w.activar_ci();
        let base = w.base.clone();
        let lider = w.approved_pr(1, ApprovalSource::Supervisor);
        let h1 = w.filas[0].head.clone().unwrap();
        let rojo = w.approved_pr(2, ApprovalSource::Supervisor);
        let h2 = w.filas[1].head.clone().unwrap();
        w.forge_ci(&h1, "completed", Some("success"));
        w.forge_ci(&h2, "completed", Some("failure"));
        w.forge_ci(&base, "completed", Some("success"));
        assert_eq!(
            w.batch(&lider, 0.0),
            std::slice::from_ref(&lider),
            "{rojo} no entra"
        );
        w.forge_ci(&base, "completed", Some("failure"));
        assert_eq!(w.batch(&lider, 0.0), [lider.clone(), rojo.clone()]);
        let fila = w.fila_en_cola(&rojo);
        assert!(fila
            .resto
            .get("ci_motivo")
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("heredado")));
    }

    /// An expired wait joins the batch with the motive recorded.
    #[test]
    fn una_espera_vencida_entra_al_lote() {
        let mut w = World::new();
        w.activar_ci();
        let lider = w.approved_pr(1, ApprovalSource::Supervisor);
        let h1 = w.filas[0].head.clone().unwrap();
        let vencida = w.approved_pr(2, ApprovalSource::Supervisor);
        let h2 = w.filas[1].head.clone().unwrap();
        w.filas[1]
            .resto
            .insert("ci_espera_desde".into(), json!(NOW - 46.0 * 60.0));
        cola_io_write(&w.place.gestion, &w.filas);
        w.forge_ci(&h1, "completed", Some("success"));
        w.forge_ci(&h2, "in_progress", None);
        assert_eq!(w.batch(&lider, 0.0), [lider, vencida.clone()]);
        let fila = w.fila_en_cola(&vencida);
        assert!(fila
            .resto
            .get("ci_motivo")
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("vencida")));
    }
}
