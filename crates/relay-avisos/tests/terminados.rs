//! Finished devs tell their PM once, with a ticket obligation (RUST-95).
#![allow(clippy::expect_used)]

use std::collections::HashMap;
use std::path::PathBuf;

use tempfile::TempDir;

use relay_avisos::evidencia::{Sesiones, Tienda, Turno};
use relay_avisos::terminados::{pasar_terminados, Buzones, Destino, Resultado};
use relay_harness::sesion::Estado;
use relay_notify::mailbox::Mailbox;

const AHORA_MS: i64 = 1_800_000_000_000;

#[derive(Default)]
struct Falso {
    estados: HashMap<String, Estado>,
    turnos: HashMap<String, Turno>,
    commits: HashMap<String, Vec<String>>,
    trabajos: HashMap<String, (String, i64)>,
}

impl Sesiones for Falso {
    fn estado(&self, sesion: &str) -> Option<Estado> {
        self.estados.get(sesion).copied()
    }
    fn turno(&self, sesion: &str) -> Turno {
        self.turnos.get(sesion).cloned().unwrap_or_default()
    }
    fn commits(&self, sesion: &str) -> Vec<String> {
        self.commits.get(sesion).cloned().unwrap_or_default()
    }
    fn trabajo(&self, sesion: &str) -> Option<(String, i64)> {
        self.trabajos.get(sesion).cloned()
    }
}

struct Mundo {
    _tmp: TempDir,
    raiz: PathBuf,
    base: rusqlite::Connection,
    sesiones: Falso,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = TempDir::new().expect("tempdir");
        let raiz = tmp.path().join("inbox");
        std::fs::create_dir_all(raiz.join(".lanzar")).expect("lanzar dir");
        let base = relay_log::conectar(&relay_log::ruta_db(&raiz)).expect("eventos.db");
        Self {
            _tmp: tmp,
            raiz,
            base,
            sesiones: Falso::default(),
        }
    }

    fn lanzar(&self, sesion: &str, pm: &str, ticket: &str, pedido: &str) {
        let linea = serde_json::json!({
            "session": sesion, "pm": pm, "ticket": ticket, "id": pedido,
            "directory": "/tmp/wt-1", "expected": null,
        });
        let ruta = self.raiz.join(".lanzar").join("log");
        let antes = std::fs::read_to_string(&ruta).unwrap_or_default();
        std::fs::write(&ruta, format!("{antes}{linea}\n")).expect("log");
    }

    fn muerta(&mut self, sesion: &str, turno: Turno) {
        self.sesiones
            .estados
            .insert(sesion.to_string(), Estado::Muerta);
        self.sesiones.turnos.insert(sesion.to_string(), turno);
    }

    fn pasa_con(&self, destino: &mut dyn Destino) -> Vec<String> {
        pasar_terminados(&self.raiz, AHORA_MS, &self.sesiones, destino)
    }

    fn pasa(&self) -> Vec<String> {
        let mut buzones = Buzones {
            base: &self.base,
            raiz: &self.raiz,
        };
        self.pasa_con(&mut buzones)
    }

    fn textos(&self, buzon: &str) -> Vec<String> {
        Mailbox::new(&self.raiz, buzon)
            .expect("mailbox")
            .messages()
            .expect("messages")
            .into_iter()
            .map(|m| m.text)
            .collect()
    }

    fn marcas(&self, archivo: &str) -> Vec<String> {
        std::fs::read_to_string(self.raiz.join(".lanzar").join(archivo))
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    }

    fn compromisos_abiertos(&self) -> Vec<(String, String, Option<String>)> {
        self.base
            .prepare(
                "SELECT para, id, objeto FROM compromiso WHERE cerrada_ts IS NULL ORDER BY para, id",
            )
            .expect("stmt")
            .query_map([], |f| Ok((f.get(0)?, f.get(1)?, f.get(2)?)))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("collect")
    }
}

fn turno_vivo(prompt: &str) -> Turno {
    Turno {
        vivo: true,
        prompt: prompt.to_string(),
        shell: Vec::new(),
    }
}

