//! The launch effects of the Rust dev launcher (RUST-91A-LANZADOR L3): prompt,
//! worktree, launch flow, PR-branch reuse, recording, notices, quota pause, orphans.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod lanzar_doble {
    use relay_core::evento::CausaCaida;
    use relay_engine_base::lanzador::lanzar::{FallaCli, Mundo};
    use serde_json::Value;
    #[derive(Default)]
    pub struct M {
        pub falla_prep: Option<String>,
        pub cli: Option<Result<String, FallaCli>>,
        pub recuperada: Option<String>,
        pub previa: Option<String>,
        pub hechos: Vec<String>,
    }
    impl Mundo for M {
        fn preparar(&mut self, _: &Value) -> Result<Value, String> {
            self.falla_prep
                .take()
                .map_or_else(|| Ok(serde_json::json!({"directory": "/wt"})), Err)
        }
        fn reintentar_preparacion(&mut self, e: &mut Value, error: &str) -> bool {
            if !relay_engine_base::lanzador::reintento::es_fallo_fetch(error) {
                return false;
            }
            if !relay_engine_base::lanzador::reintento::registrar_fallo_fetch(e) {
                return false;
            }
            self.hechos.push("reintento-prep".to_string());
            e["status"] = serde_json::json!("pending");
            let _ = self.mover(e, ".json");
            true
        }
        fn escribir(&mut self, e: &Value) -> Result<(), String> {
            self.hechos
                .push(format!("escribir {}", e["fase"].as_str().unwrap_or("")));
            Ok(())
        }
        fn arrancar(&mut self, _: &Value, p: &str) -> Result<String, FallaCli> {
            self.hechos.push(format!("cli {p}"));
            self.cli.take().unwrap()
        }
        fn sesion_recuperada(&mut self, _: &Value) -> Option<String> {
            self.recuperada.clone()
        }
        fn registrar(&mut self, _: &Value, s: &str) -> Result<(), String> {
            self.hechos.push(format!("registrar {s}"));
            Ok(())
        }
        fn registrada(&mut self, _: &str) -> Option<String> {
            self.previa.clone()
        }
        fn mover(&mut self, _: &mut Value, s: &str) -> Result<(), String> {
            self.hechos.push(format!("mover {s}"));
            Ok(())
        }
        fn pausar_harness(&mut self, h: &str, _: Option<&str>) {
            self.hechos.push(format!("pausa {h}"));
        }
        fn sin_sesion(
            &mut self,
            _: &mut Value,
            causa: CausaCaida,
            detalle: &str,
            sesion: Option<&str>,
        ) {
            self.hechos.push(format!(
                "sin_sesion {} {detalle} {}",
                causa.as_str(),
                sesion.unwrap_or("")
            ));
        }
        fn avisar(&mut self, _: &Value, m: &str) {
            self.hechos.push(format!("aviso {m}"));
        }
        fn omitir_tick(&mut self, m: &str) {
            self.hechos.push(format!("tick {m}"));
        }
        fn prompt(&mut self, e: &Value) -> String {
            format!("en {}", e["directory"].as_str().unwrap_or(""))
        }
    }
}

