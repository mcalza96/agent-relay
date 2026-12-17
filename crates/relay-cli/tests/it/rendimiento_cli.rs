//! RENDIMIENTO-CMD: `relay rendimiento <gestion>` mide con las fuentes que el
//! flujo ya registra y no escribe nada.
//!
//! Pasos: un `eventos.db` temporal de dos pedidos con un par invertido deja
//! medianas exactas y el invertido fuera. Gate: un `gate-cola.jsonl` que
//! repite un id cuenta solo su última fila. Subcomandos: agrupa por los dos
//! primeros tokens y respeta la ventana. Procesos: el agrupador clasifica un
//! proceso real con los ejecutables que declara un adapter de prueba. Disco:
//! cada ruta administrada sale con su tamaño.
//!
//! Solo usa rutas y comandos de siempre (gestion temporal, `AGENT_RELAY_DIR`,
//! `HOME`, el binario compilado), así que en un árbol sin la función falla en
//! las aserciones de abajo, nunca en un import.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn ahora_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64
}

/// Instante del flujo en el formato que escribe eventos.db.
fn iso(epoch: i64) -> String {
    relay_observe::metricas::fecha::Ts { utc: epoch, off: 0 }.iso()
}

struct Mundo {
    _tmp: tempfile::TempDir,
    base: PathBuf,
    gestion: PathBuf,
    machine: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(tmp.path()).expect("canon");
        let gestion = base.join("gestion");
        let machine = base.join("machine");
        let home = base.join("home");
        let repo = base.join("app");
        for d in [&gestion, &machine, &home, &repo] {
            std::fs::create_dir_all(d).expect("dir");
        }
        std::fs::create_dir_all(gestion.join("inbox")).expect("inbox");
        // Un repo de verdad: la raíz de worktrees se resuelve con git.
        let estado = Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(&repo)
            .status()
            .expect("git init");
        assert!(estado.success(), "git init");
        Mundo {
            _tmp: tmp,
            base,
            gestion,
            machine,
            home,
            repo,
        }
    }

    fn gestion_s(&self) -> String {
        self.gestion.display().to_string()
    }

    fn correr(&self, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(binary())
            .args(args)
            .current_dir(&self.repo)
            .env("AGENT_RELAY_DIR", &self.machine)
            .env("HOME", &self.home)
            .env_remove("CARGO_TARGET_DIR")
            .output()
            .expect("relay runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    }

    fn json(&self, args: &[&str]) -> serde_json::Value {
        let (code, out, err) = self.correr(args);
        assert_eq!(code, 0, "rendimiento sale 0: {err}");
        serde_json::from_str(&out).expect("json")
    }
}

fn crear_eventos(gestion: &Path, filas: &[(i64, &str, &str)]) {
    let dir = gestion.join("inbox").join(".relay");
    std::fs::create_dir_all(&dir).expect("dir eventos");
    let base = rusqlite::Connection::open(dir.join("eventos.db")).expect("eventos.db");
    base.execute_batch(
        "CREATE TABLE eventos(
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           pedido TEXT NOT NULL,
           tipo TEXT NOT NULL,
           ts TEXT NOT NULL
         );",
    )
    .expect("esquema");
    for (epoch, pedido, tipo) in filas {
        base.execute(
            "INSERT INTO eventos(pedido, tipo, ts) VALUES (?1, ?2, ?3)",
            rusqlite::params![pedido, tipo, iso(*epoch)],
        )
        .expect("fila");
    }
}

fn escribir_jsonl(ruta: &Path, filas: &[serde_json::Value]) {
    if let Some(dir) = ruta.parent() {
        std::fs::create_dir_all(dir).expect("dir");
    }
    let texto = filas
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(ruta, texto + "\n").expect("jsonl");
}

