//! A contact that has the right key and another program: `quinn-proto` with
//! settings that no plane has, against a plane.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use quinn_proto::{
    ClientConfig, Connection, ConnectionHandle, DatagramEvent, Dir, Endpoint, EndpointConfig,
    Event as QuicEvent, ServerConfig, StreamId, TransportConfig, ValidationTokenConfig,
};

use crate::{Budget, Code, End, Event, Places, Plane, Read, Settings, Stream, StreamKey, tls};

const THERE: std::net::SocketAddr =
    std::net::SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 1);

struct Hostile {
    now: Instant,
    plane: Plane,
    endpoint: Endpoint,
    conn: Connection,
    handle: ConnectionHandle,
    events: Vec<Event>,
    lost: bool,
}

/// Every contact's plane is to run in a task of its own.
#[test]
fn a_plane_can_go_to_another_thread() {
    fn can<T: Send + 'static>() {}
    can::<Plane>();
}

fn key(n: u8) -> StreamKey {
    StreamKey::from_seed([n; 32]).expect("key")
}

impl Hostile {
    fn new(set: impl FnOnce(&mut TransportConfig)) -> Hostile {
        let now = Instant::now();
        let (me, it) = (key(1), key(2));
        let plane = Plane::new(
            &me,
            &it.public(),
            Settings::default(),
            Budget::new(384 << 10),
            Places::new(4),
            now,
        );
        let mut t = TransportConfig::default();
        t.initial_mtu(1773).min_mtu(1200).mtu_discovery_config(None);
        set(&mut t);
        let mut c = ClientConfig::new(tls::client(&it, &me.public()).expect("tls"));
        c.transport_config(Arc::new(t));
        let mut e = EndpointConfig::default();
        e.max_udp_payload_size(1773).expect("size");
        let mut endpoint = Endpoint::new(Arc::new(e), None, false, None);
        let (handle, conn) = endpoint.connect(now, c, THERE, "x").expect("begun");
        let mut h = Hostile {
            now,
            plane: plane.expect("plane"),
            endpoint,
            conn,
            handle,
            events: vec![],
            lost: false,
        };
        h.run(20);
        assert!(matches!(
            h.events.remove(0),
            Event::Connected { ours: false, .. }
        ));
        h
    }

    /// So many times 50 ms, and what is said meanwhile arrives at once.
    fn run(&mut self, n: u32) {
        for _ in 0..n {
            self.now += Duration::from_millis(50);
            self.exchange();
        }
    }

    fn exchange(&mut self) {
        let now = self.now;
        let mut buf = Vec::with_capacity(4096);
        for _ in 0..200 {
            let mut busy = false;
            if self.conn.poll_timeout().is_some_and(|t| t <= now) {
                self.conn.handle_timeout(now);
            }
            while let Some(e) = self.conn.poll() {
                self.lost |= matches!(e, QuicEvent::ConnectionLost { .. });
            }
            while let Some(e) = self.conn.poll_endpoint_events() {
                if let Some(e) = self.endpoint.handle_event(self.handle, e) {
                    self.conn.handle_event(e);
                }
            }
            buf.clear();
            while let Some(t) = self.conn.poll_transmit(now, 1, &mut buf) {
                busy = true;
                self.plane.receive(now, &buf[..t.size]);
                buf.clear();
            }
            if self.plane.timeout().is_some_and(|t| t <= now) {
                self.plane.on_timeout(now);
            }
            while let Some(d) = self.plane.transmit(now) {
                busy = true;
                let mut answer = vec![];
                let e = self.endpoint.handle(
                    now,
                    THERE,
                    None,
                    None,
                    BytesMut::from(&d[..]),
                    &mut answer,
                );
                if let Some(DatagramEvent::ConnectionEvent(_, e)) = e {
                    self.conn.handle_event(e);
                }
            }
            while let Some(e) = self.plane.poll() {
                self.events.push(e);
            }
            if !busy {
                break;
            }
        }
    }

    fn opened(&mut self) -> Vec<Stream> {
        let mut all = vec![];
        self.events.retain(|e| {
            if let Event::Opened(s) = e {
                all.push(*s);
            }
            !matches!(e, Event::Opened(_))
        });
        all
    }

    fn open(&mut self) -> Option<StreamId> {
        self.conn.streams().open(Dir::Bi)
    }
}

#[test]
fn it_opens_only_what_a_plane_allows() {
    let mut h = Hostile::new(|_| {});
    assert_eq!(h.conn.streams().open(Dir::Uni), None);
    assert_eq!(
        h.conn.datagrams().max_size(),
        None,
        "QUIC datagrams are off"
    );
    let n = std::iter::from_fn(|| h.open()).count();
    assert_eq!(n, 64);
}

