//! RUST-65 B: port of `test_motor_reconciliar.py` and the closed-PR cases of
//! `test_relevo_pr_sin_descarte.py`, over the pure decision and the pass.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use relay_engine_motor::reconciliar::{
    decidir, pasar_en, Efecto, Ejecutor, MemoriaFallos, SalidaPaso, Vista, MAX_FALLOS_RECORDADOS,
    REGLA,
};
use serde_json::{json, Value};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const AHORA: f64 = 1_765_000_000.0;

#[derive(Default)]
struct Doble {
    en_main: BTreeSet<String>,
    cerradas: BTreeMap<u64, String>,
    relevos: BTreeMap<String, u64>,
    mergeadas: BTreeMap<u64, String>,
    verdes: BTreeSet<String>,
    merges_en_cola: BTreeSet<String>,
    huerfanos: bool,
}

impl Vista for Doble {
    fn sha_on_main(&self, _proyecto: &str, valor: &str) -> Option<String> {
        self.en_main.contains(valor).then(|| valor.to_string())
    }
    fn pr_cerrada(&self, datos: &Value) -> Option<(u64, String)> {
        let pr = datos.get("pr")?.as_u64()?;
        self.cerradas.get(&pr).map(|head| (pr, head.clone()))
    }
    fn relevo(&self, _datos: &Value, _pr: u64, head: &str) -> Option<u64> {
        self.relevos.get(head).copied()
    }
    fn pr_mergeada(&self, datos: &Value) -> Option<String> {
        self.mergeadas.get(&datos.get("pr")?.as_u64()?).cloned()
    }
    fn entrega_verde(&self, datos: &Value) -> bool {
        datos
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| self.verdes.contains(id))
    }
    fn merge_en_cola(&self, datos: &Value) -> bool {
        datos
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| self.merges_en_cola.contains(id))
    }
    fn ticket_cerrado(&self, _datos: &Value, _gestion: &Path) -> bool {
        self.huerfanos
    }
    fn sin_trabajo(&self, _datos: &Value) -> bool {
        self.huerfanos
    }
}

#[derive(Default)]
struct Registro {
    aplicados: Vec<Efecto>,
    proyectados: Vec<(String, Value)>,
    falla: Option<String>,
}

impl Ejecutor for Registro {
    fn aplicar(&mut self, efecto: &Efecto, _datos: &Value) -> Result<(), String> {
        self.aplicados.push(efecto.clone());
        self.falla.clone().map_or(Ok(()), Err)
    }
    fn proyectar(&mut self, id: &str, _datos: &Value, campos: Value) -> Result<(), String> {
        self.proyectados.push((id.to_string(), campos));
        Ok(())
    }
}

fn recibo(id: &str, campos: Value) -> (String, Value) {
    let mut datos =
        json!({"id": id, "project": "/p", "status": "delivered", "commit": "c".repeat(40)});
    for (k, v) in campos.as_object().unwrap() {
        datos[k] = v.clone();
    }
    (id.to_string(), datos)
}

fn doble() -> Doble {
    Doble {
        en_main: [SHA.to_string(), "b".repeat(40)].into_iter().collect(),
        ..Doble::default()
    }
}

#[test]
fn pedido_suelto_mergeado_se_cierra() {
    let recibos = [recibo("P1", json!({"pr_head": SHA}))];
    assert_eq!(
        decidir(&recibos, &doble()),
        [Efecto::Cerrar {
            id: "P1".into(),
            sha: SHA.into()
        }]
    );
}

/// CAUSAS-Y-DESCARTE: a `sin_diff` delivery has no PR and its empty
/// commit is off main, but its launch base is in main: the motor closes
/// it with that base as `--integrado`, once the dev session has ended.
#[test]
fn sin_diff_sin_pr_se_cierra_con_su_base() {
    let recibos = [recibo(
        "P1",
        json!({"sin_diff": true, "base": SHA, "commit": "e".repeat(40)}),
    )];
    assert_eq!(
        decidir(&recibos, &doble()),
        [Efecto::Cerrar {
            id: "P1".into(),
            sha: SHA.into()
        }]
    );
    // Without the mark, a base in main alone closes nothing.
    let recibos = [recibo("P1", json!({"base": SHA, "commit": "e".repeat(40)}))];
    assert!(decidir(&recibos, &doble()).is_empty());
}

/// RECIBO-TIENE-PR: `"pr": null` is no PR, exactly like a missing key: a
/// `sin_diff` receipt carrying it still closes with its base.
#[test]
fn pr_nula_en_un_sin_diff_se_cierra_con_su_base_como_sin_pr() {
    let con_nula = [recibo(
        "P1",
        json!({"pr": null, "sin_diff": true, "base": SHA, "commit": "e".repeat(40)}),
    )];
    let sin_pr = [recibo(
        "P1",
        json!({"sin_diff": true, "base": SHA, "commit": "e".repeat(40)}),
    )];
    assert_eq!(decidir(&con_nula, &doble()), decidir(&sin_pr, &doble()));
    assert_eq!(
        decidir(&con_nula, &doble()),
        [Efecto::Cerrar {
            id: "P1".into(),
            sha: SHA.into()
        }]
    );
}

