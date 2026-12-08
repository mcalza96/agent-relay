//! Minimal SHA-1 (FIPS 180-4) for [`super::texto::obs_id`].
//!
//! The workspace pins its dependencies (RUST-00) and carries no SHA-1 crate,
//! so the 8-hex observation digest the repetition key needs is computed here.
//! Only the digest is public; everything else is an implementation detail.
#![forbid(unsafe_code)]

/// SHA-1 digest of `texto` (20 bytes, big-endian words).
pub fn digiere(texto: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut mensaje = texto.to_vec();
    let largo_bits = (texto.len() as u64).wrapping_mul(8);
    mensaje.push(0x80);
    while mensaje.len() % 64 != 56 {
        mensaje.push(0);
    }
    mensaje.extend_from_slice(&largo_bits.to_be_bytes());
    let (bloques, resto) = mensaje.as_chunks::<64>();
    debug_assert!(resto.is_empty());
    for bloque in bloques {
        let mut w = [0u32; 80];
        for (i, palabra) in w.iter_mut().take(16).enumerate() {
            let o = i * 4;
            *palabra = u32::from_be_bytes([bloque[o], bloque[o + 1], bloque[o + 2], bloque[o + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &palabra) in w.iter().enumerate() {
            let (f, k) = if i < 20 {
                ((b & c) | ((!b) & d), 0x5A827999)
            } else if i < 40 {
                (b ^ c ^ d, 0x6ED9EBA1)
            } else if i < 60 {
                ((b & c) | (b & d) | (c & d), 0x8F1BBCDC)
            } else {
                (b ^ c ^ d, 0xCA62C1D6)
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(palabra);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut salida = [0u8; 20];
    for (i, palabra) in h.iter().enumerate() {
        salida[i * 4..i * 4 + 4].copy_from_slice(&palabra.to_be_bytes());
    }
    salida
}

/// Lowercase hex of the digest.
pub fn hexadecimal(digesto: &[u8; 20]) -> String {
    const DIGITOS: &[u8; 16] = b"0123456789abcdef";
    let mut texto = String::with_capacity(40);
    for byte in digesto {
        texto.push(DIGITOS[(byte >> 4) as usize] as char);
        texto.push(DIGITOS[(byte & 15) as usize] as char);
    }
    texto
}

#[cfg(test)]
mod pruebas {
    use super::{digiere, hexadecimal};

    /// FIPS 180-4 test vectors: a wrong rotation breaks these, not a caller.
    #[test]
    fn vectores_fips() {
        assert_eq!(
            hexadecimal(&digiere(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hexadecimal(&digiere(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hexadecimal(&digiere(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(hexadecimal(&digiere(b"FAILED"))[..8].to_owned(), "8d33f306");
    }
}
