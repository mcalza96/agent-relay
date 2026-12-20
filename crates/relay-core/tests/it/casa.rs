//! The home resolves without `HOME`: a launchd child must not build paths
//! relative to its working directory (M-7027: every launch blocked).
#![allow(clippy::expect_used)]

use relay_core::entorno::{casa, Entorno, Sistema};

#[test]
fn home_resolves_from_the_account_when_home_is_unset_or_empty() {
    let previa = std::env::var_os("HOME");
    for valor in [None, Some("")] {
        match valor {
            None => std::env::remove_var("HOME"),
            Some(v) => std::env::set_var("HOME", v),
        }
        let c = casa().expect("the account has a home");
        assert!(c.is_absolute(), "{}", c.display());
        let v = Sistema.var("HOME").expect("Sistema falls back too");
        assert!(std::path::Path::new(&v).is_absolute(), "{v}");
    }
    match previa {
        Some(p) => std::env::set_var("HOME", p),
        None => std::env::remove_var("HOME"),
    }
}
