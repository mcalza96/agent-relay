//! User command alarm channel (CANAL-COMANDO): its own configuration
//! file (`~/.agent-relay/canal.toml`, [`CONFIG_NOMBRE`]) and the channel
//! state next to it. `config.toml` is never read or written here.
//!
//! No `canal.toml` means nothing changes: [`leer_en`] is empty and
//! sending does not run. A malformed one is reported and never
//! overwritten. `excluir` leaves a project out by its path. Nothing
//! here goes through `local.toml` or `LOCAL_KEYS`: it is a machine
//! decision, not a repository one.
//!
//! Writing the configuration serializes the whole `canal.toml` with the
//! `toml` serializer, preserving `excluir`; `quitar` deletes the file.
//! Configuring or removing the channel clears the last error, which
//! belonged to the previous channel. The last send and the last error
//! live in a single state file ([`ESTADO_NOMBRE`]), written atomically
//! ([`relay_core::fs::write_atomic`]) under the machine lock
//! ([`relay_core::fs::lock_path`] on [`CANDADO_NOMBRE`]).
//!
//! The command runs without a shell, with the text on stdin and
//! stdout/stderr discarded ([`Stdio::null`], never pipes: a live
//! grandchild cannot hang the wait). At 20 s ([`PLAZO`]) its process tree
//! is terminated ([`relay_core::proceso::terminar_arbol`]).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The channel's own configuration file, next to `config.toml` (which
/// this module never touches).
pub const CONFIG_NOMBRE: &str = "canal.toml";

/// Channel state file, next to the machine configuration.
pub const ESTADO_NOMBRE: &str = "canal-estado.toml";

/// Machine lock of the channel: serializes configuration and state
/// writes across processes.
pub const CANDADO_NOMBRE: &str = "canal.lock";

/// Send deadline: past it the command's process tree is terminated.
pub const PLAZO: Duration = Duration::from_secs(20);

/// Channel configuration read from `canal.toml`; empty without the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlarmaConfig {
    /// Declared `canal` (`"comando"` is the only one that sends today).
    pub canal: Option<String>,
    /// `comando`: program and arguments, no shell.
    pub comando: Vec<String>,
    /// `excluir`: repository paths left out of the channel.
    pub excluir: Vec<String>,
}

impl AlarmaConfig {
    /// Active with `canal = "comando"` and a non-empty command, or
    /// with `canal = "telegram"` (the token and chat live in their
    /// own secret file, checked again at send time).
    #[must_use]
    pub fn activa(&self) -> bool {
        (self.canal.as_deref() == Some("comando") && !self.comando.is_empty())
            || self.canal.as_deref() == Some("telegram")
    }

    /// Whether `repo` is in `excluir` (same path, resolved or as written).
    #[must_use]
    pub fn excluido_para(&self, repo: &Path) -> bool {
        self.excluir
            .iter()
            .any(|e| misma_ruta_tolera(Path::new(e), repo))
    }

    /// The channel applies to `repo`: active and not excluded.
    #[must_use]
    pub fn incluye(&self, repo: &Path) -> bool {
        self.activa() && !self.excluido_para(repo)
    }
}

/// Tolerant path equality: resolves symlinks when both exist, else
/// compares the spellings without verbatim prefix or trailing separators.
fn misma_ruta_tolera(a: &Path, b: &Path) -> bool {
    if relay_core::fs::misma_ruta(a, b) {
        return true;
    }
    fn grafia(p: &Path) -> PathBuf {
        let limpia = relay_core::fs::sin_verbatim(p);
        let texto = limpia
            .to_string_lossy()
            .trim_end_matches(['/', '\\'])
            .to_string();
        if texto.is_empty() {
            PathBuf::from("/")
        } else {
            PathBuf::from(texto)
        }
    }
    grafia(a) == grafia(b)
}