#[test]
fn fuera_de_main_y_cerrados_no_se_tocan() {
    let recibos = [
        recibo("P1", json!({"commit": "e".repeat(40)})),
        recibo("P2", json!({"pr_head": SHA, "status": "closed"})),
    ];
    assert!(decidir(&recibos, &doble()).is_empty());
}

#[test]
fn pr_cerrada_sin_relevo_se_descarta_y_con_relevo_se_reapunta() {
    let mut vista = doble();
    vista.cerradas.insert(7, "f".repeat(40));
    let recibos = [recibo("P1", json!({"pr": 7, "pr_head": SHA}))];
    assert_eq!(
        decidir(&recibos, &vista),
        [Efecto::Descartar {
            id: "P1".into(),
            pr: 7
        }]
    );
    vista.relevos.insert("f".repeat(40), 9);
    assert_eq!(
        decidir(&recibos, &vista),
        [Efecto::Relevar {
            id: "P1".into(),
            pr: 7,
            nuevo: 9
        }]
    );
}

/// CIERRE-MERGEADO: a merged receipt is a pending close, never a discard:
/// not when its PR reads closed without merge (its content reached main
/// under another commit), nor as an orphan of a closed ticket.
#[test]
fn a_merged_receipt_is_closed_and_never_discarded() {
    use relay_engine_motor::reconciliar::decidir_huerfanos;
    let mut vista = doble();
    vista.cerradas.insert(7, "f".repeat(40));
    vista.huerfanos = true;
    let en_main = recibo("P1", json!({"status": "mergeado", "pr": 7, "pr_head": SHA}));
    let fuera = recibo("P2", json!({"status": "mergeado", "pr": 7}));
    let recibos = [en_main, fuera];
    assert_eq!(
        decidir(&recibos, &vista),
        [Efecto::Cerrar {
            id: "P1".into(),
            sha: SHA.into()
        }]
    );
    assert!(decidir_huerfanos(&recibos, &vista, Path::new("/g")).is_empty());
}

fn escribir(inbox: &Path, id: &str, datos: &Value) {
    let dir = inbox.join(".lanzar");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{id}.delivery")), datos.to_string()).unwrap();
}

#[test]
fn fallo_del_cierre_anota_y_avisa_una_sola_vez() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let (id, datos) = recibo("P1", json!({"pr_head": SHA, "ticket": "T-1", "pm": "PM-x"}));
    escribir(inbox, &id, &datos);
    let mut ejecutor = Registro {
        falla: Some("worktree con cambios".into()),
        ..Registro::default()
    };
    let SalidaPaso {
        lineas: salidas,
        avisos,
        ..
    } = pasar_en(
        inbox,
        &doble(),
        &mut ejecutor,
        AHORA,
        &mut MemoriaFallos::nuevo(),
        None,
    );
    assert_eq!(salidas.len(), 1);
    assert_eq!(avisos.len(), 1);
    assert_eq!(avisos[0].0, "PM-x");
    assert_eq!(
        avisos[0].2.as_deref(),
        Some(format!("motor:reconciliar:{id}@{}", "c".repeat(40)).as_str())
    );
    assert!(avisos[0].3.starts_with("[encargo] T-1:"));
    let (_, campos) = &ejecutor.proyectados[0];
    assert_eq!(campos["excepcion"]["regla"], REGLA);
    // Same rule and commit already noticed: the next pass stays silent.
    let mut con_excepcion = datos.clone();
    con_excepcion["excepcion"] =
        json!({"regla": REGLA, "motivo": "worktree con cambios", "commit": "c".repeat(40)});
    con_excepcion["avisado_ts"] = json!(AHORA);
    escribir(inbox, &id, &con_excepcion);
    let SalidaPaso { avisos, .. } = pasar_en(
        inbox,
        &doble(),
        &mut ejecutor,
        AHORA,
        &mut MemoriaFallos::nuevo(),
        None,
    );
    assert!(avisos.is_empty());
}

#[test]
fn exito_no_anota_ni_avisa() {
    let tmp = tempfile::tempdir().unwrap();
    let (id, datos) = recibo("P1", json!({"pr_head": SHA}));
    escribir(tmp.path(), &id, &datos);
    let mut ejecutor = Registro::default();
    let SalidaPaso {
        lineas: salidas,
        avisos,
        ..
    } = pasar_en(
        tmp.path(),
        &doble(),
        &mut ejecutor,
        AHORA,
        &mut MemoriaFallos::nuevo(),
        None,
    );
    assert_eq!(
        ejecutor.aplicados,
        [Efecto::Cerrar {
            id: "P1".into(),
            sha: SHA.into()
        }]
    );
    assert_eq!(salidas.len(), 1);
    assert!(avisos.is_empty() && ejecutor.proyectados.is_empty());
}

