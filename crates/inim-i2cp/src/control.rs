//! The INIM control channel of the fork (`f8-control-channel.md`): frames of
//! a 4-byte big-endian length (1 … 65 535) and one CBOR item of the ADR-003
//! profile. Requests and responses are paired by `id`; events (`t = "ev"`,
//! F-5 and F-6) are queued in arrival order and their `seq` is checked to
//! run from 1 without gaps.
//!
//! Requests holding a private key (`keyring.set`) are encoded into a buffer
//! that is zeroised after the write; nothing here logs a frame.

use std::collections::VecDeque;
use std::time::Duration;

use inim_cbor::{Key, Map, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroize;

use crate::Error;

/// Largest frame body either side sends.
pub const MAX_FRAME: usize = 65_535;
/// The router gives up on a request after 10 s (`stopped`); the client
/// waits a little longer.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// One event (`{t: "ev", ev, seq, dest?, ...}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub name: String,
    pub seq: u64,
    /// The local Destination's ident hash; `None` for router-level events.
    pub dest: Option<[u8; 32]>,
    /// All fields, `t`, `ev`, `seq` and `dest` included.
    pub fields: Map,
}

impl Event {
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.fields.get(&Key::from(k))
    }
}

/// The `status` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub ready: bool,
    pub ecies_sessions: u64,
    pub allowlist_enabled: bool,
    pub allowlist_keys: u64,
    pub drops_not_allowlisted: u64,
    pub drops_anonymous: u64,
    pub drops_elgamal: u64,
    pub drops_auth_failed: u64,
}

fn get<'a>(m: &'a Map, k: &str) -> Result<&'a Value, Error> {
    m.get(&Key::from(k))
        .ok_or(Error::Protocol("field missing in a router message"))
}

fn uint(m: &Map, k: &str) -> Result<u64, Error> {
    get(m, k)?
        .as_uint()
        .ok_or(Error::Protocol("field is not a uint"))
}

fn boolean(m: &Map, k: &str) -> Result<bool, Error> {
    get(m, k)?
        .as_bool()
        .ok_or(Error::Protocol("field is not a bool"))
}

fn sub<'a>(m: &'a Map, k: &str) -> Result<&'a Map, Error> {
    get(m, k)?
        .as_map()
        .ok_or(Error::Protocol("field is not a map"))
}

impl Status {
    pub fn from_result(m: &Map) -> Result<Self, Error> {
        let a = sub(m, "allowlist")?;
        let d = sub(m, "drops")?;
        Ok(Status {
            ready: boolean(m, "ready")?,
            ecies_sessions: uint(m, "ecies_sessions")?,
            allowlist_enabled: boolean(a, "enabled")?,
            allowlist_keys: uint(a, "keys")?,
            drops_not_allowlisted: uint(d, "not_allowlisted")?,
            drops_anonymous: uint(d, "anonymous")?,
            drops_elgamal: uint(d, "elgamal")?,
            drops_auth_failed: uint(d, "auth_failed")?,
        })
    }
}

/// `[before, after]` of `ecies_sessions` in `keyring.remove` and
/// `allowlist.remove` results.
pub fn sessions_before_after(m: &Map) -> Result<(u64, u64), Error> {
    let a = get(m, "ecies_sessions")?
        .as_array()
        .ok_or(Error::Protocol("ecies_sessions is not an array"))?;
    match a {
        [b, c] => Ok((
            b.as_uint().ok_or(Error::Protocol("ecies_sessions"))?,
            c.as_uint().ok_or(Error::Protocol("ecies_sessions"))?,
        )),
        _ => Err(Error::Protocol("ecies_sessions is not [before, after]")),
    }
}

/// One control-channel connection.
#[derive(Debug)]
pub struct Control<S> {
    stream: S,
    buf: Vec<u8>,
    next_id: u64,
    last_seq: u64,
    events: VecDeque<Event>,
    ops: Vec<String>,
    implementation: String,
    version: String,
}

fn keys32(keys: &[[u8; 32]]) -> Value {
    Value::Array(keys.iter().map(|k| Value::bytes(k.to_vec())).collect())
}

enum Frame {
    Res { id: u64, ok: bool, fields: Map },
    Ev(Event),
}

