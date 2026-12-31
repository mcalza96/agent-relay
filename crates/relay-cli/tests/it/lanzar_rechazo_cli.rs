//! Un pedido rechazado al lanzar se ve en `relay estado`, `estado --json`
//! y `relay panel` con ticket, motivo y arreglo (desde el recibo que ya
//! registra el bloqueo), y `relay inbox lanzar` corre antes de encolar la
//! fila del tablero y los archivos generados sin subir.
//!
//! Este test solo usa rutas largas (el binario construido, recibos
//! plantados en la base de eventos, un repo git local), así que en un
//! árbol sin la funcionalidad falla en las aserciones de abajo, nunca en
//! un import.

#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

const MOTIVO: &str = "agrega la fila de SYNTH-1 en epic-*/STATUS.md antes de lanzar";
const SIN_SUBIR: &str = ".opencode/plugin/guard.js";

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
        std::fs::create_dir_all(gestion.join("inbox").join(".lanzar")).expect("lanzar");
        std::fs::create_dir_all(&machine).expect("machine");
        std::fs::create_dir_all(&home).expect("home");
        let registro = format!(
            "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
            gestion.display(),
            gestion.display()
        );
        std::fs::write(machine.join("proyectos.toml"), registro).expect("registro");
        // Motor vivo simulado (este proceso): encolar sin binario en la
        // skill solo sale 0 con vigilancia verificada (PUE-4).
        std::fs::write(machine.join("motor.pid"), std::process::id().to_string())
            .expect("motor.pid");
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

    /// Un pedido bloqueado tal como lo deja el lanzador: recibo en cola con
    /// `status` blocked y el motivo en `error`.
    fn plantar_bloqueado(&self, id: &str, ticket: &str) {
        self.plantar(id, ticket, "blocked");
    }

    fn plantar(&self, id: &str, ticket: &str, status: &str) {
        let base = relay_log::conectar(&relay_log::ruta_db(&self.inbox())).expect("db");
        let datos = serde_json::json!({
            "id": id, "ticket": ticket, "status": status,
            "error": MOTIVO, "prompt": "/nonexistent/synth-prompt.md",
        })
        .to_string();
        base.execute(
            "INSERT INTO recibos(id, datos, huella, sufijo, ts) \
             VALUES(?1, ?2, 'h', '.json', '2026-12-21T00:00:10Z') \
             ON CONFLICT(id) DO UPDATE SET datos = excluded.datos",
            rusqlite::params![id, datos],
        )
        .expect("recibo");
    }

    fn fijar_status(&self, id: &str, ticket: &str, status: &str) {
        self.plantar(id, ticket, status);
    }

    fn correr(&self, args: &[&str]) -> (i32, String, String) {
        let out = relay_core::testkit::bin::relay!()
            .args(args)
            .env("AGENT_RELAY_DIR", &self.machine)
            .env("HOME", &self.home)
            .output()
            .expect("relay runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn estado_json(&self) -> serde_json::Value {
        let (code, out, err) =
            self.correr(&["estado", self.gestion.to_str().expect("gestion"), "--json"]);
        assert_eq!(code, 0, "estado --json sale 0: {err}");
        serde_json::from_str(&out).expect("estado --json es JSON")
    }
}

/// El rechazo ocurrido al lanzar aparece en las tres superficies con
/// ticket, motivo y arreglo.
#[test]
fn estado_y_panel_muestran_el_rechazo_con_motivo_y_arreglo() {
    let m = Mundo::nuevo();
    m.plantar_bloqueado("SYNTH-1--PM-x--1", "SYNTH-1");

    let (code, out, err) = m.correr(&["estado", m.gestion.to_str().unwrap()]);
    assert_eq!(code, 0, "estado sale 0: {err}");
    assert!(out.contains("SYNTH-1"), "estado nombra el ticket:\n{out}");
    assert!(out.contains(MOTIVO), "estado muestra el motivo:\n{out}");
    assert!(
        out.contains("relanza con relay inbox lanzar"),
        "estado muestra el arreglo de relanzar:\n{out}"
    );
    assert!(
        out.contains("descarta con relay dev_worktree descartar"),
        "estado muestra el arreglo de descartar:\n{out}"
    );

    let v = m.estado_json();
    let rechazo = v["rechazados"]
        .as_array()
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    assert_eq!(rechazo["ticket"], "SYNTH-1", "estado --json: {v}");
    assert_eq!(rechazo["pedido"], "SYNTH-1--PM-x--1", "estado --json: {v}");
    assert_eq!(rechazo["motivo"], MOTIVO, "estado --json: {v}");
    assert!(
        rechazo["arreglo"]
            .as_str()
            .is_some_and(|a| a.contains("relanza con relay inbox lanzar")),
        "estado --json muestra el arreglo: {v}"
    );

    let (code, out, err) = m.correr(&["panel", "--json", "--refrescos", "1"]);
    assert_eq!(code, 0, "panel sale 0: {err}");
    let linea = out
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .expect("panel --json emite una foto JSON");
    let foto: serde_json::Value = serde_json::from_str(linea).expect("foto JSON");
    let rechazo = foto["proyectos"][0]["rechazados"]
        .as_array()
        .and_then(|a| a.first())
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    assert_eq!(rechazo["ticket"], "SYNTH-1", "panel: {foto}");
    assert_eq!(rechazo["motivo"], MOTIVO, "panel: {foto}");
    assert!(
        rechazo["arreglo"]
            .as_str()
            .is_some_and(|a| a.contains("descarta con relay dev_worktree descartar")),
        "panel muestra el arreglo: {foto}"
    );
}

