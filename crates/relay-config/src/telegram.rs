//! Telegram channel (CANAL-TELEGRAM): a dedicated bot reached only
//! through `curl`, whose token, chat id and text travel on stdin
//! (the `-K -` config), never in the process arguments.
//!
//! The token and chat live in their own file in the machine dir
//! ([`SECRETO_NOMBRE`]), written with
//! [`relay_core::fs::write_atomic_privado`] (mode `0600` from the first
//! byte on Unix). `canal.toml` only says `canal = "telegram"`.
//!
//! Pairing asks for the token, validates it with `getMe`, refuses a
//! bot that already has a webhook (or answers `409` to `getUpdates`:
//! another reader), shows `https://t.me/<bot>?start=<code>` and waits
//! for a private `/start <code>`. The previous connection is replaced
//! only after the new one sent its test message.
//!
//! This module is the second implementation of the common channel
//! interface ([`crate::alarma::Canal`]); the alarm core that drains
//! pending alarms only sees that trait and never names Telegram.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::alarma::FalloEnvio;

/// Production Bot API base. A local test server is injected only by
/// test code calling the `_con` entries with their own base.
pub const BASE_URL: &str = "https://api.telegram.org";

/// The secret file: token, chat and bot username, beside `canal.toml`.
pub const SECRETO_NOMBRE: &str = "canal-telegram.toml";

/// Pairing code lifetime: 5 minutes.
pub const VIDA_CODIGO_SECS: i64 = 300;

/// Telegram accepts at most 4096 characters of text.
pub const MAX_TEXTO: usize = 4096;

/// Text of the test send that proves a new connection.
pub const TEXTO_PRUEBA: &str = "relay canal: test message\n";

/// `curl --max-time`: a send never waits the full 20 s channel deadline.
const PLAZO_CURL_SECS: u64 = 15;

/// The secret file of `dir` (the machine dir).
#[must_use]
pub fn ruta_secreto(dir: &Path) -> PathBuf {
    dir.join(SECRETO_NOMBRE)
}

/// What the secret file holds. The token never leaves this crate
/// except inside the stdin config handed to `curl`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secreto {
    /// Bot token from @BotFather.
    pub token: String,
    /// Private chat that started the bot with the pairing code.
    pub chat_id: String,
    /// Bot username without `@` (from `getMe`).
    pub bot: String,
}

/// Never prints the token: a `{:?}` in a log or a panic must not leak it.
impl std::fmt::Debug for Secreto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secreto")
            .field("bot", &self.bot)
            .finish_non_exhaustive()
    }
}

/// Reads the secret file. Every failure is a generic reconnect recipe:
/// no parser detail is copied, because it could quote the token.
pub fn leer_secreto_en(dir: &Path) -> Result<Secreto, String> {
    let generico = || {
        "telegram: could not read its secret file; reconnect with `relay canal telegram`"
            .to_string()
    };
    let texto = std::fs::read_to_string(ruta_secreto(dir)).map_err(|_| generico())?;
    let tabla: toml::Table = texto.parse().map_err(|_| generico())?;
    let texto_de = |clave: &str| -> Result<String, String> {
        tabla
            .get(clave)
            .and_then(toml::Value::as_str)
            .map(str::to_string)
            .ok_or_else(generico)
    };
    Ok(Secreto {
        token: texto_de("token")?,
        chat_id: texto_de("chat_id")?,
        bot: tabla
            .get("bot")
            .and_then(toml::Value::as_str)
            .map(str::to_string)
            .unwrap_or_default(),
    })
}

/// Writes the secret file atomically and privately (mode `0600` from
/// the first byte on Unix; it inherits the profile permissions on
/// Windows). Only called once the new connection was proven.
pub(crate) fn guardar_secreto_en(dir: &Path, secreto: &Secreto) -> Result<(), String> {
    let mut tabla = toml::Table::new();
    tabla.insert(
        "token".to_string(),
        toml::Value::String(secreto.token.clone()),
    );
    tabla.insert(
        "chat_id".to_string(),
        toml::Value::String(secreto.chat_id.clone()),
    );
    if !secreto.bot.is_empty() {
        tabla.insert("bot".to_string(), toml::Value::String(secreto.bot.clone()));
    }
    let texto = toml::to_string(&tabla)
        .map_err(|_| "telegram: could not serialize its secret file".to_string())?;
    relay_core::fs::write_atomic_privado(&ruta_secreto(dir), texto)
        .map_err(|e| format!("telegram: could not write its secret file: {e}"))
}

/// Deletes the secret file (absent is fine); `quitar` calls this so
/// removing the channel removes the key too.
pub fn borrar_secreto_en(dir: &Path) -> Result<(), String> {
    match std::fs::remove_file(ruta_secreto(dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("telegram: could not remove its secret file: {e}")),
    }
}

/// Whether `token` has the @BotFather shape: digits, `:`, then
/// `[A-Za-z0-9_-]+`. The token itself is never echoed anywhere.
#[must_use]
pub fn token_valido(token: &str) -> bool {
    let Some((id, resto)) = token.split_once(':') else {
        return false;
    };
    !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_digit())
        && resto.len() >= 5
        && !resto.contains(':')
        && resto
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The pairing code for `bytes`: base64url without padding, so 16
/// bytes (128 bits) become 22 chars of `[A-Za-z0-9_-]`.
#[must_use]
pub fn codigo_desde(bytes: &[u8]) -> String {
    const ALFABETO: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut salida = String::new();
    for trozo in bytes.chunks(3) {
        let b0 = u32::from(trozo[0]);
        let b1 = u32::from(*trozo.get(1).unwrap_or(&0));
        let b2 = u32::from(*trozo.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        salida.push(ALFABETO[(n >> 18) as usize & 63] as char);
        salida.push(ALFABETO[(n >> 12) as usize & 63] as char);
        if trozo.len() > 1 {
            salida.push(ALFABETO[(n >> 6) as usize & 63] as char);
        }
        if trozo.len() > 2 {
            salida.push(ALFABETO[n as usize & 63] as char);
        }
    }
    salida
}

/// `N` bytes from the operating system's secure random source.
fn bytes_aleatorios<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|_| "telegram: could not draw randomness for the pairing code".to_string())?;
    Ok(bytes)
}

