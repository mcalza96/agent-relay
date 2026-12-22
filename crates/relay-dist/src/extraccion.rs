//! Release-package extraction for `relay update` (UPDATE-COMPLETO):
//! stored-deflate gzip plus ustar, the exact format
//! [`super::paquete::gzip`] and [`super::paquete::tarifa`] write, so a
//! download installs without a `tar` binary and without new
//! dependencies. Anything else (compressed deflate blocks, paths that
//! escape the target, a truncated stream) fails closed before the
//! installed tree is touched; extraction only ever writes inside the
//! staging directory the caller owns.

use std::path::{Component, Path, PathBuf};

/// Extracts package `bytes` (`.tar.gz`) into `destino`, creating it.
pub fn extrae(bytes: &[u8], destino: &Path) -> Result<(), String> {
    let tar = descomprime(bytes)?;
    extrae_tar(&tar, destino)
}

/// Stored-block gunzip: header, blocks, then the CRC32/ISIZE trailer
/// (verified, so a cut download cannot pass as a whole package).
fn descomprime(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() < 18 || bytes[0] != 0x1f || bytes[1] != 0x8b || bytes[2] != 8 {
        return Err("not a gzip package; nothing installed".to_string());
    }
    let flg = bytes[3];
    let mut pos = 10usize;
    if flg & 0x04 != 0 {
        if pos + 2 > bytes.len() {
            return Err("truncated gzip header; nothing installed".to_string());
        }
        let xlen = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    for bit in [0x08u8, 0x10] {
        if flg & bit != 0 {
            while pos < bytes.len() && bytes[pos] != 0 {
                pos += 1;
            }
            pos += 1;
        }
    }
    if flg & 0x02 != 0 {
        pos += 2;
    }
    if pos > bytes.len() - 8 {
        return Err("truncated gzip stream; nothing installed".to_string());
    }
    let fin = bytes.len() - 8;
    let mut fuera: Vec<u8> = Vec::new();
    let mut p = pos;
    loop {
        if p >= fin {
            return Err("truncated gzip stream; nothing installed".to_string());
        }
        let cabecera = bytes[p];
        p += 1;
        if (cabecera >> 1) & 0b11 != 0 {
            return Err(
                "package uses compressed deflate blocks, which update does not read; \
                 nothing installed"
                    .to_string(),
            );
        }
        if p + 4 > fin {
            return Err("truncated gzip stream; nothing installed".to_string());
        }
        let largo = u16::from_le_bytes([bytes[p], bytes[p + 1]]);
        let negado = u16::from_le_bytes([bytes[p + 2], bytes[p + 3]]);
        if largo != !negado {
            return Err("corrupt gzip block length; nothing installed".to_string());
        }
        p += 4;
        let largo = largo as usize;
        if p + largo > fin {
            return Err("truncated gzip stream; nothing installed".to_string());
        }
        fuera.extend_from_slice(&bytes[p..p + largo]);
        p += largo;
        if cabecera & 1 == 1 {
            break;
        }
    }
    let crc = u32::from_le_bytes([bytes[fin], bytes[fin + 1], bytes[fin + 2], bytes[fin + 3]]);
    let tamano = u32::from_le_bytes([
        bytes[fin + 4],
        bytes[fin + 5],
        bytes[fin + 6],
        bytes[fin + 7],
    ]);
    if crc != super::stored_zip::crc32(&fuera) || tamano != fuera.len() as u32 {
        return Err("gzip checksum mismatch; nothing installed".to_string());
    }
    Ok(fuera)
}

/// One NUL-terminated header field as text.
fn campo(bloque: &[u8]) -> String {
    let fin = bloque.iter().position(|b| *b == 0).unwrap_or(bloque.len());
    String::from_utf8_lossy(&bloque[..fin]).trim().to_string()
}

/// One octal header field.
fn octal(campo: &[u8]) -> Result<u64, String> {
    let texto = String::from_utf8_lossy(campo);
    let texto = texto.trim_matches(|c| c == '\0' || c == ' ').trim();
    if texto.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(texto, 8).map_err(|_| "corrupt tar header; nothing installed".to_string())
}

/// `rel` resolved inside `base`, or failure when it would escape.
fn ruta_segura(base: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\\') {
        return Err(format!(
            "unsafe path in package: {rel:?}; nothing installed"
        ));
    }
    let mut salida = base.to_path_buf();
    for parte in Path::new(rel).components() {
        match parte {
            Component::Normal(nombre) => salida.push(nombre),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "unsafe path in package: {rel:?}; nothing installed"
                ));
            }
        }
    }
    Ok(salida)
}

#[cfg(unix)]
fn aplicar_modo(ruta: &Path, modo: u64) {
    use std::os::unix::fs::PermissionsExt;
    if modo != 0 {
        let _ =
            std::fs::set_permissions(ruta, std::fs::Permissions::from_mode(modo as u32 & 0o777));
    }
}

#[cfg(not(unix))]
fn aplicar_modo(_ruta: &Path, _modo: u64) {}

/// Ustar walk: directory and file entries only, end blocks required.
fn extrae_tar(tar: &[u8], destino: &Path) -> Result<(), String> {
    std::fs::create_dir_all(destino).map_err(|e| {
        format!(
            "cannot create {} ({e}); nothing installed",
            destino.display()
        )
    })?;
    let mut pos = 0usize;
    let mut ceros = 0usize;
    while pos + 512 <= tar.len() {
        let bloque = &tar[pos..pos + 512];
        pos += 512;
        if bloque.iter().all(|b| *b == 0) {
            ceros += 1;
            if ceros >= 2 {
                break;
            }
            continue;
        }
        ceros = 0;
        let nombre = campo(&bloque[0..100]);
        let prefijo = if bloque[257..263] == *b"ustar\0" {
            campo(&bloque[345..500])
        } else {
            String::new()
        };
        let rel = if prefijo.is_empty() {
            nombre
        } else {
            format!("{prefijo}/{nombre}")
        };
        let modo = octal(&bloque[100..108])?;
        let tamano = octal(&bloque[124..136])? as usize;
        let tipo = bloque[156];
        if pos + tamano > tar.len() {
            return Err("truncated package; nothing installed".to_string());
        }
        let datos = &tar[pos..pos + tamano];
        pos += tamano.div_ceil(512) * 512;
        let ruta = ruta_segura(destino, rel.trim_end_matches('/'))?;
        match tipo {
            b'5' => std::fs::create_dir_all(&ruta).map_err(|e| {
                format!("cannot create {} ({e}); nothing installed", ruta.display())
            })?,
            b'0' | 0 => {
                if let Some(padre) = ruta.parent() {
                    std::fs::create_dir_all(padre).map_err(|e| {
                        format!("cannot create {} ({e}); nothing installed", padre.display())
                    })?;
                }
                std::fs::write(&ruta, datos).map_err(|e| {
                    format!("cannot write {} ({e}); nothing installed", ruta.display())
                })?;
                aplicar_modo(&ruta, modo);
            }
            otro => {
                return Err(format!(
                    "unsupported package entry type {} for {rel:?}; nothing installed",
                    otro as char
                ));
            }
        }
    }
    if ceros < 1 {
        return Err("truncated package; nothing installed".to_string());
    }
    Ok(())
}