#[test]
fn a_launch_blocks_before_the_cli_requeues_on_quota_and_is_uncertain_without_a_session() {
    use lanzar_doble::M;
    use relay_engine_base::lanzador::lanzar::{lanzar, FallaCli};
    let e = || serde_json::json!({"id": "P1", "ticket": "T"});
    let mut ok = M {
        cli: Some(Ok("ses_1".into())),
        ..M::default()
    };
    let mut x = e();
    assert_eq!(lanzar(&mut ok, &mut x, 9).as_deref(), Some("ses_1"));
    assert_eq!(
        ok.hechos,
        [
            "escribir preparado",
            "escribir cli",
            "cli en /wt",
            "registrar ses_1"
        ]
    );
    assert_eq!(
        (x["cli_desde"].as_i64(), x["isolation"].as_i64()),
        (Some(9), Some(1))
    );

    let mut prep = M {
        falla_prep: Some("línea de otro PM".into()),
        ..M::default()
    };
    let mut x = e();
    assert_eq!(lanzar(&mut prep, &mut x, 9), None);
    assert_eq!(x["status"], "blocked");
    assert!(
        prep.hechos.contains(&"mover .blocked".to_string())
            && !prep.hechos.iter().any(|h| h.starts_with("cli"))
    );

    let cuota = FallaCli::Cuota {
        harness: "opencode".into(),
        reanudar: None,
    };
    let mut q = M {
        cli: Some(Err(cuota)),
        ..M::default()
    };
    let mut x = e();
    assert_eq!(lanzar(&mut q, &mut x, 9), None);
    assert_eq!(x["status"], "pending");
    assert!(
        q.hechos.contains(&"mover .json".to_string())
            && q.hechos.contains(&"pausa opencode".to_string())
    );

    let mut rec = M {
        cli: Some(Err(FallaCli::Otra("rc 1".into()))),
        recuperada: Some("ses_r".into()),
        ..M::default()
    };
    assert_eq!(lanzar(&mut rec, &mut e(), 9).as_deref(), Some("ses_r"));

    let mut inc = M {
        cli: Some(Err(FallaCli::Otra("rc 1".into()))),
        ..M::default()
    };
    let mut x = e();
    assert_eq!(lanzar(&mut inc, &mut x, 9), None);
    assert_eq!(x["status"], "uncertain");
    assert!(
        !inc.hechos.iter().any(|h| h.starts_with("mover")),
        "the claim stays"
    );
}

/// RECIBO-QUITA-CAMPOS: the quota branch of `lanzar` removes `launcher_pid`
/// from its copy and writes through `escribir` + `mover`; with the real
/// writer over a real base, the pid claimed by `reclamar` must not survive
/// in the stored row the pending request comes back with.
#[test]
fn quota_requeue_drops_launcher_pid_from_the_stored_row() {
    use relay_core::evento::CausaCaida;
    use relay_engine_base::lanzador::lanzar::{lanzar, FallaCli, Mundo};
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};

    struct MundoBaseReal {
        root: PathBuf,
    }
    impl MundoBaseReal {
        fn ruta(entry: &Value) -> PathBuf {
            PathBuf::from(entry["_path"].as_str().unwrap_or(""))
        }
        fn escribir_real(&self, ruta: &Path, entry: &Value) {
            relay_engine::lanzador::reserva::escribir(
                &self.root,
                ruta,
                entry,
                "2026-12-10T01:00:00Z",
            )
            .unwrap();
        }
    }
    impl Mundo for MundoBaseReal {
        fn preparar(&mut self, _: &Value) -> Result<Value, String> {
            Ok(json!({"directory": "/wt"}))
        }
        fn reintentar_preparacion(&mut self, _: &mut Value, _: &str) -> bool {
            false
        }
        fn escribir(&mut self, entry: &Value) -> Result<(), String> {
            let ruta = Self::ruta(entry);
            self.escribir_real(&ruta, entry);
            Ok(())
        }
        fn arrancar(&mut self, _: &Value, _: &str) -> Result<String, FallaCli> {
            Err(FallaCli::Cuota {
                harness: "opencode".into(),
                reanudar: None,
            })
        }
        fn sesion_recuperada(&mut self, _: &Value) -> Option<String> {
            None
        }
        fn registrar(&mut self, _: &Value, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn registrada(&mut self, _: &str) -> Option<String> {
            None
        }
        fn mover(&mut self, entry: &mut Value, sufijo: &str) -> Result<(), String> {
            let origen = Self::ruta(entry);
            let base = origen.to_string_lossy();
            let raiz = base.trim_end_matches(".claim").trim_end_matches(".json");
            let destino = format!("{raiz}.json{sufijo}");
            let destino_ruta = PathBuf::from(&destino);
            self.escribir_real(&destino_ruta, entry);
            if origen != destino_ruta {
                let _ = std::fs::remove_file(&origen);
            }
            if let Some(m) = entry.as_object_mut() {
                m.insert("_path".into(), json!(destino));
            }
            Ok(())
        }
        fn pausar_harness(&mut self, _: &str, _: Option<&str>) {}
        fn sin_sesion(&mut self, _: &mut Value, _: CausaCaida, _: &str, _: Option<&str>) {}
        fn avisar(&mut self, _: &Value, _: &str) {}
        fn omitir_tick(&mut self, _: &str) {}
        fn prompt(&mut self, _: &Value) -> String {
            "p".into()
        }
    }

    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("inbox");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let id = "T-1--PM-x--1";
    let claim = q.join(format!("{id}.json.claim"));
    let mut entry = json!({
        "id": id, "ticket": "T-1", "pm": "PM-x", "status": "launching",
        "launcher_pid": 999_999, "fase": "reservado", "intentos": 0,
        "_path": claim.to_string_lossy(),
    });
    relay_engine::lanzador::reserva::escribir(&root, &claim, &entry, "2026-12-10T00:00:00Z")
        .unwrap();
    let mut m = MundoBaseReal { root: root.clone() };
    assert_eq!(lanzar(&mut m, &mut entry, 9), None);
    let fila = relay_log::receipt_at(&root, id).expect("la fila guardada");
    assert_eq!(fila["status"], json!("pending"), "{fila}");
    assert!(
        fila.get("launcher_pid").is_none(),
        "launcher_pid sobrevive en la fila reencolada por cuota: {fila}"
    );
}