fn pull(numero: u64, repo: &str, rama: &str, state: &str, merged: Option<&str>) -> String {
    json!({
        "number": numero, "state": state, "merged_at": merged,
        "base": {"ref": "main", "repo": {"full_name": repo}},
        "head": {"ref": rama, "sha": "f".repeat(40)},
    })
    .to_string()
}

#[test]
fn pr_cerrada_valida_identidad_y_estado() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_motor::reconciliar::VistaReal;
    let datos = json!({"pr": 7, "pr_repo": "owner/app", "project": "/p", "branch": "dev/P1"});
    let ruta = "api repos/owner/app/pulls/7";
    let caso = |respuesta: String| {
        let gh = FakeGitHub::default().with(ruta, Ok(&respuesta));
        VistaReal::new(&gh).pr_cerrada(&datos)
    };
    assert_eq!(
        caso(pull(7, "owner/app", "dev/P1", "closed", None)),
        Some((7, "f".repeat(40)))
    );
    // Merged, still open, another repo, another branch or another number: no discard.
    assert_eq!(
        caso(pull(
            7,
            "owner/app",
            "dev/P1",
            "closed",
            Some("2026-12-06T18:00:00Z")
        )),
        None
    );
    assert_eq!(caso(pull(7, "owner/app", "dev/P1", "open", None)), None);
    assert_eq!(caso(pull(7, "other/app", "dev/P1", "closed", None)), None);
    assert_eq!(caso(pull(7, "owner/app", "other", "closed", None)), None);
    assert_eq!(caso(pull(8, "owner/app", "dev/P1", "closed", None)), None);
    // A transplanted PR is matched on the branch the PO registered.
    let transplante = json!({"pr": 7, "pr_repo": "owner/app", "project": "/p",
                             "branch": "dev/P1", "pr_branch": "sim185-pr"});
    let gh =
        FakeGitHub::default().with(ruta, Ok(&pull(7, "owner/app", "sim185-pr", "closed", None)));
    assert!(VistaReal::new(&gh).pr_cerrada(&transplante).is_some());
    // A forge failure invents nothing.
    let gh = FakeGitHub::default().with(ruta, Err("GH 503"));
    assert_eq!(VistaReal::new(&gh).pr_cerrada(&datos), None);
}

/// 2026-12-09: six PRs merged by squash kept their receipts `delivered`
/// (their files and dependants blocked) because the delivered commit is
/// never an ancestor of main. The forge's merge commit closes them.
#[test]
fn squash_mergeado_se_cierra_con_el_merge_de_la_forja() {
    let merge = "d".repeat(40);
    let vista = Doble {
        mergeadas: [(7, merge.clone())].into_iter().collect(),
        ..Doble::default()
    };
    let recibos = [
        recibo("P1", json!({"pr": 7, "pr_head": "e".repeat(40)})),
        recibo("P2", json!({"pr": 8, "pr_head": "f".repeat(40)})),
    ];
    assert_eq!(
        decidir(&recibos, &vista),
        [Efecto::Cerrar {
            id: "P1".into(),
            sha: merge
        }]
    );
}

/// FLUJO-CIERRE-WEB-MERGE criterio 3: pedido suelto mergeado por squash desde
/// la web, sin preview. El `pr_head` del recibo se movió tras entregar, pero
/// el `commit` entregado es el head que la forja mergeó: el paso emite
/// `Cerrar` con el merge-commit (cierra con `integracion-en-main`), en vez de
/// quedar en `excepcion: reconciliar`.
#[test]
fn suelto_squash_web_con_head_movido_se_cierra_con_el_merge() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_core::testkit::repo::Repo;
    use relay_engine_motor::reconciliar::VistaReal;
    let repo = Repo::new().unwrap();
    let app = repo.app().to_path_buf();
    repo.git(&["checkout", "-q", "-b", "dev/P9"]).unwrap();
    std::fs::write(app.join("f.txt"), "change\n").expect("f.txt");
    repo.git(&["add", "f.txt"]).unwrap();
    repo.git(&["commit", "-q", "-m", "entrega"]).unwrap();
    let tip = repo.git(&["rev-parse", "HEAD"]).unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    repo.git(&["merge", "-q", "--squash", "dev/P9"]).unwrap();
    repo.git(&["commit", "-q", "-m", "squash web"]).unwrap();
    let merge = repo.git(&["rev-parse", "HEAD"]).unwrap();
    repo.git(&["push", "-q", "origin", "HEAD:main"]).unwrap();
    repo.git(&["fetch", "-q", "origin"]).unwrap();
    let proyecto = app.to_string_lossy().into_owned();
    let respuesta = json!({
        "number": 7, "state": "closed", "merged": true,
        "merged_at": "2026-12-09T00:00:00Z",
        "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
        "head": {"ref": "dev/P9", "sha": tip},
        "merge_commit_sha": merge,
    })
    .to_string();
    let gh = FakeGitHub::default().with("api repos/owner/app/pulls/7", Ok(respuesta.as_str()));
    // An empty gate queue: no live merge holds the close.
    let gestion = tempfile::tempdir().unwrap();
    let datos = json!({
        "id": "P9", "project": proyecto, "status": "delivered",
        "pr": 7, "pr_repo": "owner/app", "branch": "dev/P9",
        "pr_head": "e".repeat(40), "commit": tip,
    });
    assert_eq!(
        decidir(
            &[("P9".to_string(), datos)],
            &VistaReal::new(&gh).con_gestion(gestion.path())
        ),
        [Efecto::Cerrar {
            id: "P9".into(),
            sha: merge
        }]
    );
}

