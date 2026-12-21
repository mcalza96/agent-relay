//! Inherited reds outside `fallos_conocidos` (ROJO-HEREDADO-COMPROMISO,
//! issue #2294): a merge F whose every red also fails on its base passes
//! either way, but each inherited test that nobody declared known still
//! owes the PO one commitment (`rojo:<project>@<test>`) until a later gate
//! of the same project runs without that test in its reds.

use relay_gate::atribucion::clave;
use std::collections::BTreeSet;
use std::path::Path;

/// The commitment object of one inherited red: `rojo:<project>@<test>`,
/// with the test reduced to its cross-run identity ([`clave`]) so a
/// parametrized spelling still matches the next gate's word on it.
#[must_use]
pub fn red_object(project: &str, test: &str) -> String {
    format!("rojo:{}@{}", project_slug(project), clave(test))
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
/// A name matches literally or by cross-run identity ([`clave`]), the same
/// two spellings the gate itself accepts.
#[must_use]
pub fn split_inherited(
    inherited: &[String],
    known: &BTreeSet<String>,
) -> (Vec<String>, Vec<String>) {
    let known_claves: BTreeSet<String> = known.iter().map(|k| clave(k)).collect();
    let (mut dentro, mut fuera) = (Vec::new(), Vec::new());
    for test in inherited {
        if known.contains(test) || known_claves.contains(&clave(test)) {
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
    /// Stamp of this verdict, as the mailbox stamps it.
    pub when: &'a str,
}

/// Reconcile the project's inherited-red commitments with one gate verdict:
/// close every open `rojo:` row of the project whose test is absent from
/// `reds_now` (the gate ran without it: green, or red only elsewhere), then
/// ensure one commitment per test in `inherited_outside` for `holder`.
/// Ensuring the same object twice merges into the one open row. An ack or
/// reply never closes these rows (`relay_log::compromiso::responder`).
pub fn sync(db: &rusqlite::Connection, req: &SyncRequest<'_>) -> Result<(), String> {
    let SyncRequest {
        project,
        holder,
        base,
        pr,
        inherited_outside,
        reds_now,
        when,
    } = req;
    let project = *project;
    let holder = *holder;
    let base = *base;
    let pr = *pr;
    let inherited_outside = *inherited_outside;
    let reds_now = *reds_now;
    let when = *when;
    let prefijo = format!("rojo:{}@", project_slug(project));
    let actuales: BTreeSet<String> = reds_now.iter().map(|t| clave(t)).collect();
    for fila in
        relay_log::compromiso::abiertas_con_prefijo(db, &prefijo).map_err(|e| e.to_string())?
    {
        let test = fila
            .objeto
            .as_deref()
            .and_then(|o| o.strip_prefix(&prefijo))
            .unwrap_or("");
        if !actuales.contains(test) {
            let cierre = format!("test {test} sin rojo en el gate de {project}");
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
             hasta que un gate posterior corra sin ese rojo"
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

    fn db() -> (tempfile::TempDir, rusqlite::Connection) {
        let tmp = tempfile::tempdir().unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(tmp.path())).unwrap();
        (tmp, base)
    }

    fn abiertas(db: &rusqlite::Connection, objeto: &str) -> Vec<relay_log::compromiso::Encargo> {
        relay_log::compromiso::abiertas_objeto(db, objeto).unwrap()
    }

    fn correr(db: &rusqlite::Connection, fuera: &[String], rojos: &[String]) {
        sync(
            db,
            &SyncRequest {
                project: "costos",
                holder: "claude",
                base: BASE,
                pr: 538,
                inherited_outside: fuera,
                reds_now: rojos,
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
    fn a_later_gate_without_the_red_closes_the_commitment() {
        let (_t, db) = db();
        let objeto = red_object("costos", TEST);
        correr(&db, &[TEST.into()], &[TEST.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        // A later F red only elsewhere: the test is gone from the reds.
        correr(&db, &[], &["otro.test_x".into()]);
        assert!(abiertas(&db, &objeto).is_empty(), "closed by the gate fact");
        // And a fully green F leaves nothing behind either.
        correr(&db, &[TEST.into()], &[TEST.into()]);
        assert_eq!(abiertas(&db, &objeto).len(), 1);
        correr(&db, &[], &[]);
        assert!(
            abiertas(&db, &objeto).is_empty(),
            "a green gate closes it too"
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