/// A git fetch the network did not answer is not a request defect: the
/// launch goes back to the queue behind the retry deadline with no blocked
/// notice, and the next try (fetch healed) launches.
#[test]
fn a_fetch_failure_before_the_cli_requeues_and_the_next_try_launches() {
    use lanzar_doble::M;
    use relay_engine_base::lanzador::lanzar::lanzar;
    let mut m = M {
        falla_prep: Some(
            "fetch: fatal: unable to access 'https://x/r.git/': Could not resolve host: x".into(),
        ),
        cli: Some(Ok("ses_9".into())),
        ..M::default()
    };
    let mut x = serde_json::json!({"id": "P1", "ticket": "T"});
    assert_eq!(lanzar(&mut m, &mut x, 9), None);
    assert_eq!(x["status"], "pending", "back in the queue, not blocked");
    assert!(
        m.hechos.contains(&"reintento-prep".to_string())
            && m.hechos.contains(&"mover .json".to_string())
            && !m.hechos.contains(&"mover .blocked".to_string())
            && !m.hechos.iter().any(|h| h.starts_with("aviso")),
        "silent requeue: {:?}",
        m.hechos
    );
    // The fetch healed: the retry launches.
    assert_eq!(lanzar(&mut m, &mut x, 999).as_deref(), Some("ses_9"));
    assert_eq!(m.hechos.last().map(String::as_str), Some("registrar ses_9"));
}