/// CIERRE-PR-MERGEADA: a rework pushed a new head to the PR without
/// updating the receipt, and the forge merged that head. The receipt still
/// stores the stale head (outside main); the merge is the ground truth, so
/// the pass still emits `Cerrar` with the merge commit instead of leaving
/// the request stuck.
#[test]
fn merged_pr_with_a_stale_receipt_head_still_closes() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_core::testkit::repo::Repo;
    use relay_engine_motor::reconciliar::VistaReal;
    let repo = Repo::new().unwrap();
    let app = repo.app().to_path_buf();
    repo.git(&["checkout", "-q", "-b", "tmp-viejo"]).unwrap();
    std::fs::write(app.join("viejo.txt"), "old\n").expect("viejo.txt");
    repo.git(&["add", "viejo.txt"]).unwrap();
    repo.git(&["commit", "-q", "-m", "stale"]).unwrap();
    let stale = repo.git(&["rev-parse", "HEAD"]).unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    repo.git(&["checkout", "-q", "-b", "dev/P9"]).unwrap();
    std::fs::write(app.join("f.txt"), "change\n").expect("f.txt");
    repo.git(&["add", "f.txt"]).unwrap();
    repo.git(&["commit", "-q", "-m", "rework"]).unwrap();
    let tip = repo.git(&["rev-parse", "HEAD"]).unwrap();
    repo.git(&["checkout", "-q", "main"]).unwrap();
    repo.git(&["merge", "-q", "--no-ff", "dev/P9", "-m", "merge pr 7"])
        .unwrap();
    let merge = repo.git(&["rev-parse", "HEAD"]).unwrap();
    repo.git(&["push", "-q", "origin", "HEAD:main"]).unwrap();
    repo.git(&["fetch", "-q", "origin"]).unwrap();
    let proyecto = app.to_string_lossy().into_owned();
    let respuesta = json!({
        "number": 7, "state": "closed", "merged": true,
        "merged_at": "2026-12-09T00:00:00Z",
        "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
        "head": {"ref": "dev/P9", "sha": tip},
        "merge_commit_sha": merge,
    })
    .to_string();
    let gh = FakeGitHub::default().with("api repos/owner/app/pulls/7", Ok(respuesta.as_str()));
    // An empty gate queue: no live merge holds the close.
    let gestion = tempfile::tempdir().unwrap();
    let datos = json!({
        "id": "P9", "project": proyecto, "status": "delivered",
        "pr": 7, "pr_repo": "owner/app", "branch": "dev/P9",
        "pr_head": stale, "commit": stale,
    });
    assert_eq!(
        decidir(
            &[("P9".to_string(), datos)],
            &VistaReal::new(&gh).con_gestion(gestion.path())
        ),
        [Efecto::Cerrar {
            id: "P9".into(),
            sha: merge
        }]
    );
}

#[test]
fn merge_de_forja_exige_el_head_entregado_y_el_merge() {
    use relay_engine_motor::reconciliar::merge_de_forja;
    let tip = "e".repeat(40);
    let pr = |head: &str, merged: Option<&str>| json!({"head": {"sha": head}, "merged_at": merged, "merge_commit_sha": "m".repeat(40)});
    assert_eq!(
        merge_de_forja(&pr(&tip, Some("2026-12-09T00:00:00Z")), &tip),
        Some("m".repeat(40))
    );
    assert_eq!(
        merge_de_forja(&pr(&"x".repeat(40), Some("2026-12-09T00:00:00Z")), &tip),
        None,
        "another head merged: the delivery is not what reached main"
    );
    assert_eq!(merge_de_forja(&pr(&tip, None), &tip), None, "not merged");
}

// RELEVO-REWORK: a delivered rework with a green delivery gate retires its
// predecessor by itself, so the next `Registrar` pass registers it.

fn rework() -> (Vec<(String, Value)>, Doble) {
    let r1 = recibo("R1", json!({"ticket": "T", "pr": 10, "created": 100.0}));
    let r2 = recibo(
        "R2",
        json!({"ticket": "T", "retry": true, "causa": "rojo-dev", "commit": "c".repeat(40), "created": 200.0}),
    );
    let vista = Doble {
        verdes: ["R2".to_string()].into_iter().collect(),
        ..Doble::default()
    };
    (vec![r1, r2], vista)
}

#[test]
fn rework_verde_reemplaza_a_su_predecesor() {
    let (recibos, vista) = rework();
    assert_eq!(
        decidir(&recibos, &vista),
        [Efecto::Reemplazar {
            viejo: "R1".into(),
            nuevo: "R2".into(),
            causa: "rojo-dev".into()
        }]
    );
}

