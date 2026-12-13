//! INIM deterministic CBOR — the ADR-003 profile.
//!
//! The same profile as the fork's control channel (`libi2pd_client/InimCbor`,
//! fork patch `0008`) and the stand client (`i2pd-fork/scripts/inimctl.py`):
//!
//! - RFC 8949 §4.2.1 core deterministic encoding: shortest form for every
//!   integer, length and count; definite lengths only;
//! - map keys are text strings only, unique, in the bytewise order of their
//!   encoded form (shorter keys first, then byte order);
//! - types: unsigned and negative integers, byte strings, UTF-8 text, arrays,
//!   maps, `false` / `true` / `null`; no tags, no floats, no `undefined`, no
//!   other simple values;
//! - nesting depth ≤ 8 (the top-level item is depth 1), ≤ 1 024 entries per
//!   container;
//! - the decoder accepts only input that is already in this form; it never
//!   normalises.
//!
//! Signatures over INIM structures cover `"INIM/<object>/<v>" || encode(value)`
//! (ADR-003); this crate provides only the encoding.

use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Maximum nesting depth; the top-level item is depth 1.
pub const MAX_DEPTH: usize = 8;
/// Maximum number of entries in one array or map.
pub const MAX_ITEMS: usize = 1024;

/// Why an input or a value is outside the profile. The `Display` strings keep
/// the keywords of `inimctl.py --selftest` so the vectors can be shared.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("empty input")]
    Empty,
    #[error("truncated input")]
    Truncated,
    #[error("trailing bytes after the item")]
    Trailing,
    #[error("non-shortest argument")]
    NonShortest,
    #[error("indefinite length")]
    Indefinite,
    #[error("reserved additional information")]
    Reserved,
    #[error("map keys out of order")]
    KeyOrder,
    #[error("duplicate map key")]
    DuplicateKey,
    #[error("map key is not a text string")]
    KeyNotText,
    #[error("tag is outside the profile")]
    Tag,
    #[error("float is outside the profile")]
    Float,
    #[error("undefined is outside the profile")]
    Undefined,
    #[error("simple value outside the profile")]
    Simple,
    #[error("invalid UTF-8 in a text string")]
    Utf8,
    #[error("nesting too deep")]
    TooDeep,
    #[error("too many entries in a container")]
    TooMany,
    #[error("length does not fit in memory")]
    TooLong,
}

/// Text map key, ordered as ADR-003 requires: shorter encoded form first, then
/// bytewise. For text keys of the profile the encoded form's order equals
/// (UTF-8 length, UTF-8 bytes).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key(pub String);

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.as_bytes().cmp(other.0.as_bytes()))
    }
}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl From<&str> for Key {
    fn from(s: &str) -> Self {
        Key(s.to_owned())
    }
}

/// A map in canonical key order.
pub type Map = BTreeMap<Key, Value>;

/// A value of the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Major type 0.
    Uint(u64),
    /// Major type 1: the value is `-1 - n`.
    Nint(u64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Value>),
    Map(Map),
    Bool(bool),
    Null,
}

impl Value {
    /// Builds a map from `(key, value)` pairs; later duplicates replace earlier ones.
    pub fn map<I, K>(entries: I) -> Value
    where
        I: IntoIterator<Item = (K, Value)>,
        K: Into<String>,
    {
        Value::Map(
            entries
                .into_iter()
                .map(|(k, v)| (Key(k.into()), v))
                .collect(),
        )
    }

    pub fn text(s: impl Into<String>) -> Value {
        Value::Text(s.into())
    }

    pub fn bytes(b: impl Into<Vec<u8>>) -> Value {
        Value::Bytes(b.into())
    }

