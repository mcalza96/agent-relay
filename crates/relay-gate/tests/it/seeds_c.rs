#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Family-C seeds from `MAQUINA-ESTADOS.md` §1 (RUST-41 range).
//!
//! Each name is a historical bug; the test pins the decision that closed it.
//! Fixtures copy to `tempdir` and never touch real data.
//!
//! Two R2 seeds (`locks_in_delivery`, `locks_main_record`) return with
//! `red.rs`: their cache/waiver protocol stays in Python in this PR and no
//! production caller moves it to the bridge (M-218).

use relay_core::ids::ArbolId;

fn tree() -> ArbolId {
    ArbolId::nuevo("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("tree")
}

#[test]
fn parallel_paths() {
    // TICKET: PARALELO-RUTAS
    let other = ArbolId::nuevo("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").expect("tree");
    assert_ne!(tree(), other);
}