#[test]
fn pasos_descarta_el_par_invertido_y_da_medianas_exactas() {
    let m = Mundo::nuevo();
    let t = ahora_epoch() - 3_600;
    crear_eventos(
        &m.gestion,
        &[
            // Pedido A: P1 invertido (Arrancado antes de Lanzado) y P2 de 630 s.
            (t, "A--PM-x--1", "Lanzado"),
            (t - 30, "A--PM-x--1", "Arrancado"),
            (t + 600, "A--PM-x--1", "Entregado"),
            // Pedido B: P1 de 120 s y P2 de 600 s.
            (t, "B--PM-x--2", "Lanzado"),
            (t + 120, "B--PM-x--2", "Arrancado"),
            (t + 720, "B--PM-x--2", "Entregado"),
        ],
    );
    let v = m.json(&["rendimiento", &m.gestion_s(), "--json"]);
    let p1 = &v["pasos"][0];
    assert_eq!(p1["paso"], "P1");
    assert_eq!(p1["n"], serde_json::json!(1), "el par invertido no cuenta");
    assert_eq!(p1["mediana_s"], serde_json::json!(120.0));
    let p2 = &v["pasos"][1];
    assert_eq!(p2["n"], serde_json::json!(2));
    assert_eq!(p2["mediana_s"], serde_json::json!(615.0));
    assert_eq!(p2["p90_s"], serde_json::json!(630.0));

    let (code, texto, _) = m.correr(&["rendimiento", &m.gestion_s()]);
    assert_eq!(code, 0);
    assert!(texto.contains("## Pasos del flujo"), "{texto}");
}

#[test]
fn gate_cuenta_solo_la_ultima_fila_por_id() {
    let m = Mundo::nuevo();
    let t = ahora_epoch() as f64 - 600.0;
    let fila = |id: &str, tipo: &str, encolado: f64, inicio: f64, estado: &str, veredicto: f64| {
        serde_json::json!({
            "id": id,
            "tipo": tipo,
            "encolado_ts": encolado,
            "inicio_ts": inicio,
            "veredicto": {"estado": estado, "detalle": "", "ts": veredicto},
        })
    };
    escribir_jsonl(
        &m.gestion.join(".sesiones/gate-cola.jsonl"),
        &[
            // G-1 repetido: la última fila (espera 200 s, corrida 60 s, rojo) gana.
            fila("G-1", "entrega", t, t + 100.0, "ok", t + 160.0),
            fila("G-1", "entrega", t, t + 200.0, "rojo", t + 260.0),
            // G-2: merge, espera 300 s y corrida 120 s.
            fila("G-2", "merge", t, t + 300.0, "ok", t + 420.0),
            // G-3: fuera de la ventana de 1 día.
            fila(
                "G-3",
                "entrega",
                t - 2.0 * 86_400.0,
                t - 2.0 * 86_400.0 + 50.0,
                "ok",
                t - 2.0 * 86_400.0 + 90.0,
            ),
        ],
    );
    let v = m.json(&["rendimiento", &m.gestion_s(), "--json"]);
    let gate = v["gate"].as_array().expect("gate");
    let de = |tipo: &str| {
        gate.iter()
            .find(|f| f["tipo"] == tipo)
            .unwrap_or_else(|| panic!("fila {tipo}: {gate:?}"))
    };
    let entrega = de("entrega");
    assert_eq!(entrega["n"], serde_json::json!(1));
    assert_eq!(entrega["no_ok"], serde_json::json!(1));
    assert_eq!(entrega["espera_mediana_s"], serde_json::json!(200.0));
    assert_eq!(entrega["corrida_mediana_s"], serde_json::json!(60.0));
    let merge = de("merge");
    assert_eq!(merge["n"], serde_json::json!(1));
    assert_eq!(merge["no_ok"], serde_json::json!(0));
    assert_eq!(merge["espera_mediana_s"], serde_json::json!(300.0));
    assert_eq!(merge["corrida_mediana_s"], serde_json::json!(120.0));
}

