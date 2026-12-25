//! `relay canal`: el canal de alarma por comando del usuario
//! (CANAL-COMANDO), sobre `relay_config::alarma`.
//!
//! `comando -- <programa> [args…]` configura la tabla `[alarma]` de
//! `~/.agent-relay/config.toml`; `probar` envía un mensaje de prueba y
//! sale con error si el comando falla, no existe o no termina; `estado`
//! muestra canal, último envío y último error; `quitar` borra la tabla.
//! La lógica (configuración de máquina, reescritura byte a byte, envío
//! sin shell con plazo y estado atómico bajo candado) vive en
//! `relay-config`: aquí solo se resuelve el dir de máquina y se traduce
//! a códigos de salida.

use std::path::Path;

/// Texto exacto del envío de prueba: lo que `probar` manda por stdin.
pub const TEXTO_PRUEBA: &str = "relay canal: mensaje de prueba\n";

const USO: &str = "usage: relay canal comando -- <programa> [args…] | probar | estado | quitar";

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    run_en(args, relay_core::entorno::agent_relay_dir().as_deref())
}

fn run_en(args: &[String], dir_maquina: Option<&Path>) -> i32 {
    let Some(dir) = dir_maquina else {
        eprintln!("canal: error: no se pudo localizar el dir de máquina (~/.agent-relay)");
        return 1;
    };
    match args.first().map(String::as_str) {
        Some("comando") => comando(&args[1..], dir),
        Some("probar") if args.len() == 1 => probar(dir),
        Some("estado") if args.len() == 1 => estado(dir),
        Some("quitar") if args.len() == 1 => quitar(dir),
        _ => {
            eprintln!("{USO}");
            2
        }
    }
}

fn comando(args: &[String], dir: &Path) -> i32 {
    // `comando -- <programa> …` es la forma del ticket; sin `--` también
    // se acepta, porque el resto ya viene tal cual tras el subcomando.
    let resto: &[String] = match args.first().map(String::as_str) {
        Some("--") => &args[1..],
        _ => args,
    };
    if resto.is_empty() {
        eprintln!("{USO}");
        return 2;
    }
    match relay_config::alarma::configurar_en(dir, resto) {
        Ok(()) => {
            println!("canal: comando configurado: {}", resto.join(" "));
            0
        }
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            1
        }
    }
}

fn probar(dir: &Path) -> i32 {
    match relay_config::alarma::enviar_en(dir, TEXTO_PRUEBA) {
        Ok(()) => {
            let cfg = relay_config::alarma::leer_en(dir);
            println!("canal: prueba enviada a {}", cfg.comando.join(" "));
            0
        }
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            1
        }
    }
}

fn estado(dir: &Path) -> i32 {
    let cfg = relay_config::alarma::leer_en(dir);
    let estado = relay_config::alarma::leer_estado_en(dir);
    println!("canal: {}", cfg.canal.as_deref().unwrap_or("ninguno"));
    if !cfg.comando.is_empty() {
        println!("comando: {}", cfg.comando.join(" "));
    }
    if !cfg.excluir.is_empty() {
        println!("excluir: {}", cfg.excluir.join(", "));
    }
    println!(
        "último envío: {}",
        estado.ultimo_envio.as_deref().unwrap_or("nunca")
    );
    println!(
        "último error: {}",
        estado.ultimo_error.as_deref().unwrap_or("ninguno")
    );
    0
}

fn quitar(dir: &Path) -> i32 {
    match relay_config::alarma::quitar_en(dir) {
        Ok(()) => {
            println!("canal: configuración borrada");
            0
        }
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            1
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod pruebas {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn dir_temporal(nombre: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("relay-canal-{nombre}-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| (*x).to_string()).collect()
    }

    fn sh() -> String {
        relay_core::proceso::shell()
            .expect("un shell para el comando de prueba")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn comando_configura_y_estado_muestra_el_canal() {
        let dir = dir_temporal("configura");
        let args = v(&["comando", "--", "prog", "arg"]);
        assert_eq!(run_en(&args, Some(&dir)), 0);
        let cfg = relay_config::alarma::leer_en(&dir);
        assert!(cfg.activa());
        assert_eq!(cfg.comando, ["prog", "arg"]);
        assert_eq!(run_en(&v(&["estado"]), Some(&dir)), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn comando_sin_programa_es_uso() {
        let dir = dir_temporal("sin-programa");
        assert_eq!(run_en(&v(&["comando", "--"]), Some(&dir)), 2);
        assert_eq!(run_en(&v(&["comando"]), Some(&dir)), 2);
        assert_eq!(run_en(&v(&["otra"]), Some(&dir)), 2);
        assert_eq!(run_en(&v(&[]), Some(&dir)), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probar_envia_el_texto_exacto_y_estado_lo_muestra() {
        let dir = dir_temporal("probar-ok");
        let salida = dir.join("recibido.txt");
        let args = vec![
            "comando".to_string(),
            "--".to_string(),
            sh(),
            "-c".to_string(),
            "cat > \"$1\"".to_string(),
            "sh".to_string(),
            salida.to_string_lossy().into_owned(),
        ];
        assert_eq!(run_en(&args, Some(&dir)), 0);
        assert_eq!(run_en(&v(&["probar"]), Some(&dir)), 0);
        assert_eq!(std::fs::read_to_string(&salida).unwrap(), TEXTO_PRUEBA);
        let estado = relay_config::alarma::leer_estado_en(&dir);
        assert!(estado.ultimo_envio.is_some(), "{estado:?}");
        assert_eq!(run_en(&v(&["estado"]), Some(&dir)), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probar_falla_cuando_el_comando_falla() {
        let dir = dir_temporal("probar-falla");
        let args = vec![
            "comando".to_string(),
            "--".to_string(),
            sh(),
            "-c".to_string(),
            "exit 3".to_string(),
        ];
        assert_eq!(run_en(&args, Some(&dir)), 0);
        assert_eq!(run_en(&v(&["probar"]), Some(&dir)), 1);
        let estado = relay_config::alarma::leer_estado_en(&dir);
        assert!(
            estado.ultimo_error.clone().unwrap().contains("código 3"),
            "{estado:?}"
        );
        assert_eq!(run_en(&v(&["estado"]), Some(&dir)), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probar_sin_configurar_sale_con_error() {
        let dir = dir_temporal("probar-sin-config");
        assert_eq!(run_en(&v(&["probar"]), Some(&dir)), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitar_borra_la_tabla_y_conserva_el_resto() {
        let dir = dir_temporal("quitar");
        std::fs::write(dir.join("config.toml"), "# mio\n[dist]\nclave = 1 # fin\n").unwrap();
        assert_eq!(run_en(&v(&["comando", "--", "prog"]), Some(&dir)), 0);
        assert_eq!(run_en(&v(&["quitar"]), Some(&dir)), 0);
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml")).unwrap(),
            "# mio\n[dist]\nclave = 1 # fin\n"
        );
        assert!(!relay_config::alarma::leer_en(&dir).activa());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
