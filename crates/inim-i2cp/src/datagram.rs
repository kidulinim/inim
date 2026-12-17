//! Datagram2 (protocol 19) and Datagram3 (protocol 20) in the I2CP gzip
//! frame, as `f9-datagrams.md` §3 requires: one gzip member, FLG = 0,
//! nothing after it; ports in MTIME (bytes 4–7), protocol in OS (byte 9).
//!
//! The writer uses stored deflate blocks (MLS ciphertext does not
//! compress). The reader accepts stored blocks only: INIM reads datagrams
//! from INIM peers, which write them this way; anything else is refused
//! rather than decoded by a second inflater (U4 in `f9-datagrams.md`).

use crate::Error;
use crate::base::crc32;
use crate::keys::{DEST_LEN, Destination, LocalKeys, SIG_LEN};

pub const PROTOCOL_DATAGRAM2: u8 = 19;
pub const PROTOCOL_DATAGRAM3: u8 = 20;
/// Largest inflated datagram the router's F-9 check accepts.
pub const MAX_INFLATED: usize = 64 * 1024;

const FLAG_OPTIONS: u8 = 0x10;
const FLAG_OFFLINE: u8 = 0x20;

/// Wraps `data` into the gzip frame of one I2CP payload.
pub fn gzip_wrap(protocol: u8, src_port: u16, dst_port: u16, data: &[u8]) -> Vec<u8> {
    let blocks = data.len().div_ceil(65_535).max(1);
    let mut out = Vec::with_capacity(10 + data.len() + 5 * blocks + 8);
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0]);
    out.extend_from_slice(&src_port.to_be_bytes());
    out.extend_from_slice(&dst_port.to_be_bytes());
    out.push(0); // XFL
    out.push(protocol); // OS
    let mut chunks: Vec<&[u8]> = data.chunks(65_535).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let last = chunks.len() - 1;
    for (i, c) in chunks.iter().enumerate() {
        out.push(u8::from(i == last)); // BFINAL, BTYPE 00
        let n = c.len() as u16;
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&(!n).to_le_bytes());
        out.extend_from_slice(c);
    }
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

/// One I2CP payload, unwrapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwrapped {
    pub protocol: u8,
    pub src_port: u16,
    pub dst_port: u16,
    pub data: Vec<u8>,
}

/// Reverses [`gzip_wrap`]; refuses any other gzip form.
pub fn gzip_unwrap(p: &[u8]) -> Result<Unwrapped, Error> {
    if p.len() < 18 || p[..4] != [0x1f, 0x8b, 8, 0] {
        return Err(Error::Malformed("gzip header (one member, FLG = 0)"));
    }
    let src_port = u16::from_be_bytes([p[4], p[5]]);
    let dst_port = u16::from_be_bytes([p[6], p[7]]);
    let protocol = p[9];
    let mut at = 10;
    let mut data = Vec::new();
    loop {
        let h = *p.get(at).ok_or(Error::Malformed("deflate block"))?;
        if h & 0x06 != 0 {
            return Err(Error::Unsupported(
                "compressed deflate block (INIM writes stored blocks)",
            ));
        }
        if h & !0x07 != 0 {
            return Err(Error::Malformed("stored block header padding"));
        }
        let l = p
            .get(at + 1..at + 5)
            .ok_or(Error::Malformed("stored block length"))?;
        let n = u16::from_le_bytes([l[0], l[1]]);
        if !n != u16::from_le_bytes([l[2], l[3]]) {
            return Err(Error::Malformed("stored block NLEN"));
        }
        let c = p
            .get(at + 5..at + 5 + n as usize)
            .ok_or(Error::Malformed("stored block data"))?;
        if data.len() + c.len() > MAX_INFLATED {
            return Err(Error::TooLarge("datagram over 64 KiB"));
        }
        data.extend_from_slice(c);
        at += 5 + n as usize;
        if h & 1 == 1 {
            break;
        }
    }
    let t = p.get(at..at + 8).ok_or(Error::Malformed("gzip trailer"))?;
    if p.len() != at + 8 {
        return Err(Error::Malformed("bytes after the gzip member"));
    }
    if u32::from_le_bytes([t[0], t[1], t[2], t[3]]) != crc32(&data) {
        return Err(Error::Malformed("gzip CRC32"));
    }
    if u32::from_le_bytes([t[4], t[5], t[6], t[7]]) as usize != data.len() {
        return Err(Error::Malformed("gzip ISIZE"));
    }
    Ok(Unwrapped {
        protocol,
        src_port,
        dst_port,
        data,
    })
}

