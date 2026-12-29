//! What a stream of the stream plane begins with (spec §7.11 "Streams",
//! ADR-026), what a listed folder looks like in one, and `inim.stream.key.v1`,
//! by which two contacts give each other the keys of that plane.
//!
//! A header is a length (`u16`, big-endian, 1 to 1 024) and a CBOR map
//! ([`header`], [`take`]). The opener of a stream sends a [`Request`], the
//! other side an [`Answer`]; one with [`Status::Waiting`] is followed by
//! another. Then come the bytes. The entries of a folder have the form of a
//! header, too, one after the other ([`Entry`], [`Listing`]): an array of the
//! CBOR profile ends at 1 024 items.

use inim_cbor::{Key, Map, Value};

use crate::WireError;
use crate::body::id16;
use crate::contact::{
    CONTACT_VERSION, ContactError, Fields, Npub, payload_content, payload_value, put,
};

/// Version of the headers (`v`).
pub const STREAM_VERSION: u64 = 1;
/// Largest map in a header, bytes.
pub const MAX_HEADER: usize = 1024;
/// Names in a path below the folder, and bytes of a name.
pub const MAX_DEPTH: usize = 32;
pub const MAX_NAME: usize = 255;
/// Entries of one listed folder.
pub const MAX_ENTRIES: usize = 10_000;
/// The largest number in a header and in a stream key: beyond it JSON has no
/// whole numbers, and one more always fits.
pub const MAX_NUMBER: u64 = (1 << 53) - 1;
/// `d` tag of the message with a stream key.
pub const D_TAG_STREAM_KEY: &str = "inim.stream.key.v1";

type Result<T> = std::result::Result<T, WireError>;

fn header(m: Map) -> Result<Vec<u8>> {
    if m.values().any(|v| v.as_uint() > Some(MAX_NUMBER)) {
        return Err(WireError::Shape("number"));
    }
    let map = inim_cbor::encode(&Value::Map(m))?;
    if map.len() > MAX_HEADER {
        return Err(WireError::TooLong(map.len()));
    }
    let n = u16::try_from(map.len()).map_err(|_| WireError::TooLong(map.len()))?;
    Ok([&n.to_be_bytes()[..], &map].concat())
}

/// The first header in `buf` without its length, and what follows it; `None`
/// if more has to be read first. A length that cannot be is refused at once.
pub fn take(buf: &[u8]) -> Result<Option<(&[u8], &[u8])>> {
    let Some((n, rest)) = buf.split_first_chunk::<2>() else {
        return Ok(None);
    };
    let n = usize::from(u16::from_be_bytes(*n));
    if n == 0 {
        return Err(WireError::Shape("empty header"));
    }
    if n > MAX_HEADER {
        return Err(WireError::TooLong(n));
    }
    Ok(rest.split_at_checked(n))
}

/// The map of a header. Its version is looked at before anything else, so that
/// a later one is told apart from a faulty one.
fn map_of(map: &[u8]) -> Result<Map> {
    let Value::Map(m) = inim_cbor::decode(map)? else {
        return Err(WireError::Shape("not a map"));
    };
    match uint(&m, "v")? {
        STREAM_VERSION => Ok(m),
        v => Err(WireError::ProtocolMismatch(v)),
    }
}

fn uint(m: &Map, k: &'static str) -> Result<u64> {
    let v = m.get(&Key::from(k)).and_then(Value::as_uint);
    v.filter(|v| *v <= MAX_NUMBER).ok_or(WireError::Shape(k))
}

/// Exactly these keys, and `v`.
fn only(m: &Map, keys: &[&str]) -> Result<()> {
    let all = keys.iter().all(|k| m.contains_key(&Key::from(*k)));
    if all && m.len() == keys.len() + 1 {
        Ok(())
    } else {
        Err(WireError::Shape("keys"))
    }
}

/// Whether this can be the name of a file or folder in a path: 1 to 255 bytes,
/// no separator of any system, no control character, not `.` or `..`. It may
/// still hold what does not show, such as U+202E: that is for whoever shows it.
/// Whoever opens the file has more to look at (spec §6.12).
#[must_use]
pub fn is_name(n: &str) -> bool {
    (1..=MAX_NAME).contains(&n.len())
        && n != "."
        && n != ".."
        && !n.chars().any(|c| matches!(c, '/' | '\\') || c.is_control())
}

/// What the opener of a stream wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// `t` 1 `{v, t, o, f}`: the ciphertext of an offered file from byte
    /// `from` on. From its very end there are 0 bytes; from beyond it the
    /// request is refused.
    File { offer: [u8; 16], from: u64 },
    /// `t` 2 `{v, t, i}`: a service, bytes both ways.
    Service { service: [u8; 16] },
    /// `t` 5 `{v, t, i, p, f}`: something in an offered folder, or the offered
    /// text; `path` from its root, empty for itself.
    Item {
        service: [u8; 16],
        path: Vec<String>,
        from: u64,
    },
}

