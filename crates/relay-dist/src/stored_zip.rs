//! Stored-method zip writer for the packaged app (RUST-92-DIST, part A).
//!
//! Split out of [`super::build`] so each file stays under the 400-line cap.
//! The package is stored, not compressed, like `zipapp` without `-c`.

/// SHA-256 of `datos` as lowercase hex.
#[must_use]
pub fn sha256_hex(datos: &[u8]) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(datos);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn crc32(datos: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in datos {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mascara = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mascara);
        }
    }
    !crc
}

/// Stored-method zip over `(name, bytes)`: headers plus central directory.
pub fn escribir(archivos: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut fuera = Vec::new();
    let mut central = Vec::new();
    for (nombre, contenido) in archivos {
        if !nombre.is_ascii() {
            return Err(format!("nombre no ascii en el paquete: {nombre}"));
        }
        let inicio = fuera.len() as u32;
        let crc = crc32(contenido);
        let tamano = contenido.len() as u32;
        fuera.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        fuera.extend_from_slice(&20u16.to_le_bytes());
        fuera.extend_from_slice(&0u16.to_le_bytes());
        fuera.extend_from_slice(&0u16.to_le_bytes());
        fuera.extend_from_slice(&0u16.to_le_bytes());
        fuera.extend_from_slice(&0u16.to_le_bytes());
        fuera.extend_from_slice(&crc.to_le_bytes());
        fuera.extend_from_slice(&tamano.to_le_bytes());
        fuera.extend_from_slice(&tamano.to_le_bytes());
        fuera.extend_from_slice(&(nombre.len() as u16).to_le_bytes());
        fuera.extend_from_slice(&0u16.to_le_bytes());
        fuera.extend_from_slice(nombre.as_bytes());
        fuera.extend_from_slice(contenido);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&tamano.to_le_bytes());
        central.extend_from_slice(&tamano.to_le_bytes());
        central.extend_from_slice(&(nombre.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&inicio.to_le_bytes());
        central.extend_from_slice(nombre.as_bytes());
    }
    let inicio_central = fuera.len() as u32;
    let tamano_central = central.len() as u32;
    fuera.extend_from_slice(&central);
    fuera.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    fuera.extend_from_slice(&0u16.to_le_bytes());
    fuera.extend_from_slice(&0u16.to_le_bytes());
    fuera.extend_from_slice(&(archivos.len() as u16).to_le_bytes());
    fuera.extend_from_slice(&(archivos.len() as u16).to_le_bytes());
    fuera.extend_from_slice(&tamano_central.to_le_bytes());
    fuera.extend_from_slice(&inicio_central.to_le_bytes());
    fuera.extend_from_slice(&0u16.to_le_bytes());
    Ok(fuera)
}