#[test]
fn rework_revision_calidad_reemplaza_a_su_predecesor() {
    // RETRY-CAUSA-REVISION: a rework carrying a review-only cause is not
    // dropped: it retires its predecessor with that same cause.
    let (mut recibos, vista) = rework();
    if let Some(campos) = recibos[1].1.as_object_mut() {
        campos.insert("causa".into(), json!("revision-calidad"));
    }
    assert_eq!(
        decidir(&recibos, &vista),
        [Efecto::Reemplazar {
            viejo: "R1".into(),
            nuevo: "R2".into(),
            causa: "revision-calidad".into()
        }]
    );
}

#[test]
fn rework_sin_causa_cerrada_no_reemplaza() {
    let (mut recibos, vista) = rework();
    if let Some(campos) = recibos[1].1.as_object_mut() {
        campos.remove("causa");
    }
    assert_eq!(decidir(&recibos, &vista), []);
}

#[test]
fn sin_gate_verde_del_rework_no_hay_reemplazo() {
    let (recibos, _) = rework();
    assert!(decidir(&recibos, &Doble::default()).is_empty());
}

#[test]
fn sin_retry_no_hay_reemplazo() {
    let r1 = recibo("R1", json!({"ticket": "T", "pr": 10, "created": 100.0}));
    let r2 = recibo("R2", json!({"ticket": "T", "created": 200.0}));
    let vista = Doble {
        verdes: ["R2".to_string()].into_iter().collect(),
        ..Doble::default()
    };
    assert!(decidir(&[r1, r2], &vista).is_empty());
}

#[test]
fn tickets_distintos_no_hay_reemplazo() {
    let r1 = recibo("R1", json!({"ticket": "T-1", "pr": 10, "created": 100.0}));
    let r2 = recibo(
        "R2",
        json!({"ticket": "T-2", "retry": true, "created": 200.0}),
    );
    let vista = Doble {
        verdes: ["R2".to_string()].into_iter().collect(),
        ..Doble::default()
    };
    assert!(decidir(&[r1, r2], &vista).is_empty());
}

#[test]
fn merge_del_viejo_en_cola_no_hay_reemplazo() {
    let (recibos, _) = rework();
    let vista = Doble {
        verdes: ["R2".to_string()].into_iter().collect(),
        merges_en_cola: ["R1".to_string()].into_iter().collect(),
        ..Doble::default()
    };
    assert!(decidir(&recibos, &vista).is_empty());
}

#[test]
fn viejo_con_otro_efecto_no_se_reemplaza() {
    let r1 = recibo(
        "R1",
        json!({"ticket": "T", "pr": 10, "pr_head": SHA, "created": 100.0}),
    );
    let r2 = recibo(
        "R2",
        json!({"ticket": "T", "retry": true, "created": 200.0}),
    );
    let vista = Doble {
        en_main: [SHA.to_string()].into_iter().collect(),
        verdes: ["R2".to_string()].into_iter().collect(),
        ..Doble::default()
    };
    assert_eq!(
        decidir(&[r1, r2], &vista),
        [Efecto::Cerrar {
            id: "R1".into(),
            sha: SHA.into()
        }]
    );
}

struct RunnerFalso {
    argv: Vec<Vec<String>>,
}

impl relay_engine_servicio::child_runner::ChildRunner for RunnerFalso {
    fn run_pass(
        &mut self,
        argv: &[String],
        _tope: u64,
    ) -> Result<relay_engine_servicio::child_runner::ChildOutcome, String> {
        self.argv.push(argv.to_vec());
        Ok(relay_engine_servicio::child_runner::ChildOutcome {
            code: 0,
            output: String::new(),
            timed_out: false,
        })
    }
}

#[test]
fn aplicar_reemplazo_descarta_al_viejo_con_el_motivo_esperado() {
    use relay_engine_motor::reconciliar::EjecutorReal;
    use std::path::PathBuf;
    let mut runner = RunnerFalso { argv: Vec::new() };
    let mut ejecutor = EjecutorReal {
        runner: &mut runner,
        relay: PathBuf::from("relay"),
        inbox: PathBuf::from("/tmp/inbox"),
        cuando: "ahora".into(),
        candado_ms: 0,
    };
    // No `pr` on the receipt: the forge close is skipped, this asserts the
    // `descartar` child alone.
    let (_, viejo) = recibo("R1", json!({"ticket": "T"}));
    ejecutor
        .aplicar(
            &Efecto::Reemplazar {
                viejo: "R1".into(),
                nuevo: "R2".into(),
                causa: "rojo-dev".into(),
            },
            &viejo,
        )
        .unwrap();
    assert_eq!(runner.argv.len(), 1);
    let argv = &runner.argv[0];
    assert_eq!(argv[0], "relay");
    assert_eq!(argv[1], "dev_worktree");
    assert_eq!(argv[2], "descartar");
    assert_eq!(argv[4], "--pedido");
    assert_eq!(argv[5], "R1");
    // `descartar` takes only a closed `--causa` (RELANZAR-MOTIVO): the
    // rework's own cause, never free text (2026-12-12: rc 2 usage).
    assert_eq!(argv[6], "--causa");
    assert_eq!(argv[7], "rojo-dev");
    assert_eq!(argv.len(), 8);
}