#[test]
fn dead_archived_session_opens_a_ticket_obligation() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta("ses-1", Turno::default());

    let lineas = mundo.pasa();
    assert_eq!(lineas.len(), 1, "{lineas:?}");
    let textos = mundo.textos("PM-x");
    assert_eq!(textos.len(), 1, "{textos:?}");
    assert!(
        textos[0].starts_with("[encargo] X terminó sin entregar"),
        "{textos:?}"
    );

    let abiertos = mundo.compromisos_abiertos();
    assert_eq!(abiertos.len(), 1, "{abiertos:?}");
    assert_eq!(abiertos[0].0, "PM-x");
    assert_eq!(abiertos[0].2.as_deref(), Some("ticket:X"), "{abiertos:?}");
    assert_eq!(mundo.marcas(".aviso-dev"), vec!["ses-1".to_string()]);
}

#[test]
fn delivery_means_handed_over() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta("ses-1", turno_vivo("terminé el ticket"));
    std::fs::write(mundo.raiz.join(".lanzar").join("X--PM-x--1.delivery"), "{}").expect("delivery");

    mundo.pasa();
    let textos = mundo.textos("PM-x");
    assert_eq!(textos.len(), 1, "{textos:?}");
    assert!(
        textos[0].contains("terminó y entregó sin avisarte"),
        "{textos:?}"
    );
}

#[test]
fn commits_or_reports_without_delivery_mean_unhanded_work() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta("ses-1", turno_vivo("avancé"));
    mundo
        .sesiones
        .commits
        .insert("ses-1".to_string(), vec!["abc1234".to_string()]);
    mundo.lanzar("ses-2", "PM-x", "Y", "Y--PM-x--1");
    mundo.muerta("ses-2", turno_vivo("listo"));
    let gr = mundo.raiz.parent().expect("gestion").to_path_buf();
    std::fs::create_dir_all(gr.join("epic-a")).expect("epic");
    std::fs::write(
        gr.join("epic-a").join("STATUS.md"),
        "| Y | t | d | reported |\n",
    )
    .expect("status");

    mundo.pasa();
    let textos = mundo.textos("PM-x");
    assert_eq!(textos.len(), 2, "{textos:?}");
    let de_x = textos
        .iter()
        .find(|t| t.contains("commits abc1234"))
        .expect("commits text");
    assert!(
        de_x.contains("terminó con trabajo sin `entregar`"),
        "{de_x:?}"
    );
    let de_y = textos
        .iter()
        .find(|t| t.contains("reported: sí"))
        .expect("reported text");
    assert!(
        de_y.contains("terminó con trabajo sin `entregar`"),
        "{de_y:?}"
    );
}

/// FUENTE-UNICA-R3 item 14: a `.delivery` row without its file still
/// means handed over (the single relay-log delivery enumeration).
#[test]
fn db_only_delivery_row_means_handed_over() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta("ses-1", turno_vivo("terminé el ticket"));
    mundo
        .base
        .execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES('X--PM-x--1', ?1, 'h', '.delivery', '2026-12-05T00:00:00Z')",
            [serde_json::json!({"id": "X--PM-x--1", "status": "delivered"}).to_string()],
        )
        .expect("delivery row");

    mundo.pasa();
    let textos = mundo.textos("PM-x");
    assert_eq!(textos.len(), 1, "{textos:?}");
    assert!(
        textos[0].contains("terminó y entregó sin avisarte"),
        "{textos:?}"
    );
}

#[test]
fn second_pass_does_not_repeat() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta("ses-1", Turno::default());

    assert_eq!(mundo.pasa().len(), 1);
    assert!(mundo.pasa().is_empty());
    assert_eq!(mundo.textos("PM-x").len(), 1);
}

struct FallaUna {
    fallos: usize,
    enviados: Vec<(String, String, Option<String>)>,
}

