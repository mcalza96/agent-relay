//! UI-PULSO (fase 1): `relay panel --foto` muestra el pulso de solo
//! lectura de la gestion (pedidos por estado, cola del gate con su
//! veredicto, PRs y PMs), y sin motor sigue mostrando el ultimo estado sin
//! escribir nada. PANEL-MUESTRA-RECHAZO: `--foto` tambien muestra cada
//! pedido rechazado al lanzar con ticket, motivo y arreglo.
//!
//! Este test solo usa rutas largas (un gestion temporal, un
//! `proyectos.toml`, el binario construido), asi que en un arbol sin la
//! funcionalidad falla en las aserciones de abajo, nunca en un import.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_relay"))
}

struct Mundo {
    _tmp: tempfile::TempDir,
    gestion: PathBuf,
    machine: PathBuf,
    home: PathBuf,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = relay_core::fs::canonical(tmp.path()).expect("canon");
        let gestion = base.join("gestion");
        let machine = base.join("machine");
        let home = base.join("home");
        std::fs::create_dir_all(gestion.join("inbox").join(".relay")).expect("inbox");
        std::fs::create_dir_all(&machine).expect("machine");
        std::fs::create_dir_all(&home).expect("home");
        let registro = format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            gestion.display(),
            gestion.display()
        );
        std::fs::write(machine.join("proyectos.toml"), registro).expect("registro");
        Mundo {
            _tmp: tmp,
            gestion,
            machine,
            home,
        }
    }

    fn inbox(&self) -> PathBuf {
        self.gestion.join("inbox")
    }

    fn correr(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(binary())
            .args(args)
            .env("AGENT_RELAY_DIR", &self.machine)
            .env("HOME", &self.home)
            .output()
            .expect("relay runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )
    }

    /// Un pedido lanzado con su entrada de cola y su veredicto de gate.
    fn plantar_pedido(&self, id: &str, ticket: &str) {
        let base = relay_log::conectar(&relay_log::ruta_db(&self.inbox())).expect("db");
        let datos =
            serde_json::json!({"id": id, "ticket": ticket, "status": "lanzado"}).to_string();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) VALUES(?1, ?2, 'h', '.delivery', ?3)",
            rusqlite::params![id, datos, "2026-12-01 12:00 +0000"],
        )
        .expect("recibo");
        drop(base);
        std::fs::create_dir_all(self.inbox().join(".lanzar")).expect("lanzar");
        std::fs::write(
            self.inbox().join(".lanzar").join(format!("{id}.json")),
            format!("{{\"id\":\"{id}\",\"ticket\":\"{ticket}\",\"status\":\"lanzado\"}}"),
        )
        .expect("cola");
        let mut base = relay_log::conectar(&relay_log::ruta_db(&self.inbox())).expect("db");
        relay_log::gate::registrar(
            &mut base,
            &serde_json::json!({
                "ticket": ticket,
                "resultado": "ok-incremental",
                "modo": "incremental",
                "inicio": "2026-12-01T12:00:00Z",
                "sha": "abc123",
            }),
        )
        .expect("gate");
    }
}

#[test]
fn foto_muestra_el_pulso_con_el_dato_nuevo() {
    let m = Mundo::nuevo();
    m.plantar_pedido("T-7--PM-x--1", "T-7");
    let (code, out) = m.correr(&["panel", "--foto"]);
    assert_eq!(code, 0, "panel --foto sale 0");
    assert!(out.contains("pulso"), "cabeza del pulso:\n{out}");
    assert!(
        out.contains("pedidos por estado"),
        "seccion de pedidos:\n{out}"
    );
    assert!(out.contains("T-7"), "el dato nuevo esta:\n{out}");
    assert!(out.contains("cola del gate"), "seccion de cola:\n{out}");
    assert!(out.contains("encolado"), "la etapa de la cola:\n{out}");
    assert!(
        out.contains("ok-incremental"),
        "el veredicto del gate:\n{out}"
    );
    assert!(out.contains("== prs =="), "seccion de prs:\n{out}");
    assert!(out.contains("== pms y devs =="), "seccion de pms:\n{out}");
}

const MOTIVO_REJ: &str = "falta la fila sintetica de REJ-9 en el tablero";

/// Un pedido rechazado al lanzar: recibo `blocked` con el motivo en `error`.
fn plantar_bloqueado(m: &Mundo, id: &str, ticket: &str, status: &str, motivo: &str) {
    let base = relay_log::conectar(&relay_log::ruta_db(&m.inbox())).expect("db");
    let datos = serde_json::json!({
        "id": id, "ticket": ticket, "status": status, "error": motivo,
        "prompt": "/nonexistent/synth-prompt.md",
    })
    .to_string();
    base.execute(
        "INSERT INTO recibos(id, datos, huella, sufijo, ts) \
         VALUES(?1, ?2, 'h', '.json', '2026-12-01 12:00 +0000') \
         ON CONFLICT(id) DO UPDATE SET datos = excluded.datos",
        rusqlite::params![id, datos],
    )
    .expect("recibo");
}

#[test]
fn foto_muestra_el_rechazo_con_ticket_motivo_y_arreglo() {
    let m = Mundo::nuevo();
    plantar_bloqueado(&m, "REJ-9--PM-x--1", "REJ-9", "blocked", MOTIVO_REJ);
    let (code, out) = m.correr(&["panel", "--foto"]);
    assert_eq!(code, 0, "panel --foto sale 0");
    assert!(out.contains("== rechazados =="), "seccion:\n{out}");
    assert!(out.contains("REJ-9"), "ticket:\n{out}");
    assert!(out.contains(MOTIVO_REJ), "motivo:\n{out}");
    assert!(
        out.contains("relanza con relay inbox lanzar"),
        "arreglo de relanzar:\n{out}"
    );
    assert!(
        out.contains("descarta con relay dev_worktree descartar"),
        "arreglo de descartar:\n{out}"
    );

    plantar_bloqueado(&m, "REJ-9--PM-x--1", "REJ-9", "discarded", MOTIVO_REJ);
    let (code, out) = m.correr(&["panel", "--foto"]);
    assert_eq!(code, 0, "panel --foto sale 0 tras descartar");
    assert!(
        !out.contains("rechazados"),
        "descartado ya no se muestra:\n{out}"
    );
    assert!(
        !out.contains(MOTIVO_REJ),
        "el motivo ya no se muestra:\n{out}"
    );
}

#[test]
fn sin_motor_la_vista_muestra_el_ultimo_estado_y_no_escribe() {
    let m = Mundo::nuevo();
    let db = relay_log::ruta_db(&m.inbox());
    assert!(!db.is_file(), "parte sin base");
    let (code, out) = m.correr(&["panel", "--foto"]);
    assert_eq!(code, 0, "panel --foto sale 0 sin motor");
    assert!(out.contains("sin motor"), "avisa que no hay motor:\n{out}");
    assert!(
        out.contains("pedidos por estado"),
        "las secciones existen igual:\n{out}"
    );
    assert!(
        !db.is_file(),
        "la UI nunca escribe en eventos.db: la base sigue sin existir"
    );
}
