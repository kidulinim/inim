//! `SYNC_REQ` and `SYNC_RESP` (spec §6.3, §6.8; ADR-021 item 14): two
//! members compare what they have of a group, and one asks for what it
//! lacks. The frames themselves then come as the `EVENT`s they were.

use inim_cbor::{Key, Map, Value};

use crate::WireError;
use crate::body::{bytes_field, id16, map_of};

/// Ids of group `EVENT`s: their frame ids (the first 16 bytes of the
/// transport id).
pub type FrameId = [u8; 16];

/// Buckets a `SYNC_REQ` holds at most.
pub const SYNC_MAX_BUCKETS: usize = 512;
/// Ids of frames held unopened a `SYNC_REQ` names at most.
pub const SYNC_MAX_HELD: usize = 128;
/// Frames one `SYNC_REQ` asks for at most.
pub const SYNC_MAX_WANTED: usize = 64;
/// Ids a `SYNC_RESP` lists at most: it has to fit in one frame.
pub const SYNC_MAX_LISTED: usize = 352;
/// States a `SYNC_RESP` names at most.
pub const SYNC_MAX_WAY: usize = 64;
/// The buckets an epoch of many frames is divided into, by the first four
/// bits of the id.
pub const SYNC_PARTS: u64 = 16;
/// Bound of a group id in a sync frame.
pub const SYNC_MAX_GROUP_ID: usize = 1024;

/// What a member has of one epoch of a group, or of one [`SYNC_PARTS`]th
/// of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncBucket {
    pub epoch: u64,
    /// 0 … 15: the frames whose id begins with these four bits; `None`: all
    /// of the epoch.
    pub part: Option<u64>,
    /// [`sync_print`] of their ids.
    pub print: [u8; 8],
}

/// The first 8 bytes of SHA-256 over `INIM/sync/v1` and the ids, sorted.
pub fn sync_print<'a>(ids: impl IntoIterator<Item = &'a FrameId>) -> [u8; 8] {
    use sha2::{Digest, Sha256};
    let sorted: std::collections::BTreeSet<&FrameId> = ids.into_iter().collect();
    let mut h = Sha256::new();
    h.update(b"INIM/sync/v1");
    for id in sorted {
        h.update(id);
    }
    let mut out = [0u8; 8];
    out.copy_from_slice(&h.finalize()[..8]);
    out
}

/// What a `SYNC_REQ` asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAsk {
    /// "This is what I have; what have you that I lack?"
    Compare {
        /// From this epoch on; what is older the asker can do nothing with.
        from: u64,
        /// The epoch the asker is in, and 8 bytes that name its branch (as
        /// in an `ACK`, §8.2).
        epoch: u64,
        diag: [u8; 8],
        /// An epoch or a part that is not here: nothing of it.
        have: Vec<SyncBucket>,
        /// Frames held that could not be opened: they are in no bucket.
        held: Vec<FrameId>,
        /// The answer before this one was cut there: at this epoch, and
        /// where [`SyncOutcome::More`] said.
        after: Option<(u64, u64)>,
    },
    /// "Send me these", in this order.
    Send(Vec<FrameId>),
}

/// `SYNC_REQ` body (ADR-021 item 14): `{g, k, …}`. `k` 0: `f`, `e`, `d`,
/// `b` = `[[epoch, part (16: all), print] …]`, `h` = ids in a row, `a`? =
/// `[epoch, c]`; `k` 1: `w` = ids in a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncReq {
    pub group: Vec<u8>,
    pub ask: SyncAsk,
}

/// Frames of one epoch the answerer can send, in the order it got them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncList {
    pub epoch: u64,
    /// Application messages.
    pub messages: Vec<FrameId>,
    /// Commits and proposals.
    pub changes: Vec<FrameId>,
}

/// `SYNC_RESP` body (ADR-021 item 14): `{q, l, m, e, d}` or `{q, l, m, r}`:
/// the answer to the `SYNC_REQ` with frame id `q`. `l` = `[[epoch, message
/// ids in a row, change ids in a row] …]`: what the answerer can send of the
/// buckets that differ, epoch by epoch, in the order it got them. `m`: 0:
/// nothing differs; 1: this is all of it; 2: there is more, and `c` is where
/// this ends, a number that means something to the answerer alone.
/// `e`, `d`: the epoch the answerer is in, and its branch; `n`? = `[epoch,
/// names in a row]`: the branch by which it got there, if the asker is not
/// where it is. To somebody who was removed `r` instead of these: the epoch
/// from which on it is not in the group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncResp {
    pub q: FrameId,
    pub lists: Vec<SyncList>,
    pub outcome: SyncOutcome,
    pub from: SyncFrom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOutcome {
    /// Nothing differs.
    Same,
    /// These are all.
    All,
    /// There are others, from here on.
    More(u64),
}

/// Where whoever answers a `SYNC_REQ` stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncFrom {
    Member {
        epoch: u64,
        diag: [u8; 8],
        /// The states its group went through until then: the epoch of the
        /// first, and 8 bytes for each, as `diag`. Empty: not said.
        way: (u64, Vec<[u8; 8]>),
    },
    /// The asker is no member any more since this epoch.
    Removed { epoch: u64 },
}

