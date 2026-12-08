//! AVISO-DISCO: under the floor the pass tells the owner, once per day.
#![allow(clippy::unwrap_used)]

use relay_avisos::disco::{aviso, libre_gb, DISCO_MIN_GB};

#[test]
fn under_the_floor_tells_the_owner_with_a_daily_key() {
    let (texto, clave) = aviso(17.15, DISCO_MIN_GB, "2026-12-08").unwrap();
    assert!(texto.starts_with("[al-dueño] disco bajo: 17.1 GB libres < 20 GB"));
    assert_eq!(clave, "disco-bajo:2026-12-08");
    let (_, otra) = aviso(12.0, DISCO_MIN_GB, "2026-12-08").unwrap();
    assert_eq!(otra, clave, "same day, same key: one notice");
}

#[test]
fn at_or_over_the_floor_says_nothing_and_an_unreadable_disk_never_alarms() {
    assert!(aviso(DISCO_MIN_GB, DISCO_MIN_GB, "2026-12-08").is_none());
    assert!(aviso(80.0, DISCO_MIN_GB, "2026-12-08").is_none());
    let nada = libre_gb(std::path::Path::new("/no/such/path/at/all"));
    assert!(aviso(nada, DISCO_MIN_GB, "2026-12-08").is_none());
}