/// Opened and broken off at once, over and over ("rapid reset"): there are
/// never more than 64 at the plane, however fast they come, and the contact
/// gets a new one only for one that the plane is done with, too.
#[test]
fn streams_opened_and_broken_off() {
    let mut h = Hostile::new(|_| {});
    let (mut opened, mut seen) = (0, 0);
    for round in 0..200 {
        while let Some(id) = h.open() {
            h.conn.send_stream(id).write(b"x").expect("room");
            h.conn.send_stream(id).reset(7u32.into()).expect("open");
            h.conn.recv_stream(id).stop(7u32.into()).expect("open");
            opened += 1;
        }
        h.run(1);
        assert!(h.plane.streams() <= 64, "{}", h.plane.streams());
        assert!(h.events.len() < 400, "{} events", h.events.len());
        let now = h.now;
        for s in h.opened() {
            seen += 1;
            assert_eq!(h.plane.read(now, s, 100), Ok(Read::Cut(7)));
            // told to stop, and so done with writing already
            assert!(h.plane.write(s, b"y").is_err(), "round {round}");
        }
        h.events.clear();
    }
    assert!(opened > 1000 && seen > 1000, "{opened} {seen}");
    assert_eq!(h.plane.streams(), 0);
}

/// It never reads: the plane takes from the program what the contact allows,
/// and no more.
#[test]
fn it_never_reads() {
    let mut h = Hostile::new(|t| {
        t.stream_receive_window(5000u32.into());
    });
    let id = h.open().expect("room");
    h.conn.send_stream(id).write(b"x").expect("room");
    h.run(3);
    let s = h.opened()[0];
    let mut taken = 0;
    for _ in 0..100 {
        taken += h.plane.write(s, &[0; 10_000]).expect("open");
        h.run(1);
    }
    assert_eq!(taken, 5000);
}

/// `network.changed` while acknowledgements are under way: they arrive later
/// and speak of the way that was, so the window of the new one stays the one
/// every connection begins with.
#[test]
fn late_word_of_the_old_way_does_not_measure_the_new_one() {
    let mut h = Hostile::new(|_| {});
    let id = h.open().expect("room");
    h.conn.send_stream(id).write(b"x").expect("room");
    h.run(3);
    let s = h.opened()[0];
    let window = |h: &Hostile| h.plane.traffic(s.conn).expect("a connection").window;
    h.plane.write(s, &[1; 256 << 10]).expect("open");
    let (mut sent, mut answers) = (0, vec![]);
    while let Some(d) = h.plane.transmit(h.now) {
        sent += d.len();
        let mut buf = vec![];
        let d = BytesMut::from(&d[..]);
        if let Some(DatagramEvent::ConnectionEvent(_, e)) =
            h.endpoint.handle(h.now, THERE, None, None, d, &mut buf)
        {
            h.conn.handle_event(e);
        }
        while let Some(t) = h.conn.poll_transmit(h.now, 1, &mut buf) {
            answers.push(buf[..t.size].to_vec());
            buf.clear();
        }
    }
    assert!(sent > 10_000 && !answers.is_empty(), "{sent}");
    h.now += Duration::from_secs(1);
    h.plane.network_changed(h.now);
    while h.plane.transmit(h.now).is_some() {}
    let first = window(&h);
    assert!(first < 100_000, "{first}");
    h.now += Duration::from_secs(2);
    for a in answers {
        h.plane.receive(h.now, &a);
    }
    assert_eq!(window(&h), first);
}

/// It ends the connection with a number and a text: the number arrives.
#[test]
fn its_text_goes_nowhere() {
    let mut h = Hostile::new(|_| {});
    let id = h.open().expect("room");
    h.conn.send_stream(id).write(b"x").expect("room");
    h.run(3);
    let s = h.opened()[0];
    h.conn
        .close(h.now, 77u32.into(), b"/home/u/secret"[..].into());
    h.run(3);
    let end = h.events.pop();
    assert!(
        matches!(
            end,
            Some(Event::Ended {
                end: End::Closed(77),
                ..
            })
        ),
        "{end:?}"
    );
    assert!(h.plane.write(s, b"x").is_err());
    assert_eq!(h.plane.timeout(), None, "nothing is left of it");
}