fn ids_value(ids: &[FrameId]) -> Value {
    Value::Bytes(ids.concat())
}

fn ids_of(v: Option<&Value>, max: usize) -> Result<Vec<FrameId>, WireError> {
    let b = v
        .and_then(Value::as_bytes)
        .ok_or(WireError::Shape("ids missing"))?;
    let (ids, rest) = b.as_chunks::<16>();
    if !rest.is_empty() || ids.len() > max {
        return Err(WireError::Shape("ids"));
    }
    Ok(ids.to_vec())
}

fn way_of(v: Option<&Value>) -> Result<(u64, Vec<[u8; 8]>), WireError> {
    let Some(v) = v else {
        return Ok((0, Vec::new()));
    };
    let bad = || WireError::Shape("n");
    let Some([e, names]) = v.as_array() else {
        return Err(bad());
    };
    let (names, rest) = names.as_bytes().ok_or_else(bad)?.as_chunks::<8>();
    if names.is_empty() || !rest.is_empty() || names.len() > SYNC_MAX_WAY {
        return Err(bad());
    }
    Ok((e.as_uint().ok_or_else(bad)?, names.to_vec()))
}

fn part_value(part: Option<u64>) -> Value {
    Value::Uint(part.unwrap_or(SYNC_PARTS))
}

fn part_of(v: &Value) -> Result<Option<u64>, WireError> {
    match v.as_uint() {
        Some(SYNC_PARTS) => Ok(None),
        Some(p) if p < SYNC_PARTS => Ok(Some(p)),
        _ => Err(WireError::Shape("part")),
    }
}

fn uint_of(m: &Map, key: &'static str) -> Result<u64, WireError> {
    m.get(&Key::from(key))
        .and_then(Value::as_uint)
        .ok_or(WireError::Shape(key))
}

fn b8(b: Option<&[u8]>) -> Result<[u8; 8], WireError> {
    b.and_then(|b| b.try_into().ok())
        .ok_or(WireError::Shape("8 bytes"))
}

/// `Err` unless `buckets` are in order, each once, and none is both whole
/// and in parts.
fn in_order(buckets: impl Iterator<Item = (u64, Option<u64>)>) -> Result<(), WireError> {
    let mut last: Option<(u64, Option<u64>)> = None;
    for (epoch, part) in buckets {
        let ok = match last {
            None => true,
            Some((e, _)) if epoch > e => true,
            Some((e, Some(p))) => epoch == e && part.is_some_and(|q| q > p),
            Some((_, None)) => false,
        };
        if !ok {
            return Err(WireError::Shape("buckets are not in order"));
        }
        last = Some((epoch, part));
    }
    Ok(())
}

fn sync_group(m: &Map) -> Result<Vec<u8>, WireError> {
    match bytes_field(m, "g") {
        Some(g) if !g.is_empty() && g.len() <= SYNC_MAX_GROUP_ID => Ok(g.to_vec()),
        _ => Err(WireError::Shape("g")),
    }
}

impl SyncReq {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut m = Map::new();
        m.insert(Key::from("g"), Value::Bytes(self.group.clone()));
        match &self.ask {
            SyncAsk::Compare {
                from,
                epoch,
                diag,
                have,
                held,
                after,
            } => {
                m.insert(Key::from("k"), Value::Uint(0));
                m.insert(Key::from("f"), Value::Uint(*from));
                m.insert(Key::from("e"), Value::Uint(*epoch));
                m.insert(Key::from("d"), Value::Bytes(diag.to_vec()));
                let b = have
                    .iter()
                    .map(|b| {
                        Value::Array(vec![
                            Value::Uint(b.epoch),
                            part_value(b.part),
                            Value::Bytes(b.print.to_vec()),
                        ])
                    })
                    .collect();
                m.insert(Key::from("b"), Value::Array(b));
                m.insert(Key::from("h"), ids_value(held));
                if let Some((e, c)) = after {
                    m.insert(
                        Key::from("a"),
                        Value::Array(vec![Value::Uint(*e), Value::Uint(*c)]),
                    );
                }
            }
            SyncAsk::Send(ids) => {
                m.insert(Key::from("k"), Value::Uint(1));
                m.insert(Key::from("w"), ids_value(ids));
            }
        }
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    pub fn decode(buf: &[u8]) -> Result<SyncReq, WireError> {
        let m = map_of(buf, &["g", "k", "f", "e", "d", "b", "h", "a", "w"])?;
        let k = uint_of(&m, "k")?;
        let keys = m.len();
        let ask = match k {
            0 => {
                let after = match m.get(&Key::from("a")).map(Value::as_array) {
                    None => None,
                    Some(Some([e, c])) => match (e.as_uint(), c.as_uint()) {
                        (Some(e), Some(c)) => Some((e, c)),
                        _ => return Err(WireError::Shape("a")),
                    },
                    Some(_) => return Err(WireError::Shape("a")),
                };
                if keys != 7 + usize::from(after.is_some()) {
                    return Err(WireError::Shape("SYNC_REQ keys do not match its kind"));
                }
                let b = m
                    .get(&Key::from("b"))
                    .and_then(Value::as_array)
                    .filter(|b| b.len() <= SYNC_MAX_BUCKETS)
                    .ok_or(WireError::Shape("b"))?;
                let mut have = Vec::with_capacity(b.len());
                for v in b {
                    let Some([e, p, x]) = v.as_array() else {
                        return Err(WireError::Shape("b"));
                    };
                    have.push(SyncBucket {
                        epoch: e.as_uint().ok_or(WireError::Shape("b"))?,
                        part: part_of(p)?,
                        print: b8(x.as_bytes())?,
                    });
                }
                in_order(have.iter().map(|b| (b.epoch, b.part)))?;
                SyncAsk::Compare {
                    from: uint_of(&m, "f")?,
                    epoch: uint_of(&m, "e")?,
                    diag: b8(bytes_field(&m, "d"))?,
                    have,
                    held: ids_of(m.get(&Key::from("h")), SYNC_MAX_HELD)?,
                    after,
                }
            }
            1 if keys == 3 => {
                let ids = ids_of(m.get(&Key::from("w")), SYNC_MAX_WANTED)?;
                if ids.is_empty() {
                    return Err(WireError::Shape("w is empty"));
                }
                SyncAsk::Send(ids)
            }
            _ => return Err(WireError::Shape("k")),
        };
        Ok(SyncReq {
            group: sync_group(&m)?,
            ask,
        })
    }
}