fn codigo_nuevo() -> Result<String, String> {
    Ok(codigo_desde(&bytes_aleatorios::<16>()?))
}

/// Percent-encodes everything outside `[A-Za-z0-9-._~]`.
fn porcentaje(valor: &str) -> String {
    let mut salida = String::new();
    for b in valor.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            salida.push(b as char);
        } else {
            salida.push_str(&format!("%{b:02X}"));
        }
    }
    salida
}

/// The Bot API URL of `metodo`. It holds the token, so it goes to
/// `curl` on stdin only.
fn url_metodo(base: &str, token: &str, metodo: &str) -> String {
    format!("{}/bot{token}/{metodo}", base.trim_end_matches('/'))
}

/// `params` as a percent-encoded form.
fn formulario(params: &[(&str, &str)]) -> String {
    let pares: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{}={}", porcentaje(k), porcentaje(v)))
        .collect();
    pares.join("&")
}

/// Only https leaves this crate; plain http is refused except against
/// a loopback address (the local test server test code injects).
fn base_permitida(base: &str) -> bool {
    if let Some(resto) = base.strip_prefix("https://") {
        return !resto.is_empty();
    }
    if let Some(resto) = base.strip_prefix("http://") {
        let host = resto.split(['/', '?', '#']).next().unwrap_or("");
        let nombre = host
            .rsplit_once(':')
            .map_or(host, |(nombre, _puerto)| nombre);
        return !host.contains('@') && matches!(nombre, "localhost" | "127.0.0.1" | "[::1]");
    }
    false
}

/// The `curl` arguments (token-free): `-q` first (no curlrc), config
/// from stdin, a deadline under 20 s, no redirects, and the HTTP code
/// appended to the body on stdout. stderr is never captured.
#[must_use]
pub fn argumentos_curl() -> Vec<String> {
    vec![
        "-q".to_string(),
        "-K".to_string(),
        "-".to_string(),
        "--max-time".to_string(),
        PLAZO_CURL_SECS.to_string(),
        "-sS".to_string(),
        "-w".to_string(),
        "\n%{http_code}".to_string(),
    ]
}

/// The stdin handed to `curl`: its config file, with the URL (token
/// inside) and the parameters. They go in the request body: a full
/// 4096-character text does not fit in a URL.
fn config_curl(url: &str, params: &[(&str, &str)]) -> String {
    let escapada = url.replace('\\', "\\\\").replace('"', "\\\"");
    let mut config = format!("url = \"{escapada}\"\n");
    if !params.is_empty() {
        config.push_str(&format!("data = \"{}\"\n", formulario(params)));
    }
    config
}

/// Translates a Telegram failure to its remedy. Only the numeric code
/// and `retry_after` are read from the body: no description (which
/// could echo request data) and never the token reaches a message.
#[must_use]
pub fn traducir_error(codigo_http: u32, cuerpo: &Value, ahora: i64) -> FalloEnvio {
    let codigo = cuerpo
        .get("error_code")
        .and_then(Value::as_u64)
        .and_then(|c| u32::try_from(c).ok())
        .unwrap_or(codigo_http);
    match codigo {
        400 => FalloEnvio::nuevo(
            "telegram: Telegram rejected the request (400); reconnect with \
             `relay canal telegram` and check that the bot and chat are the right ones",
        ),
        401 => FalloEnvio::nuevo(
            "telegram: invalid bot token (401); paste the dedicated bot token from \
             @BotFather again with `relay canal telegram`",
        ),
        403 => FalloEnvio::nuevo(
            "telegram: the bot is blocked (403); unblock the bot in Telegram, \
             or reconnect with `relay canal telegram`",
        ),
        409 => FalloEnvio::nuevo(
            "telegram: conflict (409): another reader or a webhook is using this bot; \
             relay does not touch it — use a bot dedicated to relay \
             (`relay canal telegram`)",
        ),
        429 => {
            let espera = cuerpo
                .pointer("/parameters/retry_after")
                .and_then(Value::as_i64)
                .unwrap_or(60)
                .max(0);
            limitado(ahora, ahora.saturating_add(espera))
        }
        otro => FalloEnvio::nuevo(&format!(
            "telegram: Telegram error {otro}; check the bot with \
             `relay canal telegram` (generic error; the token is never shown)"
        )),
    }
}

/// The rate-limit failure: how long is left and when to try again.
fn limitado(ahora: i64, proximo: i64) -> FalloEnvio {
    FalloEnvio {
        mensaje: format!(
            "telegram: rate limited (429) for {} s; next attempt saved for {} \
             (relay does not sleep)",
            proximo.saturating_sub(ahora),
            relay_core::reloj::fmt_cuando(proximo)
        ),
        reintentar_en: Some(proximo),
    }
}

/// A failure while pairing: nothing is saved there, so a rate limit only
/// says when to run the command again.
fn fallo_al_conectar(fallo: FalloEnvio) -> String {
    match fallo.reintentar_en {
        Some(proximo) => format!(
            "telegram: rate limited (429); run `relay canal telegram` again after {}",
            relay_core::reloj::fmt_cuando(proximo)
        ),
        None => fallo.mensaje,
    }
}

fn fallo_red() -> FalloEnvio {
    FalloEnvio::nuevo(
        "telegram: could not reach Telegram (network error); \
         check the connection and run the command again",
    )
}

fn fallo_sin_curl() -> FalloEnvio {
    FalloEnvio::nuevo("telegram: curl not found; install curl and run `relay canal telegram` again")
}

/// A Bot API client: base and program are injectable only so tests
/// can point at a local server / a missing program.
struct Cliente<'a> {
    base: String,
    programa: String,
    ahora: &'a dyn Fn() -> i64,
}