/// Al descartar (o al relanzar: el anterior queda superseded) el rechazo
/// deja de verse, porque su recibo ya no está bloqueado.
#[test]
fn el_rechazo_deja_de_verse_cuando_ya_no_esta_bloqueado() {
    let m = Mundo::nuevo();
    m.plantar_bloqueado("SYNTH-1--PM-x--1", "SYNTH-1");
    assert_eq!(
        m.estado_json()["rechazados"].as_array().map(Vec::len),
        Some(1)
    );

    m.fijar_status("SYNTH-1--PM-x--1", "SYNTH-1", "discarded");
    assert_eq!(
        m.estado_json()["rechazados"].as_array().map(Vec::len),
        Some(0),
        "descartado ya no se muestra"
    );

    m.plantar_bloqueado("SYNTH-1--PM-x--1", "SYNTH-1");
    assert_eq!(
        m.estado_json()["rechazados"].as_array().map(Vec::len),
        Some(1)
    );

    m.fijar_status("SYNTH-1--PM-x--1", "SYNTH-1", "superseded");
    assert_eq!(
        m.estado_json()["rechazados"].as_array().map(Vec::len),
        Some(0),
        "reencolado (el anterior superseded) ya no se muestra"
    );
}

/// Un mundo lanzable app+gestión según `lanzar_retry_cli`, con el proyecto
/// como repo git y una skill mínima con un adapter marcado. El repo nace
/// con todas las entradas canónicas commiteadas en main salvo `SIN_SUBIR`,
/// que el test escribe después sin subir.
struct MundoLanzar {
    _tmp: tempfile::TempDir,
    repo: relay_core::testkit::repo::Repo,
    root: PathBuf,
    prompt: PathBuf,
    skill: PathBuf,
    guard_contenido: String,
}

impl MundoLanzar {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = relay_core::fs::canonical(tmp.path()).expect("canon");
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).expect("lanzar");
        std::fs::create_dir_all(root.join(".relay")).expect("relay");
        let prompt = gestion.join("SYNTH-2.md");
        std::fs::write(&prompt, "TO: dev SYNTH-2\n").expect("prompt");
        let skill = base.join("skill-min");
        let operativa = skill.join("adapters/opencode");
        std::fs::create_dir_all(&operativa).expect("adapters");
        std::fs::write(operativa.join("adapter.toml"), "variables_sesion = []\n").expect("mark");
        std::fs::write(operativa.join("guard.js"), "G = 1\n").expect("guard");

        let entradas = relay_dist::canonicas::entradas(&skill.join("adapters"));
        let guard_contenido = entradas
            .get(SIN_SUBIR)
            .expect("la entrada del guard existe en el mapa canónico")
            .clone();
        let mut builder = relay_core::testkit::repo::Builder::new().config("").file(
            ".agent-relay/local.toml",
            format!("gestion = '{}'\n", gestion.display()),
        );
        for (rel, texto) in &entradas {
            if rel != SIN_SUBIR {
                builder = builder.file(rel.clone(), texto.clone());
            }
        }
        let repo = builder.build().expect("repo");
        // Mundo vigilado en la casa del testkit (PUE-4): sin binario en la
        // skill mínima, `inbox lanzar` solo sale 0 vigilado.
        let casa = relay_core::testkit::bin::test_home();
        std::fs::create_dir_all(&casa).expect("casa");
        std::fs::write(
            casa.join("proyectos.toml"),
            format!(
                "[[proyecto]]\nrepo = '{}'\ngestion = '{}'\n",
                repo.app().display(),
                gestion.display()
            ),
        )
        .expect("registro");
        std::fs::write(casa.join("motor.pid"), std::process::id().to_string()).expect("motor.pid");
        MundoLanzar {
            _tmp: tmp,
            repo,
            root,
            prompt,
            skill,
            guard_contenido,
        }
    }

    fn project(&self) -> PathBuf {
        self.repo.app().to_path_buf()
    }

    fn encolar_synth2(&self) -> (i32, String, String) {
        self.encolar_con(&[])
    }

    fn encolar_con(&self, extra: &[&str]) -> (i32, String, String) {
        let project = self.project();
        let mut args = vec![
            "inbox",
            "lanzar",
            self.root.to_str().expect("root"),
            "--ticket",
            "SYNTH-2",
            "--prompt",
            self.prompt.to_str().expect("prompt"),
            "--repo",
            project.to_str().expect("project"),
        ];
        args.extend_from_slice(extra);
        let out = relay_core::testkit::bin::relay!()
            .env("AGENT_RELAY_SKILL", &self.skill)
            .env_remove("AGENT_RELAY_SELF_HOSTED")
            .args(&args)
            .output()
            .expect("relay runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn encolados(&self) -> Vec<String> {
        let dir = self.root.join(".lanzar");
        let mut nombres: Vec<String> = match std::fs::read_dir(&dir) {
            Ok(rd) => rd
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".json"))
                .collect(),
            Err(_) => Vec::new(),
        };
        nombres.sort();
        nombres
    }
}

