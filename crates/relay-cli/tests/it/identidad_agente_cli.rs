//! IDENTIDAD-AGENTE end to end over the binary: the token relay mints is the
//! identity, the provider id an attribute. (a) a session after `/clear`
//! (new id, same token) stays current and the id joins the lineage without
//! touching the registry by hand; (c) a foreign token never adopts a mailbox.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;
use std::process::Output;

use serde_json::{json, Value};

fn relay(inbox: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = relay_core::testkit::bin::relay!();
    cmd.args(args)
        .env("AGENT_RELAY_TEST_REPO", inbox)
        .env_remove("AGENT_RELAY_BUZON")
        .env_remove("AGENT_RELAY_AGENTE");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("relay runs")
}

fn mundo(registro: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join(".relay")).expect("marker");
    std::fs::write(tmp.path().join(".pm-sessions.json"), registro).expect("registro");
    tmp
}

fn relevada(inbox: &Path, sesion: &str, token: Option<&str>) -> String {
    let root = inbox.to_string_lossy();
    let args = ["inbox", "relevada", root.as_ref(), "--sesion", sesion];
    let env: Vec<(&str, &str)> = token
        .into_iter()
        .map(|t| ("AGENT_RELAY_AGENTE", t))
        .collect();
    let out = relay(inbox, &args, &env);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn registro(inbox: &Path) -> Value {
    let texto = std::fs::read_to_string(inbox.join(".pm-sessions.json")).expect("read");
    serde_json::from_str(&texto).expect("json")
}

const CON_TOKEN: &str = r#"{"PM-x": {"id": "ses_1", "harness": "opencode", "token": "tok-1"}}"#;

/// (a) `/clear`: id nuevo, mismo token → vigente y el id entra al linaje.
#[test]
fn el_token_sobrevive_al_clear_y_anota_la_sucesora() {
    let tmp = mundo(CON_TOKEN);
    assert_eq!(relevada(tmp.path(), "ses_2", Some("tok-1")), "vigente PM-x");
    let reg = registro(tmp.path());
    assert_eq!(reg["PM-x"]["id"], "ses_2");
    assert_eq!(reg["PM-x"]["sesiones"], json!(["ses_1", "ses_2"]));
    assert_eq!(reg["PM-x"]["token"], "tok-1");
    // El id viejo sigue siendo parte del linaje: también resuelve vigente.
    assert_eq!(relevada(tmp.path(), "ses_1", Some("tok-1")), "vigente PM-x");
}

/// (c) un token ajeno no adopta el buzón, ni siquiera con el id exacto.
#[test]
fn token_ajeno_no_adopta_el_buzon() {
    let tmp = mundo(CON_TOKEN);
    let salida = relevada(tmp.path(), "ses_1", Some("tok-2"));
    assert!(!salida.starts_with("vigente"), "{salida}");
    assert_eq!(salida, "ajena");
    // El registro queda intacto.
    assert_eq!(registro(tmp.path())["PM-x"]["id"], "ses_1");
}

/// Sin token, el camino actual no cambia.
#[test]
fn sin_token_el_registro_decide_por_id() {
    let tmp = mundo(CON_TOKEN);
    assert_eq!(relevada(tmp.path(), "ses_1", None), "vigente PM-x");
}

/// `relay quien` con token: un dev relanzado (id nuevo, mismo token) se
/// encuentra por el token y el id nuevo entra al linaje; un token ajeno no
/// adopta el buzón aunque el entorno lo reclame.
#[test]
fn quien_resuelve_por_token_y_un_token_ajeno_no_adopta() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    std::fs::write(
        inbox.join(".pm-sessions.json"),
        r#"{"dev-T": {"id": "ses_1", "harness": "claude", "token": "tok-1"}}"#,
    )
    .expect("registro");
    let repo = tmp.path().join("app");
    std::fs::create_dir_all(&repo).expect("repo");
    relay_core::testkit::repo::init(&repo).expect("repo");
    let env = [
        ("AGENT_RELAY_AGENTE", "tok-1"),
        ("AGENT_RELAY_GESTION", gestion.to_str().expect("utf8")),
    ];
    let out = relay(
        &inbox,
        &["quien", repo.to_str().expect("utf8"), "--sesion", "ses_2"],
        &env,
    );
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], "dev-T");
    assert_eq!(
        registro(&inbox)["dev-T"]["sesiones"],
        json!(["ses_1", "ses_2"])
    );

    // Token ajeno: el entorno reclama dev-T, pero el registro tiene otro token.
    let out = relay(
        &inbox,
        &["quien", repo.to_str().expect("utf8"), "--sesion", "ses_1"],
        &[
            ("AGENT_RELAY_AGENTE", "tok-2"),
            ("AGENT_RELAY_BUZON", "dev-T"),
            ("AGENT_RELAY_GESTION", gestion.to_str().expect("utf8")),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], Value::Null);
    assert_eq!(registro(&inbox)["dev-T"]["id"], "ses_2");
}

fn repo(dir: &Path) {
    std::fs::create_dir_all(dir).expect("repo");
    relay_core::testkit::repo::init(dir).expect("repo");
}