/// RELANZAR-ACOTADO ronda 1: a fetch that never lands is not retried
/// forever — two automatic retries requeue silently, and the third
/// failure takes the blocked path with its notice instead of pending.
#[test]
fn a_fetch_failure_past_the_tope_blocks_with_a_notice() {
    use lanzar_doble::M;
    use relay_engine_base::lanzador::lanzar::lanzar;
    let fetch = || {
        Some("fetch: fatal: unable to access 'https://x/r.git/': connection refused".to_string())
    };
    let mut m = M {
        cli: Some(Ok("ses_9".into())),
        ..M::default()
    };
    let mut x = serde_json::json!({"id": "P1", "ticket": "T"});
    for esperado in [1, 2] {
        m.falla_prep = fetch();
        assert_eq!(lanzar(&mut m, &mut x, 9), None);
        assert_eq!(x["status"], "pending", "reintento {esperado} reencola");
        assert_eq!(x["fetch_intentos"], esperado);
        assert!(
            !m.hechos.iter().any(|h| h.starts_with("aviso")),
            "{:?}",
            m.hechos
        );
    }
    m.falla_prep = fetch();
    assert_eq!(lanzar(&mut m, &mut x, 9), None);
    assert_eq!(x["status"], "blocked", "al tercero bloquea, no reencola");
    assert!(
        x["error"].as_str().unwrap().contains("connection refused"),
        "conserva la causa: {x}"
    );
    assert!(
        m.hechos.contains(&"mover .blocked".to_string())
            && !m.hechos.contains(&"mover .json".to_string())
            || m.hechos.iter().filter(|h| *h == "mover .json").count() == 2,
        "los dos primeros movieron a la cola y el tercero a blocked: {:?}",
        m.hechos
    );
    assert!(
        m.hechos
            .iter()
            .any(|h| h.starts_with("aviso preparación rechazada antes del CLI")),
        "un solo aviso por el camino blocked: {:?}",
        m.hechos
    );
    assert!(
        !m.hechos.iter().any(|h| h.starts_with("cli")),
        "nunca arrancó el CLI: {:?}",
        m.hechos
    );
}

/// RELANZAR-ACOTADO ronda 1, sobre el mundo real: `Real` cuenta los
/// fallos de fetch del pedido (sin quemar el contador de CLI) y al
/// tercero deja de reencolar — devuelve `false` para que el llamador
/// tome el camino blocked + aviso.
#[test]
fn el_mundo_real_cuenta_los_fetch_y_al_tercero_no_reencola() {
    use relay_engine::lanzador::real::Real;
    use relay_engine_base::lanzador::lanzar::Mundo;
    use relay_git::arbol::GitCli;
    use relay_harness::lanzar_opencode::LanzarOpencode;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    let git = GitCli;
    let adapter = LanzarOpencode;
    let corriendo = |_: &serde_json::Value| None;
    let mut real = Real {
        root: &root,
        relay: None,
        git: &git,
        adapter: &adapter,
        harness: "opencode",
        binario: "opencode",
        modelo: None,
        tienda: None,
        corriendo: &corriendo,
        dev: None,
        superficie: None,
        hospedado: None,
    };
    let claim = root.join(".lanzar").join("P1.json.claim");
    let mut entry = serde_json::json!({
        "id": "P1", "ticket": "T", "pm": "PM-x",
        "_path": claim.to_string_lossy(),
        "status": "launching",
    });
    let error = "fetch: fatal: connection refused";
    for esperado in [1, 2] {
        assert!(
            Mundo::reintentar_preparacion(&mut real, &mut entry, error),
            "fallo {esperado}: reencola tras el plazo"
        );
        assert_eq!(entry["status"], "pending");
        assert_eq!(entry["fetch_intentos"], esperado);
        assert!(
            entry.get("intentos").is_none(),
            "un fetch no quema intentos de CLI: {entry}"
        );
    }
    assert!(
        !Mundo::reintentar_preparacion(&mut real, &mut entry, error),
        "tercer fallo: tope alcanzado, el llamador bloquea y avisa"
    );
    assert_eq!(entry["fetch_intentos"], 2);
}

/// LANZAMIENTO-SIN-DEV: the adapter's cause reaches the engine as data and
/// decides at once; the engine never waits 600 s to infer it.
#[test]
fn the_adapter_cause_decides_the_failed_launch() {
    use lanzar_doble::M;
    use relay_core::evento::CausaCaida;
    use relay_engine_base::lanzador::lanzar::{lanzar, FallaCli};
    let falla = |causa, sesion: Option<String>| FallaCli::SinSesion {
        causa,
        detalle: "el servicio no responde".into(),
        sesion,
    };
    let mut serv = M {
        cli: Some(Err(falla(CausaCaida::ServicioCaido, None))),
        ..M::default()
    };
    assert_eq!(
        lanzar(&mut serv, &mut serde_json::json!({"id": "P1"}), 9),
        None
    );
    assert_eq!(
        serv.hechos.last().map(String::as_str),
        Some("sin_sesion servicio_caido el servicio no responde ")
    );

    let mut dev = M {
        cli: Some(Err(falla(
            CausaCaida::SesionSinMensaje,
            Some("ses_1".into()),
        ))),
        ..M::default()
    };
    assert_eq!(
        lanzar(&mut dev, &mut serde_json::json!({"id": "P1"}), 9),
        None
    );
    assert_eq!(
        dev.hechos.last().map(String::as_str),
        Some("sin_sesion sesion_sin_mensaje el servicio no responde ses_1")
    );
}

