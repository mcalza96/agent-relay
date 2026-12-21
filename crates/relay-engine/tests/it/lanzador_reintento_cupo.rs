//! LANZADOR-REINTENTO-Y-CUPO: el rechazo por recursos se reintenta por
//! plazo, el cupo de máquina se decide y toma bajo un solo candado, y un
//! pedido «encolado» se descarta sin lanzar.
//!
//! Cada test nombra el punto del ticket que cierra; donde el mecanismo ya
//! existía (plazos, reparto, conteo de vivos) el test fija el eslabón nuevo
//! y cita el eslabón previo.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use relay_core::entorno::Criador;
use relay_core::testkit::{FakeProcess, FakeSpawner};
use relay_engine::cupo::{puede_lanzar, reparto, Recursos};
use relay_engine::lanzador::elegir::Candidato;
use relay_engine::lanzador::reintento;
use relay_engine::lanzador::uno::{uno, Resultado, Tick};
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct Casa {
    anterior: Option<std::ffi::OsString>,
}

impl Casa {
    fn fijar(dir: &Path) -> Self {
        let anterior = std::env::var_os("AGENT_RELAY_DIR");
        std::env::set_var("AGENT_RELAY_DIR", dir);
        Self { anterior }
    }
}

impl Drop for Casa {
    fn drop(&mut self) {
        match &self.anterior {
            Some(v) => std::env::set_var("AGENT_RELAY_DIR", v),
            None => std::env::remove_var("AGENT_RELAY_DIR"),
        }
    }
}

/// The suite marker turns the consumer into a no-op (`Resultado::EnSuite`),
/// so a test that asserts the launcher event cannot see it. These tests use
/// a fake spawner, never a real launch, and nextest runs one process per
/// test: dropping the marker here touches nobody else.
struct SinSuite {
    anterior: Option<std::ffi::OsString>,
}

impl SinSuite {
    fn quitar() -> Self {
        let clave = relay_core::entorno::SUITE;
        let anterior = std::env::var_os(clave);
        std::env::remove_var(clave);
        Self { anterior }
    }
}

impl Drop for SinSuite {
    fn drop(&mut self) {
        if let Some(v) = &self.anterior {
            std::env::set_var(relay_core::entorno::SUITE, v);
        }
    }
}

fn inbox(dir: &Path) -> PathBuf {
    let inbox = dir.join("inbox");
    std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
    inbox
}

fn gestion(dir: &Path, nombre: &str) -> PathBuf {
    let g = dir.join(nombre);
    std::fs::create_dir_all(g.join("inbox/.lanzar")).unwrap();
    std::fs::create_dir_all(g.join("epic-x")).unwrap();
    std::fs::write(
        g.join("epic-x/STATUS.md"),
        "| Ticket | Title | Owner | State |\n|---|---|---|---|\n",
    )
    .unwrap();
    g
}

/// Punto 1, eslabón decisión: un tick rechazado por disco registra el plazo;
/// el mecanismo de plazos existente lo dispara; con disco recuperado el
/// permiso se da sin tick manual.
#[test]
fn rechazo_por_disco_deja_plazo_y_al_recuperarse_permite() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = inbox(tmp.path());
    let mut conteo = HashMap::new();
    conteo.insert("g".to_string(), 0usize);
    let (puede, razon) = puede_lanzar(
        12,
        &conteo,
        "g",
        &|_| false,
        &Recursos {
            disco_libre_gb: 1.0,
            memoria_baja: false,
        },
        20.0,
    );
    assert!(!puede);
    let razon = razon.expect("motivo");
    assert!(razon.starts_with("free disk"), "{razon}");
    // El tick rechazado registra el plazo: primer reintento en 2 minutos.
    reintento::registrar(&inbox, &razon, 1_000.0);
    let arriendo = relay_engine::plazos::Arriendo::leer(
        &inbox.join(".lanzar").join(reintento::REINTENTO_PLAZO),
    )
    .expect("plazo");
    assert_eq!(arriendo.fin, 1_000.0 + 120.0);
    // El mecanismo existente lo dispara: el plazo vence y avisa una vez.
    let mut plazos = relay_engine::plazos::Plazos::nuevos();
    plazos.registrar(vec![relay_engine::plazos::Plazo {
        id: inbox
            .join(".lanzar")
            .join(reintento::REINTENTO_PLAZO)
            .to_string_lossy()
            .into_owned(),
        fin_base: arriendo.fin,
        dueno: Some(arriendo.pid),
    }]);
    let acciones = plazos.tick(1_000.0 + 121.0);
    assert_eq!(acciones.len(), 2, "avisa y escala una vez");
    assert!(reintento::inbox_de_plazo(
        &inbox
            .join(".lanzar")
            .join(reintento::REINTENTO_PLAZO)
            .to_string_lossy()
    )
    .is_some());
    // Con disco recuperado el permiso se da: el despertar lanza sin tick manual.
    let (puede, _) = puede_lanzar(
        12,
        &conteo,
        "g",
        &|_| false,
        &Recursos {
            disco_libre_gb: 35.0,
            memoria_baja: false,
        },
        20.0,
    );
    assert!(puede);
    reintento::limpiar(&inbox);
    assert!(!inbox
        .join(".lanzar")
        .join(reintento::REINTENTO_PLAZO)
        .exists());
}

