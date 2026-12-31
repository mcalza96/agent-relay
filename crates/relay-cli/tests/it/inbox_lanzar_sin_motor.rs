//! PUE-4: sin binario en la skill, `relay inbox lanzar` solo sale 0 con
//! vigilancia verificada (entrada válida en el registro de la casa y
//! `motor.pid` vivo). Sin ella encola durable, deja la marca
//! `espera_sin_motor` en la BD de la gestión y sale ≠ 0 con error
//! accionable. Casa siempre temporal (`AGENT_RELAY_DIR` propio).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

struct Mundo {
    _dir: tempfile::TempDir,
    project: PathBuf,
    gestion: PathBuf,
    root: PathBuf,
    prompt: PathBuf,
    skill: PathBuf,
    casa: PathBuf,
}

impl Mundo {
    fn nuevo() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = relay_core::fs::canonical(dir.path()).unwrap();
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).unwrap();
        std::fs::create_dir_all(root.join(".relay")).unwrap();
        let project = base.join("app");
        std::fs::create_dir_all(project.join(".agent-relay")).unwrap();
        std::fs::write(
            project.join(".agent-relay/local.toml"),
            format!("gestion = '{}'\n", gestion.display()),
        )
        .unwrap();
        std::fs::write(project.join(".agent-relay/proyecto.toml"), "").unwrap();
        let prompt = gestion.join("T-1.md");
        std::fs::write(&prompt, "TO: dev T-1\n").unwrap();
        // Skill sin binario: la rama bajo prueba.
        let skill = base.join("skill-vacia");
        std::fs::create_dir_all(&skill).unwrap();
        let casa = base.join("casa");
        std::fs::create_dir_all(&casa).unwrap();
        Mundo {
            _dir: dir,
            project,
            gestion,
            root,
            prompt,
            skill,
            casa,
        }
    }

    fn relay(&self) -> Command {
        let mut cmd = relay_core::testkit::bin::relay!();
        cmd.env("AGENT_RELAY_SKILL", &self.skill)
            .env("AGENT_RELAY_DIR", &self.casa)
            .env_remove("AGENT_RELAY_SELF_HOSTED");
        cmd
    }

    fn lanzar(&self) -> (i32, String, String) {
        let out = self
            .relay()
            .args([
                "inbox",
                "lanzar",
                self.root.to_str().unwrap(),
                "--ticket",
                "T-1",
                "--prompt",
                self.prompt.to_str().unwrap(),
                "--repo",
                self.project.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn estado(&self) -> (i32, String, String) {
        let out = self
            .relay()
            .args(["estado", self.gestion.to_str().unwrap()])
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn estado_json(&self) -> (i32, String, String) {
        let out = self
            .relay()
            .args(["estado", self.gestion.to_str().unwrap(), "--json"])
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn registrar(&self, pausada: bool) {
        let mut texto = format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            self.project.display(),
            self.gestion.display()
        );
        if pausada {
            texto.push_str(&format!(
                "\n[[pausado]]\ngestion = '{}'\n",
                self.gestion.display()
            ));
        }
        std::fs::write(self.casa.join("proyectos.toml"), texto).unwrap();
    }

    fn motor_vivo(&self) {
        // Este proceso de test: un pid vivo sin tocar el motor real.
        std::fs::write(self.casa.join("motor.pid"), std::process::id().to_string()).unwrap();
    }

    fn motor_muerto(&self) {
        // Un pid que no existe en la práctica: kill(2) lo da por muerto.
        std::fs::write(self.casa.join("motor.pid"), "999999937").unwrap();
    }

    fn recibo(&self, id: &str) -> serde_json::Value {
        let base = relay_log::conectar(&relay_log::ruta_db(&self.root)).unwrap();
        let datos: String = base
            .query_row("SELECT datos FROM recibos WHERE id = ?1", [id], |f| {
                f.get(0)
            })
            .unwrap();
        serde_json::from_str(&datos).unwrap()
    }

    fn marca(&self, id: &str) -> Option<String> {
        self.recibo(id)
            .get("espera_sin_motor")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }
}

/// Sin registro ni motor: encola durable con marca en la BD, `relay
/// estado` la muestra con su causa y el exit es ≠ 0 con error accionable
/// que nombra ambas causas.
#[test]
fn sin_registro_encola_con_marca_y_sale_distinto_de_cero() {
    let m = Mundo::nuevo();
    let (code, out, err) = m.lanzar();
    assert_ne!(code, 0, "sin vigilancia verificada nunca sale 0:\n{err}");
    let id = out.trim().to_string();
    assert!(id.starts_with("T-1--"), "imprime el id encolado: {out}");
    assert!(err.contains("sin binario instalado en la skill"), "{err}");
    assert!(
        err.contains("no está registrada"),
        "nombra la gestión no registrada:\n{err}"
    );
    assert!(err.contains("relay init"), "da el arreglo:\n{err}");
    assert_eq!(
        m.recibo(&id).get("id").and_then(serde_json::Value::as_str),
        Some(id.as_str()),
        "el pedido quedó durable en la BD de la gestión"
    );
    let marca = m.marca(&id).expect("marca durable en la BD");
    assert!(marca.contains("sin binario"), "{marca}");
    assert_eq!(
        m.recibo(&id)
            .get("status")
            .and_then(serde_json::Value::as_str),
        Some("encolado"),
        "la marca no rompe el recibo"
    );
    let (code, out, err) = m.estado();
    assert_eq!(code, 0, "estado sale 0: {err}");
    assert!(
        out.contains("espera-sin-motor"),
        "estado muestra la espera:\n{out}"
    );
    assert!(out.contains("T-1"), "estado nombra el ticket:\n{out}");
    let (code, out, err) = m.estado_json();
    assert_eq!(code, 0, "estado --json sale 0: {err}");
    let json: serde_json::Value = serde_json::from_str(&out)
        .unwrap_or_else(|e| panic!("estado --json imprime JSON válido ({e}):\n{out}"));
    let esperas = json
        .get("espera_sin_motor")
        .and_then(serde_json::Value::as_array)
        .unwrap_or_else(|| panic!("--json lleva espera_sin_motor:\n{out}"));
    assert_eq!(esperas.len(), 1, "una espera sin motor:\n{out}");
    assert_eq!(
        esperas[0].get("ticket").and_then(serde_json::Value::as_str),
        Some("T-1"),
        "el JSON nombra el ticket:\n{out}"
    );
    assert_eq!(
        esperas[0].get("pedido").and_then(serde_json::Value::as_str),
        Some(id.as_str()),
        "el JSON nombra el pedido:\n{out}"
    );
    assert!(
        esperas[0]
            .get("causa")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|c| c.contains("sin binario")),
        "el JSON lleva la causa:\n{out}"
    );
}

/// Registrada y con motor vivo (simulado): exit 0 y mensaje preciso de
/// vigilancia; sin marca.
#[test]
fn registrado_y_con_motor_vivo_sale_cero_vigilado() {
    let m = Mundo::nuevo();
    m.registrar(false);
    m.motor_vivo();
    let (code, out, err) = m.lanzar();
    assert_eq!(code, 0, "vigilada sale 0:\n{err}");
    let id = out.trim().to_string();
    assert!(id.starts_with("T-1--"), "imprime el id: {out}");
    assert!(
        err.contains("vigila esta gestión") && err.contains("tick"),
        "mensaje preciso con el próximo tick:\n{err}"
    );
    assert_eq!(m.marca(&id), None, "vigilada no lleva marca");
    assert_eq!(
        m.recibo(&id)
            .get("status")
            .and_then(serde_json::Value::as_str),
        Some("encolado")
    );
}

/// La gestión pausada no es entrada válida para el daemon: cuenta como no
/// vigilada aunque el motor viva.
#[test]
fn gestion_pausada_cuenta_como_no_vigilada() {
    let m = Mundo::nuevo();
    m.registrar(true);
    m.motor_vivo();
    let (code, out, err) = m.lanzar();
    assert_ne!(code, 0, "pausada no vigila:\n{err}");
    let id = out.trim().to_string();
    assert!(m.marca(&id).is_some(), "marca presente en la BD");
}

/// Registrada pero con el motor muerto: tampoco hay vigilancia.
#[test]
fn registrada_sin_motor_vivo_cuenta_como_no_vigilada() {
    let m = Mundo::nuevo();
    m.registrar(false);
    m.motor_muerto();
    let (code, out, err) = m.lanzar();
    assert_ne!(code, 0, "motor muerto no vigila:\n{err}");
    assert!(
        err.contains("no está vivo"),
        "nombra el motor muerto:\n{err}"
    );
    let id = out.trim().to_string();
    assert!(m.marca(&id).is_some(), "marca presente en la BD");
}

/// Entrada registrada con la gestión igual al propio inbox: el daemon
/// barre `<inbox>/inbox`, nunca esta cola, así que tampoco es vigilancia
/// verificada aunque el motor viva.
#[test]
fn gestion_igual_al_inbox_no_vigila() {
    let m = Mundo::nuevo();
    std::fs::write(
        m.casa.join("proyectos.toml"),
        format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            m.project.display(),
            m.root.display()
        ),
    )
    .unwrap();
    m.motor_vivo();
    let (code, out, err) = m.lanzar();
    assert_ne!(code, 0, "gestion=inbox no vigila esta cola:\n{err}");
    let id = out.trim().to_string();
    assert!(m.marca(&id).is_some(), "marca presente en la BD");
}