/// Reads `dir/canal.toml` (the machine dir, `~/.agent-relay`). A missing
/// file is an empty configuration; an unreadable or malformed one is an
/// error, so nobody mistakes a broken channel for an absent one.
pub fn leer_en(dir: &Path) -> Result<AlarmaConfig, String> {
    let ruta = dir.join(CONFIG_NOMBRE);
    match std::fs::read_to_string(&ruta) {
        Ok(texto) => {
            desde_texto(&texto).map_err(|e| format!("could not read {}: {e}", ruta.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AlarmaConfig::default()),
        Err(e) => Err(format!("could not read {}: {e}", ruta.display())),
    }
}

/// The channel configuration of an already-read TOML text: `canal`,
/// `comando` and `excluir` are root keys of `canal.toml`. A key of the
/// wrong type is an error: rewriting the file would lose it.
fn desde_texto(texto: &str) -> Result<AlarmaConfig, String> {
    let tabla = texto
        .parse::<toml::Table>()
        .map_err(|e| e.message().to_string())?;
    let canal = match tabla.get("canal") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .ok_or_else(|| "`canal` must be a string".to_string())?
                .trim()
                .to_string(),
        )
        .filter(|s| !s.is_empty()),
    };
    Ok(AlarmaConfig {
        canal,
        comando: lista_de_texto(&tabla, "comando")?,
        excluir: lista_de_texto(&tabla, "excluir")?,
    })
}

fn lista_de_texto(tabla: &toml::Table, clave: &str) -> Result<Vec<String>, String> {
    let Some(valor) = tabla.get(clave) else {
        return Ok(Vec::new());
    };
    valor
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .ok_or_else(|| format!("`{clave}` must be a list of strings"))
}

/// The full `canal.toml` text, serialized with `toml`: `canal` and, when
/// non-empty, `comando = [...]` and `excluir = [...]`, all of them root
/// keys. It never holds a token or a chat.
fn texto_config(canal: &str, comando: &[String], excluir: &[String]) -> Result<String, String> {
    fn lista(valores: &[String]) -> toml::Value {
        toml::Value::Array(
            valores
                .iter()
                .map(|v| toml::Value::String(v.clone()))
                .collect(),
        )
    }
    let mut tabla = toml::Table::new();
    tabla.insert("canal".to_string(), toml::Value::String(canal.to_string()));
    if !comando.is_empty() {
        tabla.insert("comando".to_string(), lista(comando));
    }
    if !excluir.is_empty() {
        tabla.insert("excluir".to_string(), lista(excluir));
    }
    toml::to_string(&tabla).map_err(|e| format!("could not serialize canal configuration: {e}"))
}

/// Takes the channel machine lock in `dir` (blocking). The holder
/// serializes a whole batch of sends: whoever drains pending alarms
/// holds it so two drainers cannot send the same row twice.
pub fn tomar_candado(dir: &Path) -> Result<std::fs::File, String> {
    candado(dir)
}

/// The channel machine lock in `dir`, already taken.
fn candado(dir: &Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    relay_core::fs::lock_path(&dir.join(CANDADO_NOMBRE))
        .map_err(|e| format!("could not take the channel lock in {}: {e}", dir.display()))
}

/// Configures the `comando` channel in `dir/canal.toml`, under the
/// machine lock and with an atomic write: the whole file is serialized
/// with `toml`, an existing `excluir` is preserved, and the last error
/// is cleared. `config.toml` is never touched.
pub fn configurar_en(dir: &Path, comando: &[String]) -> Result<(), String> {
    if comando.is_empty() || comando[0].trim().is_empty() {
        return Err(
            "canal comando: missing program (relay canal comando -- <program> [args…])".to_string(),
        );
    }
    let _candado = candado(dir)?;
    let ruta = dir.join(CONFIG_NOMBRE);
    let excluir = leer_en(dir)?.excluir;
    let nuevo = texto_config("comando", comando, &excluir)?;
    relay_core::fs::write_atomic(&ruta, nuevo)
        .map_err(|e| format!("could not write {}: {e}", ruta.display()))?;
    // The replaced channel leaves no key behind.
    crate::telegram::borrar_secreto_en(dir)?;
    limpiar_error_bajo_candado(dir)
}

