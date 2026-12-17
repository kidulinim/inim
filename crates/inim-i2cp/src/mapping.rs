//! I2P Mapping: 2-byte size, then `len key '=' len value ';'` per entry.
//! Written in key order (the I2P rule for signed mappings); keys and values
//! are 1 … 255 bytes of UTF-8 without `=` or `;` in keys.

use std::collections::BTreeMap;

use crate::Error;

/// Encodes a mapping, size prefix included.
pub fn encode(m: &BTreeMap<String, String>) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    for (k, v) in m {
        if k.is_empty() || k.len() > 255 || v.len() > 255 {
            return Err(Error::TooLarge("mapping key or value"));
        }
        if k.contains(['=', ';']) || v.contains(';') {
            return Err(Error::Malformed("mapping key or value contains '=' or ';'"));
        }
        body.push(k.len() as u8);
        body.extend_from_slice(k.as_bytes());
        body.push(b'=');
        body.push(v.len() as u8);
        body.extend_from_slice(v.as_bytes());
        body.push(b';');
    }
    let n = u16::try_from(body.len()).map_err(|_| Error::TooLarge("mapping"))?;
    let mut out = Vec::with_capacity(body.len() + 2);
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Decodes a mapping at the start of `buf`; returns it and the bytes used.
pub fn decode(buf: &[u8]) -> Result<(BTreeMap<String, String>, usize), Error> {
    if buf.len() < 2 {
        return Err(Error::Malformed("mapping size"));
    }
    let n = u16::from_be_bytes([buf[0], buf[1]]) as usize;
    let body = buf
        .get(2..2 + n)
        .ok_or(Error::Malformed("mapping truncated"))?;
    let mut m = BTreeMap::new();
    let mut p = 0;
    let s = |p: &mut usize| -> Result<String, Error> {
        let l = *body.get(*p).ok_or(Error::Malformed("mapping entry"))? as usize;
        let b = body
            .get(*p + 1..*p + 1 + l)
            .ok_or(Error::Malformed("mapping entry"))?;
        *p += 1 + l;
        String::from_utf8(b.to_vec()).map_err(|_| Error::Malformed("mapping UTF-8"))
    };
    while p < body.len() {
        let k = s(&mut p)?;
        if body.get(p) != Some(&b'=') {
            return Err(Error::Malformed("mapping '='"));
        }
        p += 1;
        let v = s(&mut p)?;
        if body.get(p) != Some(&b';') {
            return Err(Error::Malformed("mapping ';'"));
        }
        p += 1;
        if m.insert(k, v).is_some() {
            return Err(Error::Malformed("mapping duplicate key"));
        }
    }
    Ok((m, 2 + n))
}

/// Builds a mapping from `key=value` pairs.
pub fn from_pairs<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> BTreeMap<String, String> {
    pairs
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_bytes_as_the_stand_helper() {
        // e1-keyhelper build-session writes [len]key[=][len]value[;] per pair
        let m = from_pairs([("i2cp.dontPublishLeaseSet", "true")]);
        let e = encode(&m).expect("encode");
        let mut want = vec![0, 32, 24];
        want.extend_from_slice(b"i2cp.dontPublishLeaseSet=\x04true;");
        assert_eq!(e, want);
        assert_eq!(decode(&e).expect("decode"), (m, e.len()));
    }

    #[test]
    fn sorted_and_refusals() {
        let m = from_pairs([("b", "1"), ("a", "2")]);
        let e = encode(&m).expect("encode");
        assert_eq!(&e[2..], b"\x01a=\x012;\x01b=\x011;");
        assert!(encode(&from_pairs([("a=b", "1")])).is_err());
        assert!(encode(&from_pairs([("a", "1;")])).is_err());
        assert!(encode(&from_pairs([("", "1")])).is_err());
        assert!(decode(&[0, 5, 1, b'a', b'=', 1]).is_err());
        assert!(decode(&[0, 4, 1, b'a', b'x', 0]).is_err());
    }
}