#[test]
fn cerrar_pr_del_viejo_cierra_la_abierta_nombrando_al_nuevo() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_motor::reconciliar::cerrar_pr_del_viejo;
    let datos = json!({"id": "R1", "project": "/p", "pr": 10,
                       "pr_repo": "owner/app", "branch": "dev/R1"});
    let respuesta = pull(10, "owner/app", "dev/R1", "open", None);
    let mut gh = FakeGitHub::default().with("api repos/owner/app/pulls/10", Ok(respuesta.as_str()));
    cerrar_pr_del_viejo(&mut gh, &datos, "R2").unwrap();
    assert_eq!(gh.closed, [10]);
    assert_eq!(gh.comments.len(), 1);
    assert!(
        gh.comments[0].1.contains("R2"),
        "the comment names the rework: {}",
        gh.comments[0].1
    );
}

#[test]
fn cerrar_pr_del_viejo_no_toca_la_ya_cerrada() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_motor::reconciliar::cerrar_pr_del_viejo;
    let datos = json!({"id": "R1", "project": "/p", "pr": 10,
                       "pr_repo": "owner/app", "branch": "dev/R1"});
    let respuesta = pull(10, "owner/app", "dev/R1", "closed", None);
    let mut gh = FakeGitHub::default().with("api repos/owner/app/pulls/10", Ok(respuesta.as_str()));
    cerrar_pr_del_viejo(&mut gh, &datos, "R2").unwrap();
    assert!(gh.closed.is_empty() && gh.comments.is_empty());
}

#[test]
fn reemplazo_aplicado_avisa_una_vez_al_pm() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path();
    let (r1, d1) = recibo(
        "R1",
        json!({"ticket": "T", "pr": 10, "pm": "PM-x", "created": 100.0}),
    );
    let (r2, d2) = recibo(
        "R2",
        json!({"ticket": "T", "retry": true, "causa": "rojo-dev", "created": 200.0}),
    );
    escribir(inbox, &r1, &d1);
    escribir(inbox, &r2, &d2);
    let mut ejecutor = Registro::default();
    let vista = Doble {
        verdes: ["R2".to_string()].into_iter().collect(),
        ..Doble::default()
    };
    let SalidaPaso {
        lineas: salidas,
        avisos,
        ..
    } = pasar_en(
        inbox,
        &vista,
        &mut ejecutor,
        AHORA,
        &mut MemoriaFallos::nuevo(),
        None,
    );
    assert_eq!(salidas.len(), 1);
    assert_eq!(
        ejecutor.aplicados,
        [Efecto::Reemplazar {
            viejo: "R1".into(),
            nuevo: "R2".into(),
            causa: "rojo-dev".into()
        }]
    );
    assert_eq!(
        avisos,
        [(
            "PM-x".to_string(),
            "T".to_string(),
            Some("motor:reemplazar:R2".to_string()),
            "R1 reemplazado por R2; #10 cerrada; registro en curso".to_string()
        )]
    );
}
/// 2026-12-10: a manual `motor tick` took ~3 min because every open PR was
/// fetched twice per pass (`pr_cerrada`, then `pr_mergeada`). One pass asks
/// the forge once per PR.
#[test]
fn one_pass_fetches_each_pr_once() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_core::GitHub;
    use relay_engine_motor::reconciliar::{Vista, VistaReal};
    use std::cell::Cell;

    struct Contador {
        falso: FakeGitHub,
        llamadas: Cell<u32>,
    }
    impl GitHub for Contador {
        fn repo_visto(&self, repo: &str) -> Result<String, String> {
            self.falso.repo_visto(repo)
        }
        fn nombre_forja(&self, repo: &str) -> Result<String, String> {
            self.falso.nombre_forja(repo)
        }
        fn api(&self, repo: &str, ruta: &str) -> Result<String, String> {
            self.llamadas.set(self.llamadas.get() + 1);
            self.falso.api(repo, ruta)
        }
        fn crear_pr(
            &mut self,
            repo: &str,
            base: &str,
            head: &str,
            titulo: &str,
            cuerpo: &str,
        ) -> Result<u64, String> {
            self.falso.crear_pr(repo, base, head, titulo, cuerpo)
        }
        fn cerrar_pr(&mut self, repo: &str, numero: u64, comentario: &str) -> Result<(), String> {
            self.falso.cerrar_pr(repo, numero, comentario)
        }
        fn pr_view(&self, repo: &str, number: u64) -> Result<String, String> {
            self.falso.pr_view(repo, number)
        }
        fn comentar(&self, repo: &str, numero: u64, texto: &str) -> Result<(), String> {
            self.falso.comentar(repo, numero, texto)
        }
    }

    let datos = json!({"pr": 7, "pr_repo": "owner/app", "project": "/p",
                       "branch": "dev/P1", "pr_head": SHA});
    let gh = Contador {
        falso: FakeGitHub::default().with(
            "api repos/owner/app/pulls/7",
            Ok(&pull(7, "owner/app", "dev/P1", "open", None)),
        ),
        llamadas: Cell::new(0),
    };
    let vista = VistaReal::new(&gh);
    assert_eq!(vista.pr_cerrada(&datos), None);
    assert_eq!(vista.pr_mergeada(&datos), None);
    assert_eq!(vista.pr_cerrada(&datos), None);
    assert_eq!(gh.llamadas.get(), 1);
}

