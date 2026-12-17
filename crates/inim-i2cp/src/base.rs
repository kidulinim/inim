//! I2P text encodings: base64 with the I2P alphabet, lower-case base32
//! without padding (b32 and b33 addresses), and CRC-32 (b33 checksum, gzip).

use crate::Error;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-~";
const B32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Base64 with the I2P alphabet (`-` and `~` for `+` and `/`), padded.
pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Decodes I2P base64; padding optional, nothing else tolerated.
pub fn b64_decode(s: &str) -> Result<Vec<u8>, Error> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = B64
            .iter()
            .position(|&x| x == c)
            .ok_or(Error::Malformed("base64 character"))?;
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if bits >= 6 || (acc & ((1 << bits) - 1)) != 0 {
        return Err(Error::Malformed("base64 length or trailing bits"));
    }
    Ok(out)
}

/// Lower-case base32 of I2P, no padding.
pub fn b32_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 8).div_ceil(5));
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in data {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Decodes base32 of I2P (case-insensitive, no padding).
pub fn b32_decode(s: &str) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(s.len() * 5 / 8);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let c = c.to_ascii_lowercase();
        let v = B32
            .iter()
            .position(|&x| x == c)
            .ok_or(Error::Malformed("base32 character"))?;
        acc = (acc << 5) | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if bits >= 5 || (acc & ((1 << bits) - 1)) != 0 {
        return Err(Error::Malformed("base32 length or trailing bits"));
    }
    Ok(out)
}

/// CRC-32 (IEEE 802.3, reflected, as zlib's `crc32`).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// `<base32 of the hash>.b32.i2p`.
pub fn b32_address(ident_hash: &[u8; 32]) -> String {
    format!("{}.b32.i2p", b32_encode(ident_hash))
}

/// b33 flag: the LeaseSet needs per-client authorisation.
pub const B33_CLIENT_AUTH: u8 = 0x04;
/// b33 flag: two-byte signature types (never used by INIM).
pub const B33_TWO_BYTE_SIGTYPES: u8 = 0x01;

/// The b33 form of a blinded address (`BlindedPublicKey::ToB33`): flags,
/// signature type, blinded signature type, the 32-byte signing key; the
/// CRC-32 of the key XORed little-endian into the first three bytes.
pub fn b33_encode(flags: u8, sig_type: u8, blinded_sig_type: u8, key: &[u8; 32]) -> String {
    let mut addr = [0u8; 35];
    addr[0] = flags;
    addr[1] = sig_type;
    addr[2] = blinded_sig_type;
    addr[3..].copy_from_slice(key);
    let c = crc32(key).to_le_bytes();
    addr[0] ^= c[0];
    addr[1] ^= c[1];
    addr[2] ^= c[2];
    b32_encode(&addr)
}

/// A decoded b33 address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct B33 {
    pub flags: u8,
    pub sig_type: u8,
    pub blinded_sig_type: u8,
    pub key: [u8; 32],
}

/// Decodes `b33` (with or without `.b32.i2p`); only one-byte signature
/// types and 32-byte keys (Ed25519 / RedDSA), as every INIM Destination.
pub fn b33_decode(s: &str) -> Result<B33, Error> {
    let s = s.strip_suffix(".b32.i2p").unwrap_or(s);
    let mut addr = b32_decode(s)?;
    if addr.len() != 35 {
        return Err(Error::Malformed("b33 length"));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&addr[3..]);
    let c = crc32(&key).to_le_bytes();
    addr[0] ^= c[0];
    addr[1] ^= c[1];
    addr[2] ^= c[2];
    if addr[0] & B33_TWO_BYTE_SIGTYPES != 0 {
        return Err(Error::Unsupported("b33 with two-byte signature types"));
    }
    Ok(B33 {
        flags: addr[0],
        sig_type: addr[1],
        blinded_sig_type: addr[2],
        key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_round_trip_and_alphabet() {
        for n in 0..40usize {
            let data: Vec<u8> = (0..n).map(|i| (i * 37 + 250) as u8).collect();
            let s = b64_encode(&data);
            assert_eq!(b64_decode(&s).expect("decode"), data);
        }
        assert_eq!(b64_encode(&[0xfb, 0xff]), "-~8=");
        assert!(b64_decode("ab+c").is_err());
    }

    #[test]
    fn b32_round_trip() {
        for n in 0..40usize {
            let data: Vec<u8> = (0..n).map(|i| (i * 91 + 7) as u8).collect();
            assert_eq!(b32_decode(&b32_encode(&data)).expect("decode"), data);
        }
        // RFC 4648 vector, lower case, no padding
        assert_eq!(b32_encode(b"foobar"), "mzxw6ytboi");
    }

    #[test]
    fn crc32_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn b33_round_trip() {
        let key = [0x5au8; 32];
        let s = b33_encode(B33_CLIENT_AUTH, 7, 11, &key);
        assert_eq!(s.len(), 56);
        let d = b33_decode(&format!("{s}.b32.i2p")).expect("b33");
        assert_eq!(
            d,
            B33 {
                flags: B33_CLIENT_AUTH,
                sig_type: 7,
                blinded_sig_type: 11,
                key
            }
        );
    }
}