impl Destino for FallaUna {
    fn asegurar(
        &mut self,
        para: &str,
        accion: &relay_avisos::siguiente::Accion,
        _hechos: &relay_avisos::siguiente::Hechos,
        _cuando: &str,
        _clave: &str,
        objeto: Option<&str>,
    ) -> Result<Resultado, relay_avisos::Error> {
        if self.fallos > 0 {
            self.fallos -= 1;
            return Err(relay_avisos::Error::Drenaje("caído".to_string()));
        }
        self.enviados.push((
            para.to_string(),
            format!("{accion:?}"),
            objeto.map(str::to_string),
        ));
        Ok(Resultado {
            id: format!("M-{}", self.enviados.len()),
            is_new: true,
        })
    }
}

#[test]
fn failed_send_retries_on_the_next_pass() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta("ses-1", Turno::default());

    let mut destino = FallaUna {
        fallos: 1,
        enviados: Vec::new(),
    };
    assert!(mundo.pasa_con(&mut destino).is_empty());
    assert!(destino.enviados.is_empty());
    assert!(mundo.marcas(".aviso-dev").is_empty());
    assert_eq!(mundo.marcas(".aviso-pendiente"), vec!["ses-1".to_string()]);

    assert_eq!(mundo.pasa_con(&mut destino).len(), 1);
    assert_eq!(destino.enviados.len(), 1);
    assert_eq!(mundo.marcas(".aviso-dev"), vec!["ses-1".to_string()]);
    assert!(mundo.marcas(".aviso-pendiente").is_empty());
}

#[test]
fn busy_or_idle_without_a_turn_sends_nothing() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-ocupada", "PM-x", "X", "X--PM-x--1");
    mundo
        .sesiones
        .estados
        .insert("ses-ocupada".to_string(), Estado::Ocupada);
    mundo
        .sesiones
        .turnos
        .insert("ses-ocupada".to_string(), turno_vivo("trabajando"));
    mundo.lanzar("ses-quieta", "PM-x", "Y", "Y--PM-x--1");
    mundo
        .sesiones
        .estados
        .insert("ses-quieta".to_string(), Estado::Inactiva);

    assert!(mundo.pasa().is_empty());
    assert!(mundo.textos("PM-x").is_empty());
    assert!(mundo.marcas(".aviso-dev").is_empty());
}

#[test]
fn idle_with_a_turn_and_no_receipt_sends() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo
        .sesiones
        .estados
        .insert("ses-1".to_string(), Estado::Inactiva);
    mundo
        .sesiones
        .turnos
        .insert("ses-1".to_string(), turno_vivo("quedé a medias"));

    mundo.pasa();
    let textos = mundo.textos("PM-x");
    assert_eq!(textos.len(), 1, "{textos:?}");
    assert!(
        textos[0].starts_with("[encargo] X terminó sin entregar"),
        "{textos:?}"
    );
}

#[test]
fn dev_who_wrote_its_pm_is_only_marked() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta(
        "ses-1",
        Turno {
            vivo: true,
            prompt: "listo".to_string(),
            shell: vec!["relay inbox send --to PM-x 'avancé'".to_string()],
        },
    );

    assert!(mundo.pasa().is_empty());
    assert!(mundo.textos("PM-x").is_empty());
    assert_eq!(mundo.marcas(".aviso-dev"), vec!["ses-1".to_string()]);
}

#[test]
fn dev_who_wrote_its_pm_with_commits_and_no_receipt_still_notifies() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-1", "PM-x", "X", "X--PM-x--1");
    mundo.muerta(
        "ses-1",
        Turno {
            vivo: true,
            prompt: "listo".to_string(),
            shell: vec!["relay inbox send --to PM-x '[reporte] listo para entregar'".to_string()],
        },
    );
    mundo
        .sesiones
        .commits
        .insert("ses-1".to_string(), vec!["abc1234".to_string()]);

    assert_eq!(mundo.pasa().len(), 1);
    let textos = mundo.textos("PM-x");
    assert_eq!(textos.len(), 1, "{textos:?}");
    assert!(
        textos[0].contains("terminó con trabajo sin `entregar`") && textos[0].contains("abc1234"),
        "{textos:?}"
    );
    assert_eq!(
        mundo.compromisos_abiertos().len(),
        1,
        "the notice opens an obligation"
    );
}

