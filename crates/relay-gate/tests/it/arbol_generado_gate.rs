//! REGISTRO-TRAS-MERGE A: el árbol generado es un check del árbol.
//!
//! Un árbol cuyo `.agent-relay/` versionado difiere del generado se rechaza
//! en el gate (selección y completa de `mergear`), con el comando de arreglo
//! en el mensaje. En main estos tests fallan por aserción: la selección y la
//! completa aceptan el árbol no vigente y corren las fases.
//!
//! El árbol vigente se monta con el texto que `relay generar` produce para
//! una config sin roles (constantes, no el generador: el test debe compilar
//! y fallar por aserción también en main, no por import).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use relay_gate::delivery::{deliver, full, FullRequest, Outcome, Request};
use relay_git::arbol::GitCli;
use serde_json::Value;
use std::path::Path;

const PASS: &str = r#"<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="a"/></testsuite>"#;

const README: &str = "# .agent-relay\n\nEste proyecto usa **agent-relay** (skill `agent-relay`, versión mínima `0.10.0`).\n\nAntes de tocar nada:\n\n1. Carga la skill (versión mínima `0.10.0`).\n2. Regístrate: `relay registrar --rol <rol>`.\n3. Lee `ORG.md` y `FLUJO.md`.\n\n`local.toml` (no versionado) solo puede fijar estas claves, que mandan sobre `proyecto.toml` en esa máquina: `roles.*.harness`, `roles.*.modelo`, `roles.*.superficie`, `modelo_claude`, `entorno_dev.CARGO_BUILD_JOBS`, `resources.cache.dir`, `resources.cache.env`, `resources.seed_build_dirs`, `estado.piloto`, `estado.en_sitio`, `gate_entorno.CARGO_BUILD_JOBS`, `gate_entorno.NEXTEST_TEST_THREADS`.\n\n`gestion` no está en esa lista: en `local.toml` solo rellena el hueco cuando `proyecto.toml` no declara ninguna (no manda sobre lo versionado). Para una gestión externa también valen las variables `AGENT_RELAY_GESTION` y `GESTION`, que mandan sobre la declarada, y `relay setup` crea la gestión hermana por defecto (`<proyecto>-gestion`) si no hay declarada.\n\nCasa y gestión son cosas distintas: la casa de máquina (`~/.agent-relay`) se fija con `AGENT_RELAY_CASA`, y `AGENT_RELAY_DIR` es su alias legacy, **no** de la gestión; la gestión se declara con `AGENT_RELAY_GESTION`/`GESTION` como se dijo arriba.\n\nLos comandos se invocan como `relay …` desde el PATH (`relay trinquete`, `relay init <gestion>` en una máquina limpia), nunca con una ruta absoluta.\n\nGenerado por `relay generar` desde la fuente real (config y roles versionados). No editar a mano: se regenera en una PR cuando cambia la config. Sin datos privados: ni IDs de sesión, ni rutas de máquina, ni contenido de buzones.\n\n";

const ORG: &str = "# ORG.md (generado)

> Generado por `relay generar` desde la fuente real (config y roles versionados). No editar a mano: se regenera en una PR cuando cambia la config. Sin datos privados: ni IDs de sesión, ni rutas de máquina, ni contenido de buzones.

## Dueño

El dueño del proyecto. Decide diseño, releases y prioridades; su palabra (vía portavoz o directa) rige sobre este archivo.

## Portavoz del dueño: PO (cuenta maestra)

Decide en nombre del dueño SOLO lo delegado: técnica de PRs (veredicto merge/no-merge) y candados con reemplazo verificado. Escala al dueño todo lo demás (diseño, releases, prioridades, conflictos entre épicas).

## PO (product owner): PO

Es el supervisor: escribe los tickets, resuelve lo escalado (`relay resolve`) y audita; presenta localhost + cambios al dueño y firma. No está en el camino normal: el motor lleva cada pedido por sus estados.

## Roles declarados


Roles, pedidos y decisiones vivas: `relay panel` / gestión.

## Cómo escalar

1. Dev trabado o decisión fuera de su ticket → `[bloqueo]` a su buzón.
2. Duda de diseño o choque entre épicas → PO; el PO escala al dueño vía portavoz.
3. `[decisión-dueño]` o veredicto → solo del dueño (vía portavoz); nadie la inventa.
4. Urgencia (bug validado) → `[al-dueño]` al asistente del dueño.

";

const FLUJO: &str = "# FLUJO.md (generado)

> Generado por `relay generar` desde la fuente real (config y roles versionados). No editar a mano: se regenera en una PR cuando cambia la config. Sin datos privados: ni IDs de sesión, ni rutas de máquina, ni contenido de buzones.