#[test]
fn subcomandos_agrupa_por_dos_tokens_y_respeta_la_ventana() {
    let m = Mundo::nuevo();
    let t = ahora_epoch() - 60;
    let fuera = t - 2 * 86_400;
    let linea = |ts: i64, cmd: &str, ms: i64| {
        serde_json::json!({
            "ts": ts, "cmd": cmd, "ms": ms, "code": 0,
            "git": [0, 0], "gh": [0, 0], "lentas": [],
        })
    };
    escribir_jsonl(
        &m.machine.join("tiempos.jsonl"),
        &[
            linea(t, "dev_worktree entregar", 1_000),
            linea(t, "dev_worktree entregar --pedido X", 3_000),
            linea(t, "recursos slot", 2_000),
            linea(fuera, "dev_worktree entregar", 999_999),
        ],
    );
    let v = m.json(&["rendimiento", &m.gestion_s(), "--json"]);
    let subs = v["subcomandos"].as_array().expect("subcomandos");
    let de = |cmd: &str| {
        subs.iter()
            .find(|f| f["cmd"] == cmd)
            .unwrap_or_else(|| panic!("grupo {cmd}: {subs:?}"))
    };
    let entregar = de("dev_worktree entregar");
    assert_eq!(entregar["llamadas"], serde_json::json!(2));
    assert_eq!(entregar["total_ms"], serde_json::json!(4_000));
    assert_eq!(entregar["mediana_ms"], serde_json::json!(2_000.0));
    assert_eq!(entregar["max_ms"], serde_json::json!(3_000));
    assert_eq!(de("recursos slot")["llamadas"], serde_json::json!(1));

    // --dias 3 abre la ventana: la línea de dos días atrás entra.
    let v = m.json(&["rendimiento", &m.gestion_s(), "--dias", "3", "--json"]);
    let subs = v["subcomandos"].as_array().expect("subcomandos");
    let entregar = subs
        .iter()
        .find(|f| f["cmd"] == "dev_worktree entregar")
        .expect("grupo");
    assert_eq!(entregar["llamadas"], serde_json::json!(3));
    assert_eq!(entregar["total_ms"], serde_json::json!(1_003_999));
}

#[test]
fn subcomando_de_larga_vida_sale_del_top_y_va_a_su_seccion() {
    let m = Mundo::nuevo();
    let t = ahora_epoch() - 60;
    let linea = |ts: i64, cmd: &str, ms: i64| {
        serde_json::json!({
            "ts": ts, "cmd": cmd, "ms": ms, "code": 0,
            "git": [0, 0], "gh": [0, 0], "lentas": [],
        })
    };
    escribir_jsonl(
        &m.machine.join("tiempos.jsonl"),
        &[
            // Un vigía vive con su sesión: 47 min de mediana por llamada.
            linea(t, "lanzar vigia", 2_820_000),
            linea(t, "recursos slot", 2_000),
        ],
    );
    let v = m.json(&["rendimiento", &m.gestion_s(), "--json"]);
    let subs = v["subcomandos"].as_array().expect("subcomandos");
    assert!(
        subs.iter().all(|f| f["cmd"] != "lanzar vigia"),
        "el vigía no compite en el top: {subs:?}"
    );
    let largos = v["subcomandos_largos"].as_array().expect("largos");
    let vigia = largos
        .iter()
        .find(|f| f["cmd"] == "lanzar vigia")
        .unwrap_or_else(|| panic!("vigía en su sección: {largos:?}"));
    assert_eq!(vigia["llamadas"], serde_json::json!(1));
    assert_eq!(vigia["total_ms"], serde_json::json!(2_820_000));
    assert_eq!(vigia["max_ms"], serde_json::json!(2_820_000));

    let (code, texto, _) = m.correr(&["rendimiento", &m.gestion_s()]);
    assert_eq!(code, 0);
    assert!(texto.contains("## Subcomandos de larga vida"), "{texto}");
}