/// C5 over the real state machine: an orphan that fell without delivering
/// (`Caido`) on a closed ticket is retired as `Descartado`. Before, the
/// effect projected `superseded` (= `Devuelto`, only valid after a
/// delivery) and failed on every orphan, every pass (2026-12-16: 341
/// failures in the motor log).
#[test]
fn superseder_retira_al_huerfano_caido_como_descartado() {
    use relay_core::estado::Fase;
    use relay_engine_motor::reconciliar::EjecutorReal;
    let dir = tempfile::tempdir().unwrap();
    let inbox = dir.path().join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    let pedido = "T-HUERFANO--PM-x--20261216000000-1";
    let id = relay_core::ids::PedidoId::nuevo(pedido).unwrap();
    let ruta = inbox.join(".lanzar").join(format!("{pedido}.delivery"));
    let mut base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
    let mut ultimo = json!({});
    for (n, estado) in ["pending", "lanzado", "sin_entrega"]
        .into_iter()
        .enumerate()
    {
        ultimo = json!({
            "id": pedido, "ticket": "T-HUERFANO", "branch": format!("dev/{pedido}"),
            "base": "a".repeat(40), "intento": "I-1", "session": "ses-1",
            "status": estado, "motivo": "atascado", "por": "test", "_ruta": ruta.to_string_lossy(),
        });
        relay_log::registrar_recibo(
            &mut base,
            &inbox,
            &id,
            &ultimo,
            "2026-12-16T00:00:00Z",
            "test",
            &format!("h-{n}"),
        )
        .unwrap();
    }
    assert_eq!(
        relay_log::proyeccion::leer(&base, &id)
            .unwrap()
            .unwrap()
            .estado()
            .fase(),
        Fase::Caido
    );
    let mut runner = RunnerFalso { argv: Vec::new() };
    let mut ejecutor = EjecutorReal {
        runner: &mut runner,
        relay: std::path::PathBuf::from("relay"),
        inbox: inbox.clone(),
        cuando: "2026-12-16T00:01:00Z".into(),
        candado_ms: 0,
    };
    ejecutor
        .aplicar(
            &Efecto::Superseder {
                id: pedido.into(),
                motivo: "ticket cerrado sin commits".into(),
            },
            &ultimo,
        )
        .unwrap();
    assert!(runner.argv.is_empty(), "no child: a projection");
    assert_eq!(
        relay_log::proyeccion::leer(&base, &id)
            .unwrap()
            .unwrap()
            .estado()
            .fase(),
        Fase::Descartado
    );
}

#[test]
fn failure_memory_stays_bounded_across_many_distinct_receipts() {
    let mut memoria = MemoriaFallos::default();
    for n in 0..(MAX_FALLOS_RECORDADOS * 10) {
        let efecto = Efecto::Descartar {
            id: format!("P{n}"),
            pr: 7,
        };
        memoria.recordar(&efecto, &json!({"id": format!("P{n}"), "n": n}));
        assert!(
            memoria.len() <= MAX_FALLOS_RECORDADOS,
            "memory grew to {} after {n} distinct failures",
            memoria.len()
        );
    }
    assert!(!memoria.is_empty());
}

/// CIERRE-UN-DUENO: a merge alive in the gate queue belongs to `mergear`,
/// which closes its own request: the motor does not race it.
#[test]
fn a_live_queued_merge_is_not_closed_by_the_motor() {
    let mut vista = doble();
    vista.merges_en_cola.insert("P1".into());
    let recibos = [recibo("P1", json!({"pr": 7, "pr_head": SHA}))];
    assert!(decidir(&recibos, &vista).is_empty());
}

/// The production view asks the queue through `merge_auto::merge_vivo`:
/// a live merge row of the receipt's PR at its head, nothing else.
#[test]
fn the_real_view_reads_the_live_merge_row_of_the_receipt_head() {
    use relay_core::testkit::github::FakeGitHub;
    use relay_engine_motor::reconciliar::VistaReal;
    let tmp = tempfile::tempdir().unwrap();
    let gestion = tmp.path();
    let fila = |estado: &str, head: &str| -> relay_gate::cola::Entrada {
        serde_json::from_value(
            json!({"id": "G-1", "seq": 1, "proyecto": "/p", "tipo": "merge",
            "pr": 7, "head": head, "estado": estado}),
        )
        .unwrap()
    };
    let datos = json!({"id": "P1", "pr": 7, "pr_head": SHA, "project": "/p"});
    let gh = FakeGitHub::default();
    for (estado, head, vivo) in [
        ("corriendo", SHA, true),
        ("encolado", SHA, true),
        ("ok", SHA, false),
        ("corriendo", "b".repeat(40).as_str(), false),
    ] {
        relay_gate::cola_io::escribir(gestion, &[fila(estado, head)]).unwrap();
        let vista = VistaReal::new(&gh).con_gestion(gestion);
        assert_eq!(vista.merge_en_cola(&datos), vivo, "{estado} {head}");
    }
}

