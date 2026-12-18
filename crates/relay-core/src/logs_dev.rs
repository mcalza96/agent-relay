//! Names of a dev session's logs under the launch dir (`.lanzar/`).
//!
//! The writer (`relay-harness::arrancar`, `relay-engine::lanzador::real`)
//! and the retention (`relay-log::retencion`) derive them from here: one
//! source, so a rename cannot leave retention watching a file nobody writes.

use std::path::{Path, PathBuf};

/// The stdout log of dev session `id` in the launch dir `dir`.
#[must_use]
pub fn ruta_out(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.out"))
}

/// The stderr log that goes with the stdout log `out`.
#[must_use]
pub fn ruta_err(out: &Path) -> PathBuf {
    out.with_extension("err")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn err_shares_the_name_of_the_writer() {
        let out = ruta_out(Path::new("/lanzar"), "P-1");
        assert_eq!(out, Path::new("/lanzar/P-1.out"));
        assert_eq!(ruta_err(&out), Path::new("/lanzar/P-1.err"));
    }
}