/// Con un archivo generado presente pero sin commitear en main, `inbox
/// lanzar` falla con el motivo y no encola nada.
#[test]
fn lanzar_con_un_generado_sin_subir_falla_y_no_encola() {
    let m = MundoLanzar::nuevo();
    // El generado aparece en disco pero nunca se subió a main.
    m.repo
        .write(SIN_SUBIR, &m.guard_contenido)
        .expect("guard sin subir");

    let (code, out, err) = m.encolar_synth2();
    assert_ne!(code, 0, "lanzar falla: stdout={out} stderr={err}");
    assert!(
        err.contains("la entrada canónica debe estar commiteada en main"),
        "dice el motivo:\n{err}"
    );
    assert!(
        !out.contains("SYNTH-2--"),
        "no devuelve un id encolado:\n{out}"
    );
    assert!(
        m.encolados().is_empty(),
        "no encola nada: {:?}",
        m.encolados()
    );
}

/// Sin fila del tablero para el ticket, `inbox lanzar` falla con el motivo
/// de la comprobación del lanzador y no encola nada.
#[test]
fn lanzar_sin_fila_del_tablero_falla_y_no_encola() {
    let m = MundoLanzar::nuevo();
    let gestion = m.root.parent().expect("gestion");
    let epic = gestion.join("epic-x");
    std::fs::create_dir_all(epic.join("tickets")).expect("tickets");
    std::fs::write(
        epic.join("STATUS.md"),
        "| Ticket | PM | Depende | Estado | Nota | Archivo | Actualizado |\n\
         |---|---|---|---|---|---|---|\n\
         | SYNTH-9 otro | PM-x | — | pending 2026-12-20 | — | epic-x/tickets/SYNTH-9.md | 2026-12-20 |\n",
    )
    .expect("status");
    std::fs::write(epic.join("tickets/SYNTH-9.md"), "# SYNTH-9\n").expect("ticket");

    let (code, out, err) = m.encolar_synth2();
    assert_ne!(code, 0, "lanzar falla: stdout={out} stderr={err}");
    assert!(
        err.contains("agrega la fila de SYNTH-2 en epic-*/STATUS.md antes de lanzar"),
        "dice el motivo:\n{err}"
    );
    assert!(
        !out.contains("SYNTH-2--"),
        "no devuelve un id encolado:\n{out}"
    );
    assert!(
        m.encolados().is_empty(),
        "no encola nada: {:?}",
        m.encolados()
    );
}

/// El archivo ya está en el `main` remoto pero la referencia local
/// `origin/main` está atrasada: el pre-chequeo refresca con
/// `main_fresco` (como el lanzador) y `inbox lanzar` encola.
#[test]
fn lanzar_con_el_generado_en_el_main_remoto_y_la_ref_local_atrasada_encola() {
    let mut m = MundoLanzar::nuevo();
    m.repo.write(SIN_SUBIR, &m.guard_contenido).expect("guard");
    m.repo.commit("guard commiteado").expect("commit");
    m.repo
        .git(&["push", "-q", "origin", "main"])
        .expect("push a origin");
    let previa = m.repo.git(&["rev-parse", "HEAD^"]).expect("previa");
    m.repo
        .git(&["update-ref", "refs/remotes/origin/main", previa.trim()])
        .expect("ref local atrasada");

    let (code, out, err) = m.encolar_synth2();
    assert_eq!(code, 0, "lanzar encola: stdout={out} stderr={err}");
    assert!(out.contains("SYNTH-2--"), "devuelve el id encolado:\n{out}");
}

/// Un `--retry` puede correr sobre la rama anterior, no sobre `main`:
/// con el archivo solo en esa rama, el pre-chequeo no lo juzga contra
/// `main` (queda para el lanzador) y `inbox lanzar` encola.
#[test]
fn lanzar_retry_con_el_generado_solo_en_la_rama_heredada_encola() {
    let mut m = MundoLanzar::nuevo();
    m.repo
        .git(&["checkout", "-q", "-b", "rama-synth-2"])
        .expect("rama heredada");
    m.repo
        .write(SIN_SUBIR, &m.guard_contenido)
        .expect("guard en la rama");
    m.repo
        .commit("guard en la rama")
        .expect("commit en la rama");
    m.repo
        .git(&["checkout", "-q", "main"])
        .expect("vuelta a main");

    let (code, out, err) = m.encolar_con(&["--retry", "--causa", "bug-flujo"]);
    assert_eq!(code, 0, "el retry encola: stdout={out} stderr={err}");
    assert!(out.contains("SYNTH-2--"), "devuelve el id encolado:\n{out}");
}
