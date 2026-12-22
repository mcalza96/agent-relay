//! Inherited reds outside `fallos_conocidos` (ROJO-HEREDADO-COMPROMISO,
//! issue #2294): a merge F whose every red also fails on its base passes
//! either way, but each inherited test that nobody declared known still
//! owes the PO one commitment (`rojo:<project>@<test>`) until a later gate
//! of the same project runs without that test in its reds.

use relay_gate::junit::{TestDetail, TestStatus};
use std::collections::BTreeSet;
use std::path::Path;

/// The cross-run identity of one test, sanitized for a commitment object:
/// the gate's own identity ([`relay_gate::reencolable::identidad`], one key
/// for the failure name `classname > name` and the JUnit detail id
/// `classname::name`, module paths included) with every whitespace or
/// control character folded to `_`, so
/// a parametrized name (`test_x[param value]`) passes
/// `relay_log::compromiso::objeto_valido` instead of being refused. The
/// same form is built here when the commitment opens and when a later
/// gate proves the test green, so the two spellings always meet.
#[must_use]
pub fn identidad(test: &str) -> String {
    relay_gate::reencolable::identidad(test)
        .chars()
        .map(|c| {
            if c.is_whitespace() || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// The commitment object of one inherited red: `rojo:<project>@<test>`,
/// with the test reduced to its cross-run identity ([`identidad`]) so a
/// parametrized spelling still matches the next gate's word on it.
#[must_use]
pub fn red_object(project: &str, test: &str) -> String {
    format!("rojo:{}@{}", project_slug(project), identidad(test))
}

/// The project segment of a `rojo:` object: a mailbox-safe slug built from
/// the project name (anything else becomes `-`, never a separator).
fn project_slug(project: &str) -> String {
    let slug: String = project
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "proyecto".to_string()
    } else {
        slug.to_string()
    }
}

/// Names declared in the project's `fallos_conocidos` file of its tree:
/// one per line, `#` comments. An unreadable or undeclared list reads as
/// empty, so its reds count as outside the list (fail visible).
#[must_use]
pub fn known_failures(project: &Path) -> BTreeSet<String> {
    let file = relay_config::proyecto::leer(project)
        .ok()
        .and_then(|c| c.fallos_conocidos);
    file.filter(|f| relay_gate::tree::relative(f))
        .and_then(|f| std::fs::read_to_string(project.join(f)).ok())
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Split inherited reds into (declared in `fallos_conocidos`, outside it).
/// A name matches literally or by cross-run identity ([`identidad`]), the
/// same sanitized spelling the commitment object carries.
#[must_use]
pub fn split_inherited(
    inherited: &[String],
    known: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let known_claves: BTreeSet<String> = known.iter().map(|k| identidad(k)).collect();
    let (mut dentro, mut fuera) = (Vec::new(), Vec::new());
    for test in inherited {
        if known.contains(test) || known_claves.contains(&identidad(test)) {
            dentro.push(test.clone());
        } else {
            fuera.push(test.clone());
        }
    }
    (dentro, fuera)
}

/// One gate verdict to reconcile against the project's commitments.
pub struct SyncRequest<'a> {
    /// Project whose inherited reds these are (the object slug source).
    pub project: &'a str,
    /// Mailbox that owes each ensured commitment (the PO).
    pub holder: &'a str,
    /// Base SHA the inherited reds already failed on.
    pub base: &'a str,
    /// PR whose F inherited the reds.
    pub pr: u64,
    /// Inherited reds outside `fallos_conocidos` (subset of `reds_now`).
    pub inherited_outside: &'a [String],
    /// Every red of this gate run, inherited or not.
    pub reds_now: &'a [String],
    /// Per-test detail of this run's JUnit, as `relay_gate::junit` read it
    /// (`relay_gate::junit::read_details`): the only proof that a test ran
    /// in this run, and whether it passed there. Empty when the run left
    /// no per-test data (a clippy phase, a cache verdict): no proof.
    pub detalle: &'a [TestDetail],
    /// Whether this run was the complete suite (not a selection): only a
    /// complete run proves a missing test no longer exists.
    pub suite_completa: bool,
    /// Whether this verdict let the F pass (`Puerta::Verde`, including a
    /// pass by inherited reds): a rejected F never reaches main, so its
    /// run proves nothing about main's reds.
    pub puerta_verde: bool,
    /// Stamp of this verdict, as the mailbox stamps it.
    pub when: &'a str,
}

/// Reconcile the project's inherited-red commitments with one gate verdict.
/// A row closes only with proof from this very run that its test is no
/// longer red on main: the door let F pass (`puerta_verde`) and the run's
/// JUnit detail shows the test run and passed, or the run was the complete
/// suite with JUnit detail and the test is absent from it (it no longer
/// exists). Absence from `reds_now` alone proves nothing: a selection that
/// never ran the test, a rejected F, or a phase that ran no test (clippy)
/// all leave the row open. Then ensure one commitment per test in
/// `inherited_outside` for `holder`. Ensuring the same object twice merges
/// into the one open row. An ack or reply never closes these rows
/// (`relay_log::compromiso::responder`).
pub fn sync(db: &rusqlite::Connection, req: &SyncRequest<'_>) -> Result<(), String> {
    let SyncRequest {
        project,
        holder,
        base,
        pr,
        inherited_outside,
        reds_now,
        detalle,
        suite_completa,
        puerta_verde,
        when,
    } = req;
    let project = *project;
    let holder = *holder;
    let base = *base;
    let pr = *pr;
    let inherited_outside = *inherited_outside;
    let reds_now = *reds_now;
    let detalle = *detalle;
    let suite_completa = *suite_completa;
    let puerta_verde = *puerta_verde;
    let when = *when;
    let prefijo = format!("rojo:{}@", project_slug(project));
    let pasados: BTreeSet<String> = detalle
        .iter()
        .filter(|d| d.status == TestStatus::Passed)
        .map(|d| identidad(&d.id))
        .collect();
    let vistos: BTreeSet<String> = detalle.iter().map(|d| identidad(&d.id)).collect();
    let rojos: BTreeSet<String> = reds_now.iter().map(|t| identidad(t)).collect();
    for fila in
        relay_log::compromiso::abiertas_con_prefijo(db, &prefijo).map_err(|e| e.to_string())?
    {
        let test = fila
            .objeto
            .as_deref()
            .and_then(|o| o.strip_prefix(&prefijo))
            .unwrap_or("");
        let paso_en_junit = puerta_verde && pasados.contains(test) && !rojos.contains(test);
        let ya_no_existe = puerta_verde
            && suite_completa
            && !detalle.is_empty()
            && !vistos.contains(test)
            && !rojos.contains(test);
        if paso_en_junit || ya_no_existe {
            let cierre = if paso_en_junit {
                format!("test {test} volvió a verde en el gate de {project}")
            } else {
                format!("test {test} ya no existe en la suite completa de {project}")
            };
            relay_log::compromiso::cerrar(db, &fila.para, &fila.id, &cierre, when)
                .map_err(|e| e.to_string())?;
        }
    }
    for test in inherited_outside {
        let objeto = red_object(project, test);
        let base_corta: String = base.chars().take(12).collect();
        let texto = format!(
            "rojo heredado en main: el test {test} ya fallaba en la base {base_corta} \
             y pasó en la F del PR #{pr} de {project}; el compromiso queda abierto \
             hasta que un gate posterior lo corra en verde, o hasta que la \
             suite completa ya no lo tenga"
        );
        let facts = relay_avisos::siguiente::Hechos {
            alarm: Some(texto),
            ..Default::default()
        };
        relay_avisos::compromiso::asegurar_compromiso(
            db,
            &relay_avisos::compromiso::EnsureRequest {
                holder,
                message_id: &objeto,
                sender: "motor",
                when,
                object: &objeto,
                origin: "rojo-heredado",
                facts: &facts,
            },
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    const TS: &str = "2026-12-21T12:00:00Z";
    const BASE: &str = "0123456789abcdef0123456789abcdef01234567";
    const TEST: &str = "scripts.tests.test_x.TestC > test_m";
    const CLAVE: &str = "test_x.TestC.test_m";
    const TEST_PARAM: &str = "scripts.tests.test_x.TestC > test_m[param value]";
    const ID_PARAM: &str = "scripts.tests.test_x.TestC::test_m[param value]";

    fn db() -> (tempfile::TempDir, rusqlite::Connection) {
        let tmp = tempfile::tempdir().unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).unwrap();
        (tmp, base)
    }

    fn abiertas(db: &rusqlite::Connection, objeto: &str) -> Vec<relay_log::compromiso::Encargo> {
        relay_log::compromiso::abiertas_objeto(db, objeto).unwrap()
    }

    fn correr(db: &rusqlite::Connection, fuera: &[String], rojos: &[String]) {
        correr_con(db, fuera, rojos, &[], false, true);
    }

    fn detalle(id: &str, status: TestStatus) -> TestDetail {
        TestDetail {
            id: id.to_string(),
            seconds: 0.01,
            status,
            flaky: false,
        }
    }

    /// JUnit detail id (`classname::name`) of the failure name `TEST`.
    fn detalle_pasado() -> Vec<TestDetail> {
        vec![detalle(
            "scripts.tests.test_x.TestC::test_m",
            TestStatus::Passed,
        )]
    }

    #[allow(clippy::too_many_arguments)]
    fn correr_con(
        db: &rusqlite::Connection,
        fuera: &[String],
        rojos: &[String],
        detalle_junit: &[TestDetail],
        suite_completa: bool,
        puerta_verde: bool,
    ) {
        sync(
            db,
            &SyncRequest {
                project: "costos",
                holder: "claude",
                base: BASE,
                pr: 538,
                inherited_outside: fuera,
                reds_now: rojos,
                detalle: detalle_junit,
                suite_completa,
                puerta_verde,
                when: TS,
            },
        )
        .unwrap();
    }

    #[test]
    fn an_inherited_red_outside_the_known_list_leaves_one_commitment() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        assert_eq!(objeto, format!("rojo:costos@{CLAVE}"));
        correr(&db, &[TEST.into()], &[TEST.into()]);
        let filas = abiertas(&db, &objeto);
        assert_eq!(filas.len(), 1, "one commitment for the inherited red");
        assert_eq!(filas[0].para, "claude", "owed by the PO mailbox");
        let hechos = filas[0].hechos.clone().unwrap_or_default();
        assert!(hechos.contains(TEST), "the text names the test: {hechos}");
        assert!(hechos.contains(&BASE[..12]), "and the base SHA: {hechos}");
        assert!(hechos.contains("#538"), "and the inheriting PR: {hechos}");
    }

    #[test]
    fn the_same_inherited_red_twice_still_leaves_one_commitment() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        for _ in 0..2 {
            correr(&db, &[TEST.into()], &[TEST.into()]);
        }
        assert_eq!(abiertas(&db, &objeto).len(), 1);
    }

    #[test]
    fn an_inherited_red_in_the_known_list_leaves_no_commitment() {
        let (_t, db) = db();
        let known: BTreeSet<String> = [TEST.to_string()].into();
        let (conocidos, fuera) = split_inherited(&[TEST.to_string()], &known);
        assert_eq!(conocidos, vec![TEST.to_string()]);
        assert!(fuera.is_empty());
        correr(&db, &fuera, &[TEST.into()]);
        assert!(
            abiertas(&db, &red_object("costos", TEST)).is_empty(),
            "a listed red stays as today: only the log notice"
        );
    }

    #[test]
    fn a_later_green_gate_that_ran_the_test_passing_closes_the_commitment() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        correr(&db, &[TEST.into()], &[TEST.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        // A later passing F whose JUnit shows the test run and passed:
        // proof it is green again, even on a selection run.
        correr_con(&db, &[], &[], &detalle_pasado(), false, true);
        assert!(
            abiertas(&db, &objeto).is_empty(),
            "closed by the JUnit proof"
        );
    }

    #[test]
    fn a_rust_test_with_a_module_path_closes_when_a_selection_runs_it_green() {
        const RUST: &str = "relay-core > legacy::tests::cubre_todos";
        const RUST_ID: &str = "relay-core::legacy::tests::cubre_todos";
        let (_t, db) = db();
        let objeto = red_object("costos", RUST);
        correr(&db, &[RUST.into()], &[RUST.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        // Skipped in a complete suite: it still exists and proved nothing.
        let saltado = [detalle(RUST_ID, TestStatus::Skipped)];
        correr_con(&db, &[], &[], &saltado, true, true);
        assert_eq!(abiertas(&db, &objeto).len(), 1, "a skipped test stays owed");
        let pasado = [detalle(RUST_ID, TestStatus::Passed)];
        correr_con(&db, &[], &[], &pasado, false, true);
        assert!(abiertas(&db, &objeto).is_empty(), "closed by its green run");
    }

    #[test]
    fn a_later_full_suite_without_the_test_closes_the_commitment() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        correr(&db, &[TEST.into()], &[TEST.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        // A complete-suite green F with JUnit detail where the test no
        // longer exists: the full suite is the proof.
        correr_con(
            &db,
            &[],
            &[],
            &[detalle("otros.TestC::test_otro", TestStatus::Passed)],
            true,
            true,
        );
        assert!(
            abiertas(&db, &objeto).is_empty(),
            "a complete suite without the test closes it"
        );
    }

    #[test]
    fn a_green_selection_gate_that_never_ran_the_test_leaves_it_open() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        correr(&db, &[TEST.into()], &[TEST.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        // (e) A passing F by selection that never ran the inherited test:
        // absence from the reds is not a green proof.
        correr_con(
            &db,
            &[],
            &[],
            &[detalle("otros.TestC::test_otro", TestStatus::Passed)],
            false,
            true,
        );
        assert_eq!(
            abiertas(&db, &objeto).len(),
            1,
            "a selection without the test proves nothing about it"
        );
    }

    #[test]
    fn a_red_gate_without_tests_leaves_it_open() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        correr(&db, &[TEST.into()], &[TEST.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        // (f) A red F from a phase that ran no test (clippy): the failures
        // list is empty and there is no JUnit detail to prove anything.
        correr_con(&db, &[], &[], &[], false, false);
        assert_eq!(
            abiertas(&db, &objeto).len(),
            1,
            "no tests ran, so nothing about the test was proven"
        );
        // A rejected F proves nothing either, even with detail of others.
        correr_con(
            &db,
            &[],
            &["otro.test_x".into()],
            &[detalle("otros.TestC::test_otro", TestStatus::Passed)],
            true,
            false,
        );
        assert_eq!(
            abiertas(&db, &objeto).len(),
            1,
            "a rejected F never reaches main; its run closes nothing"
        );
    }

    #[test]
    fn a_parametrized_name_with_a_space_opens_and_closes() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST_PARAM);
        assert!(
            !objeto.contains(' '),
            "the object carries no space: {objeto}"
        );
        assert_eq!(objeto, "rojo:costos@test_x.TestC.test_m[param_value]");
        assert!(
            relay_log::compromiso::objeto_valido(&objeto),
            "a parametrized name with a space passes objeto_valido"
        );
        correr(&db, &[TEST_PARAM.into()], &[TEST_PARAM.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        // The later JUnit (id spelling, same param) closes it: both sides
        // sanitize to the same identity.
        correr_con(
            &db,
            &[],
            &[],
            &[detalle(ID_PARAM, TestStatus::Passed)],
            false,
            true,
        );
        assert!(
            abiertas(&db, &objeto).is_empty(),
            "closed under the same sanitized identity"
        );
    }

    #[test]
    fn an_ack_never_closes_an_inherited_red_commitment() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        correr(&db, &[TEST.into()], &[TEST.into()]);
        let fila = abiertas(&db, &objeto).pop().unwrap();
        assert!(relay_log::compromiso::responder(
            &db,
            &fila.para,
            &fila.id,
            "respuesta de prueba",
            TS,
            relay_log::compromiso::PLAZO_SECS,
        )
        .unwrap());
        assert_eq!(
            abiertas(&db, &objeto).len(),
            1,
            "the reply is progress at most; the row stays open"
        );
    }
}
