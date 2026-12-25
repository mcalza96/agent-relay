//! Canal de alarma por comando del usuario (CANAL-COMANDO): la tabla
//! `[alarma]` de la configuración de máquina (`~/.agent-relay/config.toml`)
//! y el estado del canal, junto a ella.
//!
//! Sin tabla `[alarma]` no cambia nada: [`leer_en`] rige vacío (fail-open,
//! como el resto de la config de máquina) y el envío no corre. `excluir`
//! deja fuera un proyecto por su ruta. Nada aquí pasa por `local.toml` ni
//! por `LOCAL_KEYS`: es decisión de la máquina, no del repositorio.
//!
//! Escribir la configuración toca solo la tabla `[alarma]` y conserva el
//! resto del archivo byte a byte, comentarios incluidos ([`con_alarma`],
//! [`sin_alarma`]). El último envío y el último error viven en un único
//! archivo de estado ([`ESTADO_NOMBRE`]), escrito atómicamente
//! ([`relay_core::fs::write_atomic`]) bajo el candado de máquina
//! ([`relay_core::fs::lock_path`] sobre [`CANDADO_NOMBRE`]).
//!
//! El comando corre sin shell, con el texto por stdin y stdout/stderr
//! descartados ([`Stdio::null`], nunca tuberías: un nieto vivo no puede
//! colgar la espera). A los 20 s ([`PLAZO`]) se corta su árbol de procesos
//! ([`relay_core::proceso::terminar_arbol`]).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Archivo de estado del canal, junto a la config de máquina.
pub const ESTADO_NOMBRE: &str = "canal-estado.toml";

/// Candado de máquina del canal: serializa la escritura de la config y
/// del estado entre procesos.
pub const CANDADO_NOMBRE: &str = "canal.lock";

/// Plazo del envío: a los 20 s se corta el árbol del comando.
pub const PLAZO: Duration = Duration::from_secs(20);

/// Configuración `[alarma]` leída de la máquina; vacía sin tabla.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlarmaConfig {
    /// `canal` declarado (`"comando"` es el único que envía hoy).
    pub canal: Option<String>,
    /// `comando`: programa y argumentos, sin shell.
    pub comando: Vec<String>,
    /// `excluir`: rutas de repositorio fuera del canal.
    pub excluir: Vec<String>,
}

impl AlarmaConfig {
    /// Hay canal activo solo con `canal = "comando"` y comando no vacío.
    #[must_use]
    pub fn activa(&self) -> bool {
        self.canal.as_deref() == Some("comando") && !self.comando.is_empty()
    }

    /// Si `repo` está en `excluir` (misma ruta, resuelta o tal cual).
    #[must_use]
    pub fn excluido_para(&self, repo: &Path) -> bool {
        self.excluir
            .iter()
            .any(|e| misma_ruta_tolera(Path::new(e), repo))
    }

    /// El canal aplica a `repo`: activo y no excluido.
    #[must_use]
    pub fn incluye(&self, repo: &Path) -> bool {
        self.activa() && !self.excluido_para(repo)
    }
}

/// Igualdad de rutas tolerante: resuelve symlinks cuando existen y, si
/// no, compara las grafías sin verbatim y sin separadores finales.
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

/// Lee la `[alarma]` de `dir/config.toml` (el dir de máquina,
/// `~/.agent-relay`). Archivo ausente o roto rige vacío: sin tabla no
/// cambia nada.
#[must_use]
pub fn leer_en(dir: &Path) -> AlarmaConfig {
    let Ok(texto) = std::fs::read_to_string(dir.join("config.toml")) else {
        return AlarmaConfig::default();
    };
    desde_texto(&texto)
}

/// [`leer_en`] sobre la config de esta máquina.
#[must_use]
pub fn leer() -> AlarmaConfig {
    match relay_core::entorno::agent_relay_dir() {
        Some(dir) => leer_en(&dir),
        None => AlarmaConfig::default(),
    }
}