    /// Signed integer helper (covers the whole `i64` range).
    pub fn int(i: i64) -> Value {
        if i >= 0 {
            Value::Uint(i as u64)
        } else {
            // -1 - i without overflow: !i == -1 - i for two's complement.
            Value::Nint(!i as u64)
        }
    }

    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Value::Map(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_uint(&self) -> Option<u64> {
        match self {
            Value::Uint(u) => Some(*u),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    /// Map lookup by key; `None` if this is not a map or the key is absent.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_map()?.get(&Key(key.to_owned()))
    }
}

fn head(out: &mut Vec<u8>, major: u8, arg: u64) {
    let m = major << 5;
    if arg < 24 {
        out.push(m | arg as u8);
    } else if arg <= 0xFF {
        out.push(m | 24);
        out.push(arg as u8);
    } else if arg <= 0xFFFF {
        out.push(m | 25);
        out.extend_from_slice(&(arg as u16).to_be_bytes());
    } else if arg <= 0xFFFF_FFFF {
        out.push(m | 26);
        out.extend_from_slice(&(arg as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&arg.to_be_bytes());
    }
}

fn enc(v: &Value, depth: usize, out: &mut Vec<u8>) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(Error::TooDeep);
    }
    match v {
        Value::Uint(u) => head(out, 0, *u),
        Value::Nint(n) => head(out, 1, *n),
        Value::Bytes(b) => {
            head(out, 2, b.len() as u64);
            out.extend_from_slice(b);
        }
        Value::Text(s) => {
            head(out, 3, s.len() as u64);
            out.extend_from_slice(s.as_bytes());
        }
        Value::Array(a) => {
            if a.len() > MAX_ITEMS {
                return Err(Error::TooMany);
            }
            head(out, 4, a.len() as u64);
            for x in a {
                enc(x, depth + 1, out)?;
            }
        }
        Value::Map(m) => {
            if m.len() > MAX_ITEMS {
                return Err(Error::TooMany);
            }
            head(out, 5, m.len() as u64);
            // BTreeMap<Key, _> iterates in canonical order already.
            for (k, x) in m {
                enc(&Value::Text(k.0.clone()), depth + 1, out)?;
                enc(x, depth + 1, out)?;
            }
        }
        Value::Bool(false) => out.push(0xF4),
        Value::Bool(true) => out.push(0xF5),
        Value::Null => out.push(0xF6),
    }
    Ok(())
}

/// Encodes a value in the profile. Fails only for depth or container size.
pub fn encode(v: &Value) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    enc(v, 1, &mut out)?;
    Ok(out)
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.b.len() - self.p < n {
            return Err(Error::Truncated);
        }
        let r = &self.b[self.p..self.p + n];
        self.p += n;
        Ok(r)
    }

    /// Returns (major, additional info, argument). For major 7 the argument is
    /// not read.
    fn head(&mut self) -> Result<(u8, u8, u64), Error> {
        let ib = self.take(1)?[0];
        let (major, info) = (ib >> 5, ib & 0x1F);
        if major == 7 {
            return Ok((major, info, 0));
        }
        let (n, min) = match info {
            0..=23 => return Ok((major, info, u64::from(info))),
            24 => (1, 24u64),
            25 => (2, 0x100),
            26 => (4, 0x1_0000),
            27 => (8, 0x1_0000_0000),
            31 => return Err(Error::Indefinite),
            _ => return Err(Error::Reserved),
        };
        let raw = self.take(n)?;
        let arg = raw.iter().fold(0u64, |a, &x| (a << 8) | u64::from(x));
        if arg < min {
            return Err(Error::NonShortest);
        }
        Ok((major, info, arg))
    }

    fn len(arg: u64) -> Result<usize, Error> {
        usize::try_from(arg).map_err(|_| Error::TooLong)
    }

    fn item(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        let (major, info, arg) = self.head()?;
        match major {
            0 => Ok(Value::Uint(arg)),
            1 => Ok(Value::Nint(arg)),
            2 => Ok(Value::Bytes(self.take(Self::len(arg)?)?.to_vec())),
            3 => {
                let raw = self.take(Self::len(arg)?)?;
                let s = std::str::from_utf8(raw).map_err(|_| Error::Utf8)?;
                Ok(Value::Text(s.to_owned()))
            }
            4 => {
                let n = Self::len(arg)?;
                if n > MAX_ITEMS {
                    return Err(Error::TooMany);
                }
                let mut a = Vec::with_capacity(n);
                for _ in 0..n {
                    a.push(self.item(depth + 1)?);
                }
                Ok(Value::Array(a))
            }
            5 => {
                let n = Self::len(arg)?;
                if n > MAX_ITEMS {
                    return Err(Error::TooMany);
                }
                let mut m = Map::new();
                let mut prev: Option<Key> = None;
                for _ in 0..n {
                    let k = match self.item(depth + 1)? {
                        Value::Text(s) => Key(s),
                        _ => return Err(Error::KeyNotText),
                    };
                    if let Some(p) = &prev {
                        match p.cmp(&k) {
                            Ordering::Less => {}
                            Ordering::Equal => return Err(Error::DuplicateKey),
                            Ordering::Greater => return Err(Error::KeyOrder),
                        }
                    }
                    let v = self.item(depth + 1)?;
                    prev = Some(k.clone());
                    m.insert(k, v);
                }
                Ok(Value::Map(m))
            }
            6 => Err(Error::Tag),
            7 => match info {
                20 => Ok(Value::Bool(false)),
                21 => Ok(Value::Bool(true)),
                22 => Ok(Value::Null),
                23 => Err(Error::Undefined),
                25..=27 => Err(Error::Float),
                31 => Err(Error::Indefinite),
                _ => Err(Error::Simple),
            },
            _ => unreachable!("major type is three bits"),
        }
    }
}