/// Connects the `telegram` channel: the secret file and `canal.toml`
/// under one machine lock, so no send ever sees half a connection. An
/// existing `excluir` is preserved and a broken `canal.toml` is an
/// error, never overwritten. A failure leaves the previous connection:
/// with telegram already declared the secret is the only file written,
/// and otherwise a secret whose channel was not declared is removed.
/// Only called once the new connection was proven.
pub fn conectar_telegram_en(dir: &Path, secreto: &crate::telegram::Secreto) -> Result<(), String> {
    let _candado = candado(dir)?;
    let previa = leer_en(dir)?;
    limpiar_error_bajo_candado(dir)?;
    crate::telegram::guardar_secreto_en(dir, secreto)?;
    if previa.canal.as_deref() == Some("telegram") {
        return Ok(());
    }
    let ruta = dir.join(CONFIG_NOMBRE);
    let declarado = texto_config("telegram", &[], &previa.excluir).and_then(|nuevo| {
        relay_core::fs::write_atomic(&ruta, nuevo)
            .map_err(|e| format!("could not write {}: {e}", ruta.display()))
    });
    if declarado.is_err() {
        crate::telegram::borrar_secreto_en(dir)?;
    }
    declarado
}

/// Removes the channel: deletes `dir/canal.toml` (absent is fine) and
/// the telegram secret file too, under the machine lock, and clears
/// the last error.
pub fn quitar_en(dir: &Path) -> Result<(), String> {
    let _candado = candado(dir)?;
    let ruta = dir.join(CONFIG_NOMBRE);
    match std::fs::remove_file(&ruta) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("could not remove {}: {e}", ruta.display())),
    }
    crate::telegram::borrar_secreto_en(dir)?;
    limpiar_error_bajo_candado(dir)
}

/// Clears `ultimo_error` (and any saved telegram retry time) in the
/// state file; the caller already holds the lock. Nothing recorded
/// is a no-op (no empty state file is created just to say so).
fn limpiar_error_bajo_candado(dir: &Path) -> Result<(), String> {
    let mut estado = leer_estado_en(dir);
    if estado.ultimo_error.is_none() && estado.proximo_intento_telegram.is_none() {
        return Ok(());
    }
    estado.ultimo_error = None;
    estado.proximo_intento_telegram = None;
    escribir_estado(dir, &estado)
}

/// Last send and last error of the channel, in a single state file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EstadoCanal {
    /// When the last successful send happened.
    pub ultimo_envio: Option<String>,
    /// Reason of the last failed send.
    pub ultimo_error: Option<String>,
    /// When the last low-disk alarm was sent on this machine: the
    /// one-per-24h-per-machine dedup the pending-alarm drain reads
    /// across projects, whose own stores cannot see each other.
    pub ultima_alarma_disco: Option<String>,
    /// Epoch (as text) of the next allowed telegram attempt, saved
    /// when Telegram answers 429 with `retry_after`; the channel
    /// waits for it without sleeping.
    pub proximo_intento_telegram: Option<String>,
}

/// Reads the channel state in `dir`; missing or broken counts as empty.
#[must_use]
pub fn leer_estado_en(dir: &Path) -> EstadoCanal {
    let Ok(texto) = std::fs::read_to_string(dir.join(ESTADO_NOMBRE)) else {
        return EstadoCanal::default();
    };
    let Ok(tabla) = texto.parse::<toml::Table>() else {
        return EstadoCanal::default();
    };
    EstadoCanal {
        ultimo_envio: tabla
            .get("ultimo_envio")
            .and_then(toml::Value::as_str)
            .map(str::to_string),
        ultimo_error: tabla
            .get("ultimo_error")
            .and_then(toml::Value::as_str)
            .map(str::to_string),
        ultima_alarma_disco: tabla
            .get("ultima_alarma_disco")
            .and_then(toml::Value::as_str)
            .map(str::to_string),
        proximo_intento_telegram: tabla
            .get("proximo_intento_telegram")
            .and_then(toml::Value::as_str)
            .map(str::to_string),
    }
}

fn ahora_texto() -> String {
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    relay_core::reloj::fmt_cuando(epoch)
}

/// Records a send result in the state file, under the machine lock and
/// atomically: a success sets `ultimo_envio` and clears the error; a
/// failure sets `ultimo_error` and keeps the last send.
pub fn registrar_en(dir: &Path, ok: bool, error: Option<&str>) -> Result<(), String> {
    let _candado = candado(dir)?;
    registrar_bajo_candado(dir, ok, error)
}

/// [`registrar_en`] without taking the lock: the caller already holds
/// the machine lock (the pending-alarm drain sends a whole batch
/// under it).
pub fn registrar_bajo_candado(dir: &Path, ok: bool, error: Option<&str>) -> Result<(), String> {
    registrar_con_reintento(dir, ok, error, None)
}