/// Its settings are its own affair: a short idle limit, small packets, no word
/// about acknowledgements.
#[test]
fn it_sets_limits_of_its_own() {
    let mut h = Hostile::new(|t| {
        t.max_idle_timeout(Some(Duration::from_secs(5).try_into().expect("time")));
        t.ack_frequency_config(None);
    });
    let id = h.open().expect("room");
    h.conn.send_stream(id).write(b"x").expect("room");
    h.run(3);
    let s = h.opened()[0];
    assert_eq!(h.plane.write(s, &[1; 50_000]), Ok(50_000));
    h.run(20);
    let mut r = h.conn.recv_stream(id);
    let mut chunks = r.read(true).expect("open");
    let mut n = 0;
    while let Ok(Some(c)) = chunks.next(usize::MAX) {
        n += c.bytes.len();
    }
    let _ = chunks.finalize();
    assert_eq!(n, 50_000);
    h.run(200);
    assert!(h.lost);
    let end = h.events.pop();
    assert!(
        matches!(
            end,
            Some(Event::Ended {
                end: End::Silent,
                ..
            })
        ),
        "{end:?}"
    );
}

/// A contact that answers calls and hands out tokens for the next one (RFC 9000
/// §8.1.3): none is kept, so no call shows that there was one before, and the
/// first flight stays one datagram.
#[test]
fn nothing_is_kept_for_the_next_call() {
    let mut now = Instant::now();
    let (me, it) = (key(1), key(2));
    let lane = Budget::new(384 << 10);
    let mut plane = Plane::new(
        &me,
        &it.public(),
        Settings::default(),
        lane,
        Places::new(4),
        now,
    )
    .expect("plane");
    let mut c = ServerConfig::with_crypto(tls::server(&it, &me.public()).expect("tls"));
    let mut tokens = ValidationTokenConfig::default();
    tokens.sent(2);
    c.validation_token_config(tokens);
    let config = Arc::new(EndpointConfig::default());
    let mut endpoint = Endpoint::new(config, Some(Arc::new(c)), false, None);
    for call in 0..3 {
        plane.connect(now).expect("begun");
        let mut conn: Option<(ConnectionHandle, Connection)> = None;
        let mut first = true;
        for _ in 0..40 {
            now += Duration::from_millis(50);
            plane.on_timeout(now);
            while let Some(d) = plane.transmit(now) {
                if std::mem::take(&mut first) {
                    let to = usize::from(d[5]);
                    let from = usize::from(d[6 + to]);
                    assert_eq!(d[7 + to + from], 0, "a token in call {call}");
                }
                let (mut a, mut b) = (vec![], vec![]);
                let d = BytesMut::from(&d[..]);
                match endpoint.handle(now, THERE, None, None, d, &mut a) {
                    Some(DatagramEvent::NewConnection(i)) => {
                        conn = endpoint.accept(i, now, &mut b, None).ok();
                    }
                    Some(DatagramEvent::ConnectionEvent(_, e)) => {
                        conn.as_mut().expect("its own").1.handle_event(e);
                    }
                    _ => {}
                }
            }
            let Some((h, c)) = conn.as_mut() else {
                continue;
            };
            while let Some(e) = c.poll_endpoint_events() {
                if let Some(e) = endpoint.handle_event(*h, e) {
                    c.handle_event(e);
                }
            }
            let mut out = vec![];
            while let Some(t) = c.poll_transmit(now, 1, &mut out) {
                plane.receive(now, &out[..t.size]);
                out.clear();
            }
        }
        assert!(plane.connected(now));
        let given = conn.expect("made").1.stats().frame_tx.new_token;
        assert_eq!(given, 2, "it has given some");
        plane.close(now, Code::Closed);
        while plane.transmit(now).is_some() {}
        now += Duration::from_secs(2);
    }
}

/// What it learns when this side ends the connection is a number.
#[test]
fn no_text_leaves() {
    for code in [Code::Closed, Code::Internal, Code::RuleChanged] {
        let mut h = Hostile::new(|_| {});
        let id = h.open().expect("room");
        h.conn.send_stream(id).write(b"x").expect("room");
        h.run(3);
        h.plane.close(h.now, code);
        let d = h.plane.transmit(h.now).expect("the last word");
        let mut buf = vec![];
        let e = h
            .endpoint
            .handle(h.now, THERE, None, None, BytesMut::from(&d[..]), &mut buf);
        let Some(DatagramEvent::ConnectionEvent(_, e)) = e else {
            panic!("it is for the connection")
        };
        h.conn.handle_event(e);
        let mut last = None;
        while let Some(e) = h.conn.poll() {
            last = Some(e);
        }
        let Some(QuicEvent::ConnectionLost {
            reason: quinn_proto::ConnectionError::ApplicationClosed(c),
        }) = last
        else {
            panic!("{last:?}")
        };
        assert_eq!(c.error_code, code.into());
        assert!(c.reason.is_empty());
    }
}
