//! Python writes `null` where a book or queue row has no value yet (a merge
//! row has no `sha` until its fusion exists; an infra red has no `fallos`).
//! These readers take `null` as the empty value, so one row never fails the
//! whole file.

use serde::Deserialize;

/// `null` or absent text reads as `""`.
pub(crate) fn texto<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// `null` or absent list reads as `[]`.
pub(crate) fn lista<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(Option::<Vec<String>>::deserialize(d)?.unwrap_or_default())
}
