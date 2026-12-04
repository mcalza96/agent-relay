//! Buzones con escritor único: todo `inbox/*.md` lo escribe este módulo.
//!
//! El candado de archivo cubre reserva del ID en el outbox y append de la fila,
//! así que cuatro procesos no pueden intercalar filas desordenadas. La clave
//! `(pedido, evento, destinatario)` hace idempotente un reenvío.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use crate::formato::{es_id, formatear_lectura, nombre_valido, normalizar, parse, HEADER};
use crate::outbox::{Clave, Outbox};
use crate::Error;

/// Parámetros de `send`. `when` fija la fecha (inyección del reloj en tests).
pub struct Envio<'a> {
    pub sender: &'a str,
    pub texto: &'a str,
    pub when: &'a str,
    pub pedido: &'a str,
    pub evento: Option<&'a str>,
}

/// Resultado de `send`: ID `M-NNN` y si era un reenvío.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RespuestaEnvio {
    pub id: String,
    pub duplicado: bool,
}

/// Un buzón `root/<pm>.md`.
pub struct Buzon {
    root: PathBuf,
    pm: String,
}

impl Buzon {
    /// Construye el buzón; un nombre inválido falla antes de tocar disco.
    pub fn nuevo(root: &Path, pm: &str) -> Result<Self, Error> {
        if !nombre_valido(pm) {
            return Err(Error::Buzon(pm.to_string()));
        }
        Ok(Self {
            root: root.to_path_buf(),
            pm: pm.to_string(),
        })
    }

    /// Ruta del archivo vivo (`<root>/<pm>.md`).
    #[must_use]
    pub fn ruta(&self) -> PathBuf {
        self.root.join(format!("{}.md", self.pm))
    }

    /// Ruta del candado compartido con el puente Python.
    fn candado(&self) -> PathBuf {
        self.root.join(".relay").join(format!("{}.lock", self.pm))
    }

    /// Lee las filas del archivo vivo; un buzón inexistente está vacío.
    pub fn mensajes(&self) -> Result<Vec<crate::formato::Mensaje>, Error> {
        match std::fs::read_to_string(self.ruta()) {
            Ok(texto) => Ok(parse(&texto)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(Error::Io {
                ruta: self.ruta().display().to_string(),
                motivo: e.to_string(),
            }),
        }
    }

    /// Máximo ID ya escrito: filas vivas, archivadas y `.seq` de Python.
    fn max_id(&self) -> Result<i64, Error> {
        let vivo = self
            .mensajes()?
            .iter()
            .filter_map(|m| m.id[2..].parse::<i64>().ok())
            .max()
            .unwrap_or(0);
        let archivado = max_archivado(&self.root, &self.pm);
        let seq = std::fs::read_to_string(format!("{}.seq", self.ruta().display()))
            .unwrap_or_default()
            .trim()
            .parse::<i64>()
            .unwrap_or(0);
        Ok(vivo.max(archivado).max(seq))
    }

    /// Envía un mensaje. El ID sale del autoincrement del outbox; un reenvío
    /// con la misma clave no añade fila y devuelve el ID original.
    pub fn send(&self, envio: &Envio<'_>) -> Result<RespuestaEnvio, Error> {
        if !nombre_valido(envio.sender) {
            return Err(Error::Remitente(envio.sender.to_string()));
        }
        let texto = normalizar(envio.texto);
        if texto.is_empty() {
            return Err(Error::Vacio);
        }
        if !crate::formato::etiqueta_valida(&texto) {
            return Err(Error::Etiqueta);
        }
        std::fs::create_dir_all(self.root.join(".relay")).map_err(|e| Error::Io {
            ruta: self.root.display().to_string(),
            motivo: e.to_string(),
        })?;
        let cerrojo = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.candado())
            .map_err(|e| Error::Io {
                ruta: self.candado().display().to_string(),
                motivo: e.to_string(),
            })?;
        cerrojo.lock().map_err(|e| Error::Candado(e.to_string()))?;
        let resultado = self.send_bajo_candado(&texto, envio);
        cerrojo.unlock().map_err(|e| Error::Candado(e.to_string()))?;
        resultado
    }