impl<S: AsyncRead + AsyncWrite + Unpin> Control<S> {
    /// Sends `hello` (v 1) and reads the router's answer.
    pub async fn connect(stream: S) -> Result<Self, Error> {
        let mut c = Control {
            stream,
            buf: Vec::new(),
            next_id: 1,
            last_seq: 0,
            events: VecDeque::new(),
            ops: Vec::new(),
            implementation: String::new(),
            version: String::new(),
        };
        c.write(&Value::map([
            ("t", Value::text("hello")),
            ("v", Value::Uint(1)),
        ]))
        .await?;
        let r = tokio::time::timeout(REQUEST_TIMEOUT, c.read_item())
            .await
            .map_err(|_| Error::Timeout)??;
        let m = r
            .as_map()
            .ok_or(Error::Protocol("hello answer is not a map"))?;
        match get(m, "t")?.as_text() {
            Some("hello") => {}
            Some("error") => return Err(router_error(m)),
            _ => return Err(Error::Protocol("hello answer")),
        }
        if uint(m, "v")? != 1 {
            return Err(Error::Protocol("router speaks another version"));
        }
        c.ops = get(m, "ops")?
            .as_array()
            .ok_or(Error::Protocol("ops"))?
            .iter()
            .map(|v| {
                v.as_text()
                    .map(str::to_owned)
                    .ok_or(Error::Protocol("ops entry"))
            })
            .collect::<Result<_, _>>()?;
        c.implementation = get(m, "impl")?.as_text().unwrap_or_default().to_owned();
        c.version = get(m, "ver")?.as_text().unwrap_or_default().to_owned();
        Ok(c)
    }

    /// Operations the router listed in its `hello`.
    pub fn ops(&self) -> &[String] {
        &self.ops
    }

    /// `impl` and `ver` of the router's `hello`.
    pub fn router(&self) -> (&str, &str) {
        (&self.implementation, &self.version)
    }

    async fn write(&mut self, v: &Value) -> Result<(), Error> {
        let mut body = inim_cbor::encode(v)?;
        let r = if body.is_empty() || body.len() > MAX_FRAME {
            Err(Error::TooLarge("control frame"))
        } else {
            let mut f = Vec::with_capacity(4 + body.len());
            f.extend_from_slice(&(body.len() as u32).to_be_bytes());
            f.extend_from_slice(&body);
            let w = self.stream.write_all(&f).await;
            f.zeroize();
            w.map_err(Error::from)
        };
        body.zeroize();
        r
    }