#[cfg(unix)]
#[test]
fn procesos_clasifica_el_harness_que_declara_el_adapter() {
    let m = Mundo::nuevo();
    let adapters = m.repo.join("adapters").join("prueba");
    std::fs::create_dir_all(&adapters).expect("adapters");
    std::fs::write(
        adapters.join("adapter.toml"),
        "variables_sesion = []\nejecutables = [\"harness-prueba\"]\n",
    )
    .expect("adapter");
    // Un proceso real con el nombre del ejecutable declarado: la foto lo ve.
    // Enlace (no copia) al binario del sistema: el argv[0] es el nombre del adapter.
    let bin = m.base.join("harness-prueba");
    std::os::unix::fs::symlink("/bin/sleep", &bin).expect("enlace");
    let mut hijo = Command::new(&bin).arg("30").spawn().expect("hijo");
    std::thread::sleep(std::time::Duration::from_millis(150));
    let (code, out, err) = m.correr(&["rendimiento", &m.gestion_s(), "--json"]);
    // El hijo se apaga antes de cualquier aserción: en un árbol sin la función
    // el test falla sin dejar el proceso vivo.
    hijo.kill().ok();
    hijo.wait().ok();
    assert_eq!(code, 0, "rendimiento sale 0: {err}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("json");
    let procesos = v["procesos"].as_array().expect("procesos");
    let prueba = procesos
        .iter()
        .find(|f| f["tipo"] == "prueba")
        .unwrap_or_else(|| panic!("harness prueba: {procesos:?}"));
    assert!(prueba["n"].as_u64().unwrap_or(0) >= 1);
}

#[test]
fn disco_mide_las_rutas_administradas() {
    let m = Mundo::nuevo();
    std::fs::create_dir_all(m.gestion.join(".sesiones")).expect("sesiones");
    std::fs::write(m.gestion.join(".sesiones/registro"), vec![b'x'; 100]).expect("sesiones");
    let relay_dir = m.gestion.join("inbox").join(".relay");
    std::fs::create_dir_all(&relay_dir).expect("relay");
    std::fs::write(relay_dir.join("registro"), vec![b'x'; 200]).expect("relay");
    std::fs::write(m.machine.join("registro"), vec![b'x'; 300]).expect("machine");
    let worktrees = m.base.join(".scrum-worktrees").join("app");
    std::fs::create_dir_all(worktrees.join("wt")).expect("worktrees");
    std::fs::write(worktrees.join("wt/archivo"), vec![b'x'; 400]).expect("worktree");
    let target = m.base.join("target");
    std::fs::create_dir_all(&target).expect("target");
    std::fs::write(target.join("archivo"), vec![b'x'; 500]).expect("target");
    let cache = m.home.join(".cache/relay");
    std::fs::create_dir_all(&cache).expect("cache");
    std::fs::write(cache.join("archivo"), vec![b'x'; 600]).expect("cache");
    std::fs::create_dir_all(m.repo.join(".agent-relay")).expect("config");
    std::fs::write(
        m.repo.join(".agent-relay/proyecto.toml"),
        format!(
            "[entorno_dev]\nCARGO_TARGET_DIR = {:?}\n\n[resources.cache]\ndir = \"~/.cache/relay\"\n",
            target.display().to_string()
        ),
    )
    .expect("proyecto.toml");

    let v = m.json(&["rendimiento", &m.gestion_s(), "--json"]);
    let rutas = v["disco"]["rutas"].as_array().expect("disco");
    let de = |nombre: &str| {
        rutas
            .iter()
            .find(|r| r["nombre"] == nombre)
            .unwrap_or_else(|| panic!("ruta {nombre}: {rutas:?}"))
    };
    assert_eq!(de("worktrees")["bytes"], serde_json::json!(400));
    assert_eq!(
        de("target (CARGO_TARGET_DIR)")["bytes"],
        serde_json::json!(500)
    );
    assert_eq!(de("sesiones")["bytes"], serde_json::json!(100));
    assert_eq!(de("inbox/.relay")["bytes"], serde_json::json!(200));
    assert_eq!(de("~/.agent-relay")["bytes"], serde_json::json!(300));
    let cache_fila = de("cache ([resources.cache])");
    assert_eq!(cache_fila["bytes"], serde_json::json!(600));
    assert_eq!(
        cache_fila["ruta"],
        serde_json::json!(m.home.join(".cache/relay").display().to_string())
    );
    assert!(v["disco"]["libre_gb"].as_f64().unwrap_or(0.0) > 0.0);
}
