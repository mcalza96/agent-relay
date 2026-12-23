//! `relay maqueta aprobar <gestion> <archivo>`: the owner approves a
//! mockup (`maquetas/<file>.html` of the gestion).
//!
//! Records one `maqueta.aprobada` event with the route and the file's
//! SHA-256 at approval time; `check_launch` refuses a ticket that
//! declares the mockup while it is missing, unapproved or changed since.
//! Only the owner runs this, from his own terminal: the shell guard
//! blocks agent sessions with the same protection as `relay away on`
//! (the `maqueta-aprobar-solo-dueno` rule in `shell_guard.js`), so no
//! agent session can approve its own mockup.

use std::path::Path;

const USO: &str = "usage: relay maqueta aprobar <gestion> <archivo>";

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("aprobar") {
        eprintln!("{USO}");
        return 2;
    }
    let (Some(gestion), Some(archivo)) = (args.get(1), args.get(2)) else {
        eprintln!("{USO}");
        return 2;
    };
    if !relay_log::maqueta::ruta_valida(archivo) {
        eprintln!(
            "maqueta aprobar: {archivo}: la ruta debe estar bajo maquetas/ y terminar en .html"
        );
        return 1;
    }
    let gestion = Path::new(gestion);
    let ruta = gestion.join(archivo);
    let bytes = match std::fs::read(&ruta) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!(
                "maqueta aprobar: {}: no se pudo leer la maqueta: {e}",
                ruta.display()
            );
            return 1;
        }
    };
    let sha256 = relay_log::maqueta::sha256_hex(&bytes);
    let inbox = relay_core::inbox::resolve_inbox(gestion);
    let mut base = match relay_log::conectar(&relay_log::ruta_db(&inbox)) {
        Ok(base) => base,
        Err(e) => {
            eprintln!("maqueta aprobar: no se pudo abrir el registro de la gestión: {e}");
            return 1;
        }
    };
    match relay_log::maqueta::registrar_aprobacion(
        &mut base,
        archivo,
        &sha256,
        &relay_core::entorno::now_stamp(),
        "relay-maqueta",
        relay_log::Origen::numerado("maqueta-aprobar"),
    ) {
        Ok(_) => {
            println!("maqueta aprobada: {archivo} sha256 {sha256}");
            0
        }
        Err(e) => {
            eprintln!("maqueta aprobar: no se registró la aprobación: {e}");
            1
        }
    }
}

#[cfg(test)]
mod pruebas {
    #![allow(clippy::unwrap_used)]

    use super::run;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    fn gestion_con_maqueta(contenido: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("maquetas")).unwrap();
        std::fs::write(dir.path().join("maquetas").join("ejemplo.html"), contenido).unwrap();
        dir
    }

    #[test]
    fn aprobar_registra_el_sha256_de_la_maqueta() {
        let dir = gestion_con_maqueta("<html>uno</html>");
        let g = dir.path().to_string_lossy().to_string();
        assert_eq!(run(&v(&["aprobar", &g, "maquetas/ejemplo.html"])), 0);
        let base = relay_log::conectar(&relay_log::ruta_db(dir.path())).unwrap();
        assert_eq!(
            relay_log::maqueta::sha_aprobado(&base, "maquetas/ejemplo.html"),
            Some(relay_log::maqueta::sha256_hex(b"<html>uno</html>"))
        );
    }

    #[test]
    fn una_ruta_fuera_de_maquetas_no_escribe_evento() {
        let dir = gestion_con_maqueta("<html>uno</html>");
        std::fs::write(dir.path().join("suelta.html"), "x").unwrap();
        let g = dir.path().to_string_lossy().to_string();
        assert_eq!(run(&v(&["aprobar", &g, "suelta.html"])), 1);
        assert_eq!(run(&v(&["aprobar", &g, "maquetas/../suelta.html"])), 1);
        assert_eq!(run(&v(&["aprobar", &g, "/tmp/ejemplo.html"])), 1);
        let base = relay_log::connection_for(dir.path());
        assert!(base.is_none(), "no approval event may be written");
    }

    #[test]
    fn una_maqueta_ausente_no_escribe_evento() {
        let dir = tempfile::tempdir().unwrap();
        let g = dir.path().to_string_lossy().to_string();
        assert_eq!(run(&v(&["aprobar", &g, "maquetas/falta.html"])), 1);
        assert!(relay_log::connection_for(dir.path()).is_none());
    }
}