#[test]
fn a_retry_reuses_the_open_pr_branch_found_through_the_launch_log() {
    use relay_engine_base::lanzador::rama_pr::reusar;
    let d = tempfile::tempdir().unwrap();
    let q = d.path().join(".lanzar");
    std::fs::create_dir_all(q.join("archivo/2026")).unwrap();
    std::fs::write(
        q.join("P0.delivery"),
        r#"{"status":"descartado","ticket":"T","pr":7,"branch":"dev/P0"}"#,
    )
    .unwrap();
    std::fs::write(
        q.join("archivo/2026/P1.delivery"),
        r#"{"status":"registered","pr":9,"branch":"dev/P1"}"#,
    )
    .unwrap();
    std::fs::write(
        q.join("log"),
        "{\"id\":\"P1\",\"ticket\":\"T\",\"session\":\"s\"}\n",
    )
    .unwrap();
    let retry = serde_json::json!({"id": "P2", "ticket": "T", "retry": true});
    assert_eq!(
        reusar(d.path(), &retry).unwrap(),
        serde_json::json!({"rama_pr": "dev/P1", "branch": "dev/P1", "pr_retry": 9})
    );
    assert!(
        reusar(d.path(), &serde_json::json!({"id": "P2", "ticket": "T"})).is_none(),
        "no retry"
    );
}

#[test]
fn recording_a_session_logs_it_once_takes_the_receipt_and_refuses_a_second_session() {
    use relay_engine::lanzador::registrar::registrar;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("g/inbox");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let claim = q.join("P1.json.claim");
    std::fs::write(&claim, "{}").unwrap();
    std::fs::write(
        q.join("P1.delivery"),
        r#"{"id":"P1","status":"encolado","ticket":"T"}"#,
    )
    .unwrap();
    let e = serde_json::json!({"id": "P1", "ticket": "T", "pm": "PM-a", "_path": claim.to_str().unwrap(), "branch": "dev/P1", "base": "b".repeat(40)});
    registrar(
        &root,
        &e,
        "ses_1",
        "opencode",
        None,
        "2026-12-08T10:00:00-03:00",
    )
    .unwrap();
    // FUENTE-UNICA-S6: the log append is cut; the receipt carries the
    // session, so the launch record lives in the `recibos` table. (The
    // `sesiones` registry row needs a project tree hash; this fixture has
    // none, so only the receipt row is asserted here — the registry row is
    // covered in `fuente_unica_s6`.)
    assert!(!q.join("log").exists());
    assert!(!claim.exists());
    let base = relay_log::connect_if_present(&relay_log::ruta_db(&root)).unwrap();
    let pid_ef = relay_core::ids::PedidoId::nuevo("P1").unwrap();
    let docs_ef = relay_log::mostrar_recibos(Some(&base), &root, &[pid_ef]).unwrap();
    let r: serde_json::Value = docs_ef.get("P1").cloned().flatten().expect("receipt row");
    assert_eq!(
        (
            r["status"].as_str(),
            r["branch"].as_str(),
            r["session"].as_str()
        ),
        (Some("lanzado"), Some("dev/P1"), Some("ses_1"))
    );
    let otra = registrar(&root, &e, "ses_2", "opencode", None, "x").unwrap_err();
    assert!(otra.contains("dos sesiones"), "{otra}");
}