#[test]
fn fresh_job_waits_and_stale_job_is_noted() {
    let mut mundo = Mundo::nuevo();
    mundo.lanzar("ses-fresco", "PM-x", "X", "X--PM-x--1");
    mundo.muerta("ses-fresco", Turno::default());
    mundo.sesiones.trabajos.insert(
        "ses-fresco".to_string(),
        ("job-1".to_string(), AHORA_MS - 60_000),
    );
    mundo.lanzar("ses-colgado", "PM-x", "Y", "Y--PM-x--1");
    mundo.muerta("ses-colgado", Turno::default());
    mundo.sesiones.trabajos.insert(
        "ses-colgado".to_string(),
        ("job-2".to_string(), AHORA_MS - 2 * 1_800_000),
    );

    mundo.pasa();
    let textos = mundo.textos("PM-x");
    assert_eq!(textos.len(), 1, "{textos:?}");
    assert!(textos[0].contains("Job job-2 sin cierre"), "{textos:?}");
    assert_eq!(mundo.marcas(".aviso-dev"), vec!["ses-colgado".to_string()]);
}

#[test]
fn store_history_reads_prompt_shell_commits_and_jobs() {
    let tmp = TempDir::new().expect("tempdir");
    let db_path = tmp.path().join("opencode.db");
    let base = rusqlite::Connection::open(&db_path).expect("open");
    base.execute_batch(
        "CREATE TABLE session_v2(id TEXT PRIMARY KEY, time_archived INTEGER, time_busy INTEGER,
          time_idle INTEGER, directory TEXT, title TEXT);
         CREATE TABLE session_message(session_id TEXT, type TEXT, time_created INTEGER,
          time_updated INTEGER, data TEXT);
         INSERT INTO session_v2 VALUES ('ses-9', 1700000000000, 3, 2, '/tmp/wt', 'dev T');
         INSERT INTO session_message VALUES ('ses-9', 'user', 100, NULL, '{\"text\":\"haz X\"}');
         INSERT INTO session_message VALUES ('ses-9', 'assistant', 200, NULL,
          '{\"content\":[{\"type\":\"tool\",\"state\":{\"input\":{\"command\":\"git commit -m avance\"},
          \"content\":[{\"text\":\"[main abc1234] listo\"}]}}]}');
         INSERT INTO session_message VALUES ('ses-9', 'assistant', 300, NULL,
          '{\"content\":[{\"type\":\"tool\",\"state\":{\"input\":{\"command\":\"relay inbox send --to PM-x hola\"},
          \"content\":[]}}]}');
         INSERT INTO session_message VALUES ('ses-9', 'assistant', 400, NULL,
          '{\"content\":[{\"type\":\"tool\",\"state\":{\"metadata\":{\"shellID\":\"job-7\"}}}]}');
         INSERT INTO session_message VALUES ('ses-9', 'synthetic', 500, NULL,
          '{\"metadata\":{\"jobID\":\"job-7\"}}');
         INSERT INTO session_message VALUES ('ses-9', 'assistant', 600, NULL,
          '{\"content\":[{\"type\":\"tool\",\"state\":{\"metadata\":{\"shellID\":\"job-8\"}}}]}');",
    ).expect("seed");
    drop(base);

    let tienda = Tienda::en(db_path);
    assert_eq!(tienda.estado("ses-9"), Some(Estado::Muerta));
    assert_eq!(tienda.estado("ses-otra"), Some(Estado::Muerta));
    let turno = tienda.turno("ses-9");
    assert!(turno.vivo);
    assert_eq!(turno.prompt, "haz X");
    assert!(
        turno
            .shell
            .iter()
            .any(|c| c.contains("inbox send --to PM-x")),
        "{turno:?}"
    );
    assert_eq!(tienda.commits("ses-9"), vec!["abc1234".to_string()]);
    assert_eq!(tienda.trabajo("ses-9"), Some(("job-8".to_string(), 600)));
    assert_eq!(tienda.trabajo("ses-otra"), None);
}
