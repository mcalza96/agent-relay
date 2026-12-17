//! MAPA-USO-MEDIDO: `relay mapa uso <gestion> --desde FECHA` prints,
//! per role and day, injected maps with their omission rate (parsed
//! from the tick-log measurements) against own calls to map tools
//! (`[mapa] herramientas`, by MCP name or CLI program) and blind
//! exploration (grep/glob/read), read from a synthetic opencode store.
//! `relay estado --rol tecnica` adds the `Mapa: <rol> exploró a ciegas
//! N veces sin mapa hoy` line only for roles over `[mapa] alerta_ciegas`.
//! On main none of this exists, so these fail on the stdout assertions,
//! not on an import error.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

fn hoy() -> String {
    let out = Command::new("date").arg("+%F").output().expect("date runs");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn ahora_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

struct Mundo {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    wt: PathBuf,
    gestion: PathBuf,
}

/// Scratch world: a project config, a gestion with a tick log and a
/// session registry, and an opencode store with three sessions —
/// `ses-dev` (title `dev …`), `ses-pm` and `ses-po` (registry) —
/// calling tools today (and dev once yesterday).
impl Mundo {
    fn nuevo(config_mapa: &str) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = relay_core::fs::canonical(tmp.path()).unwrap();
        let home = base.join("home");
        let wt = base.join("wt");
        let gestion = base.join("gestion");
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(wt.join(".agent-relay")).unwrap();
        std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
        std::fs::create_dir_all(home.join(".local/share/opencode")).unwrap();
        std::fs::write(
            wt.join(".agent-relay/proyecto.toml"),
            format!("[mapa]\ncomando = \"true\"\n{config_mapa}max_chars = 4000\ntimeout_s = 10\n"),
        )
        .unwrap();
        std::fs::write(
            inbox.join(".pm-sessions.json"),
            "{\"PM-ejecutable\":\"ses-pm\",\"PO\":\"ses-po\"}",
        )
        .unwrap();
        let hoy = hoy();
        std::fs::write(
            inbox.join(".lanzar/tick.log"),
            format!(
                "{hoy}T08:00:00-03:00 mapa proveedor=codegraph chars=100 ms=5\n\
                 {hoy}T08:01:00-03:00 mapa proveedor=codegraph chars=90 ms=5\n\
                 {hoy}T08:02:00-03:00 mapa omitido proveedor=codegraph motivo=fallo ms=5\n\
                 {hoy}T08:03:00-03:00 mapa-alta proveedor=mcview archivos=2 chars=10 ms=5\n\
                 {hoy}T08:04:00-03:00 mapa-compactacion sesion=ses-po proveedor=mcview archivos=a.rs chars=5 ms=1\n\
                 {hoy}T08:05:00-03:00 mapa-duplicados proveedor=mcview candidatos=1 chars=2 ms=1\n\
                 2000-01-01T08:00:00-03:00 mapa proveedor=codegraph chars=1 ms=1\n"
            ),
        )
        .unwrap();

        let db =
            rusqlite::Connection::open(home.join(".local/share/opencode/opencode.db")).unwrap();
        db.execute("CREATE TABLE session (id TEXT, title TEXT)", [])
            .unwrap();
        db.execute(
            "CREATE TABLE part (session_id TEXT, time_created INTEGER, data TEXT)",
            [],
        )
        .unwrap();
        for (sid, titulo) in [
            ("ses-dev", "dev MAPA-USO-MEDIDO [pedido-1]"),
            ("ses-pm", "PM-ejecutable"),
            ("ses-po", "PO"),
        ] {
            db.execute("INSERT INTO session VALUES (?1, ?2)", [sid, titulo])
                .unwrap();
        }
        let ahora = ahora_ms();
        let ayer = ahora - 86_400_000;
        let parte = |sid: &str, ts: i64, data: &str| {
            db.execute(
                "INSERT INTO part VALUES (?1, ?2, ?3)",
                rusqlite::params![sid, ts, data],
            )
            .unwrap();
        };
        // dev today: 2 CLI map calls, 1 by MCP name, 3 reads, 1 grep,
        // 1 edit (counts nowhere); yesterday 5 reads (out of window).
        for _ in 0..2 {
            parte(
                "ses-dev",
                ahora,
                "{\"type\":\"tool\",\"tool\":\"bash\",\"state\":{\"input\":{\"command\":\"mcview --orient src/a.rs\"}}}",
            );
        }
        parte(
            "ses-dev",
            ahora,
            "{\"type\":\"tool\",\"tool\":\"codegraph_context\"}",
        );
        for _ in 0..3 {
            parte("ses-dev", ahora, "{\"type\":\"tool\",\"tool\":\"read\"}");
        }
        parte("ses-dev", ahora, "{\"type\":\"tool\",\"tool\":\"grep\"}");
        parte("ses-dev", ahora, "{\"type\":\"tool\",\"tool\":\"edit\"}");
        for _ in 0..5 {
            parte("ses-dev", ayer, "{\"type\":\"tool\",\"tool\":\"read\"}");
        }
        // PM today: 1 own, 1 blind — exactly at the 0.5 threshold.
        parte(
            "ses-pm",
            ahora,
            "{\"type\":\"tool\",\"tool\":\"mcview_orient\"}",
        );
        parte("ses-pm", ahora, "{\"type\":\"tool\",\"tool\":\"glob\"}");
        // PO today: only blind calls.
        for _ in 0..2 {
            parte("ses-po", ahora, "{\"type\":\"tool\",\"tool\":\"read\"}");
        }

        Mundo {
            _tmp: tmp,
            home,
            wt,
            gestion,
        }
    }

    fn relay(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(bin())
            .args(args)
            .current_dir(&self.wt)
            .env("HOME", &self.home)
            .env_remove("OPENCODE_DB")
            .env("AGENT_RELAY_MAPA_DIR", self.wt.join("estado-mapa"))
            .output()
            .expect("relay runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
    }

    fn uso(&self) -> (i32, String) {
        self.relay(&[
            "mapa",
            "uso",
            &self.gestion.to_string_lossy(),
            "--desde",
            &hoy(),
        ])
    }

    fn estado_tecnica(&self) -> (i32, String) {
        self.relay(&[
            "estado",
            &self.gestion.to_string_lossy(),
            "--rol",
            "tecnica",
        ])
    }
}

const CONFIG: &str = "herramientas = [\"mcview\", \"codegraph\"]\nalerta_ciegas = 0.5\n";

#[test]
fn uso_imprime_inyectados_y_clasificacion_por_rol() {
    let m = Mundo::nuevo(CONFIG);
    let (code, out) = m.uso();
    assert_eq!(code, 0, "mapa uso exits 0: {out}");
    let hoy = hoy();
    for esperado in [
        format!("rol=dev dia={hoy} inyectados=2 omitidos=1 omision=33.3% propias=3 ciegas=4 ciegas_pct=57.1%"),
        format!("rol=PM dia={hoy} inyectados=1 omitidos=0 omision=0.0% propias=1 ciegas=1 ciegas_pct=50.0%"),
        format!("rol=PO dia={hoy} inyectados=1 omitidos=0 omision=0.0% propias=0 ciegas=2 ciegas_pct=100.0%"),
    ] {
        assert!(out.contains(&esperado), "falta {esperado:?} en:\n{out}");
    }
}

#[test]
fn estado_tecnica_alerta_solo_sobre_el_umbral() {
    let m = Mundo::nuevo(CONFIG);
    let (code, out) = m.estado_tecnica();
    assert_eq!(code, 0, "estado exits 0: {out}");
    assert!(
        out.contains("Mapa: dev exploró a ciegas 4 veces sin mapa hoy"),
        "dev supera el umbral: {out}"
    );
    assert!(
        out.contains("Mapa: PO exploró a ciegas 2 veces sin mapa hoy"),
        "PO solo explora a ciegas: {out}"
    );
    assert!(
        !out.contains("Mapa: PM exploró"),
        "PM está justo en el umbral, sin alerta: {out}"
    );
}

#[test]
fn sin_alerta_ciegas_no_hay_alerta_aunque_sobre() {
    let m = Mundo::nuevo("herramientas = [\"mcview\", \"codegraph\"]\n");
    let (code, out) = m.estado_tecnica();
    assert_eq!(code, 0, "estado exits 0: {out}");
    assert!(
        !out.contains("exploró a ciegas"),
        "sin la clave no hay alerta: {out}"
    );
}

#[test]
fn sin_herramientas_ninguna_llamada_es_propia() {
    let m = Mundo::nuevo("alerta_ciegas = 0.5\n");
    let (code, out) = m.uso();
    assert_eq!(code, 0, "mapa uso exits 0: {out}");
    assert!(
        out.contains("rol=dev") && out.contains("propias=0 ciegas=4"),
        "sin patrón no hay propias: {out}"
    );
}