    /// One CBOR item. Cancel-safe (the bytes stay in `buf`).
    async fn read_item(&mut self) -> Result<Value, Error> {
        loop {
            if self.buf.len() >= 4 {
                let n = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]])
                    as usize;
                if n == 0 || n > MAX_FRAME {
                    return Err(Error::Protocol("control frame length"));
                }
                if self.buf.len() >= 4 + n {
                    let v = inim_cbor::decode(&self.buf[4..4 + n]);
                    self.buf.drain(..4 + n);
                    return Ok(v?);
                }
            }
            let mut chunk = [0u8; 8192];
            let r = self.stream.read(&mut chunk).await?;
            if r == 0 {
                return Err(Error::Closed);
            }
            self.buf.extend_from_slice(&chunk[..r]);
        }
    }

    async fn read_frame(&mut self) -> Result<Frame, Error> {
        let v = self.read_item().await?;
        let Value::Map(m) = v else {
            return Err(Error::Protocol("control message is not a map"));
        };
        match get(&m, "t")?.as_text() {
            Some("res") => Ok(Frame::Res {
                id: uint(&m, "id")?,
                ok: boolean(&m, "ok")?,
                fields: m,
            }),
            Some("ev") => {
                let seq = uint(&m, "seq")?;
                if seq != self.last_seq + 1 {
                    return Err(Error::Protocol("event seq has a gap"));
                }
                self.last_seq = seq;
                let name = get(&m, "ev")?
                    .as_text()
                    .ok_or(Error::Protocol("ev"))?
                    .to_owned();
                let dest = match m.get(&Key::from("dest")) {
                    Some(v) => Some(
                        v.as_bytes()
                            .and_then(|b| <[u8; 32]>::try_from(b).ok())
                            .ok_or(Error::Protocol("event dest is not bstr32"))?,
                    ),
                    None => None,
                };
                Ok(Frame::Ev(Event {
                    name,
                    seq,
                    dest,
                    fields: m,
                }))
            }
            Some("error") => Err(router_error(&m)),
            _ => Err(Error::Protocol("unknown message type")),
        }
    }

    /// Sends one request and waits for its response; events that arrive
    /// meanwhile are queued. `ok: false` is [`Error::Refused`] with the code.
    pub async fn request(&mut self, op: &str, args: Vec<(&str, Value)>) -> Result<Map, Error> {
        let id = self.next_id;
        self.next_id += 1;
        let mut m: Vec<(&str, Value)> = vec![
            ("t", Value::text("req")),
            ("id", Value::Uint(id)),
            ("op", Value::text(op)),
        ];
        m.extend(args);
        let mut v = Value::map(m);
        let w = self.write(&v).await;
        scrub(&mut v);
        w?;
        let wait = async {
            loop {
                match self.read_frame().await? {
                    Frame::Ev(e) => self.events.push_back(e),
                    Frame::Res {
                        id: rid,
                        ok,
                        fields,
                    } if rid == id => {
                        return if ok {
                            Ok(fields)
                        } else {
                            Err(Error::Refused(
                                fields
                                    .get(&Key::from("err"))
                                    .and_then(Value::as_text)
                                    .unwrap_or("?")
                                    .to_owned(),
                            ))
                        };
                    }
                    Frame::Res { .. } => {
                        return Err(Error::Protocol("response to an unknown request"));
                    }
                }
            }
        };
        tokio::time::timeout(REQUEST_TIMEOUT, wait)
            .await
            .map_err(|_| Error::Timeout)?
    }

    /// The next event (queued first). Cancel-safe.
    pub async fn next_event(&mut self) -> Result<Event, Error> {
        if let Some(e) = self.events.pop_front() {
            return Ok(e);
        }
        match self.read_frame().await? {
            Frame::Ev(e) => Ok(e),
            Frame::Res { .. } => Err(Error::Protocol("response without a request")),
        }
    }

    /// Events already received and not yet taken.
    pub fn take_queued_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    // ---- typed operations ----

    /// F-1 `keyring.set`: the client-auth private key for a remote blinded
    /// identity, optionally with the peer's static keys.
    pub async fn keyring_set(
        &mut self,
        dest: &[u8; 32],
        blinded: &[u8; 32],
        key: &[u8; 32],
        statics: &[[u8; 32]],
    ) -> Result<(), Error> {
        let mut a = vec![
            ("dest", Value::bytes(dest.to_vec())),
            ("blinded", Value::bytes(blinded.to_vec())),
            ("key", Value::bytes(key.to_vec())),
        ];
        if !statics.is_empty() {
            a.push(("static", keys32(statics)));
        }
        self.request("keyring.set", a).await.map(|_| ())
    }

    /// F-1 `keyring.remove`: `(removed, ecies_sessions before/after)`.
    pub async fn keyring_remove(
        &mut self,
        dest: &[u8; 32],
        blinded: &[u8; 32],
    ) -> Result<(bool, (u64, u64)), Error> {
        let r = self
            .request(
                "keyring.remove",
                vec![
                    ("dest", Value::bytes(dest.to_vec())),
                    ("blinded", Value::bytes(blinded.to_vec())),
                ],
            )
            .await?;
        Ok((boolean(&r, "removed")?, sessions_before_after(&r)?))
    }

    /// F-4 on or off; returns the state read back.
    pub async fn allowlist_set(&mut self, dest: &[u8; 32], enabled: bool) -> Result<bool, Error> {
        let r = self
            .request(
                "allowlist.set",
                vec![
                    ("dest", Value::bytes(dest.to_vec())),
                    ("enabled", Value::Bool(enabled)),
                ],
            )
            .await?;
        boolean(&r, "enabled")
    }

    /// F-4 add; returns the number of allowed keys.
    pub async fn allowlist_add(
        &mut self,
        dest: &[u8; 32],
        keys: &[[u8; 32]],
    ) -> Result<u64, Error> {
        let r = self
            .request(
                "allowlist.add",
                vec![
                    ("dest", Value::bytes(dest.to_vec())),
                    ("keys", keys32(keys)),
                ],
            )
            .await?;
        uint(&r, "allowed")
    }

    /// F-4 remove: `(allowed, revoked, ecies_sessions before/after)`.
    pub async fn allowlist_remove(
        &mut self,
        dest: &[u8; 32],
        keys: &[[u8; 32]],
    ) -> Result<(u64, u64, (u64, u64)), Error> {
        let r = self
            .request(
                "allowlist.remove",
                vec![
                    ("dest", Value::bytes(dest.to_vec())),
                    ("keys", keys32(keys)),
                ],
            )
            .await?;
        Ok((
            uint(&r, "allowed")?,
            uint(&r, "revoked")?,
            sessions_before_after(&r)?,
        ))
    }

    pub async fn status(&mut self, dest: &[u8; 32]) -> Result<Status, Error> {
        let r = self
            .request("status", vec![("dest", Value::bytes(dest.to_vec()))])
            .await?;
        Status::from_result(&r)
    }

    /// F-5 `subscribe`; `events` empty = all. Returns the snapshot.
    pub async fn subscribe(&mut self, dest: &[u8; 32], events: &[&str]) -> Result<Map, Error> {
        let mut a = vec![("dest", Value::bytes(dest.to_vec()))];
        if !events.is_empty() {
            a.push((
                "events",
                Value::Array(events.iter().map(|e| Value::text(*e)).collect()),
            ));
        }
        self.request("subscribe", a).await
    }

    pub async fn unsubscribe(&mut self, dest: &[u8; 32]) -> Result<(), Error> {
        self.request("unsubscribe", vec![("dest", Value::bytes(dest.to_vec()))])
            .await
            .map(|_| ())
    }

    /// F-6 transit state.
    pub async fn transit_get(&mut self) -> Result<Map, Error> {
        self.request("transit.get", vec![]).await
    }

    /// F-6: returns the state the router read back after applying.
    pub async fn transit_set(
        &mut self,
        enabled: bool,
        share: u64,
        max_tunnels: u64,
    ) -> Result<Map, Error> {
        self.request(
            "transit.set",
            vec![
                ("enabled", Value::Bool(enabled)),
                ("share", Value::Uint(share)),
                ("max_tunnels", Value::Uint(max_tunnels)),
            ],
        )
        .await
    }

    pub async fn router_subscribe(&mut self) -> Result<Map, Error> {
        self.request("router.subscribe", vec![]).await
    }

    pub async fn router_unsubscribe(&mut self) -> Result<(), Error> {
        self.request("router.unsubscribe", vec![]).await.map(|_| ())
    }
}