const PEDIDO: &str = "T-1--PM-x--20261219000000-1";

/// A runner whose first `cerrar` meets a concurrent close: `mergear`
/// verified the receipt while the motor's child ran, so the child fails.
struct CierreAjeno {
    ruta: std::path::PathBuf,
    ganador: Value,
    corridas: u32,
}

impl relay_engine_servicio::child_runner::ChildRunner for CierreAjeno {
    fn run_pass(
        &mut self,
        _argv: &[String],
        _tope: u64,
    ) -> Result<relay_engine_servicio::child_runner::ChildOutcome, String> {
        self.corridas += 1;
        let code = if self.corridas == 1 {
            std::fs::write(&self.ruta, self.ganador.to_string()).unwrap();
            1
        } else {
            0
        };
        Ok(relay_engine_servicio::child_runner::ChildOutcome {
            code,
            output: "el recibo cambió durante la transición; reintenta".into(),
            timed_out: false,
        })
    }
}

/// CIERRE-UN-DUENO: the failure bookkeeping is projected over the photo the
/// pass read. When another closer moved the receipt meanwhile, nothing is
/// written (the stale photo never overwrites `verified`), no human notice
/// goes out, and the next pass closes.
#[test]
fn a_photo_collision_writes_nothing_notifies_nobody_and_the_next_pass_closes() {
    use relay_engine_motor::reconciliar::EjecutorReal;
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    let (_, datos) = recibo(
        PEDIDO,
        json!({"pr_head": SHA, "ticket": "T-1", "pm": "PM-x"}),
    );
    escribir(&inbox, PEDIDO, &datos);
    let ruta = inbox.join(".lanzar").join(format!("{PEDIDO}.delivery"));
    let mut ganador = datos.clone();
    ganador["status"] = json!("verified");
    ganador["verified"] = json!(SHA);
    let mut runner = CierreAjeno {
        ruta: ruta.clone(),
        ganador: ganador.clone(),
        corridas: 0,
    };
    let mut memoria = MemoriaFallos::nuevo();
    let mut ejecutor = EjecutorReal {
        runner: &mut runner,
        relay: std::path::PathBuf::from("relay"),
        inbox: inbox.clone(),
        cuando: "2026-12-19T00:00:00Z".into(),
        candado_ms: 0,
    };
    let primera = pasar_en(&inbox, &doble(), &mut ejecutor, AHORA, &mut memoria, None);
    assert_eq!(primera.fallidos, 1);
    assert!(primera.avisos.is_empty(), "{:?}", primera.avisos);
    let guardado = relay_log::receipt_at(&inbox, PEDIDO).unwrap();
    assert_eq!(guardado["verified"], json!(SHA), "{guardado}");
    assert!(guardado.get("excepcion").is_none(), "{guardado}");
    let segunda = pasar_en(&inbox, &doble(), &mut ejecutor, AHORA, &mut memoria, None);
    assert_eq!((segunda.ok, segunda.fallidos), (1, 0));
    assert!(segunda.avisos.is_empty());
    assert_eq!(runner.corridas, 2);
}

/// CIERRE-UN-DUENO: two closers over one receipt. The loser's move to
/// `verified` collides with the photo it read; when the winner already
/// closed, the loser answers that close instead of failing (no error, so
/// no notice). A collision with a receipt still open stays an error.
#[test]
fn two_closers_one_closes_the_other_rereads() {
    use relay_core::testkit::repo::Repo;
    use relay_engine_motor::cierre_pasos::verificar_o_releer;
    use relay_git::GitCli;
    let repo = Repo::new().unwrap();
    let app = repo.app().to_path_buf();
    let main = repo.git(&["rev-parse", "HEAD"]).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let inbox = tmp.path().join("inbox");
    let (_, leido) = recibo(PEDIDO, json!({"pr_head": main, "ticket": "T-1"}));
    let mut ganador = leido.clone();
    ganador["status"] = json!("closed");
    ganador["verified"] = json!(main);
    escribir(&inbox, PEDIDO, &ganador);
    let cambios = serde_json::Map::new();
    let releido = verificar_o_releer(
        &GitCli,
        &inbox,
        PEDIDO,
        &app,
        &main,
        cambios.clone(),
        leido.clone(),
    )
    .unwrap()
    .expect("the winner's close");
    assert_eq!(releido["status"], json!("closed"));
    let mut abierto = leido.clone();
    abierto["preview"] = json!({"sha": main});
    escribir(&inbox, PEDIDO, &abierto);
    let error =
        verificar_o_releer(&GitCli, &inbox, PEDIDO, &app, &main, cambios, leido).unwrap_err();
    assert!(error.contains("cambió"), "{error}");
}