/// Test spawner: records argv, hands out the shared fake child.
#[derive(Default)]
struct Registra {
    criador: FakeSpawner,
    lanzados: Mutex<Vec<Vec<String>>>,
}

impl Criador for Registra {
    type Hijo = FakeProcess;

    fn lanzar(&mut self, programa: &str, args: &[&str]) -> Result<FakeProcess, String> {
        let mut v = vec![programa.to_string()];
        v.extend(args.iter().map(|a| (*a).to_string()));
        self.lanzados.lock().unwrap().push(v);
        self.criador.lanzar(programa, args)
    }
}

/// Punto 1, eslabón despertar: el plazo vencido dispara el evento lanzar del
/// buzón, con el mismo argv que `relay inbox lanzar`.
#[test]
fn el_plazo_vencido_dispara_el_lanzar_del_buzon() {
    // let _suite = SinSuite::quitar();
    let tmp = tempfile::tempdir().unwrap();
    let inbox = inbox(tmp.path());
    let relay = tmp.path().join("relay");
    std::fs::write(&relay, "").unwrap();
    let mut m = Registra::default();
    assert!(reintento::disparar_con(&inbox, &relay, 1_000.0, &mut m));
    let lanzados = m.lanzados.lock().unwrap();
    assert_eq!(lanzados.len(), 1);
    assert_eq!(
        lanzados[0],
        vec![
            relay.to_string_lossy().into_owned(),
            "lanzar".to_string(),
            inbox.to_string_lossy().into_owned(),
        ]
    );
    assert!(!reintento::disparar_con(
        &inbox,
        &tmp.path().join("sin-relay"),
        1_000.0,
        &mut Registra::default()
    ));
}

/// Punto 1, eslabón despertar por fin de dev: B fue rechazado por cupo;
/// al terminar un dev de A, B despierta de una vez y toma el cupo liberado
/// por parte justa por encima de A.
#[test]
fn fin_de_dev_despierta_al_rechazado_por_cupo() {
    // let _suite = SinSuite::quitar();
    let tmp = tempfile::tempdir().unwrap();
    let casa = tmp.path().join("casa");
    std::fs::create_dir_all(&casa).unwrap();
    let a = gestion(tmp.path(), "a-gestion");
    let b = gestion(tmp.path(), "b-gestion");
    std::fs::write(
        casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = \"{}\ngestion = '{}'\n[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            tmp.path().join("a").display(),
            a.display(),
            tmp.path().join("b").display(),
            b.display(),
        ),
    )
    .unwrap();
    let inbox_b = b.join("inbox");
    reintento::registrar(&inbox_b, "sin cupo de máquina (12/12)", 1_000.0);
    // Solo B espera: A nunca fue rechazado.
    assert_eq!(reintento::rechazados(Some(&casa)).len(), 1);
    let relay = tmp.path().join("relay");
    std::fs::write(&relay, "").unwrap();
    let m = Mutex::new(Registra::default());
    let disparados: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let despiertos = reintento::despertar_con(Some(&casa), &|inbox| {
        disparados.lock().unwrap().push(inbox.to_path_buf());
        reintento::disparar_con(inbox, &relay, 1_000.0, &mut *m.lock().unwrap());
    });
    assert_eq!(despiertos, 1);
    assert_eq!(*disparados.lock().unwrap(), vec![inbox_b.clone()]);
    assert!(
        m.lock().unwrap().lanzados.lock().unwrap().len() == 1,
        "B relanza su tick"
    );
    assert!(
        !inbox_b.join(".lanzar").join(".cupo-rechazado").exists(),
        "despertó: no vuelve a despertar sin un rechazo nuevo"
    );
    assert!(reintento::rechazados(Some(&casa)).is_empty());
    // Y con el cupo que el dev de A liberó, B lo toma por parte justa por
    // encima de A (reparto existente: 2 de tope, A con 1, B con 0 y demanda).
    let mut conteo = HashMap::new();
    conteo.insert("a".to_string(), 1usize);
    conteo.insert("b".to_string(), 0usize);
    assert!(reparto(2, &conteo, "b", &|_| true).0, "B lanza");
    assert!(!reparto(2, &conteo, "a", &|_| true).0, "A espera a B");
}