/// La `[alarma]` de un texto TOML ya leído; tipos inesperados rigen
/// vacío campo a campo.
fn desde_texto(texto: &str) -> AlarmaConfig {
    let Ok(tabla) = texto.parse::<toml::Table>() else {
        return AlarmaConfig::default();
    };
    let Some(alarma) = tabla.get("alarma").and_then(toml::Value::as_table) else {
        return AlarmaConfig::default();
    };
    AlarmaConfig {
        canal: alarma
            .get("canal")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        comando: lista_de_texto(alarma.get("comando")),
        excluir: lista_de_texto(alarma.get("excluir")),
    }
}

fn lista_de_texto(valor: Option<&toml::Value>) -> Vec<String> {
    let Some(arreglo) = valor.and_then(toml::Value::as_array) else {
        return Vec::new();
    };
    // Un arreglo con algo que no es texto no es un comando utilizable:
    // rige vacío entero, nunca a medias.
    let mut salida = Vec::with_capacity(arreglo.len());
    for item in arreglo {
        match item.as_str() {
            Some(s) => salida.push(s.to_string()),
            None => return Vec::new(),
        }
    }
    salida
}

/// Un string básico TOML con escapes, para reescribir claves propias.
fn entrecomillado(s: &str) -> String {
    let mut salida = String::with_capacity(s.len() + 2);
    salida.push('"');
    for c in s.chars() {
        match c {
            '"' => salida.push_str("\\\""),
            '\\' => salida.push_str("\\\\"),
            '\n' => salida.push_str("\\n"),
            '\r' => salida.push_str("\\r"),
            '\t' => salida.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                salida.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => salida.push(c),
        }
    }
    salida.push('"');
    salida
}

fn rinde_lista(clave: &str, valores: &[String]) -> String {
    let items: Vec<String> = valores.iter().map(|v| entrecomillado(v)).collect();
    format!("{clave} = [{}]\n", items.join(", "))
}

/// Tramos `[tabla]` de un texto: `(nombre, inicio, fin)` en bytes, donde
/// `fin` es el inicio de la tabla siguiente o el fin del texto. El resto
/// del archivo queda fuera de todo tramo y se conserva tal cual.
fn tramos(texto: &str) -> Vec<(String, usize, usize)> {
    let mut hallados: Vec<(String, usize)> = Vec::new();
    let mut desde = 0usize;
    for linea in texto.split_inclusive('\n') {
        let nombre = nombre_de_tabla(linea);
        if let Some(nombre) = nombre {
            hallados.push((nombre, desde));
        }
        desde += linea.len();
    }
    hallados
        .iter()
        .enumerate()
        .map(|(i, (nombre, inicio))| {
            let fin = hallados.get(i + 1).map_or(texto.len(), |(_, s)| *s);
            (nombre.clone(), *inicio, fin)
        })
        .collect()
}

/// Nombre de la tabla si la línea es un encabezado `[nombre]` (con
/// espacios y comentario final tolerados); `[[arreglo]]` también cuenta
/// como encabezado, para acotar el tramo anterior.
fn nombre_de_tabla(linea: &str) -> Option<String> {
    let recortada = linea.trim();
    let codigo = recortada.split('#').next()?.trim();
    if let Some(inner) = codigo.strip_prefix("[[") {
        return inner.strip_suffix("]]").map(|s| s.trim().to_string());
    }
    let inner = codigo.strip_prefix('[')?;
    let inner = inner.strip_suffix(']')?;
    Some(inner.trim().trim_matches('"').to_string())
}

/// Si antes de la primera tabla hay una clave raíz `alarma` (inline o
/// punteada), ya hay una tabla creada fuera de `[alarma]`: reescribir
/// encima la duplicaría y dejaría el TOML inválido, así que se aborta.
fn alarma_en_raiz(texto: &str, tramos: &[(String, usize, usize)]) -> bool {
    let hasta = tramos.first().map_or(texto.len(), |(_, s, _)| *s);
    for linea in texto[..hasta].lines() {
        let recortada = linea.trim_start();
        let resto = recortada.strip_prefix("alarma");
        let Some(resto) = resto else { continue };
        let resto = resto.trim_start();
        if resto.starts_with('=') || resto.starts_with('.') {
            return true;
        }
    }
    false
}

