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

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

/// Exact text of the test send: what `probar` writes to stdin.
pub const TEXTO_PRUEBA: &str = "relay canal: test message\n";

const USO: &str =
    "usage: relay canal comando -- <program> [args…] | telegram | probar | estado | quitar";

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    run_en(args, relay_core::entorno::agent_relay_dir().as_deref())
}

pub(crate) fn run_en(args: &[String], dir_maquina: Option<&Path>) -> i32 {
    let Some(dir) = dir_maquina else {
        eprintln!("canal: error: could not locate the machine dir (~/.agent-relay)");
        return 1;
    };
    match args.first().map(String::as_str) {
        Some("comando") => comando(&args[1..], dir),
        Some("telegram") if args.len() == 1 => telegram(dir),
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

/// `relay canal telegram`: asks for a dedicated bot's token without
/// showing it (hidden terminal read, or stdin when there is no
/// terminal; never an argument) and pairs it. The token is only
/// handed to the pairing in `relay-config`, whose errors never echo
/// it, and this frame drops it right after.
fn telegram(dir: &Path) -> i32 {
    println!("canal telegram: use a bot dedicated to relay (create one with @BotFather).");
    println!(
        "canal telegram: the token is stored in ~/.agent-relay/canal-telegram.toml \
         readable only by your user (mode 0600; on Windows, your profile \
         permissions). That does not protect it from another process of the \
         same user, which is why the bot must be dedicated. Never pass the \
         token as an argument or give it to a dev agent."
    );
    let clave = match leer_clave() {
        Ok(c) => c,
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            return 1;
        }
    };
    if clave.trim().is_empty() {
        eprintln!("canal: error: telegram: empty bot token; paste the dedicated bot token from @BotFather (never as a command argument)");
        return 1;
    }
    let mostrar = |enlace: &str| {
        println!("canal telegram: open {enlace} and press Start (the code expires in 5 minutes)");
        let _ = std::io::stdout().flush();
    };
    match relay_config::telegram::emparejar(dir, clave.trim(), &mostrar) {
        Ok(bot) => {
            println!("canal telegram: connected as @{bot}; test message sent");
            0
        }
        Err(motivo) => {
            eprintln!("canal: error: {motivo}");
            1
        }
    }
}

/// What a key press does to the hidden token being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeclaClave {
    Sigue,
    Terminar,
    Cancelar,
}

fn aplicar_tecla(
    clave: &mut String,
    codigo: crossterm::event::KeyCode,
    modificadores: crossterm::event::KeyModifiers,
) -> TeclaClave {
    use crossterm::event::{KeyCode, KeyModifiers};
    if modificadores.contains(KeyModifiers::CONTROL)
        && matches!(codigo, KeyCode::Char('c') | KeyCode::Char('C'))
    {
        return TeclaClave::Cancelar;
    }
    match codigo {
        KeyCode::Enter => TeclaClave::Terminar,
        KeyCode::Esc => TeclaClave::Cancelar,
        KeyCode::Backspace => {
            clave.pop();
            TeclaClave::Sigue
        }
        // Ctrl-W and the like are not text. AltGr reaches Windows as
        // Ctrl+Alt and does type a character.
        KeyCode::Char(c)
            if !c.is_control()
                && (!modificadores.contains(KeyModifiers::CONTROL)
                    || modificadores.contains(KeyModifiers::ALT)) =>
        {
            if clave.chars().count() < 512 {
                clave.push(c);
            }
            TeclaClave::Sigue
        }
        _ => TeclaClave::Sigue,
    }
}

/// [`aplicar_tecla`] for a terminal event. Windows reports each key
/// twice, on press and on release: only the press counts, or the token
/// would double and the shell's own Enter would end it empty.
fn aplicar_evento(clave: &mut String, evento: &crossterm::event::Event) -> TeclaClave {
    match evento {
        crossterm::event::Event::Key(tecla)
            if tecla.kind != crossterm::event::KeyEventKind::Release =>
        {
            aplicar_tecla(clave, tecla.code, tecla.modifiers)
        }
        _ => TeclaClave::Sigue,
    }
}

/// Restores the terminal by dropping, on every path out of the
/// hidden read — error and Ctrl-C included.
struct ModoOculto;