/// Decodes exactly one item that is already in the profile's canonical form.
pub fn decode(buf: &[u8]) -> Result<Value, Error> {
    if buf.is_empty() {
        return Err(Error::Empty);
    }
    let mut r = Reader { b: buf, p: 0 };
    let v = r.item(1)?;
    if r.p != buf.len() {
        return Err(Error::Trailing);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(s: &str) -> Vec<u8> {
        hex::decode(s).expect("test vector hex")
    }

    /// RFC 8949 Appendix A vectors and the encodings of inimctl.py --selftest.
    #[test]
    fn vectors_round_trip() {
        let vec: Vec<(Value, &str)> = vec![
            (Value::Uint(0), "00"),
            (Value::Uint(23), "17"),
            (Value::Uint(24), "1818"),
            (Value::Uint(100), "1864"),
            (Value::Uint(1000), "1903e8"),
            (Value::Uint(1_000_000), "1a000f4240"),
            (Value::Uint(1 << 32), "1b0000000100000000"),
            (Value::Uint(u64::MAX), "1bffffffffffffffff"),
            (Value::int(-1), "20"),
            (Value::int(-100), "3863"),
            (Value::Nint(u64::MAX), "3bffffffffffffffff"),
            (Value::bytes(vec![]), "40"),
            (Value::bytes(vec![1, 2, 3, 4]), "4401020304"),
            (Value::text(""), "60"),
            (Value::text("a"), "6161"),
            (Value::text("IETF"), "6449455446"),
            (Value::Array(vec![]), "80"),
            (
                Value::Array(vec![Value::Uint(1), Value::Uint(2), Value::Uint(3)]),
                "83010203",
            ),
            (Value::Map(Map::new()), "a0"),
            (Value::Bool(false), "f4"),
            (Value::Bool(true), "f5"),
            (Value::Null, "f6"),
            (
                Value::map([
                    ("b", Value::Uint(1)),
                    ("a", Value::Uint(2)),
                    ("aa", Value::Uint(3)),
                ]),
                "a3616102616201626161\
                 03",
            ),
            (
                Value::map([("t", Value::text("hello")), ("v", Value::Uint(1))]),
                "a261746568656c6c6f617601",
            ),
        ];
        for (v, hx) in vec {
            let e = encode(&v).expect("encode");
            assert_eq!(hex::encode(&e), hx, "{v:?}");
            let d = decode(&e).expect("decode");
            assert_eq!(d, v);
            assert_eq!(encode(&d).expect("re-encode"), e);
        }
    }

    /// The refusal cases of inimctl.py --selftest (= fork tests/test-cbor K1–K9).
    #[test]
    fn refusals() {
        let refuse: &[(&str, Error)] = &[
            ("1817", Error::NonShortest),
            ("190017", Error::NonShortest),
            ("1a0000ffff", Error::NonShortest),
            ("1b00000000ffffffff", Error::NonShortest),
            ("580161", Error::NonShortest),
            ("980100", Error::NonShortest),
            ("5f4101ff", Error::Indefinite),
            ("7f6161ff", Error::Indefinite),
            ("9f01ff", Error::Indefinite),
            ("bf616101ff", Error::Indefinite),
            ("a2616201616101", Error::KeyOrder),
            ("a262616101616201", Error::KeyOrder),
            ("a2616101616101", Error::DuplicateKey),
            ("a10101", Error::KeyNotText),
            ("c11a514b67b0", Error::Tag),
            ("f93c00", Error::Float),
            ("fa47c35000", Error::Float),
            ("fb3ff199999999999a", Error::Float),
            ("f7", Error::Undefined),
            ("f0", Error::Simple),
            ("f818", Error::Simple),
            ("62c0af", Error::Utf8),
            ("63eda080", Error::Utf8),
            ("64f4908080", Error::Utf8),
            ("61c3", Error::Utf8),
            ("61ff", Error::Utf8),
            ("818181818181818180", Error::TooDeep),
            ("0000", Error::Trailing),
            ("1a0000", Error::Truncated),
            ("6461", Error::Truncated),
            ("", Error::Empty),
            ("1c", Error::Reserved),
        ];
        for (hx, want) in refuse {
            assert_eq!(decode(&h(hx)), Err(want.clone()), "input {hx}");
        }
    }

    #[test]
    fn depth_eight_accepted_nine_refused() {
        let ok = decode(&h("8181818181818180")).expect("depth 8");
        let mut d = 0;
        let mut cur = &ok;
        while let Value::Array(a) = cur {
            d += 1;
            match a.first() {
                Some(x) => cur = x,
                None => break,
            }
        }
        assert_eq!(d, 8);
        let mut v = Value::Array(vec![]);
        for _ in 0..8 {
            v = Value::Array(vec![v]);
        }
        assert_eq!(encode(&v), Err(Error::TooDeep));
    }

    #[test]
    fn container_limit() {
        let mut big = vec![0x99, 0x04, 0x01];
        big.extend(std::iter::repeat_n(0u8, 1025));
        assert_eq!(decode(&big), Err(Error::TooMany));
        let v = Value::Array(vec![Value::Uint(0); MAX_ITEMS + 1]);
        assert_eq!(encode(&v), Err(Error::TooMany));
        let v = Value::Array(vec![Value::Uint(0); MAX_ITEMS]);
        assert!(decode(&encode(&v).expect("1024 entries")).is_ok());
    }

    #[test]
    fn int_helper_covers_i64() {
        assert_eq!(Value::int(i64::MIN), Value::Nint(i64::MAX as u64));
        assert_eq!(Value::int(i64::MAX), Value::Uint(i64::MAX as u64));
        assert_eq!(Value::int(0), Value::Uint(0));
    }

    #[test]
    fn key_order_is_length_first() {
        let m = Value::map([
            ("zz", Value::Null),
            ("b", Value::Null),
            ("a", Value::Null),
            ("é", Value::Null), // 2 UTF-8 bytes: sorts with the 2-byte keys
        ]);
        let e = encode(&m).expect("encode");
        // a, b, then the 2-byte keys in byte order: "zz" (7a7a) < "é" (c3a9).
        assert_eq!(hex::encode(&e), "a46161f66162f6627a7af662c3a9f6");
        assert_eq!(decode(&e).expect("decode"), m);
    }
}