/// El texto con la tabla `[alarma]` puesta (canal `comando` y `comando`
/// dados), tocando solo esa tabla: el resto queda byte a byte. Un
/// `excluir` ya declarado se conserva. Falla si `comando` está vacío o
/// si ya hay una clave raíz `alarma`.
pub fn con_alarma(texto: &str, comando: &[String]) -> Result<String, String> {
    if comando.is_empty() || comando[0].trim().is_empty() {
        return Err(
            "canal comando: falta el programa (relay canal comando -- <programa> [args…])"
                .to_string(),
        );
    }
    let excluir = desde_texto(texto).excluir;
    let mut bloque = String::from("[alarma]\ncanal = \"comando\"\n");
    bloque.push_str(&rinde_lista("comando", comando));
    if !excluir.is_empty() {
        bloque.push_str(&rinde_lista("excluir", &excluir));
    }
    let tramos = tramos(texto);
    if alarma_en_raiz(texto, &tramos) {
        return Err(
            "config.toml: `alarma` ya está declarada fuera de la tabla [alarma]; bórrala a mano y reintenta"
                .to_string(),
        );
    }
    match tramos.iter().find(|(nombre, _, _)| nombre == "alarma") {
        Some((_, inicio, fin)) => {
            let mut salida = String::with_capacity(texto.len() + bloque.len());
            salida.push_str(&texto[..*inicio]);
            salida.push_str(&bloque);
            salida.push_str(&texto[*fin..]);
            Ok(salida)
        }
        None => {
            let mut salida = String::with_capacity(texto.len() + bloque.len() + 1);
            salida.push_str(texto);
            if !texto.is_empty() && !texto.ends_with('\n') {
                salida.push('\n');
            }
            salida.push_str(&bloque);
            Ok(salida)
        }
    }
}

/// El texto sin la tabla `[alarma]`; el resto byte a byte. Sin tabla,
/// el texto sale intacto.
#[must_use]
pub fn sin_alarma(texto: &str) -> String {
    match tramos(texto)
        .iter()
        .find(|(nombre, _, _)| nombre == "alarma")
    {
        Some((_, inicio, fin)) => {
            let mut salida = String::with_capacity(texto.len());
            salida.push_str(&texto[..*inicio]);
            salida.push_str(&texto[*fin..]);
            salida
        }
        None => texto.to_string(),
    }
}

/// El candado de máquina del canal en `dir`, ya tomado.
fn candado(dir: &Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("no se pudo crear {}: {e}", dir.display()))?;
    relay_core::fs::lock_path(&dir.join(CANDADO_NOMBRE)).map_err(|e| {
        format!(
            "no se pudo tomar el candado del canal en {}: {e}",
            dir.display()
        )
    })
}

/// Configura el canal `comando` en `dir/config.toml`, bajo el candado de
/// máquina y con escritura atómica; el resto del archivo no se toca.
pub fn configurar_en(dir: &Path, comando: &[String]) -> Result<(), String> {
    if comando.is_empty() || comando[0].trim().is_empty() {
        return Err(
            "canal comando: falta el programa (relay canal comando -- <programa> [args…])"
                .to_string(),
        );
    }
    let _candado = candado(dir)?;
    let ruta = dir.join("config.toml");
    let texto = leer_crudo(&ruta)?;
    let nuevo = con_alarma(&texto, comando)?;
    relay_core::fs::write_atomic(&ruta, nuevo)
        .map_err(|e| format!("no se pudo escribir {}: {e}", ruta.display()))
}

/// Borra la tabla `[alarma]` de `dir/config.toml`, bajo el candado de
/// máquina y con escritura atómica; el resto del archivo no se toca.
pub fn quitar_en(dir: &Path) -> Result<(), String> {
    let _candado = candado(dir)?;
    let ruta = dir.join("config.toml");
    let texto = leer_crudo(&ruta)?;
    let nuevo = sin_alarma(&texto);
    if nuevo == texto {
        return Ok(());
    }
    relay_core::fs::write_atomic(&ruta, nuevo)
        .map_err(|e| format!("no se pudo escribir {}: {e}", ruta.display()))
}