impl Request {
    /// With its length, as it is written on the stream.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(STREAM_VERSION));
        match self {
            Request::File { offer, from } => {
                put(&mut m, "t", Value::Uint(1));
                put(&mut m, "o", Value::Bytes(offer.to_vec()));
                put(&mut m, "f", Value::Uint(*from));
            }
            Request::Service { service } => {
                put(&mut m, "t", Value::Uint(2));
                put(&mut m, "i", Value::Bytes(service.to_vec()));
            }
            Request::Item {
                service,
                path,
                from,
            } => {
                check_path(path)?;
                put(&mut m, "t", Value::Uint(5));
                put(&mut m, "i", Value::Bytes(service.to_vec()));
                let p = path.iter().cloned().map(Value::Text).collect();
                put(&mut m, "p", Value::Array(p));
                put(&mut m, "f", Value::Uint(*from));
            }
        }
        header(m)
    }

    /// From what [`take`] gives. [`WireError::ProtocolMismatch`] is answered
    /// with [`Status::Version`], anything else with [`Status::Refused`].
    pub fn decode(map: &[u8]) -> Result<Request> {
        let m = map_of(map)?;
        match uint(&m, "t")? {
            1 => {
                only(&m, &["t", "o", "f"])?;
                Ok(Request::File {
                    offer: id16(&m, "o")?,
                    from: uint(&m, "f")?,
                })
            }
            2 => {
                only(&m, &["t", "i"])?;
                Ok(Request::Service {
                    service: id16(&m, "i")?,
                })
            }
            5 => {
                only(&m, &["t", "i", "p", "f"])?;
                let p = m.get(&Key::from("p")).and_then(Value::as_array);
                let path = p.ok_or(WireError::Shape("p"))?.iter();
                let path = path.map(|n| n.as_text().map(str::to_owned));
                let path = path
                    .collect::<Option<Vec<_>>>()
                    .ok_or(WireError::Shape("p"))?;
                check_path(&path)?;
                Ok(Request::Item {
                    service: id16(&m, "i")?,
                    path,
                    from: uint(&m, "f")?,
                })
            }
            t => Err(WireError::UnknownType(t)),
        }
    }
}

fn check_path(path: &[String]) -> Result<()> {
    if path.len() <= MAX_DEPTH && path.iter().all(|n| is_name(n)) {
        Ok(())
    } else {
        Err(WireError::Shape("p"))
    }
}

/// `s` of an answer other than 0 (ADR-026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    /// No right, unknown, removed, switched off, an unknown type: all the same
    /// to whoever asks.
    Refused = 1,
    /// The host is being asked. Another answer follows.
    Waiting = 2,
    /// The offer is over.
    Gone = 3,
    /// A limit is reached.
    Busy = 4,
    /// What is behind it does not answer.
    Unavailable = 5,
    /// The header was of another version.
    Version = 6,
}

impl Status {
    const ALL: [Status; 6] = [
        Status::Refused,
        Status::Waiting,
        Status::Gone,
        Status::Busy,
        Status::Unavailable,
        Status::Version,
    ];
}

/// What the other side says to a [`Request`]. Where a number of bytes is said
/// and the stream ends before them, it was broken off, whatever way it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// `{v, s}`, `s` not 0.
    No(Status),
    /// To a file, `{v, s, l}`: so many bytes follow.
    File { bytes: u64 },
    /// To a service, `{v, s}`: its bytes follow.
    Service,
    /// To an item, `{v, s, k, l}`, `k` 0: so many bytes of a file follow.
    ItemFile { bytes: u64 },
    /// `k` 1: so many bytes of [`Entry`]s follow.
    ItemFolder { bytes: u64 },
}

impl Answer {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(STREAM_VERSION));
        let (s, k, l) = match *self {
            Answer::No(s) => (s as u64, None, None),
            Answer::File { bytes } => (0, None, Some(bytes)),
            Answer::Service => (0, None, None),
            Answer::ItemFile { bytes } => (0, Some(0), Some(bytes)),
            Answer::ItemFolder { bytes } => (0, Some(1), Some(bytes)),
        };
        put(&mut m, "s", Value::Uint(s));
        for (key, v) in [("k", k), ("l", l)] {
            if let Some(v) = v {
                put(&mut m, key, Value::Uint(v));
            }
        }
        header(m)
    }

    /// The answer to `request`, from what [`take`] gives.
    pub fn decode(map: &[u8], request: &Request) -> Result<Answer> {
        let m = map_of(map)?;
        let s = uint(&m, "s")?;
        if s != 0 {
            only(&m, &["s"])?;
            let status = Status::ALL.into_iter().find(|x| *x as u64 == s);
            return status.map(Answer::No).ok_or(WireError::Shape("s"));
        }
        match request {
            Request::File { .. } => {
                only(&m, &["s", "l"])?;
                Ok(Answer::File {
                    bytes: uint(&m, "l")?,
                })
            }
            Request::Service { .. } => {
                only(&m, &["s"])?;
                Ok(Answer::Service)
            }
            Request::Item { .. } => {
                only(&m, &["s", "k", "l"])?;
                let bytes = uint(&m, "l")?;
                match uint(&m, "k")? {
                    0 => Ok(Answer::ItemFile { bytes }),
                    1 => Ok(Answer::ItemFolder { bytes }),
                    _ => Err(WireError::Shape("k")),
                }
            }
        }
    }
}