    fn send_bajo_candado(
        &self,
        texto: &str,
        envio: &Envio<'_>,
    ) -> Result<RespuestaEnvio, Error> {
        let outbox = Outbox::abrir(&self.root)?;
        outbox.asegurar_minimo(self.max_id()?)?;
        let clave = Clave {
            pedido: envio.pedido.to_string(),
            evento: envio.evento.unwrap_or(texto).to_string(),
            destinatario: self.pm.clone(),
        };
        let reserva = outbox.reservar(&clave)?;
        if !reserva.nuevo {
            return Ok(RespuestaEnvio {
                id: format!("M-{}", reserva.id),
                duplicado: true,
            });
        }
        let id = format!("M-{}", reserva.id);
        let mensaje = crate::formato::Mensaje {
            id: id.clone(),
            sender: envio.sender.to_string(),
            sent: envio.when.to_string(),
            text: texto.to_string(),
            read: "unread".to_string(),
            ack_by: String::new(),
        };
        let anterior = std::fs::read_to_string(self.ruta()).unwrap_or_default();
        let base = if anterior.is_empty() {
            HEADER.replace("{pm}", &self.pm)
        } else {
            anterior
        };
        let nuevo = format!("{}\n{}\n", base.trim_end_matches('\n'), mensaje.row());
        std::fs::write(self.ruta(), nuevo).map_err(|e| Error::Io {
            ruta: self.ruta().display().to_string(),
            motivo: e.to_string(),
        })?;
        std::fs::write(format!("{}.seq", self.ruta().display()), reserva.id.to_string())
            .map_err(|e| Error::Io {
                ruta: self.ruta().display().to_string(),
                motivo: e.to_string(),
            })?;
        Ok(RespuestaEnvio {
            id,
            duplicado: false,
        })
    }

    /// `inbox.py read`: prints only unread rows unless `todos`.
    pub fn leer(&self, todos: bool) -> Result<String, Error> {
        let raiz = self.root.to_string_lossy();
        Ok(formatear_lectura(
            &self.mensajes()?,
            &raiz,
            &self.pm,
            todos,
        ))
    }

    /// `inbox.py ack`: marca los IDs leídos; devuelve los que no existían.
    pub fn ack(&self, ids: &[String], when: &str, actor: &str) -> Result<Vec<String>, Error> {
        std::fs::create_dir_all(self.root.join(".relay")).map_err(|e| Error::Io {
            ruta: self.root.display().to_string(),
            motivo: e.to_string(),
        })?;
        let cerrojo = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.candado())
            .map_err(|e| Error::Io {
                ruta: self.candado().display().to_string(),
                motivo: e.to_string(),
            })?;
        cerrojo.lock().map_err(|e| Error::Candado(e.to_string()))?;
        let resultado = self.ack_bajo_candado(ids, when, actor);
        cerrojo.unlock().map_err(|e| Error::Candado(e.to_string()))?;
        resultado
    }

    fn ack_bajo_candado(
        &self,
        ids: &[String],
        when: &str,
        actor: &str,
    ) -> Result<Vec<String>, Error> {
        let texto = match std::fs::read_to_string(self.ruta()) {
            Ok(texto) => texto,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ids.to_vec());
            }
            Err(e) => {
                return Err(Error::Io {
                    ruta: self.ruta().display().to_string(),
                    motivo: e.to_string(),
                })
            }
        };
        let archivado = max_archivado(&self.root, &self.pm);
        let buscados: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut vistos = HashSet::new();
        let mut salida = Vec::new();
        for linea in texto.lines() {
            let mut mensajes = parse(linea);
            if let Some(mut m) = mensajes.pop() {
                if buscados.contains(m.id.as_str()) {
                    vistos.insert(m.id.clone());
                    if m.unread() {
                        m.read = when.to_string();
                        m.ack_by = actor.to_string();
                    }
                    salida.push(m.row());
                    continue;
                }
            }
            salida.push(linea.to_string());
        }
        std::fs::write(self.ruta(), format!("{}\n", salida.join("\n"))).map_err(|e| Error::Io {
            ruta: self.ruta().display().to_string(),
            motivo: e.to_string(),
        })?;
        let mut faltan: Vec<String> = ids
            .iter()
            .filter(|id| !vistos.contains(*id) && !ya_archivado(id, archivado))
            .cloned()
            .collect();
        faltan.sort();
        Ok(faltan)
    }
}

/// `M-NNN` ya archivado: `archivar` solo mueve filas leídas.
fn ya_archivado(id: &str, archivado: i64) -> bool {
    id.starts_with("M-") && id[2..].parse::<i64>().is_ok_and(|n| n <= archivado)
}

fn max_archivado(root: &Path, pm: &str) -> i64 {
    let carpeta = root.join("archivo");
    let mut maximo = 0_i64;
    if let Ok(entradas) = std::fs::read_dir(carpeta) {
        for entrada in entradas.flatten() {
            let nombre = entrada.file_name().to_string_lossy().to_string();
            if !nombre.starts_with(&format!("{pm}-")) || !nombre.ends_with(".md") {
                continue;
            }
            if let Ok(texto) = std::fs::read_to_string(entrada.path()) {
                for m in parse(&texto) {
                    if let Ok(n) = m.id[2..].parse::<i64>() {
                        maximo = maximo.max(n);
                    }
                }
            }
        }
    }
    maximo
}