/// [`registrar_bajo_candado`] plus the next allowed attempt a channel
/// saved (telegram `retry_after`): a success clears it.
fn registrar_con_reintento(
    dir: &Path,
    ok: bool,
    error: Option<&str>,
    reintentar_en: Option<i64>,
) -> Result<(), String> {
    let mut estado = leer_estado_en(dir);
    if ok {
        estado.ultimo_envio = Some(ahora_texto());
        estado.ultimo_error = None;
        estado.proximo_intento_telegram = None;
    } else {
        estado.ultimo_error = error.map(str::to_string);
        if let Some(epoch) = reintentar_en {
            estado.proximo_intento_telegram = Some(epoch.to_string());
        }
    }
    escribir_estado(dir, &estado)
}

/// A channel send failure, already translated to its remedy.
/// `reintentar_en` (epoch seconds) is set when the channel saved a
/// `retry_after` the next attempt must wait out (without sleeping).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FalloEnvio {
    /// User-facing remedy; never carries a secret.
    pub mensaje: String,
    /// Epoch of the next allowed attempt, when the channel saved one.
    pub reintentar_en: Option<i64>,
}

impl FalloEnvio {
    /// A failure with no saved retry time.
    #[must_use]
    pub fn nuevo(mensaje: &str) -> Self {
        Self {
            mensaje: mensaje.to_string(),
            reintentar_en: None,
        }
    }
}

/// The common channel interface (born with the second channel): the
/// alarm core sends through this trait and names no concrete channel.
pub trait Canal {
    /// Channel name as declared in `canal.toml`.
    fn nombre(&self) -> &'static str;
    /// Sends `texto` (plain) through this channel.
    fn enviar(&self, dir: &Path, texto: &str, plazo: Duration) -> Result<(), FalloEnvio>;
}

/// The `comando` channel: a user program, text on stdin.
struct ComandoCanal {
    comando: Vec<String>,
}

impl Canal for ComandoCanal {
    fn nombre(&self) -> &'static str {
        "comando"
    }

    fn enviar(&self, _dir: &Path, texto: &str, plazo: Duration) -> Result<(), FalloEnvio> {
        ejecutar_con_plazo(&self.comando, texto, plazo).map_err(|m| FalloEnvio::nuevo(&m))
    }
}

/// The channel `config` declares; the single dispatch point.
/// `base` is a test-code-only injection (a local server); production
/// passes `None` and the telegram channel uses the real Bot API.
fn canal_para(config: &AlarmaConfig, base: Option<&str>) -> Result<Box<dyn Canal>, FalloEnvio> {
    match config.canal.as_deref() {
        Some("comando") if !config.comando.is_empty() => Ok(Box::new(ComandoCanal {
            comando: config.comando.clone(),
        })),
        Some("telegram") => Ok(Box::new(match base {
            Some(b) => crate::telegram::CanalTelegram::con_base(b),
            None => crate::telegram::CanalTelegram::nuevo(),
        })),
        Some(otro) if otro != "comando" => Err(FalloEnvio::nuevo(&format!(
            "canal not configured: unknown canal \"{otro}\" in \
             ~/.agent-relay/canal.toml (use `relay canal comando -- <program> [args…]` \
             or `relay canal telegram`)"
        ))),
        _ => Err(FalloEnvio::nuevo(
            "canal not configured: missing canal = \"comando\" and comando (or \
             canal = \"telegram\") in ~/.agent-relay/canal.toml \
             (relay canal comando -- <program> [args…] | relay canal telegram)",
        )),
    }
}

/// Stamps the last low-disk alarm send in the channel state, without
/// taking the lock: the caller already holds it. `cuando` is the
/// sender's stamp, kept verbatim so the drain can compare ages in
/// its own clock.
pub fn marcar_alarma_disco_bajo_candado(dir: &Path, cuando: &str) -> Result<(), String> {
    let mut estado = leer_estado_en(dir);
    estado.ultima_alarma_disco = Some(cuando.to_string());
    escribir_estado(dir, &estado)
}