fn router_error(m: &Map) -> Error {
    Error::RouterError(
        m.get(&Key::from("err"))
            .and_then(Value::as_text)
            .unwrap_or("?")
            .to_owned(),
    )
}

/// Zeroises every byte string of a request after it was sent (keys).
fn scrub(v: &mut Value) {
    match v {
        Value::Bytes(b) => b.zeroize(),
        Value::Array(a) => a.iter_mut().for_each(scrub),
        Value::Map(m) => m.values_mut().for_each(scrub),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::DuplexStream;

    async fn read_req(s: &mut DuplexStream) -> Map {
        let mut h = [0u8; 4];
        s.read_exact(&mut h).await.expect("len");
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        s.read_exact(&mut b).await.expect("body");
        match inim_cbor::decode(&b).expect("cbor") {
            Value::Map(m) => m,
            _ => panic!("not a map"),
        }
    }

    async fn send(s: &mut DuplexStream, v: Value) {
        let b = inim_cbor::encode(&v).expect("enc");
        s.write_all(&(b.len() as u32).to_be_bytes())
            .await
            .expect("w");
        s.write_all(&b).await.expect("w");
    }

    fn hello() -> Value {
        Value::map([
            ("t", Value::text("hello")),
            ("v", Value::Uint(1)),
            ("impl", Value::text("i2pd-inim")),
            ("ver", Value::text("2.61.0")),
            ("ops", Value::Array(vec![Value::text("status")])),
        ])
    }

    #[tokio::test]
    async fn hello_request_event_order() {
        let (a, mut b) = tokio::io::duplex(1 << 16);
        let router = tokio::spawn(async move {
            let h = read_req(&mut b).await;
            assert_eq!(h.get(&Key::from("t")), Some(&Value::text("hello")));
            send(&mut b, hello()).await;
            let r = read_req(&mut b).await;
            assert_eq!(r.get(&Key::from("op")), Some(&Value::text("allowlist.add")));
            assert_eq!(r.get(&Key::from("id")), Some(&Value::Uint(1)));
            // an event before the response
            send(
                &mut b,
                Value::map([
                    ("t", Value::text("ev")),
                    ("ev", Value::text("ready")),
                    ("seq", Value::Uint(1)),
                    ("dest", Value::bytes(vec![1; 32])),
                ]),
            )
            .await;
            send(
                &mut b,
                Value::map([
                    ("t", Value::text("res")),
                    ("id", Value::Uint(1)),
                    ("ok", Value::Bool(true)),
                    ("allowed", Value::Uint(2)),
                ]),
            )
            .await;
            let r = read_req(&mut b).await;
            assert_eq!(r.get(&Key::from("id")), Some(&Value::Uint(2)));
            send(
                &mut b,
                Value::map([
                    ("t", Value::text("res")),
                    ("id", Value::Uint(2)),
                    ("ok", Value::Bool(false)),
                    ("err", Value::text("unknown_dest")),
                ]),
            )
            .await;
            send(
                &mut b,
                Value::map([
                    ("t", Value::text("ev")),
                    ("ev", Value::text("transit")),
                    ("seq", Value::Uint(2)),
                ]),
            )
            .await;
            send(
                &mut b,
                Value::map([
                    ("t", Value::text("ev")),
                    ("ev", Value::text("drops")),
                    ("seq", Value::Uint(4)),
                ]),
            )
            .await;
            b
        });
        let mut c = Control::connect(a).await.expect("hello");
        assert_eq!(c.ops(), ["status"]);
        assert_eq!(c.router(), ("i2pd-inim", "2.61.0"));
        assert_eq!(
            c.allowlist_add(&[1; 32], &[[2; 32], [3; 32]])
                .await
                .expect("add"),
            2
        );
        match c.allowlist_set(&[1; 32], true).await {
            Err(Error::Refused(code)) => assert_eq!(code, "unknown_dest"),
            other => panic!("{other:?}"),
        }
        let e = c.next_event().await.expect("ev1");
        assert_eq!(
            (e.name.as_str(), e.seq, e.dest),
            ("ready", 1, Some([1; 32]))
        );
        let e = c.next_event().await.expect("ev2");
        assert_eq!((e.name.as_str(), e.dest), ("transit", None));
        assert!(
            matches!(c.next_event().await, Err(Error::Protocol(_))),
            "seq gap"
        );
        drop(router.await.expect("join"));
    }

    #[tokio::test]
    async fn error_frame_on_hello() {
        let (a, mut b) = tokio::io::duplex(1024);
        tokio::spawn(async move {
            read_req(&mut b).await;
            send(
                &mut b,
                Value::map([
                    ("t", Value::text("error")),
                    ("err", Value::text("version")),
                    ("msg", Value::text("x")),
                ]),
            )
            .await;
            b
        });
        match Control::connect(a).await {
            Err(Error::RouterError(e)) => assert_eq!(e, "version"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn scrub_clears_keys() {
        let mut v = Value::map([
            ("key", Value::bytes(vec![9; 32])),
            ("keys", Value::Array(vec![Value::bytes(vec![8; 32])])),
        ]);
        scrub(&mut v);
        let m = v.as_map().expect("map");
        // Vec::zeroize writes zeros, then truncates
        assert_eq!(
            m.get(&Key::from("key")).and_then(Value::as_bytes),
            Some(&[][..])
        );
        let inner = m
            .get(&Key::from("keys"))
            .and_then(Value::as_array)
            .expect("keys");
        assert_eq!(inner[0].as_bytes(), Some(&[][..]));
    }
}