/// Datagram2: the sender's Destination, flags (version 2), payload, and the
/// sender's signature over the **target's** identity hash ‖ flags ‖ payload.
pub fn datagram2(from: &LocalKeys, target_hash: &[u8; 32], payload: &[u8]) -> Vec<u8> {
    let flags = [0u8, 2];
    let mut signed = Vec::with_capacity(34 + payload.len());
    signed.extend_from_slice(target_hash);
    signed.extend_from_slice(&flags);
    signed.extend_from_slice(payload);
    let sig = from.sign(&signed);
    let mut d = Vec::with_capacity(DEST_LEN + 2 + payload.len() + SIG_LEN);
    d.extend_from_slice(from.destination().as_bytes());
    d.extend_from_slice(&flags);
    d.extend_from_slice(payload);
    d.extend_from_slice(&sig);
    d
}

/// Datagram3: the sender's identity hash, flags (version 3), payload.
pub fn datagram3(from_hash: &[u8; 32], payload: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(34 + payload.len());
    d.extend_from_slice(from_hash);
    d.extend_from_slice(&[0, 3]);
    d.extend_from_slice(payload);
    d
}

/// A received datagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
    /// Datagram2 with a signature this client verified over its own hash.
    Datagram2 { from: Destination, payload: Vec<u8> },
    /// Datagram3: `from_hash` is router-proven only on a session with
    /// `inim.requireDatagramSender=true` (F-9).
    Datagram3 {
        from_hash: [u8; 32],
        payload: Vec<u8>,
    },
}

/// Parses the unwrapped data of protocol 19 or 20. A Datagram2 signature is
/// verified over `own_hash` (the receiving Destination); options and
/// offline signatures are not used by INIM and are refused.
pub fn parse(protocol: u8, data: &[u8], own_hash: &[u8; 32]) -> Result<Received, Error> {
    match protocol {
        PROTOCOL_DATAGRAM2 => {
            let from = Destination::parse(data)?;
            let f = data
                .get(DEST_LEN..DEST_LEN + 2)
                .ok_or(Error::Malformed("Datagram2 flags"))?;
            check_flags(f, 2)?;
            if data.len() < DEST_LEN + 2 + SIG_LEN {
                return Err(Error::Malformed("Datagram2 too short"));
            }
            let payload = &data[DEST_LEN + 2..data.len() - SIG_LEN];
            let mut sig = [0u8; SIG_LEN];
            sig.copy_from_slice(&data[data.len() - SIG_LEN..]);
            let mut signed = Vec::with_capacity(34 + payload.len());
            signed.extend_from_slice(own_hash);
            signed.extend_from_slice(f);
            signed.extend_from_slice(payload);
            if !from.verify(&signed, &sig) {
                return Err(Error::Malformed("Datagram2 signature"));
            }
            Ok(Received::Datagram2 {
                from,
                payload: payload.to_vec(),
            })
        }
        PROTOCOL_DATAGRAM3 => {
            let h = data
                .get(..32)
                .ok_or(Error::Malformed("Datagram3 too short"))?;
            check_flags(
                data.get(32..34)
                    .ok_or(Error::Malformed("Datagram3 flags"))?,
                3,
            )?;
            let mut from_hash = [0u8; 32];
            from_hash.copy_from_slice(h);
            Ok(Received::Datagram3 {
                from_hash,
                payload: data[34..].to_vec(),
            })
        }
        _ => Err(Error::Unsupported("protocol other than 19 or 20")),
    }
}