/// One entry of a listed folder: `{n, k, l}` for a file (`k` 0, `l` its size),
/// `{n, k}` for a folder (`k` 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// The size of a file; `None`: a folder.
    pub size: Option<u64>,
}

impl Entry {
    pub fn encode(&self) -> Result<Vec<u8>> {
        if !is_name(&self.name) {
            return Err(WireError::Shape("n"));
        }
        let mut m = Map::new();
        put(&mut m, "n", Value::Text(self.name.clone()));
        put(&mut m, "k", Value::Uint(u64::from(self.size.is_none())));
        if let Some(l) = self.size {
            put(&mut m, "l", Value::Uint(l));
        }
        header(m)
    }

    fn decode(map: &[u8]) -> Result<Entry> {
        let Value::Map(m) = inim_cbor::decode(map)? else {
            return Err(WireError::Shape("not a map"));
        };
        let size = match (uint(&m, "k")?, m.len()) {
            (0, 3) => Some(uint(&m, "l")?),
            (1, 2) => None,
            _ => return Err(WireError::Shape("keys")),
        };
        let name = m.get(&Key::from("n")).and_then(Value::as_text);
        let name = name.filter(|n| is_name(n)).ok_or(WireError::Shape("n"))?;
        Ok(Entry {
            name: name.to_owned(),
            size,
        })
    }
}

/// Reads the entries of a folder as they come: each name once, in the order of
/// their bytes, 10 000 at most.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    last: Option<String>,
    count: usize,
}

impl Listing {
    /// The next entry, from what [`take`] gives.
    pub fn entry(&mut self, map: &[u8]) -> Result<Entry> {
        let e = Entry::decode(map)?;
        if self.last.as_ref().is_some_and(|l| *l >= e.name) {
            return Err(WireError::Shape("order"));
        }
        if self.count == MAX_ENTRIES {
            return Err(WireError::Shape("too many entries"));
        }
        self.count += 1;
        self.last = Some(e.name.clone());
        Ok(e)
    }
}

/// `inim.stream.key.v1` `{v, k, s, h, to?}`: the key by which the sender is
/// known on the stream plane, for one contact. The content of a Marmot app
/// event, as the payloads of the transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamKeyMsg {
    /// Ed25519, the public half.
    pub key: [u8; 32],
    /// Unix milliseconds, never lower than the last one: the highest counts.
    pub number: u64,
    /// The number of the receiver's key that the sender holds; 0: none.
    pub holds: u64,
    /// In a group: the member it is for.
    pub to: Option<Npub>,
}

impl StreamKeyMsg {
    fn check(&self) -> std::result::Result<(), ContactError> {
        for (bad, k) in [
            (self.key == [0; 32], "k"),
            (self.number == 0 || self.number > MAX_NUMBER, "s"),
            (self.holds > MAX_NUMBER, "h"),
            (self.to == Some([0; 32]), "to"),
        ] {
            if bad {
                return Err(ContactError::Shape(k));
            }
        }
        Ok(())
    }

    pub fn to_content(&self) -> std::result::Result<String, ContactError> {
        self.check()?;
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "k", Value::Bytes(self.key.to_vec()));
        put(&mut m, "s", Value::Uint(self.number));
        put(&mut m, "h", Value::Uint(self.holds));
        if let Some(to) = self.to {
            put(&mut m, "to", Value::Bytes(to.to_vec()));
        }
        payload_content(&Value::Map(m))
    }

    pub fn from_content(content: &str) -> std::result::Result<Self, ContactError> {
        let v = payload_value(content)?;
        let f = Fields::new(&v, &["k", "s", "h", "to"], true)?;
        let msg = StreamKeyMsg {
            key: f.fixed("k")?,
            number: f.uint("s")?,
            holds: f.uint("h")?,
            to: f.get("to").map(|_| f.fixed("to")).transpose()?,
        };
        msg.check()?;
        Ok(msg)
    }
}
