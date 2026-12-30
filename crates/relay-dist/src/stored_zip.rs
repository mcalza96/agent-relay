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

/// CRC-32 (IEEE) of every byte value, so [`crc32`] takes one step per byte.
const CRC32_TABLE: [u32; 256] = {
    let mut table = [0_u32; 256];
    let mut byte = 0;
    while byte < 256 {
        let mut crc = byte as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
            bit += 1;
        }
        table[byte] = crc;
        byte += 1;
    }
    table
};

/// CRC-32 of `datos`, the one gzip carries. By table: packages hold the
/// whole binary, tens of megabytes.
pub(crate) fn crc32(datos: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in datos {
        crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize];
    }
    !crc
}

#[cfg(test)]
mod pruebas {
    use super::crc32;

    #[test]
    fn crc32_matches_the_published_check_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
        let every_byte: Vec<u8> = (0..=255).collect();
        assert_eq!(crc32(&every_byte), 0x2905_8C73);
    }
}