/// Punto 2, eslabón composición: el tick cuenta, decide y toma bajo el
/// candado de máquina (el de gestión queda para el resto del tick).
#[test]
fn el_tick_toma_el_cupo_bajo_el_candado_de_maquina() {
    #[derive(Default)]
    struct Mundo {
        eventos: Vec<String>,
        lleno: bool,
    }
    impl Tick for Mundo {
        fn acquire(&mut self) {
            self.eventos.push("gestion".into());
        }
        fn candado_maquina(&mut self) {
            self.eventos.push("maquina".into());
        }
        fn soltar(&mut self) {
            self.eventos.push("suelta-gestion".into());
        }
        fn soltar_maquina(&mut self) {
            self.eventos.push("suelta-maquina".into());
        }
        fn reconciliar(&mut self) {}
        fn vivos(&mut self) -> (usize, usize) {
            (0, 0)
        }
        fn puede(&mut self, _: usize) -> (bool, Option<String>) {
            self.eventos.push("puede".into());
            (!self.lleno, self.lleno.then(|| "sin cupo".into()))
        }
        fn cupo_lleno(&mut self, _: usize, _: usize, _: Option<&str>) {
            self.eventos.push("lleno".into());
        }
        fn cupo_libre(&mut self) {}
        fn cola(&mut self) -> Vec<Candidato> {
            vec![Candidato::nuevo("x".into(), json!({"id": "P1"}))]
        }
        fn pausa(&mut self) -> Option<Option<String>> {
            None
        }
        fn harness(&self, _: &Candidato) -> String {
            "opencode".into()
        }
        fn cuota_agotada(&self, _: &str) -> bool {
            false
        }
        fn omitir(&mut self, _: &str) {}
        fn rechazo(&mut self, _: &mut Candidato, _: &str) -> Option<String> {
            None
        }
        fn bloquear(&mut self, _: &mut Candidato, _: &str) -> bool {
            false
        }
        fn reclamar(&mut self, _: &mut Candidato) -> Result<(), String> {
            self.eventos.push("toma".into());
            Ok(())
        }
        fn proyectar(&mut self, _: &str, _: &str) {}
        fn reap(&mut self) {}
        fn lanzar(&mut self, _: Candidato) -> Option<String> {
            self.eventos.push("lanza".into());
            Some("ses".into())
        }
    }
    let mut vista = BTreeSet::new();
    let mut m = Mundo::default();
    assert_eq!(uno(&mut m, &mut vista), Resultado::Lanzado("ses".into()));
    let orden = |e: &str| m.eventos.iter().position(|x| x == e).unwrap();
    assert!(orden("maquina") < orden("puede"), "decide bajo el candado");
    assert!(orden("puede") < orden("toma"), "toma bajo el candado");
    assert!(
        orden("toma") < orden("suelta-maquina"),
        "toma bajo el candado"
    );
    assert!(
        orden("suelta-maquina") < orden("lanza"),
        "lanza fuera del candado"
    );
    assert!(orden("suelta-maquina") < orden("suelta-gestion"));
    // Rechazado: también suelta el candado de máquina.
    let mut m = Mundo {
        lleno: true,
        ..Mundo::default()
    };
    assert_eq!(uno(&mut m, &mut vista), Resultado::Vacio);
    assert_eq!(
        m.eventos,
        vec![
            "gestion",
            "maquina",
            "puede",
            "lleno",
            "suelta-maquina",
            "suelta-gestion"
        ]
    );
}