/// Buzones presentes en `<root>/*.md`, ordenados como `mailboxes()` de Python.
pub fn buzones(root: &Path) -> Result<Vec<String>, Error> {
    let mut nombres = Vec::new();
    let entradas = match std::fs::read_dir(root) {
        Ok(entradas) => entradas,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(nombres),
        Err(e) => {
            return Err(Error::Io {
                ruta: root.display().to_string(),
                motivo: e.to_string(),
            })
        }
    };
    for entrada in entradas.flatten() {
        let nombre = entrada.file_name().to_string_lossy().to_string();
        if nombre.ends_with(".md") && entrada.path().is_file() {
            nombres.push(nombre.trim_end_matches(".md").to_string());
        }
    }
    nombres.sort();
    Ok(nombres)
}

/// `inbox.py check`: duplicados, fechas ilegibles y mensajes demasiado viejos.
///
/// `ahora` se inyecta (reloj de `relay-core::entorno::Sistema` en la CLI; doble
/// fijo en tests). No dispara barrido ni despertar: eso vive en el motor.
pub fn check(root: &Path, max_horas: f64, ahora: &str) -> Result<Vec<String>, Error> {
    let ahora_seg = match segundos(ahora) {
        Some(s) => s,
        None => return Err(Error::Fecha(ahora.to_string())),
    };
    let mut flags = Vec::new();
    for pm in buzones(root)? {
        let buz = Buzon::nuevo(root, &pm)?;
        let mut vistos = HashSet::new();
        for m in buz.mensajes()? {
            if !vistos.insert(m.id.clone()) {
                flags.push(format!("{pm}: {} repeats", m.id));
            }
            if !m.unread() {
                continue;
            }
            match segundos(&m.sent) {
                None => flags.push(format!(
                    "{pm}: {} has an unreadable date '{}'",
                    m.id, m.sent
                )),
                Some(sent) => {
                    let horas = (ahora_seg - sent) as f64 / 3600.0;
                    if horas > max_horas {
                        flags.push(format!(
                            "{pm}: {} from {} unread for {:.0} h",
                            m.id, m.sender, horas
                        ));
                    }
                }
            }
        }
    }
    Ok(flags)
}

/// Segundos desde la época para `FMT` de Python y para RFC 3339 de Rust.
fn segundos(texto: &str) -> Option<i64> {
    let b = texto.as_bytes();
    if b.len() < 16 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let anio = texto.get(0..4)?.parse::<i64>().ok()?;
    let mes = texto.get(5..7)?.parse::<u32>().ok()?;
    let dia = texto.get(8..10)?.parse::<u32>().ok()?;
    if !matches!(b.get(10), Some(b' ') | Some(b'T')) {
        return None;
    }
    let hora = texto.get(11..13)?.parse::<i64>().ok()?;
    let minuto = texto.get(14..16)?.parse::<i64>().ok()?;
    let cola = texto.get(16..).unwrap_or("").trim();
    let (segundo, zona) = if cola.starts_with(':') {
        (cola.get(1..3)?.parse::<i64>().ok()?, cola.get(3..)?.trim())
    } else {
        (0_i64, cola)
    };
    let desfase = if zona.is_empty() || zona == "Z" {
        0_i64
    } else {
        let (signo, resto) = match zona.as_bytes().first() {
            Some(b'+') => (1_i64, &zona[1..]),
            Some(b'-') => (-1_i64, &zona[1..]),
            _ => return None,
        };
        let limpio = resto.replace(':', "");
        let hh = limpio.get(0..2)?.parse::<i64>().ok()?;
        let mm = limpio.get(2..4)?.parse::<i64>().ok()?;
        signo * (hh * 3600 + mm * 60)
    };
    let dias = dias_desde_civil(anio, mes, dia);
    Some(dias * 86_400 + hora * 3600 + minuto * 60 + segundo - desfase)
}

/// Algoritmo de Hinnant, el mismo que usa `relay-core::entorno::Sistema`.
fn dias_desde_civil(anio: i64, mes: u32, dia: u32) -> i64 {
    let anio = anio - i64::from(mes <= 2);
    let era = anio.div_euclid(400);
    let yoe = anio - era * 400;
    let mp = i64::from(mes) + if mes > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(dia) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Un ID `M-NNN` y su número, para los tests de frontera.
#[must_use]
pub fn numero(id: &str) -> Option<i64> {
    if es_id(id) {
        id[2..].parse().ok()
    } else {
        None
    }
}