impl SyncResp {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut m = Map::new();
        m.insert(Key::from("q"), Value::Bytes(self.q.to_vec()));
        let l = self
            .lists
            .iter()
            .map(|l| {
                Value::Array(vec![
                    Value::Uint(l.epoch),
                    ids_value(&l.messages),
                    ids_value(&l.changes),
                ])
            })
            .collect();
        m.insert(Key::from("l"), Value::Array(l));
        let outcome = match self.outcome {
            SyncOutcome::Same => 0,
            SyncOutcome::All => 1,
            SyncOutcome::More(c) => {
                m.insert(Key::from("c"), Value::Uint(c));
                2
            }
        };
        m.insert(Key::from("m"), Value::Uint(outcome));
        match &self.from {
            SyncFrom::Member { epoch, diag, way } => {
                m.insert(Key::from("e"), Value::Uint(*epoch));
                m.insert(Key::from("d"), Value::Bytes(diag.to_vec()));
                if !way.1.is_empty() {
                    m.insert(
                        Key::from("n"),
                        Value::Array(vec![Value::Uint(way.0), Value::Bytes(way.1.concat())]),
                    );
                }
            }
            SyncFrom::Removed { epoch } => {
                m.insert(Key::from("r"), Value::Uint(*epoch));
            }
        }
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    pub fn decode(buf: &[u8]) -> Result<SyncResp, WireError> {
        let m = map_of(buf, &["q", "l", "m", "c", "e", "d", "n", "r"])?;
        let has = |key: &str| m.contains_key(&Key::from(key));
        let from = match (has("e"), has("d"), has("r")) {
            (true, true, false) => SyncFrom::Member {
                epoch: uint_of(&m, "e")?,
                diag: b8(bytes_field(&m, "d"))?,
                way: way_of(m.get(&Key::from("n")))?,
            },
            (false, false, true) if !has("n") => SyncFrom::Removed {
                epoch: uint_of(&m, "r")?,
            },
            _ => return Err(WireError::Shape("SYNC_RESP needs e and d, or r")),
        };
        let l = m
            .get(&Key::from("l"))
            .and_then(Value::as_array)
            .filter(|l| l.len() <= SYNC_MAX_LISTED)
            .ok_or(WireError::Shape("l"))?;
        let mut lists = Vec::with_capacity(l.len());
        let mut n = 0;
        for v in l {
            let Some([e, a, c]) = v.as_array() else {
                return Err(WireError::Shape("l"));
            };
            let one = SyncList {
                epoch: e.as_uint().ok_or(WireError::Shape("l"))?,
                messages: ids_of(Some(a), SYNC_MAX_LISTED)?,
                changes: ids_of(Some(c), SYNC_MAX_LISTED)?,
            };
            n += one.messages.len() + one.changes.len();
            lists.push(one);
        }
        in_order(lists.iter().map(|l| (l.epoch, None)))?;
        let outcome = match uint_of(&m, "m")? {
            0 if lists.is_empty() && !has("c") => SyncOutcome::Same,
            1 if !has("c") => SyncOutcome::All,
            2 if !lists.is_empty() => SyncOutcome::More(uint_of(&m, "c")?),
            _ => return Err(WireError::Shape("m")),
        };
        if n > SYNC_MAX_LISTED {
            return Err(WireError::Shape("l"));
        }
        Ok(SyncResp {
            q: id16(&m, "q")?,
            lists,
            outcome,
            from,
        })
    }
}
