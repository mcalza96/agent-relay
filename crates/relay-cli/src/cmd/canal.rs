//! `relay canal`: the user-command alarm channel (CANAL-COMANDO),
//! over `relay_config::alarma`.
//!
//! `comando -- <program> [args…]` writes the whole
//! `~/.agent-relay/canal.toml` (its own file; `config.toml` is never
//! touched); `probar` sends a test message and exits with an error if
//! the command fails, does not exist or does not finish; `estado`
//! shows channel, last send and last error; `quitar` deletes
//! `canal.toml`. The logic (machine configuration serialized as a
//! whole, shell-less sending with a deadline, atomic state under a
//! lock, last-error cleanup on configure/remove) lives in
//! `relay-config`: here we only resolve the machine dir and translate
//! to exit codes.

use std::path::Path;

/// Exact text of the test send: what `probar` writes to stdin.
pub const TEXTO_PRUEBA: &str = "relay canal: test message\n";

const USO: &str = "usage: relay canal comando -- <program> [args…] | probar | estado | quitar | enviar-pendientes <root>";

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    run_en(args, relay_core::entorno::agent_relay_dir().as_deref())
}

fn run_en(args: &[String], dir_maquina: Option<&Path>) -> i32 {
    let Some(dir) = dir_maquina else {
        eprintln!("canal: error: could not locate the machine dir (~/.agent-relay)");
        return 1;
    };
    match args.first().map(String::as_str) {
        Some("comando") => comando(&args[1..], dir),
        Some("probar") if args.len() == 1 => probar(dir),
        Some("estado") if args.len() == 1 => estado(dir),
        Some("quitar") if args.len() == 1 => quitar(dir),
        Some("enviar-pendientes") if args.len() == 2 => enviar_pendientes(&args[1], dir),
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
            println!("canal: command configured: {}", resto.join(" "));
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
            println!("canal: test sent");
            0
        }
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            1
        }
    }
}

fn estado(dir: &Path) -> i32 {
    let cfg = match relay_config::alarma::leer_en(dir) {
        Ok(cfg) => cfg,
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            return 1;
        }
    };
    let estado = relay_config::alarma::leer_estado_en(dir);
    println!("canal: {}", cfg.canal.as_deref().unwrap_or("none"));
    if !cfg.comando.is_empty() {
        println!("command: {}", cfg.comando.join(" "));
    }
    if !cfg.excluir.is_empty() {
        println!("exclude: {}", cfg.excluir.join(", "));
    }
    println!(
        "last send: {}",
        estado.ultimo_envio.as_deref().unwrap_or("never")
    );
    println!(
        "last error: {}",
        estado.ultimo_error.as_deref().unwrap_or("none")
    );
    0
}

/// Internal drain (ALARMA-SALE-POR-CANAL): sends the pending alarms
/// stored for `root` through the configured channel under the machine
/// lock. The avisos pass releases this detached and never waits; the
/// exit code reports whether any send failed (the row stays pending
/// and a later pass retries it).
fn enviar_pendientes(root: &str, dir: &Path) -> i32 {
    let raiz = relay_core::inbox::resolve_inbox(Path::new(root));
    let ahora = i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX);
    match relay_avisos::alarma::enviar_pendientes(&raiz, dir, ahora) {
        Ok(resumen) => {
            println!("canal: {} alarm(s) sent", resumen.enviadas.len());
            if resumen.fallidas.is_empty() {
                0
            } else {
                1
            }
        }
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            1
        }
    }
}