Ticket → worktree → entrega → gate → PR → revisión → firma del PO → merge del motor.

1. **Ticket:** una tarea por sesión; el dev trabaja en su propio worktree.
2. **Worktree:** el dev entrega un commit; no hace push, PR ni merge.
3. **Gate:** la suite completa corre una vez por árbol en `relay dev_worktree mergear`; `relay dev_worktree entregar` corre la selección afectada sobre el commit del dev y `relay dev_worktree registrar-pr` no corre suite. El dev corre solo los tests de lo que tocó.
4. **PR:** el motor registra la PR del pedido; los revisores miran el head por lente y el veredicto combinado emite `Approved`.
5. **Firma:** el PO firma sobre el head exacto (`aprobar`); sin su firma no se encola el merge.
6. **Merge:** el motor encola, fusiona main en la PR (F), corre la completa sobre F y empuja ese mismo F a main.

## Qué impone el código

- `relay registrar --rol …` exige el hash vigente de esta carpeta; sin `.agent-relay/` o con hash viejo rechaza con los 3 pasos del README.
- Regeneración idempotente: misma fuente, mismo hash. Solo `relay generar` escribe, en una PR y cuando cambia la config; el barrido no toca el checkout.
- Sin datos privados en esta carpeta; la ruta de la gestión sigue en `.agent-relay/local.toml`.

";

use relay_core::testkit::git::run as git;

/// Repo vigente: proyecto.toml + los tres generados + JUnit para la fase.
fn repo_vigente(config: &str) -> (tempfile::TempDir, tempfile::TempDir) {
    let project = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = project.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    std::fs::write(p.join(".agent-relay/proyecto.toml"), config).unwrap();
    std::fs::write(p.join(".agent-relay/README.md"), README).unwrap();
    std::fs::write(p.join(".agent-relay/ORG.md"), ORG).unwrap();
    std::fs::write(p.join(".agent-relay/FLUJO.md"), FLUJO).unwrap();
    std::fs::write(p.join("fx/pass.xml"), PASS).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base"]);
    (project, gestion)
}

fn head(p: &Path) -> String {
    git(p, &["rev-parse", "HEAD"])
}

/// Cambia la fuente versionada sin regenerar: el árbol deja de estar vigente.
fn envilecer(p: &Path) {
    let config = std::fs::read_to_string(p.join(".agent-relay/proyecto.toml")).unwrap();
    std::fs::write(
        p.join(".agent-relay/proyecto.toml"),
        config + "\n[roles.nuevo]\nharness = \"opencode\"\n",
    )
    .unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "fuente sin regenerar"]);
}

fn book(gestion: &Path) -> Vec<Value> {
    relay_log::gate::rows_for(gestion)
}

/// Repo sin `.agent-relay/proyecto.toml`: el proyecto no declara árbol
/// generado y el check no mide; su config vive en `local.toml`.
fn repo_sin_marcador(config: &str) -> (tempfile::TempDir, tempfile::TempDir) {
    let project = tempfile::tempdir().unwrap();
    let gestion = tempfile::tempdir().unwrap();
    let p = project.path();
    git(p, &["init", "-q", "-b", "main"]);
    git(p, &["config", "user.email", "t@t"]);
    git(p, &["config", "user.name", "t"]);
    std::fs::create_dir_all(p.join(".agent-relay")).unwrap();
    std::fs::create_dir_all(p.join("fx")).unwrap();
    std::fs::write(p.join(".agent-relay/local.toml"), config).unwrap();
    std::fs::write(p.join("fx/pass.xml"), PASS).unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "base sin marcador"]);
    (project, gestion)
}

#[test]
fn sin_agent_relay_la_seleccion_pasa_sin_medir() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) = repo_sin_marcador(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(book(g.path())[0]["resultado"], "ok-incremental");
}

#[test]
fn sin_agent_relay_la_completa_pasa_sin_medir() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) =
        repo_sin_marcador("gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n");
    let req = FullRequest {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        class: "mejora".to_string(),
        stage: Some("mergear".to_string()),
        ..FullRequest::default()
    };
    let report = full(&req, &GitCli, p.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
}

#[test]
fn seleccion_rechaza_el_arbol_no_vigente_con_el_arreglo() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) = repo_vigente(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    envilecer(p.path());
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    let Outcome::Red { detail, .. } = report.outcome else {
        panic!(
            "el árbol no vigente pasa la selección: {:?}",
            report.outcome
        );
    };
    assert!(
        detail.contains("relay generar"),
        "el rechazo no trae el arreglo: {detail}"
    );
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "rojo");
    assert_eq!(row["motivo"], "arbol-no-vigente");
    assert!(
        !report.output.contains("[fase-roja]"),
        "las fases no debieron correr: {}",
        report.output
    );
}