/// The launch records the dev process with its start time, so a harness
/// without a session reader can still be asked whether its dev runs.
#[test]
fn registrar_records_the_dev_process_with_its_start_time() {
    use relay_engine::lanzador::registrar::registrar;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let claim = q.join("P2.json.claim");
    std::fs::write(&claim, "{}").unwrap();
    std::fs::write(
        q.join("P2.delivery"),
        r#"{"id":"P2","status":"encolado","ticket":"T"}"#,
    )
    .unwrap();
    let e = serde_json::json!({"id": "P2", "ticket": "T", "pm": "PM-a", "_path": claim.to_str().unwrap(), "branch": "dev/P2", "base": "b".repeat(40)});
    let yo = std::process::id();
    registrar(
        &root,
        &e,
        "56a8388e-7870-40c0-a69c-25a226c6cb87",
        "grok",
        Some(yo),
        "2026-12-17T10:00:00-03:00",
    )
    .unwrap();
    let r = relay_log::receipt_at(&root, "P2").expect("receipt row");
    assert_eq!(r["dev"]["pid"].as_u64(), Some(u64::from(yo)));
    let desde = r["dev"]["inicio"].as_u64().expect("start time recorded");
    assert!(
        relay_core::proceso::sigue(yo, desde),
        "the recorded process is this one"
    );
    assert_eq!(
        relay_engine::reacciones::viveza_de(&r, None, |_| false, relay_core::proceso::sigue),
        relay_engine::reacciones::Viveza::Viva
    );
}

#[test]
fn a_blocked_launch_is_a_task_with_relaunch_and_discard_and_an_uncertain_one_a_block() {
    use relay_engine::lanzador::aviso::texto;
    let root = std::path::Path::new("/g/inbox");
    let b = serde_json::json!({"id": "P1", "ticket": "T", "pm": "PM-a", "status": "blocked", "error": "línea ajena", "prompt": "/g/T.md"});
    let (clase, t) = texto(root, &b, "preparación rechazada.");
    assert_eq!(clase, "decision");
    assert!(t.starts_with("[encargo] T: preparación rechazada."));
    assert!(t.contains("inbox lanzar /g/inbox --ticket T --prompt /g/T.md --retry --causa"));
    assert!(t.contains("descartar /g/inbox --pedido P1 --causa"));
    for cause in [
        "rojo-dev",
        "alcance-partido",
        "bug-flujo",
        "choque-pr",
        "premisa-falsa",
    ] {
        assert!(t.contains(cause), "{t}");
    }
    let u = serde_json::json!({"id": "P1", "ticket": "T", "status": "uncertain"});
    assert_eq!(
        texto(root, &u, "inicio incierto"),
        ("bloqueo", "[bloqueo] T: inicio incierto".to_string())
    );
    assert!(
        relay_avisos::ruteo::po_allows("bloqueo"),
        "an uncertain start lands in the PO box"
    );
}

#[test]
fn a_quota_pause_marks_the_live_sessions_of_that_harness_once() {
    use relay_engine::lanzador::pausa::atender;
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("g/inbox");
    std::fs::create_dir_all(root.join(".lanzar")).unwrap();
    std::fs::write(
        root.join(".lanzar/log"),
        "{\"id\":\"P1\",\"ticket\":\"T\",\"session\":\"ses_vivo\",\"harness\":\"opencode\"}\n\
         {\"id\":\"P2\",\"ticket\":\"U\",\"session\":\"ses_muerto\",\"harness\":\"opencode\"}\n\
         {\"id\":\"P3\",\"ticket\":\"V\",\"session\":\"ses_otro\",\"harness\":\"claude\"}\n",
    )
    .unwrap();
    let corre = |e: &serde_json::Value| Some(e["session"] != "ses_muerto");
    assert!(atender(&root, None, "opencode", "2026-12-08T15:00:00+00:00", &corre).unwrap());
    let marca: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join(".cuota-opencode")).unwrap())
            .unwrap();
    assert_eq!(marca["sesiones"], serde_json::json!(["ses_vivo"]));
    assert!(
        !atender(&root, None, "opencode", "2026-12-08T16:00:00+00:00", &corre).unwrap(),
        "once"
    );
    assert!(atender(&root, None, "Mal Nombre", "x", &corre).is_err());
}