fn leer_crudo(ruta: &Path) -> Result<String, String> {
    match std::fs::read_to_string(ruta) {
        Ok(texto) => Ok(texto),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("no se pudo leer {}: {e}", ruta.display())),
    }
}

/// Último envío y último error del canal, en un solo archivo de estado.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EstadoCanal {
    /// Cuándo fue el último envío que terminó bien.
    pub ultimo_envio: Option<String>,
    /// Motivo del último envío fallido.
    pub ultimo_error: Option<String>,
}

/// Lee el estado del canal en `dir`; ausente o roto rige vacío.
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
    }
}

fn ahora_texto() -> String {
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    relay_core::reloj::fmt_cuando(epoch)
}

/// Registra el resultado de un envío en el único archivo de estado, bajo
/// el candado de máquina y con escritura atómica: un éxito fija
/// `ultimo_envio` y limpia el error; un fallo fija `ultimo_error` y
/// conserva el último envío.
pub fn registrar_en(dir: &Path, ok: bool, error: Option<&str>) -> Result<(), String> {
    let _candado = candado(dir)?;
    let mut estado = leer_estado_en(dir);
    if ok {
        estado.ultimo_envio = Some(ahora_texto());
        estado.ultimo_error = None;
    } else {
        estado.ultimo_error = error.map(str::to_string);
    }
    let mut texto = String::new();
    if let Some(envio) = &estado.ultimo_envio {
        texto.push_str(&format!("ultimo_envio = {}\n", entrecomillado(envio)));
    }
    if let Some(error) = &estado.ultimo_error {
        texto.push_str(&format!("ultimo_error = {}\n", entrecomillado(error)));
    }
    relay_core::fs::write_atomic(&dir.join(ESTADO_NOMBRE), texto)
        .map_err(|e| format!("no se pudo escribir el estado del canal: {e}"))
}

/// Corre `comando` sin shell: `texto` por stdin, stdout y stderr
/// descartados. Pasado `plazo` se corta el árbol entero del proceso. El
/// escritor de stdin va en su propio hilo y nadie lo espera sin plazo:
/// un nieto que herede stdin no puede colgar el envío.
pub fn ejecutar_con_plazo(comando: &[String], texto: &str, plazo: Duration) -> Result<(), String> {
    let (programa, args) = comando
        .split_first()
        .ok_or_else(|| "canal: el comando está vacío".to_string())?;
    let mut cmd = Command::new(programa);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    relay_core::proceso::detach(&mut cmd);
    let mut hijo = cmd
        .spawn()
        .map_err(|e| format!("no se pudo ejecutar {programa}: {e}"))?;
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
                            format!("el comando {programa} terminó con código {code}")
                        }
                        None => format!("el comando {programa} terminó sin código de salida"),
                    })
                };
            }
            Ok(None) if Instant::now() >= limite => {
                cortar_arbol(pid);
                let _ = hijo.kill();
                let _ = hijo.wait();
                let _ = rx.recv_timeout(Duration::from_millis(200));
                return Err(format!(
                    "el comando {programa} no terminó en {plazo:?}; se cortó su árbol de procesos"
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                cortar_arbol(pid);
                let _ = hijo.kill();
                let _ = hijo.wait();
                return Err(format!("no se pudo esperar al comando {programa}: {e}"));
            }
        }
    }
}

fn cortar_arbol(pid: u32) {
    if let Ok(pid32) = i32::try_from(pid) {
        let _ = relay_core::proceso::terminar_arbol(pid32);
    }
}

/// Envía `texto` por el canal configurado en `dir` (plazo [`PLAZO`]) y
/// registra el resultado en el estado. Sin canal activo es un error y
/// también queda registrado como último error.
pub fn enviar_en(dir: &Path, texto: &str) -> Result<(), String> {
    enviar_con_plazo_en(dir, texto, PLAZO)
}