impl Cliente<'_> {
    fn llamar(
        &self,
        token: &str,
        metodo: &str,
        params: &[(&str, &str)],
    ) -> Result<Value, FalloEnvio> {
        if !base_permitida(&self.base) {
            return Err(FalloEnvio::nuevo(
                "telegram: refusing a non-https Bot API address; \
                 reconnect with `relay canal telegram`",
            ));
        }
        let config = config_curl(&url_metodo(&self.base, token, metodo), params);
        let hijo = Command::new(&self.programa)
            .args(argumentos_curl())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut hijo = match hijo {
            Ok(h) => h,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(fallo_sin_curl()),
            Err(_) => return Err(fallo_red()),
        };
        if let Some(mut entrada) = hijo.stdin.take() {
            let _ = entrada.write_all(config.as_bytes());
            let _ = entrada.flush();
        }
        let salida = hijo.wait_with_output().map_err(|_| fallo_red())?;
        let texto = String::from_utf8_lossy(&salida.stdout).into_owned();
        let codigo_http: u32 = match texto.rsplit_once('\n') {
            Some((_, codigo)) => codigo.trim().parse().unwrap_or(0),
            None => 0,
        };
        if codigo_http == 0 {
            return Err(fallo_red());
        }
        let cuerpo_json: Value = serde_json::from_str(cuerpo_en(&texto)).unwrap_or(Value::Null);
        if codigo_http == 200 && cuerpo_json.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(cuerpo_json.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(traducir_error(codigo_http, &cuerpo_json, (self.ahora)()))
    }
}

fn cuerpo_en(texto: &str) -> &str {
    match texto.rsplit_once('\n') {
        Some((cuerpo, _)) => cuerpo,
        None => texto,
    }
}

/// Cuts `texto` to Telegram's 4096-character limit (characters, not
/// bytes). Plain text: no `parse_mode` is ever sent.
#[must_use]
pub fn recortar(texto: &str) -> String {
    texto.chars().take(MAX_TEXTO).collect()
}

/// One pending pairing code: single use and expiring.
#[derive(Debug, Clone)]
pub struct CodigoPendiente {
    codigo: String,
    bot: String,
    vence_epoch: i64,
    consumido: bool,
}

impl CodigoPendiente {
    /// A code that dies at `vence_epoch`.
    #[must_use]
    pub fn nuevo(codigo: String, bot: String, vence_epoch: i64) -> Self {
        Self {
            codigo,
            bot,
            vence_epoch,
            consumido: false,
        }
    }

    /// Whether this message opens the pairing: private chat only, the
    /// exact code, before expiry, and only the first time.
    pub fn aceptar(&mut self, texto: &str, es_privado: bool, ahora: i64) -> bool {
        if self.consumido || !es_privado || ahora >= self.vence_epoch {
            return false;
        }
        let exacto = texto.trim() == format!("/start {}", self.codigo)
            || (!self.bot.is_empty()
                && texto.trim() == format!("/start@{} {}", self.bot, self.codigo));
        if exacto {
            self.consumido = true;
        }
        exacto
    }
}

fn id_de_chat(valor: Option<&Value>) -> Option<String> {
    let v = valor?;
    v.as_i64()
        .map(|n| n.to_string())
        .or_else(|| v.as_str().filter(|s| !s.is_empty()).map(str::to_string))
}