#[test]
fn orphan_claims_record_return_or_hold_uncertain_with_one_notice() {
    use relay_engine_base::lanzador::reconciliar::{reconciliar, Reconcilio};
    use serde_json::{json, Value};
    #[derive(Default)]
    struct Doble {
        registradas: Vec<String>,
        avisos: Vec<String>,
    }
    impl Reconcilio for Doble {
        fn respaldo(&mut self, _: &Value) -> (Option<String>, bool) {
            (None, true)
        }
        fn registrar(&mut self, e: &Value, sid: &str) -> Result<(), String> {
            self.registradas
                .push(format!("{}={sid}", e["id"].as_str().unwrap()));
            Ok(())
        }
        fn pid_vivo(&self, _: u64) -> bool {
            false
        }
        fn escribir(&mut self, ruta: &std::path::Path, e: &Value) -> Result<(), String> {
            std::fs::write(ruta, e.to_string()).map_err(|x| x.to_string())
        }
        fn avisar_pm(&mut self, _: &Value, t: &str) {
            self.avisos.push(t.into());
        }
        fn avisar_error(&mut self, _: &Value, m: &str) {
            self.avisos.push(m.into());
        }
    }
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("inbox");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    std::fs::write(q.join("log"), "{\"id\":\"P1\",\"session\":\"ses_a\"}\n").unwrap();
    let reclamo = |id: &str, intentos: u64| {
        json!({"id": id, "ticket": "T", "status": "launching", "launcher_pid": 999_999,
               "fase": "reservado", "intentos": intentos})
    };
    for (id, n) in [("P1", 0), ("P2", 0), ("P3", 2)] {
        std::fs::write(
            q.join(format!("{id}.json.claim")),
            reclamo(id, n).to_string(),
        )
        .unwrap();
    }
    let mut r = Doble::default();
    reconciliar(&mut r, &root, 1e10);
    assert_eq!(r.registradas, vec!["P1=ses_a"]);
    assert!(q.join("P2.json").is_file(), "sure + expired goes back");
    assert!(q.join("P3.json.claim").is_file(), "out of retries stays");
    assert_eq!(r.avisos.len(), 2);
    reconciliar(&mut r, &root, 1e10);
    assert_eq!(r.avisos.len(), 2, "the uncertain notice goes once");
}

/// The queue stores `harness: null` until the launch decides it. The receipt
/// must end with the harness that ran: null reads as the default one, and a
/// stop then asks the wrong harness.
#[test]
fn registrar_replaces_the_null_harness_the_queue_left() {
    use relay_engine::lanzador::registrar::registrar;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inbox");
    let q = root.join(".lanzar");
    std::fs::create_dir_all(&q).unwrap();
    let claim = q.join("P3.json.claim");
    std::fs::write(&claim, "{}").unwrap();
    std::fs::write(
        q.join("P3.delivery"),
        r#"{"id":"P3","status":"encolado","ticket":"T","harness":null}"#,
    )
    .unwrap();
    let e = serde_json::json!({"id": "P3", "ticket": "T", "pm": "PM-a", "harness": null, "_path": claim.to_str().unwrap(), "branch": "dev/P3", "base": "b".repeat(40)});
    registrar(
        &root,
        &e,
        "56a8388e-7870-40c0-a69c-25a226c6cb87",
        "claude",
        None,
        "2027-01-01T10:00:00-03:00",
    )
    .unwrap();
    let r = relay_log::receipt_at(&root, "P3").expect("receipt row");
    assert_eq!(r["harness"], "claude");
}
