//! Checksums of the release package: the SHA-256 of its sidecar and the
//! CRC-32 of its gzip trailer.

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