/// [`enviar_en`] con plazo inyectado (tests).
pub fn enviar_con_plazo_en(dir: &Path, texto: &str, plazo: Duration) -> Result<(), String> {
    let config = leer_en(dir);
    if !config.activa() {
        let motivo = "canal no configurado: falta [alarma] canal = \"comando\" y comando en \
                      ~/.agent-relay/config.toml (relay canal comando -- <programa> [args…])"
            .to_string();
        let _ = registrar_en(dir, false, Some(&motivo));
        return Err(motivo);
    }
    match ejecutar_con_plazo(&config.comando, texto, plazo) {
        Ok(()) => {
            registrar_en(dir, true, None)?;
            Ok(())
        }
        Err(motivo) => {
            let _ = registrar_en(dir, false, Some(&motivo));
            Err(motivo)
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

    #[test]
    fn sin_tabla_no_hay_canal() {
        let dir = dir_temporal("sin-tabla");
        assert_eq!(leer_en(&dir), AlarmaConfig::default());
        std::fs::write(dir.join("config.toml"), "[dist]\nclave = 1\n").unwrap();
        let cfg = leer_en(&dir);
        assert!(!cfg.activa());
        assert!(cfg.comando.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn leer_canal_comando_y_excluir() {
        let dir = dir_temporal("leer");
        std::fs::write(
            dir.join("config.toml"),
            "[alarma]\ncanal = \"comando\"\ncomando = [\"prog\", \"a\"]\nexcluir = [\"/repos/uno\"]\n",
        )
        .unwrap();
        let cfg = leer_en(&dir);
        assert!(cfg.activa());
        assert_eq!(cfg.comando, ["prog", "a"]);
        assert!(cfg.excluido_para(Path::new("/repos/uno")));
        assert!(cfg.excluido_para(Path::new("/repos/uno/")));
        assert!(!cfg.excluido_para(Path::new("/repos/dos")));
        assert!(!cfg.incluye(Path::new("/repos/uno")));
        assert!(cfg.incluye(Path::new("/repos/dos")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const CON_COMENTARIOS: &str = "# cabecera con comentario\n[dist] # firma\ncodesign_identity = \"X\" # no tocar\n\n[alarma]\ncanal = \"telegram\"\ncomando = [\"viejo\"]\n\n[resources]\ntmp_dir = \"/tmp\" # fin\n";

    #[test]
    fn con_alarma_reemplaza_solo_la_tabla_y_conserva_el_resto() {
        let nuevo = con_alarma(CON_COMENTARIOS, &["prog".to_string(), "a b".to_string()]).unwrap();
        let antes =
            "# cabecera con comentario\n[dist] # firma\ncodesign_identity = \"X\" # no tocar\n\n";
        let despues = "\n[resources]\ntmp_dir = \"/tmp\" # fin\n";
        assert!(nuevo.starts_with(antes), "{nuevo:?}");
        assert!(nuevo.ends_with(despues), "{nuevo:?}");
        assert!(nuevo.contains("canal = \"comando\""), "{nuevo:?}");
        assert!(nuevo.contains("comando = [\"prog\", \"a b\"]"), "{nuevo:?}");
        let cfg = desde_texto(&nuevo);
        assert!(cfg.activa());
        assert_eq!(cfg.comando, ["prog", "a b"]);
    }

    #[test]
    fn con_alarma_anade_la_tabla_al_final_sin_tocar_nada() {
        let texto = "# solo esto\n[dist]\nclave = 1\n";
        let nuevo = con_alarma(texto, &["prog".to_string()]).unwrap();
        assert!(nuevo.starts_with(texto), "{nuevo:?}");
        assert!(
            nuevo.ends_with("[alarma]\ncanal = \"comando\"\ncomando = [\"prog\"]\n"),
            "{nuevo:?}"
        );
        // Sin salto final, lo agrega solo antes de la tabla nueva.
        let sin_salto = con_alarma("clave = 1", &["prog".to_string()]).unwrap();
        assert!(
            sin_salto.starts_with("clave = 1\n[alarma]\n"),
            "{sin_salto:?}"
        );
    }

    #[test]
    fn con_alarma_conserva_un_excluir_ya_declarado() {
        let texto = "[alarma]\ncanal = \"comando\"\ncomando = [\"viejo\"]\nexcluir = [\"/repos/uno\"]\n\n[dist]\nclave = 1\n";
        let nuevo = con_alarma(texto, &["nuevo".to_string()]).unwrap();
        let cfg = desde_texto(&nuevo);
        assert_eq!(cfg.comando, ["nuevo"]);
        assert_eq!(cfg.excluir, ["/repos/uno"]);
        assert!(nuevo.ends_with("[dist]\nclave = 1\n"), "{nuevo:?}");
    }

    #[test]
    fn sin_alarma_quita_solo_la_tabla() {
        let nuevo = sin_alarma(CON_COMENTARIOS);
        assert_eq!(
            nuevo,
            "# cabecera con comentario\n[dist] # firma\ncodesign_identity = \"X\" # no tocar\n\n[resources]\ntmp_dir = \"/tmp\" # fin\n"
        );
        assert_eq!(sin_alarma(&nuevo), nuevo, "quitar dos veces no cambia nada");
    }

    #[test]
    fn configurar_y_quitar_en_disco_preservan_el_resto() {
        let dir = dir_temporal("disco");
        std::fs::write(dir.join("config.toml"), CON_COMENTARIOS).unwrap();
        configurar_en(&dir, &["prog".to_string(), "x".to_string()]).unwrap();
        let puesto = std::fs::read_to_string(dir.join("config.toml")).unwrap();
        assert!(
            puesto.starts_with("# cabecera con comentario\n"),
            "{puesto:?}"
        );
        assert!(
            puesto.ends_with("[resources]\ntmp_dir = \"/tmp\" # fin\n"),
            "{puesto:?}"
        );
        assert!(leer_en(&dir).activa());
        quitar_en(&dir).unwrap();
        let quitado = std::fs::read_to_string(dir.join("config.toml")).unwrap();
        assert_eq!(
            quitado,
            "# cabecera con comentario\n[dist] # firma\ncodesign_identity = \"X\" # no tocar\n\n[resources]\ntmp_dir = \"/tmp\" # fin\n",
            "{quitado:?}"
        );
        assert!(!leer_en(&dir).activa());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn configurar_crea_el_archivo_si_no_existe() {
        let dir = dir_temporal("crear");
        configurar_en(&dir, &["prog".to_string()]).unwrap();
        let cfg = leer_en(&dir);
        assert!(cfg.activa());
        assert_eq!(cfg.comando, ["prog"]);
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
        assert!(error.contains("código 3"), "{error}");
        let estado = leer_estado_en(&dir);
        assert_eq!(estado.ultimo_envio, None);
        assert!(estado.ultimo_error.clone().unwrap().contains("código 3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_falla_si_el_comando_no_existe() {
        let dir = dir_temporal("enviar-noexiste");
        configurar_en(&dir, &["relay-programa-que-no-existe-xyz".to_string()]).unwrap();
        let error = enviar_en(&dir, "hola").unwrap_err();
        assert!(error.contains("no se pudo ejecutar"), "{error}");
        let estado = leer_estado_en(&dir);
        assert!(
            estado
                .ultimo_error
                .clone()
                .unwrap()
                .contains("no se pudo ejecutar"),
            "{estado:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enviar_sin_configurar_falla_y_lo_registra() {
        let dir = dir_temporal("enviar-sin-config");
        let error = enviar_en(&dir, "hola").unwrap_err();
        assert!(error.contains("canal no configurado"), "{error}");
        let estado = leer_estado_en(&dir);
        assert!(estado
            .ultimo_error
            .clone()
            .unwrap()
            .contains("canal no configurado"));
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
                "sleep 60 & echo $! > \"$1\"; wait".to_string(),
                "sh".to_string(),
                pidfile.to_string_lossy().into_owned(),
            ],
        )
        .unwrap();
        let inicio = Instant::now();
        let error = enviar_con_plazo_en(&dir, "hola", Duration::from_millis(300)).unwrap_err();
        assert!(error.contains("no terminó"), "{error}");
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
            estado.ultimo_error.clone().unwrap().contains("no terminó"),
            "{estado:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