impl Drop for ModoOculto {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

fn leer_clave_terminal() -> Result<String, String> {
    // Hidden first, prompt after: nothing typed early is ever shown.
    crossterm::terminal::enable_raw_mode()
        .map_err(|e| format!("telegram: could not hide the token input: {e}"))?;
    let _oculto = ModoOculto;
    eprint!("bot token (hidden; paste and press Enter): ");
    let _ = std::io::stderr().flush();
    let mut clave = String::new();
    loop {
        let evento = crossterm::event::read()
            .map_err(|e| format!("telegram: could not read the token: {e}"))?;
        match aplicar_evento(&mut clave, &evento) {
            TeclaClave::Sigue => {}
            TeclaClave::Terminar => break,
            TeclaClave::Cancelar => {
                return Err("telegram: cancelled; the bot token was not read".to_string());
            }
        }
    }
    Ok(clave)
}

/// The token line read without a terminal: trimmed of its newline
/// and surrounding blanks; the token itself is never echoed.
fn clave_desde_linea(linea: &str) -> String {
    linea.trim().to_string()
}

fn leer_clave() -> Result<String, String> {
    if std::io::stdin().is_terminal() {
        let clave = leer_clave_terminal();
        eprintln!();
        clave
    } else {
        eprint!("bot token: ");
        let _ = std::io::stderr().flush();
        let mut linea = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut linea)
            .map_err(|e| format!("telegram: could not read the token from stdin: {e}"))?;
        Ok(clave_desde_linea(&linea))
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

    #[test]
    fn la_tecla_oculta_acumula_borra_termina_y_ctrl_c_cancela() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let mut clave = String::new();
        for c in ['1', '2', 'x'] {
            assert_eq!(
                aplicar_tecla(&mut clave, KeyCode::Char(c), KeyModifiers::NONE),
                TeclaClave::Sigue
            );
        }
        assert_eq!(clave, "12x");
        assert_eq!(
            aplicar_tecla(&mut clave, KeyCode::Backspace, KeyModifiers::NONE),
            TeclaClave::Sigue
        );
        assert_eq!(clave, "12");
        assert_eq!(
            aplicar_tecla(&mut clave, KeyCode::Enter, KeyModifiers::NONE),
            TeclaClave::Terminar
        );
        assert_eq!(
            aplicar_tecla(&mut clave, KeyCode::Char('c'), KeyModifiers::CONTROL),
            TeclaClave::Cancelar,
            "Ctrl-C cancels (the terminal guard restores the mode on drop)"
        );
    }

    #[test]
    fn a_key_release_never_types_nor_ends_the_token() {
        use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
        let evento =
            |codigo, kind| Event::Key(KeyEvent::new_with_kind(codigo, KeyModifiers::NONE, kind));
        let mut clave = String::new();
        for (codigo, kind) in [
            (KeyCode::Enter, KeyEventKind::Release),
            (KeyCode::Char('7'), KeyEventKind::Press),
            (KeyCode::Char('7'), KeyEventKind::Release),
        ] {
            assert_eq!(
                aplicar_evento(&mut clave, &evento(codigo, kind)),
                TeclaClave::Sigue
            );
        }
        let ctrl_w = Event::Key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(aplicar_evento(&mut clave, &ctrl_w), TeclaClave::Sigue);
        assert_eq!(clave, "7");
        assert_eq!(
            aplicar_evento(&mut clave, &evento(KeyCode::Enter, KeyEventKind::Press)),
            TeclaClave::Terminar
        );
    }

    #[test]
    fn sin_terminal_la_clave_se_lee_de_stdin_recortada() {
        assert_eq!(clave_desde_linea(" 123:abc\r\n"), "123:abc");
        assert_eq!(clave_desde_linea("\n"), "");
    }

    #[test]
    fn telegram_con_argumento_es_uso_y_no_crea_archivos() {
        let dir = dir_temporal("telegram-arg");
        let salida = run_en(
            &v(&["telegram", "999001:token-sintetico-de-prueba-0123456789"]),
            Some(&dir),
        );
        assert_eq!(salida, 2, "the token is never accepted as an argument");
        assert!(!dir.join("canal.toml").exists());
        assert!(!dir.join(relay_config::telegram::SECRETO_NOMBRE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn estado_telegram_no_muestra_la_clave() {
        let dir = dir_temporal("telegram-estado");
        relay_config::alarma::conectar_telegram_en(
            &dir,
            &relay_config::telegram::Secreto {
                token: "999001:token-sintetico-de-prueba-0123456789".to_string(),
                chat_id: "4242".to_string(),
                bot: "bot_sintetico".to_string(),
            },
        )
        .unwrap();
        assert_eq!(run_en(&v(&["estado"]), Some(&dir)), 0);
        let canal_toml = std::fs::read_to_string(dir.join("canal.toml")).unwrap();
        assert_eq!(canal_toml, "canal = \"telegram\"\n");
        assert!(
            !canal_toml.contains("999001"),
            "canal.toml never holds the token"
        );
        assert_eq!(run_en(&v(&["quitar"]), Some(&dir)), 0);
        assert!(
            !dir.join(relay_config::telegram::SECRETO_NOMBRE).exists(),
            "quitar deletes the key file too"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
