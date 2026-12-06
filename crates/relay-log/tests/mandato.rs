//! MANDATE-CORE: mandates live in the event log, one per addressee.
#![allow(clippy::unwrap_used)]

use relay_log::mandato::{self, Alcance, Mandato};

fn nuevo(to: &str, until: Option<&str>) -> Mandato {
    Mandato {
        id: String::new(),
        by: "owner".into(),
        to: to.into(),
        words: "hasta las 8 saca tickets de migración".into(),
        scope: Alcance {
            epic: Some("epic-rust".into()),
            tickets: vec![],
        },
        until: until.map(str::to_string),
        grants: vec!["away-merge".into()],
        opened: "2026-12-06T03:00:00Z".into(),
    }
}

fn base() -> (tempfile::TempDir, rusqlite::Connection) {
    let dir = tempfile::tempdir().unwrap();
    let base = relay_log::conectar(&dir.path().join("eventos.db")).unwrap();
    (dir, base)
}

#[test]
fn a_new_mandate_supersedes_the_addressees_live_one() {
    let (_d, mut b) = base();
    let primero = mandato::abrir(&mut b, nuevo("claude", None)).unwrap();
    let otro = mandato::abrir(&mut b, nuevo("PM-rust", None)).unwrap();
    let segundo = mandato::abrir(&mut b, nuevo("claude", None)).unwrap();
    assert_eq!(
        (primero.id.as_str(), otro.id.as_str(), segundo.id.as_str()),
        ("MD-1", "MD-2", "MD-3")
    );
    let ahora = "2026-12-06T04:00:00Z";
    assert_eq!(
        mandato::vigente(&b, "claude", ahora).unwrap().unwrap().id,
        "MD-3"
    );
    assert_eq!(mandato::vigentes(&b, ahora).unwrap().len(), 2);
}

#[test]
fn the_deadline_and_a_close_end_the_mandate() {
    let (_d, mut b) = base();
    let m = mandato::abrir(&mut b, nuevo("claude", Some("2026-12-06T11:00:00Z"))).unwrap();
    assert!(mandato::vigente(&b, "claude", "2026-12-06T10:59:59Z")
        .unwrap()
        .is_some());
    assert!(mandato::vigente(&b, "claude", "2026-12-06T11:00:00Z")
        .unwrap()
        .is_none());
    assert!(mandato::cerrar(&mut b, &m.id, "done", "claude", "2026-12-06T05:00:00Z").unwrap());
    assert!(!mandato::cerrar(&mut b, &m.id, "done", "claude", "2026-12-06T05:00:01Z").unwrap());
    assert!(mandato::vigente(&b, "claude", "2026-12-06T05:00:02Z")
        .unwrap()
        .is_none());
}

#[test]
fn nudges_count_the_same_list_in_a_row() {
    let (_d, mut b) = base();
    let m = mandato::abrir(&mut b, nuevo("claude", None)).unwrap();
    assert_eq!(mandato::empujar(&mut b, &m.id, "a", "t1").unwrap(), 1);
    assert_eq!(mandato::empujar(&mut b, &m.id, "a", "t2").unwrap(), 2);
    assert_eq!(mandato::empujar(&mut b, &m.id, "b", "t3").unwrap(), 1);
    assert_eq!(mandato::empujar(&mut b, &m.id, "b", "t4").unwrap(), 2);
}