/// Serializes the state with `toml` and writes it atomically; the
/// caller already holds the lock.
fn escribir_estado(dir: &Path, estado: &EstadoCanal) -> Result<(), String> {
    let mut tabla = toml::Table::new();
    if let Some(envio) = &estado.ultimo_envio {
        tabla.insert(
            "ultimo_envio".to_string(),
            toml::Value::String(envio.clone()),
        );
    }
    if let Some(error) = &estado.ultimo_error {
        tabla.insert(
            "ultimo_error".to_string(),
            toml::Value::String(error.clone()),
        );
    }
    if let Some(disco) = &estado.ultima_alarma_disco {
        tabla.insert(
            "ultima_alarma_disco".to_string(),
            toml::Value::String(disco.clone()),
        );
    }
    if let Some(proximo) = &estado.proximo_intento_telegram {
        tabla.insert(
            "proximo_intento_telegram".to_string(),
            toml::Value::String(proximo.clone()),
        );
    }
    let texto =
        toml::to_string(&tabla).map_err(|e| format!("could not serialize channel state: {e}"))?;
    relay_core::fs::write_atomic(&dir.join(ESTADO_NOMBRE), texto)
        .map_err(|e| format!("could not write the channel state: {e}"))
}

/// Runs `comando` without a shell: `texto` on stdin, stdout and stderr
/// discarded. Past `plazo` the whole process tree is terminated. Stdin is
/// written from its own thread and never awaited without a deadline: a
/// grandchild inheriting stdin cannot hang the send.
pub fn ejecutar_con_plazo(comando: &[String], texto: &str, plazo: Duration) -> Result<(), String> {
    let (programa, args) = comando
        .split_first()
        .ok_or_else(|| "canal: the command is empty".to_string())?;
    let mut cmd = Command::new(programa);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    relay_core::proceso::detach(&mut cmd);
    let mut hijo = cmd
        .spawn()
        .map_err(|e| format!("could not run {programa}: {e}"))?;
    let _arbol = relay_core::proceso::retener_arbol(&hijo);
    let pid = hijo.id();
    let mut stdin = hijo.stdin.take();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let texto_escritor = texto.to_string();
    std::thread::spawn(move || {
        if let Some(mut pipe) = stdin.take() {
            let _ = pipe.write_all(texto_escritor.as_bytes());
            let _ = pipe.flush();
        }
        let _ = tx.send(());
    });
    let limite = Instant::now() + plazo;
    loop {
        match hijo.try_wait() {
            Ok(Some(status)) => {
                let _ = rx.recv_timeout(Duration::from_millis(200));
                return if status.success() {
                    Ok(())
                } else {
                    Err(match status.code() {
                        Some(code) => {
                            format!("command {programa} exited with code {code}")
                        }
                        None => format!("command {programa} ended without an exit code"),
                    })
                };
            }
            Ok(None) if Instant::now() >= limite => {
                cortar_arbol(pid);
                let _ = hijo.kill();
                let _ = hijo.wait();
                let _ = rx.recv_timeout(Duration::from_millis(200));
                return Err(format!(
                    "command {programa} did not finish within {plazo:?}; its process tree was terminated"
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                cortar_arbol(pid);
                let _ = hijo.kill();
                let _ = hijo.wait();
                return Err(format!("could not wait for command {programa}: {e}"));
            }
        }
    }
}

fn cortar_arbol(pid: u32) {
    if let Ok(pid32) = i32::try_from(pid) {
        let _ = relay_core::proceso::terminar_arbol(pid32);
    }
}

/// Sends `texto` through the channel configured in `dir` (deadline
/// [`PLAZO`]) and records the result. No active channel is an error, also
/// recorded as the last error.
pub fn enviar_en(dir: &Path, texto: &str) -> Result<(), String> {
    enviar_con_plazo_en(dir, texto, PLAZO)
}

/// [`enviar_en`] with an injected deadline (tests).
pub fn enviar_con_plazo_en(dir: &Path, texto: &str, plazo: Duration) -> Result<(), String> {
    enviar_realizando_registro(dir, texto, plazo, false, None)
}

/// [`enviar_con_plazo_en`] for a caller that already holds the machine
/// lock ([`tomar_candado`]): the send and its state record run under
/// that lock, never re-taking it.
pub fn enviar_bajo_candado_en(dir: &Path, texto: &str, plazo: Duration) -> Result<(), String> {
    enviar_realizando_registro(dir, texto, plazo, true, None)
}

/// [`enviar_en`] against an injected Bot API base. Crate-private and
/// only callable from code (never read from the environment or any
/// configuration), so tests can point telegram at a local server.
#[cfg(test)]
pub(crate) fn enviar_con_base_en(
    dir: &Path,
    texto: &str,
    plazo: Duration,
    base: &str,
) -> Result<(), String> {
    enviar_realizando_registro(dir, texto, plazo, false, Some(base))
}

fn enviar_realizando_registro(
    dir: &Path,
    texto: &str,
    plazo: Duration,
    bajo_candado: bool,
    base: Option<&str>,
) -> Result<(), String> {
    // Recording the result takes the lock unless the caller holds it.
    let registrar = |dir: &Path,
                     ok: bool,
                     error: Option<&str>,
                     reintentar_en: Option<i64>|
     -> Result<(), String> {
        if bajo_candado {
            registrar_con_reintento(dir, ok, error, reintentar_en)
        } else {
            let _candado = candado(dir)?;
            registrar_con_reintento(dir, ok, error, reintentar_en)
        }
    };
    let config = match leer_en(dir) {
        Ok(c) => c,
        Err(motivo) => {
            let _ = registrar(dir, false, Some(&motivo), None);
            return Err(motivo);
        }
    };
    let canal = match canal_para(&config, base) {
        Ok(c) => c,
        Err(fallo) => {
            let _ = registrar(dir, false, Some(&fallo.mensaje), fallo.reintentar_en);
            return Err(fallo.mensaje);
        }
    };
    match canal.enviar(dir, texto, plazo) {
        Ok(()) => {
            // The channel already accepted the text: a failure to save
            // the state must not fail the send; warn on stderr instead.
            if let Err(e) = registrar(dir, true, None, None) {
                eprintln!("canal: warning: could not save the send state: {e}");
            }
            Ok(())
        }
        Err(fallo) => {
            let _ = registrar(dir, false, Some(&fallo.mensaje), fallo.reintentar_en);
            Err(fallo.mensaje)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod pruebas {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn dir_temporal(nombre: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("relay-alarma-{nombre}-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sh() -> String {
        relay_core::proceso::shell()
            .expect("un shell para el comando de prueba")
            .to_string_lossy()
            .into_owned()
    }

    /// A `config.toml` that would have fooled a line-based editor: a
    /// multiline string holding a fake `[alarma]` header and a quoted
    /// `#` in a later header. It must survive byte for byte, because
    /// nothing here reads or writes `config.toml` any more.
    const CONFIG_AJENA: &str = "# cabecera con comentario\n[dist] # firma\ncodesign_identity = \"X\" # no tocar\nnota = \"\"\"\n[alarma]\ncanal = \"falso\"\n\"\"\"\n\n[otra \"#\"]\nclave = 1 # fin\n";

    #[test]
    fn sin_tabla_no_hay_canal() {
        let dir = dir_temporal("sin-tabla");
        assert_eq!(leer_en(&dir).unwrap(), AlarmaConfig::default());
        // Even a `[alarma]` table in config.toml means nothing now:
        // the channel lives in canal.toml or not at all.
        std::fs::write(dir.join("config.toml"), CONFIG_AJENA).unwrap();
        let cfg = leer_en(&dir).unwrap();
        assert!(!cfg.activa());
        assert!(cfg.comando.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn leer_canal_comando_y_excluir() {
        let dir = dir_temporal("leer");
        std::fs::write(
            dir.join(CONFIG_NOMBRE),
            "canal = \"comando\"\ncomando = [\"prog\", \"a\"]\nexcluir = [\"/repos/uno\"]\n",
        )
        .unwrap();
        let cfg = leer_en(&dir).unwrap();
        assert!(cfg.activa());
        assert_eq!(cfg.comando, ["prog", "a"]);
        assert!(cfg.excluido_para(Path::new("/repos/uno")));
        assert!(cfg.excluido_para(Path::new("/repos/uno/")));
        assert!(!cfg.excluido_para(Path::new("/repos/dos")));
        assert!(!cfg.incluye(Path::new("/repos/uno")));
        assert!(cfg.incluye(Path::new("/repos/dos")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn configurar_escribe_canal_toml_completo_y_no_toca_config() {
        let dir = dir_temporal("disco");
        std::fs::write(dir.join("config.toml"), CONFIG_AJENA).unwrap();
        configurar_en(&dir, &["prog".to_string(), "a b".to_string()]).unwrap();
        // config.toml byte for byte, fake headers and all.
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml")).unwrap(),
            CONFIG_AJENA
        );
        // canal.toml is the whole serialized document, root keys.
        let puesto = std::fs::read_to_string(dir.join(CONFIG_NOMBRE)).unwrap();
        let tabla: toml::Table = puesto.parse().unwrap();
        assert_eq!(
            tabla.get("canal").and_then(toml::Value::as_str),
            Some("comando")
        );
        let cfg = leer_en(&dir).unwrap();
        assert!(cfg.activa());
        assert_eq!(cfg.comando, ["prog", "a b"]);
        quitar_en(&dir).unwrap();
        assert!(
            !dir.join(CONFIG_NOMBRE).exists(),
            "quitar deletes canal.toml"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("config.toml")).unwrap(),
            CONFIG_AJENA,
            "quitar does not touch config.toml either"
        );
        assert!(!leer_en(&dir).unwrap().activa());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn configurar_conserva_un_excluir_ya_declarado() {
        let dir = dir_temporal("conservar-excluir");
        std::fs::write(
            dir.join(CONFIG_NOMBRE),
            "canal = \"comando\"\ncomando = [\"viejo\"]\nexcluir = [\"/repos/uno\"]\n",
        )
        .unwrap();
        configurar_en(&dir, &["nuevo".to_string()]).unwrap();
        let cfg = leer_en(&dir).unwrap();
        assert_eq!(cfg.comando, ["nuevo"]);
        assert_eq!(cfg.excluir, ["/repos/uno"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn configurar_y_quitar_limpian_el_ultimo_error() {
        let dir = dir_temporal("limpia-error");
        configurar_en(&dir, &["prog".to_string()]).unwrap();
        registrar_en(&dir, false, Some("error del canal anterior")).unwrap();
        assert_eq!(
            leer_estado_en(&dir).ultimo_error.as_deref(),
            Some("error del canal anterior")
        );
        // Reconfiguring clears the previous channel's error.
        configurar_en(&dir, &["otro".to_string()]).unwrap();
        assert_eq!(leer_estado_en(&dir).ultimo_error, None);
        // Removing clears it too, even with canal.toml already gone.
        registrar_en(&dir, false, Some("otro error viejo")).unwrap();
        quitar_en(&dir).unwrap();
        assert!(!dir.join(CONFIG_NOMBRE).exists());
        assert_eq!(leer_estado_en(&dir).ultimo_error, None);
        registrar_en(&dir, false, Some("tercer error viejo")).unwrap();
        quitar_en(&dir).unwrap();
        assert_eq!(leer_estado_en(&dir).ultimo_error, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn configurar_crea_canal_toml_si_no_existe() {
        let dir = dir_temporal("crear");
        configurar_en(&dir, &["prog".to_string()]).unwrap();
        let cfg = leer_en(&dir).unwrap();
        assert!(cfg.activa());
        assert_eq!(cfg.comando, ["prog"]);
        assert!(dir.join(CONFIG_NOMBRE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_ok_aunque_falle_guardar_el_estado() {
        let dir = dir_temporal("estado-roto");
        configurar_en(&dir, &[sh(), "-c".to_string(), "exit 0".to_string()]).unwrap();
        // canal-estado.toml as a directory: saving the state must fail,
        // but the command already received the text, so the send is Ok
        // (the failure is warned about on stderr).
        std::fs::create_dir(dir.join(ESTADO_NOMBRE)).unwrap();
        enviar_en(&dir, "hola").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_recibe_el_texto_exacto_y_registra_el_envio() {
        let dir = dir_temporal("enviar-ok");
        let salida = dir.join("recibido.txt");
        configurar_en(
            &dir,
            &[
                sh(),
                "-c".to_string(),
                "cat > \"$1\"".to_string(),
                "sh".to_string(),
                salida.to_string_lossy().into_owned(),
            ],
        )
        .unwrap();
        let texto = "aviso de prueba\nsegunda línea\n";
        enviar_en(&dir, texto).unwrap();
        assert_eq!(std::fs::read_to_string(&salida).unwrap(), texto);
        let estado = leer_estado_en(&dir);
        assert!(estado.ultimo_envio.is_some(), "{estado:?}");
        assert_eq!(estado.ultimo_error, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_falla_si_el_comando_falla_y_lo_registra() {
        let dir = dir_temporal("enviar-falla");
        configurar_en(&dir, &[sh(), "-c".to_string(), "exit 3".to_string()]).unwrap();
        let error = enviar_en(&dir, "hola").unwrap_err();
        assert!(error.contains("code 3"), "{error}");
        let estado = leer_estado_en(&dir);
        assert_eq!(estado.ultimo_envio, None);
        assert!(estado.ultimo_error.clone().unwrap().contains("code 3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_falla_si_el_comando_no_existe() {
        let dir = dir_temporal("enviar-noexiste");
        configurar_en(&dir, &["relay-programa-que-no-existe-xyz".to_string()]).unwrap();
        let error = enviar_en(&dir, "hola").unwrap_err();
        assert!(error.contains("could not run"), "{error}");
        let estado = leer_estado_en(&dir);
        assert!(
            estado
                .ultimo_error
                .clone()
                .unwrap()
                .contains("could not run"),
            "{estado:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_sin_configurar_falla_y_lo_registra() {
        let dir = dir_temporal("enviar-sin-config");
        let error = enviar_en(&dir, "hola").unwrap_err();
        assert!(error.contains("canal not configured"), "{error}");
        let estado = leer_estado_en(&dir);
        assert!(estado
            .ultimo_error
            .clone()
            .unwrap()
            .contains("canal not configured"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_corta_el_arbol_si_el_comando_no_termina() {
        let dir = dir_temporal("enviar-cuelga");
        let pidfile = dir.join("nieto.pid");
        // Un nieto vivo en su propia sesión de shell: cortar solo el
        // proceso raíz lo dejaría huérfano y durmiendo.
        configurar_en(
            &dir,
            &[
                sh(),
                "-c".to_string(),
                // Git Bash numbers its own processes: on Windows the pid to
                // look for is the one in `winpid`, stable once `sleep` runs.
                "sleep 60 & p=$!; if [ -e /proc/$p/winpid ]; then sleep 1; \
                 p=$(cat /proc/$p/winpid); fi; echo $p > \"$1\"; wait"
                    .to_string(),
                "sh".to_string(),
                pidfile.to_string_lossy().into_owned(),
            ],
        )
        .unwrap();
        let inicio = Instant::now();
        let plazo = Duration::from_millis(if cfg!(windows) { 5000 } else { 300 });
        let error = enviar_con_plazo_en(&dir, "hola", plazo).unwrap_err();
        assert!(error.contains("did not finish"), "{error}");
        assert!(
            inicio.elapsed() < Duration::from_secs(15),
            "tardó {:?}",
            inicio.elapsed()
        );
        let nieto: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let limite = Instant::now() + Duration::from_secs(5);
        while relay_core::proceso::viva(nieto) {
            assert!(
                Instant::now() < limite,
                "el nieto {nieto} sobrevivió al corte"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let estado = leer_estado_en(&dir);
        assert!(
            estado
                .ultimo_error
                .clone()
                .unwrap()
                .contains("did not finish"),
            "{estado:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_canal_toml_is_reported_and_never_overwritten() {
        for roto in [
            "excluir = [\"/repos/uno\"\ncanal = ",
            "canal = \"comando\"\ncomando = [1]\n",
            "excluir = \"/repos/uno\"\n",
        ] {
            let dir = dir_temporal("canal-roto");
            let ruta = dir.join(CONFIG_NOMBRE);
            std::fs::write(&ruta, roto).unwrap();
            assert!(leer_en(&dir).unwrap_err().contains(CONFIG_NOMBRE));
            assert!(configurar_en(&dir, &["prog".to_string()]).is_err());
            assert!(enviar_en(&dir, "hola").is_err());
            assert_eq!(std::fs::read_to_string(&ruta).unwrap(), roto);
            assert!(leer_estado_en(&dir).ultimo_error.is_some());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn command_arguments_survive_the_round_trip() {
        let dir = dir_temporal("ida-y-vuelta");
        let comando: Vec<String> = ["C:\\bin\\p.exe", "a \"b\" 'c'", "uno\ndos\t", "ñandú"]
            .map(str::to_string)
            .to_vec();
        configurar_en(&dir, &comando).unwrap();
        assert_eq!(leer_en(&dir).unwrap().comando, comando);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