fn check_flags(f: &[u8], version: u8) -> Result<(), Error> {
    if f[0] != 0 || f[1] & 0x0F != version {
        return Err(Error::Malformed("datagram flags or version"));
    }
    if f[1] & (FLAG_OPTIONS | FLAG_OFFLINE) != 0 {
        return Err(Error::Unsupported("datagram options or offline signature"));
    }
    if f[1] & 0xC0 != 0 {
        return Err(Error::Malformed("datagram reserved flags"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_round_trip_sizes() {
        for n in [0usize, 1, 1000, 65_535, 65_536, MAX_INFLATED] {
            let data: Vec<u8> = (0..n).map(|i| (i * 31) as u8).collect();
            let g = gzip_wrap(19, 1, 2, &data);
            assert_eq!(g[3], 0);
            assert_eq!(g[9], 19);
            assert_eq!(
                gzip_unwrap(&g).expect("unwrap"),
                Unwrapped {
                    protocol: 19,
                    src_port: 1,
                    dst_port: 2,
                    data
                }
            );
        }
    }

    #[test]
    fn gzip_reader_refusals() {
        let g = gzip_wrap(20, 0, 0, b"hello");
        let mut t = g.clone();
        t.push(0);
        assert!(gzip_unwrap(&t).is_err(), "trailing byte");
        let mut t = g.clone();
        t[3] = 8;
        assert!(gzip_unwrap(&t).is_err(), "FNAME flag");
        let mut t = g.clone();
        let l = t.len();
        t[l - 8] ^= 1;
        assert!(gzip_unwrap(&t).is_err(), "CRC");
        let mut t = g.clone();
        t[l - 4] ^= 1;
        assert!(gzip_unwrap(&t).is_err(), "ISIZE");
        let mut t = g.clone();
        t[13] ^= 1;
        assert!(gzip_unwrap(&t).is_err(), "NLEN");
        let mut t = g.clone();
        t[10] = 0x03; // fixed Huffman
        assert!(matches!(gzip_unwrap(&t), Err(Error::Unsupported(_))));
        assert!(gzip_unwrap(&g[..g.len() - 1]).is_err());
        let too_big = gzip_wrap(19, 0, 0, &vec![0; MAX_INFLATED + 1]);
        assert!(matches!(gzip_unwrap(&too_big), Err(Error::TooLarge(_))));
    }

    #[test]
    fn python_gzip_stored_member_decodes() {
        // python3: gzip.compress(b"F4-x", mtime=0, compresslevel=0), bytes 4-7
        // zero and OS = 18 (as the stand writes); XFL 4 is accepted
        let g = hex::decode("1f8b0800000000000412010400fbff46342d785036adc204000000").expect("hex");
        let u = gzip_unwrap(&g).expect("unwrap");
        assert_eq!((u.protocol, &u.data[..]), (18, &b"F4-x"[..]));
        // the stand's default gzip.compress (fixed Huffman) is refused, not inflated
        let g = hex::decode("1f8b08000000000002ff7333d1ad00005036adc204000000").expect("hex");
        assert!(matches!(gzip_unwrap(&g), Err(Error::Unsupported(_))));
    }

    #[test]
    fn datagram2_signed_over_target() {
        let a = LocalKeys::from_parts(&[1; 32], &[2; 32], &[3; 32]);
        let b = LocalKeys::from_parts(&[4; 32], &[5; 32], &[6; 32]);
        let bh = b.destination().ident_hash();
        let d = datagram2(&a, &bh, b"msg");
        assert_eq!(
            parse(PROTOCOL_DATAGRAM2, &d, &bh).expect("parse"),
            Received::Datagram2 {
                from: a.destination().clone(),
                payload: b"msg".to_vec()
            }
        );
        // replayed to another Destination: the signature does not hold
        assert!(parse(PROTOCOL_DATAGRAM2, &d, &a.destination().ident_hash()).is_err());
        let mut t = d.clone();
        t[DEST_LEN + 2] ^= 1;
        assert!(parse(PROTOCOL_DATAGRAM2, &t, &bh).is_err());
        let mut t = d.clone();
        t[DEST_LEN + 1] = 0x12;
        assert!(matches!(
            parse(PROTOCOL_DATAGRAM2, &t, &bh),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn datagram3_layout() {
        let d = datagram3(&[7; 32], b"x");
        assert_eq!(&d[32..34], &[0, 3]);
        assert_eq!(
            parse(PROTOCOL_DATAGRAM3, &d, &[0; 32]).expect("parse"),
            Received::Datagram3 {
                from_hash: [7; 32],
                payload: b"x".to_vec()
            }
        );
        let mut t = d.clone();
        t[33] = 2;
        assert!(parse(PROTOCOL_DATAGRAM3, &t, &[0; 32]).is_err());
        assert!(parse(PROTOCOL_DATAGRAM3, &d[..33], &[0; 32]).is_err());
        assert!(parse(18, &d, &[0; 32]).is_err());
    }
}