/// Punto 2, carrera real: dos gestiones (dos procesos) tickean a la vez con
/// un solo cupo libre; la cuenta, la decisión y la toma van bajo el candado
/// de máquina, así que exactamente una lanza.
const HIJO: &str = "LANZADOR_CARRERA_HIJO";
const CASA_HIJO: &str = "LANZADOR_CARRERA_CASA";
const CUENTA_HIJO: &str = "LANZADOR_CARRERA_CUENTA";

#[test]
fn carrera_hijo() {
    let Ok(yo) = std::env::var(HIJO) else {
        return;
    };
    if yo.is_empty() {
        return;
    }
    let casa = PathBuf::from(std::env::var(CASA_HIJO).unwrap());
    let cuenta = PathBuf::from(std::env::var(CUENTA_HIJO).unwrap());
    std::env::set_var("AGENT_RELAY_DIR", &casa);
    let _guardia = relay_request::candado::candado_maquina(&cuenta).expect("candado");
    let mut conteo = HashMap::new();
    for g in ["a", "b"] {
        let n = std::fs::read_dir(cuenta.join(g))
            .map(|rd| rd.count())
            .unwrap_or(0);
        conteo.insert(g.to_string(), n);
    }
    let (puede, _) = reparto(1, &conteo, &yo, &|_: &str| true);
    if puede {
        std::fs::write(
            cuenta
                .join(&yo)
                .join(format!("toma-{}", std::process::id())),
            "",
        )
        .unwrap();
    }
}

#[test]
fn dos_gestiones_en_carrera_nunca_exceden_el_cupo() {
    if std::env::var(HIJO).is_ok() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let _casa = Casa::fijar(&tmp.path().join("casa"));
    let cuenta = tmp.path().join("cuenta");
    std::fs::create_dir_all(cuenta.join("a")).unwrap();
    std::fs::create_dir_all(cuenta.join("b")).unwrap();
    let exe = std::env::current_exe().unwrap();
    let mut hijos = Vec::new();
    for yo in ["a", "b"] {
        hijos.push(
            std::process::Command::new(&exe)
                .args([
                    "--exact",
                    "lanzador_reintento_cupo::carrera_hijo",
                    "--nocapture",
                ])
                .env(HIJO, yo)
                .env(CASA_HIJO, tmp.path().join("casa"))
                .env(CUENTA_HIJO, &cuenta)
                .spawn()
                .unwrap(),
        );
    }
    for mut h in hijos {
        assert!(h.wait().unwrap().success(), "el hijo termina");
    }
    let total: usize = ["a", "b"]
        .iter()
        .map(|g| {
            std::fs::read_dir(cuenta.join(g))
                .map(|rd| rd.count())
                .unwrap_or(0)
        })
        .sum();
    assert_eq!(total, 1, "un solo cupo libre, un solo lanzamiento");
}

/// Punto 4: un dev entregado con la sesión terminada no cuenta como vivo.
#[test]
fn entregado_con_sesion_terminada_no_cuenta() {
    let tmp = tempfile::tempdir().unwrap();
    let inbox = inbox(tmp.path());
    std::fs::write(
        inbox.join(".lanzar").join("log"),
        "{\"id\":\"D--PM-x--1\",\"ticket\":\"D\",\"session\":\"muerta\"}\n",
    )
    .unwrap();
    let recibo = |estado: &str| {
        std::fs::write(
            inbox.join(".lanzar").join("D--PM-x--1.delivery"),
            json!({"id": "D--PM-x--1", "status": estado, "session": "muerta"}).to_string(),
        )
        .unwrap();
    };
    // Entregado: terminal aunque el arnés ya no observe la sesión.
    recibo("entregado");
    assert!(
        relay_engine::lanzador::vivos::vivos_en(&inbox, &|_| None).is_empty(),
        "entregado no guarda cupo a ciegas"
    );
    // Lanzado sin sesión viva: no cuenta cuando el arnés lo ve muerto.
    recibo("lanzado");
    assert!(relay_engine::lanzador::vivos::vivos_en(&inbox, &|_| Some(false)).is_empty());
    // A ciegas cuenta (fail-closed): un arnés que no observa no libera cupo.
    assert_eq!(
        relay_engine::lanzador::vivos::vivos_en(&inbox, &|_| None).len(),
        1
    );
}