#[test]
fn completa_rechaza_el_arbol_no_vigente_con_el_arreglo() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) =
        repo_vigente("gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n");
    envilecer(p.path());
    let req = FullRequest {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        class: "mejora".to_string(),
        stage: Some("mergear".to_string()),
        ..FullRequest::default()
    };
    let report = full(&req, &GitCli, p.path()).unwrap();
    let Outcome::Red { detail, .. } = report.outcome else {
        panic!("el árbol no vigente pasa la completa: {:?}", report.outcome);
    };
    assert!(
        detail.contains("relay generar"),
        "el rechazo no trae el arreglo: {detail}"
    );
    let row = &book(g.path())[0];
    assert_eq!(row["resultado"], "rojo");
    assert_eq!(row["motivo"], "arbol-no-vigente");
}

#[test]
fn arbol_vigente_pasa_el_check_y_corre_las_fases() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) = repo_vigente(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(book(g.path())[0]["resultado"], "ok-incremental");
}

#[test]
fn local_role_does_not_invalidate_tree() {
    // A role declared only in unversioned local.toml must not demand a
    // change to a versioned file nor block registrar.
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) = repo_vigente(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    std::fs::write(
        p.path().join(".agent-relay/local.toml"),
        "[roles.extra]\nharness = \"opencode\"\n",
    )
    .unwrap();
    assert!(
        relay_gate::arbol_generado::verificar(p.path()).is_ok(),
        "on-disk check must ignore local.toml"
    );
    assert_eq!(
        relay_gate::arbol_generado::escribir_vigente(p.path()).unwrap(),
        Vec::<String>::new(),
        "writer stays idempotent with local.toml present"
    );
    git(p.path(), &["add", "."]);
    git(p.path(), &["commit", "-q", "-m", "local role"]);
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok);
    assert_eq!(book(g.path())[0]["resultado"], "ok-incremental");
}

/// El harness de un rol lo puede sobreescribir `local.toml` (no versionado):
/// cambiarlo en `proyecto.toml` sin regenerar no invalida el árbol.
#[test]
fn harness_de_un_rol_no_invalida_el_arbol() {
    let (p, _g) = repo_vigente("[roles.dev]\nharness = \"grok\"\nmodelo = \"composer-2.5\"\n");
    relay_gate::arbol_generado::escribir_vigente(p.path()).unwrap();
    git(p.path(), &["add", "."]);
    git(p.path(), &["commit", "-q", "-m", "rol dev con su árbol"]);
    let config = std::fs::read_to_string(p.path().join(".agent-relay/proyecto.toml")).unwrap();
    std::fs::write(
        p.path().join(".agent-relay/proyecto.toml"),
        config.replace("harness = \"grok\"", "harness = \"opencode\""),
    )
    .unwrap();
    git(p.path(), &["add", "."]);
    git(p.path(), &["commit", "-q", "-m", "harness sin regenerar"]);
    let en_disco = relay_gate::arbol_generado::verificar(p.path());
    assert!(
        en_disco.is_ok(),
        "el harness de un rol invalida el árbol en disco: {en_disco:?}"
    );
    let en_commit = relay_gate::arbol_generado::verificar_commit(p.path(), &head(p.path()));
    assert!(
        en_commit.is_ok(),
        "el harness de un rol invalida el árbol del commit: {en_commit:?}"
    );
}

/// A commit that only touches code on top of `base`.
fn commit_de_codigo(p: &Path) {
    std::fs::write(p.join("codigo.txt"), "x\n").unwrap();
    git(p, &["add", "."]);
    git(p, &["commit", "-q", "-m", "solo codigo"]);
}

/// Drift the base already carries (a new generator template, main not yet
/// regenerated) does not reject a delivery that leaves `.agent-relay/` as
/// it found it (2026-12-12: six mcview deliveries red on FLUJO.md).
#[test]
fn desfase_heredado_de_la_base_no_rechaza_la_seleccion() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) = repo_vigente(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    envilecer(p.path());
    let base = head(p.path());
    commit_de_codigo(p.path());
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        base: Some(base),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
}

