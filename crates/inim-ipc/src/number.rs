//! Numbers in parameters. JSON sets them no bound, and much of what reads it
//! keeps them as doubles, where from 2^53 on two numbers can be one (RFC 7493
//! §2.2). So the largest here is the last one before that, and nobody has to
//! fear for a sum. `1.0` and `1e3` are whole numbers, as JSON Schema has it.

use std::fmt;

use serde::Deserializer;
use serde::de::{Error, Unexpected, Visitor};

/// The largest number a parameter can be.
pub const MAX_NUMBER: u64 = (1 << 53) - 1;

/// What a number is kept as; one that is more than it holds is as much as it
/// holds.
pub trait Fits {
    fn fit(n: u64) -> Self;
}

impl Fits for u32 {
    fn fit(n: u64) -> u32 {
        u32::try_from(n).unwrap_or(u32::MAX)
    }
}

impl Fits for u64 {
    fn fit(n: u64) -> u64 {
        n
    }
}

impl Fits for i64 {
    fn fit(n: u64) -> i64 {
        // none is larger than MAX_NUMBER
        n as i64
    }
}

/// `true`: one that is larger counts as the largest.
struct Whole(bool);

impl<'de> Visitor<'de> for Whole {
    type Value = Option<u64>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a whole number from 0 to {MAX_NUMBER}")
    }

    fn visit_unit<E: Error>(self) -> Result<Option<u64>, E> {
        Ok(None)
    }

    fn visit_u64<E: Error>(self, n: u64) -> Result<Option<u64>, E> {
        if n <= MAX_NUMBER || self.0 {
            return Ok(Some(n.min(MAX_NUMBER)));
        }
        Err(E::invalid_value(Unexpected::Unsigned(n), &self))
    }

    fn visit_i64<E: Error>(self, n: i64) -> Result<Option<u64>, E> {
        match u64::try_from(n) {
            Ok(n) => self.visit_u64(n),
            Err(_) => Err(E::invalid_value(Unexpected::Signed(n), &self)),
        }
    }

    fn visit_f64<E: Error>(self, n: f64) -> Result<Option<u64>, E> {
        let top = MAX_NUMBER as f64;
        if n.fract() == 0.0 && n >= 0.0 && (n <= top || self.0) {
            return Ok(Some(n.min(top) as u64));
        }
        Err(E::invalid_value(Unexpected::Float(n), &self))
    }
}

/// A number, or null.
pub fn maybe<'de, D: Deserializer<'de>, T: Fits>(d: D) -> Result<Option<T>, D::Error> {
    Ok(d.deserialize_any(Whole(false))?.map(T::fit))
}

/// A place in the log of events. One beyond all there can be is as good as any
/// other the log never gave: the answer starts over (row EL7).
pub fn place<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let any = Whole(true);
    d.deserialize_any(any)?
        .ok_or_else(|| D::Error::invalid_type(Unexpected::Unit, &Whole(true)))
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize, PartialEq)]
    struct Some {
        #[serde(default, deserialize_with = "maybe")]
        a: Option<u64>,
        #[serde(default, deserialize_with = "maybe")]
        b: Option<u32>,
        #[serde(default, deserialize_with = "maybe")]
        c: Option<i64>,
        #[serde(default, deserialize_with = "place")]
        since: u64,
    }

    /// SF5: which numbers a parameter can be.
    #[test]
    fn sf5_numbers() {
        let read = |s: &str| serde_json::from_str::<Some>(s);
        for (is, a) in [
            ("0", 0),
            ("1", 1),
            ("1.0", 1),
            ("1e3", 1_000),
            ("9007199254740991", MAX_NUMBER),
        ] {
            let got = read(&format!(r#"{{"a": {is}}}"#)).expect(is);
            assert_eq!((got.a, got.b, got.since), (Some(a), None, 0), "{is}");
        }
        for not in [
            "-1",
            "0.5",
            "9007199254740992",
            "18446744073709551616",
            "1e300",
            "-1e3",
            r#""1""#,
            "true",
            "[]",
        ] {
            for f in ["a", "b", "c"] {
                let e = read(&format!(r#"{{"{f}": {not}}}"#)).expect_err(not);
                assert!(e.to_string().contains("a whole number from 0 to"), "{e}");
            }
        }
        assert_eq!(read(r#"{"a": null, "b": null}"#).expect("none").a, None);
        let got = read(r#"{"b": 4294967296, "c": 5}"#).expect("as much as fits");
        assert_eq!((got.b, got.c), (Some(u32::MAX), Some(5)));
        for far in [
            "9007199254740991",
            "9007199254740992",
            "18446744073709551615",
            "1e300",
        ] {
            let got = read(&format!(r#"{{"since": {far}}}"#)).expect(far);
            assert_eq!(got.since, MAX_NUMBER, "{far}");
        }
        for not in ["null", "-1", "0.5", r#""1""#] {
            assert!(read(&format!(r#"{{"since": {not}}}"#)).is_err(), "{not}");
        }
    }
}