fn quitar(dir: &Path) -> i32 {
    match relay_config::alarma::quitar_en(dir) {
        Ok(()) => {
            println!("canal: configuration removed");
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
        let cfg = relay_config::alarma::leer_en(&dir).unwrap();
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
            estado.ultimo_error.clone().unwrap().contains("code 3"),
            "{estado:?}"
        );
        assert_eq!(run_en(&v(&["estado"]), Some(&dir)), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Stores one pending supervisor alarm exactly as the avisos
    /// pass leaves it, and returns its estado_residual key.
    fn sembrar_pendiente(inbox: &Path, texto: &str) -> String {
        std::fs::create_dir_all(inbox).unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(inbox)).unwrap();
        let creada = i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap();
        let clave = format!("alarma:supervisor:buzon-x:{creada}");
        let datos = serde_json::json!({
            "texto": texto,
            "estado": "pendiente",
            "tipo": "supervisor",
            "creada_epoch": creada,
            "intentos": 0,
        });
        relay_log::estado::registrar(
            &base,
            &clave,
            &datos.to_string(),
            &relay_core::fmt_cuando(creada),
        )
        .unwrap();
        clave
    }

    fn fila_pendiente(inbox: &Path, clave: &str) -> serde_json::Value {
        serde_json::from_str(&relay_log::estado::leer(inbox, clave).unwrap()).unwrap()
    }

    #[test]
    fn enviar_pendientes_envia_lo_guardado_y_marca_la_fila() {
        let dir = dir_temporal("enviar-pendientes-ok");
        let inbox = dir_temporal("enviar-pendientes-inbox");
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
        let clave = sembrar_pendiente(&inbox, "[alarma de prueba] texto exacto");
        let drena = vec![
            "enviar-pendientes".to_string(),
            inbox.to_string_lossy().into_owned(),
        ];
        assert_eq!(run_en(&drena, Some(&dir)), 0);
        assert_eq!(
            std::fs::read_to_string(&salida).unwrap(),
            "[alarma de prueba] texto exacto"
        );
        assert_eq!(fila_pendiente(&inbox, &clave)["estado"], "enviada");
        // A second drain sends nothing again.
        assert_eq!(run_en(&drena, Some(&dir)), 0);
        assert_eq!(
            std::fs::read_to_string(&salida).unwrap(),
            "[alarma de prueba] texto exacto"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&inbox);
    }

    #[test]
    fn enviar_pendientes_falla_y_la_fila_queda_pendiente() {
        let dir = dir_temporal("enviar-pendientes-falla");
        let inbox = dir_temporal("enviar-pendientes-falla-inbox");
        let args = v(&["comando", "--", &sh(), "-c", "exit 3"]);
        assert_eq!(run_en(&args, Some(&dir)), 0);
        let clave = sembrar_pendiente(&inbox, "[alarma de prueba] pendiente");
        let drena = vec![
            "enviar-pendientes".to_string(),
            inbox.to_string_lossy().into_owned(),
        ];
        assert_eq!(run_en(&drena, Some(&dir)), 1);
        let fila = fila_pendiente(&inbox, &clave);
        assert_eq!(fila["estado"], "pendiente");
        assert_eq!(fila["intentos"], 1);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&inbox);
    }

    #[test]
    fn probar_sin_configurar_sale_con_error() {
        let dir = dir_temporal("probar-sin-config");
        assert_eq!(run_en(&v(&["probar"]), Some(&dir)), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitar_borra_canal_toml_y_no_toca_config() {
        let dir = dir_temporal("quitar");
        let ajena = "# mio\n[dist]\nclave = 1 # fin\n";
        std::fs::write(dir.join("config.toml"), ajena).unwrap();
        assert_eq!(run_en(&v(&["comando", "--", "prog"]), Some(&dir)), 0);
        assert!(dir.join("canal.toml").exists());
        relay_config::alarma::registrar_en(&dir, false, Some("stale error")).unwrap();
        assert_eq!(run_en(&v(&["quitar"]), Some(&dir)), 0);
        assert!(
            !dir.join("canal.toml").exists(),
            "quitar deletes canal.toml"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml")).unwrap(),
            ajena,
            "config.toml untouched"
        );
        assert!(!relay_config::alarma::leer_en(&dir).unwrap().activa());
        // quitar also clears the previous channel's last error.
        assert_eq!(
            relay_config::alarma::leer_estado_en(&dir).ultimo_error,
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