#[test]
fn desfase_heredado_de_la_base_no_rechaza_la_completa() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) =
        repo_vigente("gate = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n");
    envilecer(p.path());
    let base = head(p.path());
    commit_de_codigo(p.path());
    let req = FullRequest {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        gate_base: Some(base),
        class: "mejora".to_string(),
        stage: Some("mergear".to_string()),
        ..FullRequest::default()
    };
    let report = full(&req, &GitCli, p.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
}

/// A delivery that touched `.agent-relay/` and left it stale is still the
/// delivery's own drift, even over a stale base.
#[test]
fn desfase_propio_sobre_base_vigente_sigue_rechazado() {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) = repo_vigente(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    let base = head(p.path());
    envilecer(p.path());
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        base: Some(base),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    assert!(
        matches!(report.outcome, Outcome::Red { .. }),
        "{:?}",
        report.outcome
    );
}

/// A delivery that edits the generator and regenerates with it cannot be
/// judged by the installed binary's older template (#2018 went red that
/// way): the gate lets it through. The same regenerated files without a
/// generator change stay refused (the test above).
#[test]
fn una_entrega_que_cambia_el_generador_no_la_juzga_la_plantilla_vieja() {
    entrega_que_cambia("crates/relay-gate/src/arbol_fuente.rs");
}

/// The README prints the closed list of `local.toml` keys, so a delivery
/// that adds a key edits the generator too (GATE-TARGET-EN-SITIO, G-4962).
#[test]
fn a_delivery_that_changes_the_local_keys_is_not_judged_by_the_old_template() {
    entrega_que_cambia("crates/relay-config/src/local.rs");
}

fn entrega_que_cambia(generador: &str) {
    let _isolated_home = relay_core::testkit::IsolatedHome::with_one_slot().with_registry_dir();
    let (p, g) = repo_vigente(
        "gate_entrega = \"mkdir -p r && cp fx/pass.xml r/a.xml\"\njunit = \"r/a.xml\"\n",
    );
    let base = head(p.path());
    let fuente = p.path().join(generador);
    std::fs::create_dir_all(fuente.parent().unwrap()).unwrap();
    std::fs::write(&fuente, "// new template\n").unwrap();
    std::fs::write(
        p.path().join(".agent-relay/README.md"),
        format!("{README}\nnueva regla de la plantilla\n"),
    )
    .unwrap();
    git(p.path(), &["add", "."]);
    git(p.path(), &["commit", "-q", "-m", "generador y su salida"]);
    let req = Request {
        project: p.path().to_path_buf(),
        gestion: g.path().to_path_buf(),
        head: head(p.path()),
        base: Some(base),
        class: "mejora".to_string(),
        ..Request::default()
    };
    let report = deliver(&req, &GitCli, p.path()).unwrap();
    assert_eq!(report.outcome, Outcome::Ok, "{}", report.output);
}

/// A CRLF checkout (`core.autocrlf=true`) of a vigente tree is the same
/// tree: `verificar`, `verificar_commit` and `hash_archivos` agree with
/// the LF hash, and a real difference under CRLF stays refused.
#[test]
fn un_arbol_con_finales_crlf_es_el_mismo_arbol() {
    let (p, _g) = repo_vigente("");
    let hash_lf = relay_gate::arbol_generado::verificar(p.path()).unwrap();
    for nombre in ["README.md", "ORG.md", "FLUJO.md"] {
        let ruta = p.path().join(".agent-relay").join(nombre);
        let texto = std::fs::read_to_string(&ruta).unwrap();
        std::fs::write(&ruta, texto.replace('\n', "\r\n")).unwrap();
    }
    let en_disco = relay_gate::arbol_generado::verificar(p.path());
    assert_eq!(
        en_disco.as_deref(),
        Ok(hash_lf.as_str()),
        "el disco CRLF debe dar el hash LF: {en_disco:?}"
    );
    assert_eq!(
        relay_gate::arbol_generado::hash_archivos(p.path()).as_deref(),
        Some(hash_lf.as_str())
    );
    git(p.path(), &["add", "."]);
    git(p.path(), &["commit", "-q", "-m", "checkout CRLF"]);
    let en_commit = relay_gate::arbol_generado::verificar_commit(p.path(), &head(p.path()));
    assert_eq!(
        en_commit.as_deref(),
        Ok(hash_lf.as_str()),
        "el commit CRLF debe dar el hash LF: {en_commit:?}"
    );
    let ruta = p.path().join(".agent-relay/README.md");
    let texto = std::fs::read_to_string(&ruta).unwrap();
    std::fs::write(&ruta, format!("{texto}extra\r\n")).unwrap();
    assert!(
        relay_gate::arbol_generado::verificar(p.path()).is_err(),
        "una diferencia real con CRLF sigue rechazando"
    );
}