/// Pairs `token` against the Bot API at `base` through `programa`
/// (`curl` in production): `getMe`, webhook refusal, the `/start`
/// wait and a test send. Nothing on disk changes until the test send
/// succeeded. `al_mostrar` receives the `https://t.me/...` link once,
/// before polling; the caller prints it.
pub fn emparejar_con(
    dir: &Path,
    token: &str,
    base: &str,
    programa: &str,
    ahora: &dyn Fn() -> i64,
    al_mostrar: &dyn Fn(&str),
) -> Result<String, String> {
    if !token_valido(token) {
        return Err(
            "telegram: the bot token does not have the @BotFather shape; \
             paste it again (never as a command argument)"
                .to_string(),
        );
    }
    // A broken `canal.toml` stops here, before touching the old secret.
    crate::alarma::leer_en(dir)?;
    let cliente = Cliente {
        base: base.to_string(),
        programa: programa.to_string(),
        ahora,
    };
    let me = cliente
        .llamar(token, "getMe", &[])
        .map_err(fallo_al_conectar)?;
    let bot = me
        .get("username")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "telegram: getMe answered without a bot username; \
             reconnect with `relay canal telegram`"
                .to_string()
        })?
        .to_string();
    let webhook = cliente
        .llamar(token, "getWebhookInfo", &[])
        .map_err(fallo_al_conectar)?;
    let url_webhook = webhook
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !url_webhook.is_empty() {
        return Err(
            "telegram: this bot already has a webhook; relay does not touch it. \
             Use a bot dedicated to relay (`relay canal telegram`)"
                .to_string(),
        );
    }
    let mut pendiente = CodigoPendiente::nuevo(
        codigo_nuevo()?,
        bot.clone(),
        ahora().saturating_add(VIDA_CODIGO_SECS),
    );
    al_mostrar(&format!("https://t.me/{bot}?start={}", pendiente.codigo));
    let mut offset: Option<String> = None;
    let chat_id = loop {
        if ahora() >= pendiente.vence_epoch {
            return Err("telegram: the pairing code expired after 5 minutes; \
                 run `relay canal telegram` again"
                .to_string());
        }
        let mut params: Vec<(&str, &str)> =
            vec![("timeout", "5"), ("allowed_updates", "[\"message\"]")];
        if let Some(o) = &offset {
            params.push(("offset", o));
        }
        let updates = cliente
            .llamar(token, "getUpdates", &params)
            .map_err(fallo_al_conectar)?;
        let mut aceptado: Option<String> = None;
        if let Some(lista) = updates.as_array() {
            for update in lista {
                if let Some(id) = update.get("update_id").and_then(Value::as_i64) {
                    offset = Some((id + 1).to_string());
                }
                let Some(mensaje) = update.get("message") else {
                    continue;
                };
                let texto = mensaje.get("text").and_then(Value::as_str).unwrap_or("");
                let chat = mensaje.get("chat");
                let es_privado =
                    chat.and_then(|c| c.get("type")).and_then(Value::as_str) == Some("private");
                if pendiente.aceptar(texto, es_privado, ahora()) {
                    aceptado = id_de_chat(chat.and_then(|c| c.get("id")));
                    if aceptado.is_none() {
                        return Err("telegram: the /start message carried no chat id; \
                             run `relay canal telegram` again"
                            .to_string());
                    }
                    break;
                }
            }
        }
        if let Some(chat) = aceptado {
            break chat;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    cliente
        .llamar(
            token,
            "sendMessage",
            &[("chat_id", &chat_id), ("text", TEXTO_PRUEBA)],
        )
        .map_err(fallo_al_conectar)?;
    crate::alarma::conectar_telegram_en(
        dir,
        &Secreto {
            token: token.to_string(),
            chat_id,
            bot: bot.clone(),
        },
    )?;
    Ok(bot)
}

/// Pairs against the real Bot API through `curl`.
pub fn emparejar(dir: &Path, token: &str, al_mostrar: &dyn Fn(&str)) -> Result<String, String> {
    emparejar_con(
        dir,
        token,
        BASE_URL,
        "curl",
        &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        al_mostrar,
    )
}

/// The `telegram` channel: reads its secret file and sends plain
/// text. A saved `retry_after` (429) postpones the next attempt
/// without sleeping or calling the API.
#[derive(Debug, Clone)]
pub struct CanalTelegram {
    base: String,
    programa: String,
    ahora: fn() -> i64,
}

impl CanalTelegram {
    /// The production channel (real Bot API, `curl`).
    #[must_use]
    pub fn nuevo() -> Self {
        Self::con_base(BASE_URL)
    }

    /// A channel against `base`; crate-private so only code (the
    /// local test server) can inject an address, never the
    /// environment or a configuration file.
    #[must_use]
    pub(crate) fn con_base(base: &str) -> Self {
        Self {
            base: base.to_string(),
            programa: "curl".to_string(),
            ahora: || i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        }
    }
}

impl Default for CanalTelegram {
    fn default() -> Self {
        Self::nuevo()
    }
}

impl crate::alarma::Canal for CanalTelegram {
    fn nombre(&self) -> &'static str {
        "telegram"
    }

    fn enviar(&self, dir: &Path, texto: &str, _plazo: Duration) -> Result<(), FalloEnvio> {
        let secreto = leer_secreto_en(dir).map_err(|m| FalloEnvio::nuevo(&m))?;
        let ahora = (self.ahora)();
        let proximo_guardado = crate::alarma::leer_estado_en(dir)
            .proximo_intento_telegram
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|cuando| *cuando > ahora);
        if let Some(cuando) = proximo_guardado {
            return Err(limitado(ahora, cuando));
        }
        let reloj = self.ahora;
        let cliente = Cliente {
            base: self.base.clone(),
            programa: self.programa.clone(),
            ahora: &reloj,
        };
        let texto = recortar(texto);
        cliente
            .llamar(
                &secreto.token,
                "sendMessage",
                &[("chat_id", &secreto.chat_id), ("text", &texto)],
            )
            .map(|_| ())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod pruebas {
    use super::*;
    use crate::alarma::Canal as _;
    use std::io::{BufRead, BufReader, Read as _};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    const TOKEN: &str = "999001:token-sintetico-de-prueba-0123456789";

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn dir_temporal(nombre: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "relay-telegram-{nombre}-{n}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A local stand-in for the Bot API: records each request line
    /// and answers through `responder`. Test code only.
    struct Servidor {
        base: String,
        peticiones: Arc<Mutex<Vec<String>>>,
        parar: Arc<AtomicBool>,
        hilo: Option<std::thread::JoinHandle<()>>,
    }

    impl Servidor {
        fn nuevo<F>(responder: F) -> Self
        where
            F: Fn(&str) -> (u16, String) + Send + Sync + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let puerto = listener.local_addr().unwrap().port();
            let peticiones = Arc::new(Mutex::new(Vec::new()));
            let parar = Arc::new(AtomicBool::new(false));
            let vistos = Arc::clone(&peticiones);
            let fin = Arc::clone(&parar);
            let responder = Arc::new(responder);
            let hilo = std::thread::spawn(move || {
                while !fin.load(Ordering::SeqCst) {
                    let (mut flujo, _) = match listener.accept() {
                        Ok(par) => par,
                        Err(_) => {
                            std::thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                    };
                    // Windows hands down the listener's non-blocking mode: without
                    // this, a request that arrives a moment late is dropped.
                    flujo.set_nonblocking(false).unwrap();
                    flujo
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut lector = BufReader::new(flujo.try_clone().unwrap());
                    let mut linea = String::new();
                    if lector.read_line(&mut linea).unwrap_or(0) == 0 {
                        continue;
                    }
                    let mut largo = 0usize;
                    loop {
                        let mut cabecera = String::new();
                        let n = lector.read_line(&mut cabecera).unwrap_or(0);
                        if n == 0 || cabecera == "\r\n" || cabecera == "\n" {
                            break;
                        }
                        if let Some(v) = cabecera
                            .to_ascii_lowercase()
                            .strip_prefix("content-length:")
                        {
                            largo = v.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut cuerpo = vec![0u8; largo];
                    let _ = lector.read_exact(&mut cuerpo);
                    let linea =
                        format!("{} {}", linea.trim_end(), String::from_utf8_lossy(&cuerpo));
                    vistos.lock().unwrap().push(linea.clone());
                    let (codigo, cuerpo) = responder(&linea);
                    let respuesta = format!(
                        "HTTP/1.1 {codigo} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{cuerpo}",
                        cuerpo.len()
                    );
                    let _ = flujo.write_all(respuesta.as_bytes());
                }
            });
            Self {
                base: format!("http://127.0.0.1:{puerto}"),
                peticiones,
                parar,
                hilo: Some(hilo),
            }
        }

        fn vistas(&self) -> Vec<String> {
            self.peticiones.lock().unwrap().clone()
        }
    }

    impl Drop for Servidor {
        fn drop(&mut self) {
            self.parar.store(true, Ordering::SeqCst);
            if let Some(h) = self.hilo.take() {
                let _ = h.join();
            }
        }
    }

    fn ok(resultado: &str) -> (u16, String) {
        (200, format!("{{\"ok\":true,\"result\":{resultado}}}"))
    }

    fn canal_para(base: &str) -> CanalTelegram {
        CanalTelegram {
            base: base.to_string(),
            programa: "curl".to_string(),
            ahora: || i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        }
    }

    #[test]
    fn codigo_desde_cero_son_22_caracteres_del_alfabeto() {
        let codigo = codigo_desde(&[0u8; 16]);
        assert_eq!(codigo, "AAAAAAAAAAAAAAAAAAAAAA");
        assert_eq!(codigo.len(), 22);
        let aleatorio = codigo_nuevo().unwrap();
        assert_eq!(aleatorio.len(), 22);
        assert!(
            aleatorio
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "solo A-Z a-z 0-9 _ -: {aleatorio}"
        );
        assert!(token_valido(TOKEN));
        assert!(!token_valido("sin-dos-puntos"));
        assert!(!token_valido("123:con espacio"));
    }

    #[test]
    fn curl_va_con_q_primero_sin_redireccion_y_sin_clave_en_argumentos() {
        let args = argumentos_curl();
        assert_eq!(args[0], "-q", "-q goes first");
        assert!(!args.iter().any(|a| a == "-L" || a == "--location"));
        let posicion = args.iter().position(|a| a == "--max-time").unwrap();
        let plazo: u64 = args[posicion + 1].parse().unwrap();
        assert!(plazo < 20, "plazo menor que 20 s: {plazo}");
        assert!(
            !args.join(" ").contains(TOKEN),
            "the token never travels in the arguments"
        );
    }

    #[test]
    fn la_config_stdin_lleva_url_chat_y_texto() {
        let url = url_metodo(BASE_URL, TOKEN, "sendMessage");
        let config = config_curl(&url, &[("chat_id", "4242"), ("text", "hola mundo & <fin>")]);
        assert!(config.contains(&format!("url = \"{url}\"\n")), "{config}");
        assert!(config.contains("chat_id=4242"), "{config}");
        assert!(
            config.contains("text=hola%20mundo%20%26%20%3Cfin%3E"),
            "{config}"
        );
        assert!(
            config.contains(TOKEN),
            "the token travels on stdin: {config}"
        );
        assert!(!config.contains("parse_mode"));
    }

    #[test]
    fn los_errores_se_traducen_a_un_arreglo_sin_la_clave() {
        let ahora = 1_700_000_000;
        let cuerpo = |codigo: u64, extra: &str| -> Value {
            serde_json::json!({"ok": false, "error_code": codigo, "description": extra})
        };
        let f400 = traducir_error(400, &cuerpo(400, TOKEN), ahora);
        assert!(
            f400.mensaje.contains("relay canal telegram"),
            "{}",
            f400.mensaje
        );
        assert!(!f400.mensaje.contains(TOKEN), "{}", f400.mensaje);
        let f401 = traducir_error(401, &cuerpo(401, "Unauthorized"), ahora);
        assert!(
            f401.mensaje.contains("invalid bot token"),
            "{}",
            f401.mensaje
        );
        assert!(f401.mensaje.contains("@BotFather"), "{}", f401.mensaje);
        let f403 = traducir_error(403, &cuerpo(403, "bot was blocked"), ahora);
        assert!(f403.mensaje.contains("blocked"), "{}", f403.mensaje);
        let mut c429 = cuerpo(429, "Too Many Requests");
        c429["parameters"] = serde_json::json!({"retry_after": 33});
        let f429 = traducir_error(429, &c429, ahora);
        assert_eq!(
            f429.reintentar_en,
            Some(ahora + 33),
            "guarded without sleeping"
        );
        assert!(f429.mensaje.contains("does not sleep"), "{}", f429.mensaje);
        let f500 = traducir_error(500, &cuerpo(500, TOKEN), ahora);
        assert!(f500.mensaje.contains("500"), "{}", f500.mensaje);
        assert!(!f500.mensaje.contains(TOKEN), "{}", f500.mensaje);
        // The HTTP code is the fallback when Telegram sends none.
        let fhttp = traducir_error(401, &Value::Null, ahora);
        assert!(
            fhttp.mensaje.contains("invalid bot token"),
            "{}",
            fhttp.mensaje
        );
    }

    #[test]
    fn sin_curl_el_arreglo_lo_nombra() {
        let cliente = Cliente {
            base: BASE_URL.to_string(),
            programa: "/ruta-que-no-existe/curl-sintetico".to_string(),
            ahora: &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        };
        let fallo = cliente.llamar(TOKEN, "getMe", &[]).unwrap_err();
        assert!(
            fallo.mensaje.contains("curl not found"),
            "{}",
            fallo.mensaje
        );
        assert!(fallo.mensaje.contains("install curl"), "{}", fallo.mensaje);
        assert!(!fallo.mensaje.contains(TOKEN), "{}", fallo.mensaje);
    }

    #[cfg(unix)]
    #[test]
    fn el_curl_recibe_la_clave_por_stdin_y_su_stderr_no_se_copia() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dir_temporal("curl-falso");
        let argv_txt = dir.join("argv.txt");
        let stdin_txt = dir.join("stdin.txt");
        let falso = dir.join("curl-falso");
        std::fs::write(
            &falso,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > '{}'\n\
                 printf '%s\\n' '{TOKEN}' >&2\n\
                 printf '{{\"ok\":true,\"result\":{{\"id\":7,\"username\":\"bot_falso\"}}}}\\n200'\n",
                argv_txt.display(),
                stdin_txt.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&falso, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cliente = Cliente {
            base: BASE_URL.to_string(),
            programa: falso.to_string_lossy().into_owned(),
            ahora: &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        };
        let resultado = cliente.llamar(TOKEN, "getMe", &[]).unwrap();
        assert_eq!(resultado["username"], "bot_falso");
        let argv = std::fs::read_to_string(&argv_txt).unwrap();
        let lineas: Vec<&str> = argv.lines().collect();
        assert_eq!(lineas.first(), Some(&"-q"), "-q goes first: {argv}");
        assert!(
            !argv.contains(TOKEN),
            "arguments never carry the token: {argv}"
        );
        let stdin = std::fs::read_to_string(&stdin_txt).unwrap();
        assert!(
            stdin.contains(&format!("/bot{TOKEN}/getMe")),
            "the URL (with the token) arrives on stdin: {stdin}"
        );
        // And when curl fails, whatever it wrote to stderr stays there.
        let roto = dir.join("curl-roto");
        std::fs::write(
            &roto,
            format!("#!/bin/sh\ncat > /dev/null\nprintf '%s\\n' '{TOKEN}' >&2\nexit 7\n"),
        )
        .unwrap();
        std::fs::set_permissions(&roto, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cliente_roto = Cliente {
            base: BASE_URL.to_string(),
            programa: roto.to_string_lossy().into_owned(),
            ahora: &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        };
        let fallo = cliente_roto.llamar(TOKEN, "getMe", &[]).unwrap_err();
        assert!(fallo.mensaje.contains("network"), "{}", fallo.mensaje);
        assert!(
            !fallo.mensaje.contains(TOKEN),
            "stderr is never copied: {}",
            fallo.mensaje
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn una_base_http_externa_se_rechaza() {
        let cliente = Cliente {
            base: "http://api.example.invalid".to_string(),
            programa: "curl".to_string(),
            ahora: &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        };
        let fallo = cliente.llamar(TOKEN, "getMe", &[]).unwrap_err();
        assert!(fallo.mensaje.contains("non-https"), "{}", fallo.mensaje);
        assert!(base_permitida("http://127.0.0.1:8080"));
        assert!(!base_permitida("http://127.0.0.1.example.invalid"));
        assert!(!base_permitida("http://127.0.0.1:80@example.invalid"));
        assert!(!fallo.mensaje.contains(TOKEN), "{}", fallo.mensaje);
    }

    #[test]
    fn el_codigo_es_de_un_solo_uso_privado_y_vigente() {
        let mut pendiente =
            CodigoPendiente::nuevo("abcXYZ09-_".to_string(), "bot_sintetico".to_string(), 1000);
        assert!(
            !pendiente.aceptar("/start otro-codigo", true, 500),
            "wrong code"
        );
        assert!(
            !pendiente.aceptar("/start abcXYZ09-_", false, 500),
            "group chat"
        );
        assert!(
            !pendiente.aceptar("/start abcXYZ09-_", true, 1000),
            "expired"
        );
        assert!(
            pendiente.aceptar("/start abcXYZ09-_", true, 999),
            "exact code"
        );
        assert!(
            !pendiente.aceptar("/start abcXYZ09-_", true, 999),
            "single use: a repetition no longer opens anything"
        );
    }

    #[test]
    fn enviar_recorta_a_4096_caracteres_sin_parse_mode() {
        let servidor = Servidor::nuevo(|linea| {
            if linea.contains("/sendMessage") {
                ok("true")
            } else {
                (404, "{}".to_string())
            }
        });
        let dir = dir_temporal("enviar");
        guardar_secreto_en(
            &dir,
            &Secreto {
                token: TOKEN.to_string(),
                chat_id: "4242".to_string(),
                bot: "bot_sintetico".to_string(),
            },
        )
        .unwrap();
        let texto = "á".repeat(5000);
        canal_para(&servidor.base)
            .enviar(&dir, &texto, Duration::from_secs(20))
            .unwrap();
        let vistas = servidor.vistas();
        assert_eq!(vistas.len(), 1, "{vistas:?}");
        let linea = &vistas[0];
        let pedido = linea.split(" HTTP/").next().unwrap();
        assert!(!pedido.contains("text="), "the text never goes in the URL");
        assert!(
            linea.contains("/bot"),
            "the token reached the server: {linea}"
        );
        assert!(linea.contains("chat_id=4242"), "{linea}");
        assert!(!linea.contains("parse_mode"), "plain text: {linea}");
        let segmento = linea.split("text=").nth(1).unwrap();
        assert_eq!(
            segmento.matches("%C3%A1").count(),
            4096,
            "4096 characters, no more"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_403_llega_traducido_y_sin_la_clave() {
        let servidor = Servidor::nuevo(|_| {
            (
                403,
                "{\"ok\":false,\"error_code\":403,\"description\":\"Forbidden: bot was blocked\"}"
                    .to_string(),
            )
        });
        let dir = dir_temporal("enviar403");
        guardar_secreto_en(
            &dir,
            &Secreto {
                token: TOKEN.to_string(),
                chat_id: "4242".to_string(),
                bot: String::new(),
            },
        )
        .unwrap();
        let fallo = canal_para(&servidor.base)
            .enviar(&dir, "hola", Duration::from_secs(20))
            .unwrap_err();
        assert!(fallo.mensaje.contains("blocked"), "{}", fallo.mensaje);
        assert!(!fallo.mensaje.contains(TOKEN), "{}", fallo.mensaje);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_429_guarda_el_proximo_intento_y_no_repite_la_llamada() {
        let servidor = Servidor::nuevo(|linea| {
            if linea.contains("/sendMessage") {
                (
                    429,
                    "{\"ok\":false,\"error_code\":429,\"parameters\":{\"retry_after\":120}}"
                        .to_string(),
                )
            } else {
                ok("true")
            }
        });
        let dir = dir_temporal("enviar429");
        crate::alarma::conectar_telegram_en(
            &dir,
            &Secreto {
                token: TOKEN.to_string(),
                chat_id: "4242".to_string(),
                bot: String::new(),
            },
        )
        .unwrap();
        let antes = i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX);
        let fallo =
            crate::alarma::enviar_con_base_en(&dir, "hola", crate::alarma::PLAZO, &servidor.base)
                .unwrap_err();
        let estado = crate::alarma::leer_estado_en(&dir);
        let proximo: i64 = estado.proximo_intento_telegram.unwrap().parse().unwrap();
        assert!(
            (antes + 120
                ..=i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX) + 120)
                .contains(&proximo),
            "saved next attempt from retry_after: {proximo}"
        );
        assert!(
            fallo.contains("120") || fallo.contains(&proximo.to_string()),
            "{fallo}"
        );
        let llamadas = servidor.vistas().len();
        let segundo =
            crate::alarma::enviar_con_base_en(&dir, "hola", crate::alarma::PLAZO, &servidor.base)
                .unwrap_err();
        assert!(segundo.contains("next attempt saved"), "{segundo}");
        assert_eq!(
            servidor.vistas().len(),
            llamadas,
            "no second call while limited"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn emparejar_completo_guarda_secreto_0600_y_solo_el_canal_en_canal_toml() {
        let codigo_visto: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let codigo_servidor = Arc::clone(&codigo_visto);
        let servidor = Servidor::nuevo(move |linea| {
            if linea.contains("/getMe") {
                ok("{\"id\":7,\"is_bot\":true,\"username\":\"bot_sintetico\"}")
            } else if linea.contains("/getWebhookInfo") {
                ok("{\"url\":\"\"}")
            } else if linea.contains("/getUpdates") {
                let codigo = codigo_servidor.lock().unwrap().clone().unwrap_or_default();
                ok(&format!(
                    "[{{\"update_id\":11,\"message\":{{\"text\":\"/start {codigo}\",\"chat\":{{\"id\":4242,\"type\":\"private\"}}}}}}]"
                ))
            } else if linea.contains("/sendMessage") {
                ok("true")
            } else {
                (404, "{}".to_string())
            }
        });
        let dir = dir_temporal("emparejar-ok");
        let capturado: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let mostrador = Arc::clone(&capturado);
        let bot = emparejar_con(
            &dir,
            TOKEN,
            &servidor.base,
            "curl",
            &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
            &move |enlace: &str| {
                if let Some(c) = enlace.split("?start=").nth(1) {
                    *codigo_visto.lock().unwrap() = Some(c.to_string());
                }
                mostrador.lock().unwrap().push(enlace.to_string());
            },
        )
        .unwrap();
        assert_eq!(bot, "bot_sintetico");
        let enlaces = capturado.lock().unwrap().clone();
        assert_eq!(enlaces.len(), 1, "the link is shown once: {enlaces:?}");
        assert!(
            enlaces[0].starts_with("https://t.me/bot_sintetico?start=")
                && enlaces[0].len() == "https://t.me/bot_sintetico?start=".len() + 22,
            "{}",
            enlaces[0]
        );
        let secreto = leer_secreto_en(&dir).unwrap();
        assert_eq!(secreto.token, TOKEN);
        assert_eq!(secreto.chat_id, "4242");
        assert_eq!(secreto.bot, "bot_sintetico");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let modo = std::fs::metadata(ruta_secreto(&dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(modo, 0o600, "the secret file is born with mode 0600");
        }
        assert_eq!(
            std::fs::read_to_string(dir.join(crate::alarma::CONFIG_NOMBRE)).unwrap(),
            "canal = \"telegram\"\n",
            "canal.toml guarda solo canal = telegram"
        );
        let vistas = servidor.vistas();
        assert!(vistas.iter().any(|l| l.contains("/getMe")), "{vistas:?}");
        assert!(
            vistas.iter().any(|l| l.contains("/getWebhookInfo")),
            "{vistas:?}"
        );
        assert!(
            vistas.iter().any(|l| l.contains("/getUpdates")),
            "{vistas:?}"
        );
        let prueba = vistas
            .iter()
            .find(|l| l.contains("/sendMessage"))
            .expect("test send");
        assert!(prueba.contains("chat_id=4242"), "{prueba}");
        assert!(prueba.contains("text=relay%20canal%3A"), "{prueba}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn emparejar_webhook_en_curso_es_conflicto_y_no_toca_al_bot() {
        let servidor = Servidor::nuevo(|linea| {
            if linea.contains("/getMe") {
                ok("{\"id\":7,\"username\":\"bot_con_webhook\"}")
            } else if linea.contains("/getWebhookInfo") {
                ok("{\"url\":\"https://example.invalid/hook\"}")
            } else {
                (500, "{}".to_string())
            }
        });
        let dir = dir_temporal("emparejar-webhook");
        let fallo = emparejar_con(
            &dir,
            TOKEN,
            &servidor.base,
            "curl",
            &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
            &|_| {},
        )
        .unwrap_err();
        assert!(fallo.contains("webhook"), "{fallo}");
        assert!(fallo.contains("dedicated"), "{fallo}");
        assert!(!fallo.contains(TOKEN), "{fallo}");
        assert!(!ruta_secreto(&dir).exists(), "nothing was stored");
        let vistas = servidor.vistas();
        assert!(
            !vistas
                .iter()
                .any(|l| l.contains("/getUpdates") || l.contains("/sendMessage")),
            "no polling, no send: {vistas:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn emparejar_clave_invalida_deja_intacta_la_conexion_anterior() {
        let servidor = Servidor::nuevo(|linea| {
            if linea.contains("/getMe") {
                (401, "{\"ok\":false,\"error_code\":401}".to_string())
            } else {
                ok("true")
            }
        });
        let dir = dir_temporal("emparejar-401");
        crate::alarma::configurar_en(&dir, &["prog".to_string()]).unwrap();
        let secreto_viejo = "token = \"viejo\"\nchat_id = \"111\"\n";
        std::fs::write(ruta_secreto(&dir), secreto_viejo).unwrap();
        let fallo = emparejar_con(
            &dir,
            TOKEN,
            &servidor.base,
            "curl",
            &|| i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
            &|_| {},
        )
        .unwrap_err();
        assert!(fallo.contains("invalid bot token"), "{fallo}");
        assert!(!fallo.contains(TOKEN), "{fallo}");
        assert_eq!(
            std::fs::read_to_string(dir.join(crate::alarma::CONFIG_NOMBRE)).unwrap(),
            "canal = \"comando\"\ncomando = [\"prog\"]\n",
            "the previous canal.toml is intact"
        );
        assert_eq!(
            std::fs::read_to_string(ruta_secreto(&dir)).unwrap(),
            secreto_viejo,
            "the previous secret file is intact"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn emparejar_codigo_equivocado_en_grupo_y_vencido_no_acepta_ni_toca_lo_anterior() {
        let reloj = Arc::new(std::sync::atomic::AtomicI64::new(
            i64::try_from(relay_core::entorno::epoch_now_secs()).unwrap_or(i64::MAX),
        ));
        let reloj_servidor = Arc::clone(&reloj);
        let codigo_visto: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let codigo_servidor = Arc::clone(&codigo_visto);
        let servidor = Servidor::nuevo(move |linea| {
            if linea.contains("/getMe") {
                ok("{\"id\":7,\"username\":\"bot_sintetico\"}")
            } else if linea.contains("/getWebhookInfo") {
                ok("{\"url\":\"\"}")
            } else if linea.contains("/getUpdates") {
                // Five minutes pass while the wrong / group messages arrive.
                reloj_servidor.fetch_add(VIDA_CODIGO_SECS + 1, Ordering::SeqCst);
                let codigo = codigo_servidor.lock().unwrap().clone().unwrap_or_default();
                ok(&format!(
                    "[{{\"update_id\":11,\"message\":{{\"text\":\"/start codigo-equivocado\",\"chat\":{{\"id\":9001,\"type\":\"private\"}}}}}},\
                     {{\"update_id\":12,\"message\":{{\"text\":\"/start {codigo}\",\"chat\":{{\"id\":9002,\"type\":\"group\"}}}}}}]"
                ))
            } else if linea.contains("/sendMessage") {
                ok("true")
            } else {
                (404, "{}".to_string())
            }
        });
        let dir = dir_temporal("emparejar-vencido");
        crate::alarma::configurar_en(&dir, &["prog".to_string()]).unwrap();
        let secreto_viejo = "token = \"viejo\"\nchat_id = \"111\"\n";
        std::fs::write(ruta_secreto(&dir), secreto_viejo).unwrap();
        let reloj_lectura = Arc::clone(&reloj);
        let ahora = move || reloj_lectura.load(Ordering::SeqCst);
        let mostrador = Arc::clone(&codigo_visto);
        let fallo = emparejar_con(
            &dir,
            TOKEN,
            &servidor.base,
            "curl",
            &ahora,
            &move |enlace: &str| {
                if let Some(c) = enlace.split("?start=").nth(1) {
                    *mostrador.lock().unwrap() = Some(c.to_string());
                }
            },
        )
        .unwrap_err();
        assert!(fallo.contains("expired"), "{fallo}");
        assert!(!fallo.contains(TOKEN), "{fallo}");
        assert_eq!(
            std::fs::read_to_string(dir.join(crate::alarma::CONFIG_NOMBRE)).unwrap(),
            "canal = \"comando\"\ncomando = [\"prog\"]\n",
            "wrong code, group chat and expiry leave the previous channel intact"
        );
        assert_eq!(
            std::fs::read_to_string(ruta_secreto(&dir)).unwrap(),
            secreto_viejo,
            "the previous secret file is intact"
        );
        assert!(
            !servidor.vistas().iter().any(|l| l.contains("/sendMessage")),
            "no test send for a chat that never opened the pairing"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn secreto_de_prueba() -> Secreto {
        Secreto {
            token: TOKEN.to_string(),
            chat_id: "4242".to_string(),
            bot: "bot_sintetico".to_string(),
        }
    }

    #[test]
    fn a_connection_that_cannot_be_declared_leaves_no_token_behind() {
        let dir = dir_temporal("sin-declarar");
        // A directory in the place of `canal.toml` cannot be read: nothing
        // is written, not even the secret.
        std::fs::create_dir_all(dir.join(crate::alarma::CONFIG_NOMBRE)).unwrap();
        assert!(crate::alarma::conectar_telegram_en(&dir, &secreto_de_prueba()).is_err());
        assert!(!ruta_secreto(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rate_limit_while_pairing_never_claims_a_saved_attempt() {
        let texto = fallo_al_conectar(limitado(1_700_000_000, 1_700_000_120));
        assert!(texto.contains("again after 2023-11-14"), "{texto}");
        assert!(!texto.contains("saved"), "{texto}");
        assert_eq!(fallo_al_conectar(fallo_red()), fallo_red().mensaje);
    }

    #[test]
    fn the_secret_debug_output_hides_the_token() {
        let secreto = Secreto {
            token: TOKEN.to_string(),
            chat_id: "4242".to_string(),
            bot: "bot_sintetico".to_string(),
        };
        let texto = format!("{secreto:?}");
        assert!(texto.contains("bot_sintetico"), "{texto}");
        assert!(!texto.contains(TOKEN), "{texto}");
    }

    #[test]
    fn connecting_keeps_the_excluded_projects() {
        let dir = dir_temporal("excluir");
        let ruta = dir.join(crate::alarma::CONFIG_NOMBRE);
        std::fs::write(
            &ruta,
            "canal = \"comando\"\ncomando = [\"prog\"]\nexcluir = [\"/x/demo\"]\n",
        )
        .unwrap();
        crate::alarma::conectar_telegram_en(&dir, &secreto_de_prueba()).unwrap();
        let config = crate::alarma::leer_en(&dir).unwrap();
        assert_eq!(config.canal.as_deref(), Some("telegram"));
        assert_eq!(config.excluir, ["/x/demo"]);
        assert!(config.comando.is_empty());
        // Going back to a command leaves no token on disk.
        crate::alarma::configurar_en(&dir, &["prog".to_string()]).unwrap();
        assert!(!ruta_secreto(&dir).exists());
        assert_eq!(crate::alarma::leer_en(&dir).unwrap().excluir, ["/x/demo"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_canal_toml_stops_the_pairing_untouched() {
        let servidor = Servidor::nuevo(|_| ok("true"));
        let dir = dir_temporal("roto");
        let ruta = dir.join(crate::alarma::CONFIG_NOMBRE);
        std::fs::write(&ruta, "canal = [").unwrap();
        let fallo =
            emparejar_con(&dir, TOKEN, &servidor.base, "curl", &|| 1000, &|_| {}).unwrap_err();
        assert!(fallo.contains("could not read"), "{fallo}");
        assert!(crate::alarma::conectar_telegram_en(&dir, &secreto_de_prueba()).is_err());
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "canal = [");
        assert!(servidor.vistas().is_empty(), "the bot was never called");
        assert!(!ruta_secreto(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitar_borra_tambien_el_archivo_de_la_clave() {
        let dir = dir_temporal("quitar");
        crate::alarma::conectar_telegram_en(
            &dir,
            &Secreto {
                token: TOKEN.to_string(),
                chat_id: "4242".to_string(),
                bot: String::new(),
            },
        )
        .unwrap();
        assert!(ruta_secreto(&dir).exists());
        crate::alarma::quitar_en(&dir).unwrap();
        assert!(!dir.join(crate::alarma::CONFIG_NOMBRE).exists());
        assert!(
            !ruta_secreto(&dir).exists(),
            "quitar deletes the key file too"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