/// (c) con el id vigente igual a la sesión consultada y un token ajeno,
/// `quien` no adopta el buzón por id ni por el entorno, y coincide con
/// `inbox relevada` (ambos leen la sesión como ajena).
#[test]
fn quien_y_relevada_coinciden_con_el_id_vigente_y_token_ajeno() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    std::fs::create_dir_all(inbox.join(".relay")).expect("marker");
    std::fs::write(inbox.join(".pm-sessions.json"), CON_TOKEN).expect("registro");
    let app = tmp.path().join("app");
    repo(&app);
    let out = relay(
        &inbox,
        &["quien", app.to_str().expect("utf8"), "--sesion", "ses_1"],
        &[
            ("AGENT_RELAY_AGENTE", "tok-2"),
            // Un reclamo que el registro no conoce: la resolución es Ajena.
            ("AGENT_RELAY_BUZON", "PM-otro"),
            ("AGENT_RELAY_GESTION", gestion.to_str().expect("utf8")),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], Value::Null);
    assert_eq!(relevada(&inbox, "ses_1", Some("tok-2")), "ajena");
}

/// (c) la primera fuente (fila de sesión en `eventos.db`) tampoco resuelve por
/// id con un token ajeno, y el token del dueño no se sobrescribe.
#[test]
fn una_fila_de_sesion_con_token_ajeno_no_resuelve_ni_se_reescribe() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    std::fs::write(inbox.join(".pm-sessions.json"), CON_TOKEN).expect("registro");
    {
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
        relay_log::sesiones::registrar(
            &base,
            "dev",
            "hash",
            Some("PM-x"),
            "claude",
            "ses_1",
            "2026-12-19T00:00:00Z",
        )
        .expect("fila");
        relay_log::sesiones::vincular_token(&base, "ses_1", "dev", "tok-1").expect("token");
    }
    let app = tmp.path().join("app");
    repo(&app);
    let out = relay(
        &inbox,
        &["quien", app.to_str().expect("utf8"), "--sesion", "ses_1"],
        &[
            ("AGENT_RELAY_AGENTE", "tok-2"),
            ("AGENT_RELAY_GESTION", gestion.to_str().expect("utf8")),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], Value::Null);
    let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
    let filas = relay_log::sesiones_todas(Some(&base), &gestion);
    let fila = filas
        .iter()
        .find(|f| f.get("sesion").and_then(Value::as_str) == Some("ses_1"))
        .expect("fila de la sesión");
    assert_eq!(fila.get("token").and_then(Value::as_str), Some("tok-1"));
}

/// Mundo QUIEN-BUZON-DEL-ROL: fila en `eventos.db` con (`rol`, `buzon`) para
/// `ses_1`, app git con `.agent-relay/proyecto.toml` = `config_app`.
fn mundo_rol(
    rol: &str,
    buzon: Option<&str>,
    config_app: &str,
) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let gestion = tmp.path().join("gestion");
    let inbox = gestion.join("inbox");
    std::fs::create_dir_all(&inbox).expect("inbox");
    {
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).expect("db");
        relay_log::sesiones::registrar(
            &base,
            rol,
            "hash",
            buzon,
            "claude",
            "ses_1",
            "2026-12-19T00:00:00Z",
        )
        .expect("fila");
    }
    let app = tmp.path().join("app");
    repo(&app);
    std::fs::create_dir_all(app.join(".agent-relay")).expect(".agent-relay");
    std::fs::write(app.join(".agent-relay/proyecto.toml"), config_app).expect("config");
    (tmp, gestion, app)
}

fn quien_ses1(inbox: &Path, gestion: &Path, app: &Path) -> Output {
    relay(
        inbox,
        &["quien", app.to_str().expect("utf8"), "--sesion", "ses_1"],
        &[("AGENT_RELAY_GESTION", gestion.to_str().expect("utf8"))],
    )
}

fn stderr_una_linea(out: &Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let lineas: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lineas.len(), 1, "{stderr}");
    lineas[0].to_string()
}

/// QUIEN-BUZON-DEL-ROL (1 y 3): fila con rol `po` y buzón `PO`, config
/// `po → claude`: `quien` responde `claude` y avisa la diferencia en una
/// línea de stderr con los dos nombres. El JSON conserva su forma.
#[test]
fn quien_responde_el_buzon_declarado_para_el_rol_y_avisa_la_diferencia() {
    let (_tmp, gestion, app) = mundo_rol("po", Some("PO"), "[roles.po]\nbuzon = \"claude\"\n");
    let out = quien_ses1(&gestion.join("inbox"), &gestion, &app);
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], "claude");
    assert!(json.get("inbox").is_some());
    let linea = stderr_una_linea(&out);
    assert!(linea.contains("PO"), "{linea}");
    assert!(linea.contains("claude"), "{linea}");
}

/// QUIEN-BUZON-DEL-ROL (2): fila sin rol conserva su buzón registrado, sin
/// aviso, aunque la config declare otro buzón para `po`.
#[test]
fn quien_conserva_el_buzon_si_la_fila_no_tiene_rol() {
    let (_tmp, gestion, app) = mundo_rol("", Some("PO-x"), "[roles.po]\nbuzon = \"claude\"\n");
    let out = quien_ses1(&gestion.join("inbox"), &gestion, &app);
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], "PO-x");
    assert!(
        String::from_utf8_lossy(&out.stderr).trim().is_empty(),
        "{out:?}"
    );
}

/// QUIEN-BUZON-DEL-ROL (2): fila con un rol sin buzón declarado conserva su
/// buzón registrado, sin aviso.
#[test]
fn quien_conserva_el_buzon_si_el_rol_no_declara_buzon() {
    let (_tmp, gestion, app) = mundo_rol("dev", Some("dev-T"), "[roles.po]\nbuzon = \"claude\"\n");
    let out = quien_ses1(&gestion.join("inbox"), &gestion, &app);
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["buzon"], "dev-T");
    assert!(
        String::from_utf8_lossy(&out.stderr).trim().is_empty(),
        "{out:?}"
    );
}
