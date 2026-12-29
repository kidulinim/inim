//! The connections with one contact.
//!
//! Whoever holds a [`Plane`] gives it every datagram of the contact on I2CP
//! port 1 ([`Plane::receive`]), calls [`Plane::on_timeout`] at
//! [`Plane::timeout`], tells it what happens beside it ([`Plane::heard`],
//! [`Plane::hello`], [`Plane::network_changed`]), and after each of these, and
//! after working on streams, takes out the datagrams ([`Plane::transmit`]) and
//! the events ([`Plane::poll`]) until there are none.
//!
//! To forget the contact at once and without a word (`ClearStreamPeer`), the
//! plane is dropped.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use quinn_proto::crypto::rustls::QuicClientConfig;
use quinn_proto::{
    ClientConfig, Connection, ConnectionHandle, DatagramEvent, Dir, Endpoint, EndpointConfig,
    EndpointEvent, Event as QuicEvent, Incoming, RandomConnectionIdGenerator, ReadError,
    ServerConfig, StreamId, WriteError,
};

use crate::ceiling::{Budget, Place, Places, Valve};
use crate::event::{
    Code, ConnId, End, Event, Gone, NoStream, Read, Stream, Traffic, Unreachable, Word, why,
};
use crate::key::{KeyRefused, PublicKey, StreamKey};
use crate::link::{AGAIN, Link, Waiting};
use crate::settings::Settings;
use crate::tls;

/// No new stream on a connection that has had none for this long: the other
/// side could end it while the first packet is on its way.
const STALE: Duration = Duration::from_secs(150);
/// Nothing heard of the contact for this long ends everything.
const DAY: Duration = Duration::from_secs(24 * 3600);
/// A kept `CONNECTION_CLOSE` goes out at intervals that double up to this.
const SELDOM: Duration = Duration::from_secs(3600);
/// At most one stateless reset in this time.
const RESETS: Duration = Duration::from_secs(5);
/// The contact begins at most one connection in this time.
const ACCEPT: Duration = Duration::from_secs(1);

/// The library wants network addresses. There is one peer here, the contact,
/// and it has no address.
const CONTACT: SocketAddr =
    SocketAddr::new(IpAddr::V6(Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1)), 1);

/// The connection id of a packet that is not of a handshake.
fn short_cid(datagram: &[u8]) -> Option<[u8; 8]> {
    let first = datagram.first()?;
    (first & 0x80 == 0)
        .then(|| datagram.get(1..9)?.try_into().ok())
        .flatten()
}

/// The last datagram of a connection that this side has ended while streams
/// were open. The contact may not have got it, and may have no reason to ask.
struct Kept {
    ours: bool,
    datagram: Vec<u8>,
    /// The connection id the contact used for that connection.
    cid: Option<[u8; 8]>,
    due: Instant,
    gap: Duration,
    sent: Option<Instant>,
    until: Instant,
}

impl Kept {
    /// At once, and from there on at growing intervals again.
    fn again(&mut self, now: Instant) {
        self.due = now;
        self.gap = AGAIN;
    }
}

/// The stream connections with one contact on one lane.
pub struct Plane {
    endpoint: Endpoint,
    client: Arc<QuicClientConfig>,
    server: ServerConfig,
    settings: Settings,
    lane: Arc<Budget>,
    places: Arc<Places>,
    links: Vec<Link>,
    next: u64,
    /// Whose turn it is to send.
    turn: usize,
    events: VecDeque<Event>,
    out: VecDeque<Vec<u8>>,
    kept: Vec<Kept>,
    /// The last word of the contact, on whichever port.
    heard: Instant,
    /// The last connection the contact has begun.
    accepted: Option<Instant>,
    buf: Vec<u8>,
}

impl fmt::Debug for Plane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plane")
            .field("connections", &self.links.len())
            .field("kept", &self.kept.len())
            .finish_non_exhaustive()
    }
}

impl Plane {
    /// `me`: the key made for this contact, `contact`: the one that came from
    /// it inside MLS. Another key on either side is another plane.
    pub fn new(
        me: &StreamKey,
        contact: &PublicKey,
        settings: Settings,
        lane: Arc<Budget>,
        places: Arc<Places>,
        now: Instant,
    ) -> Result<Plane, KeyRefused> {
        let mut e = EndpointConfig::new(me.reset_key());
        e.cid_generator(|| Box::new(RandomConnectionIdGenerator::new(8)))
            .supported_versions(vec![1])
            .grease_quic_bit(false)
            .min_reset_interval(RESETS)
            .max_udp_payload_size(settings.packet)
            .map_err(|_| KeyRefused)?;
        let mut server = ServerConfig::with_crypto(tls::server(me, contact)?);
        server
            .migration(false)
            .max_incoming(1)
            .incoming_buffer_size(16 << 10)
            .incoming_buffer_size_total(16 << 10);
        let any = Arc::new(server.clone());
        Ok(Plane {
            endpoint: Endpoint::new(Arc::new(e), Some(any), false, None),
            client: tls::client(me, contact)?,
            server,
            buf: Vec::with_capacity(usize::from(settings.packet)),
            settings,
            lane,
            places,
            links: Vec::new(),
            next: 0,
            turn: 0,
            events: VecDeque::new(),
            out: VecDeque::new(),
            kept: Vec::new(),
            heard: now,
            accepted: None,
        })
    }

    // ------------------------------------------------------ connections

    /// Sees to it that there is a connection for new streams: takes the one
    /// that is there or being made, or begins one. [`Event::Connected`] or
    /// [`Event::Ended`] follows if it was not made yet. Only to a warm contact
    /// (spec §7.11, "When a connection may start"), which the caller knows.
    pub fn connect(&mut self, now: Instant) -> Result<ConnId, Unreachable> {
        if let Some(i) = self.usable(now) {
            return Ok(self.links[i].id);
        }
        if let Some(l) = self.links.iter().find(|l| l.ours && !l.made) {
            return Ok(l.id);
        }
        let place = self.places.take().ok_or(Unreachable::Full)?;
        let valve = Arc::new(Valve::default());
        // a new one each time, and with it an empty store of tokens
        let mut c = ClientConfig::new(self.client.clone());
        c.transport_config(self.settings.transport(&self.lane, &valve));
        let (handle, conn) = self
            .endpoint
            .connect(now, c, CONTACT, tls::NAME)
            .map_err(|_| Unreachable::Library)?;
        Ok(self.add(now, handle, conn, valve, true, place))
    }

    fn add(
        &mut self,
        now: Instant,
        handle: ConnectionHandle,
        conn: Connection,
        valve: Arc<Valve>,
        ours: bool,
        place: Place,
    ) -> ConnId {
        let id = ConnId(self.next);
        self.next += 1;
        self.links.push(Link {
            id,
            handle,
            conn,
            valve,
            ours,
            made: false,
            streams: BTreeMap::new(),
            full: false,
            empty: Some(now),
            heard: now,
            cid: None,
            flies: Waiting::default(),
            counts: Waiting::default(),
            asks: false,
            pinged: None,
            flight: None,
            settles: None,
            over: None,
            _place: place,
        });
        id
    }

    /// The contact begins one. A connection it had begun before and not finished
    /// is nothing it still wants.
    fn incoming(&mut self, now: Instant, incoming: Incoming) {
        if self.accepted.is_some_and(|t| now < t + ACCEPT) {
            return self.endpoint.ignore(incoming); // its first packet comes again
        }
        while let Some(i) = self.links.iter().position(|l| !l.ours && !l.made) {
            self.drop_link(i);
        }
        self.buf.clear();
        let Some(place) = self.places.take() else {
            let t = self.endpoint.refuse(incoming, &mut self.buf);
            self.out.push_back(self.buf[..t.size].to_vec());
            return;
        };
        self.accepted = Some(now);
        let valve = Arc::new(Valve::default());
        let mut c = self.server.clone();
        c.transport_config(self.settings.transport(&self.lane, &valve));
        match self
            .endpoint
            .accept(incoming, now, &mut self.buf, Some(Arc::new(c)))
        {
            Ok((handle, conn)) => {
                self.add(now, handle, conn, valve, false, place);
            }
            Err(e) => {
                if let Some(t) = e.response {
                    self.out.push_back(self.buf[..t.size].to_vec());
                }
            }
        }
    }

    /// The connection for a new stream: made, and in use not long ago. The
    /// youngest, for that is the one the contact surely has as well.
    fn usable(&self, now: Instant) -> Option<usize> {
        self.links
            .iter()
            .rposition(|l| l.made && l.empty.is_none_or(|t| now < t + STALE))
    }

    fn link(&mut self, conn: ConnId) -> Option<&mut Link> {
        self.links.iter_mut().find(|l| l.id == conn)
    }

    /// Without a packet. What the contact still sends on it is answered with a
    /// stateless reset.
    fn drop_link(&mut self, i: usize) -> Link {
        let l = self.links.remove(i);
        self.endpoint
            .handle_event(l.handle, EndpointEvent::drained());
        l
    }

    /// Ends every connection. The contact learns the reason, at once or, if
    /// streams were open, when it can be reached within a day; for that the
    /// plane has to live on.
    pub fn close(&mut self, now: Instant, code: Code) {
        while !self.links.is_empty() {
            self.finish(now, 0, End::Here(code), Word::Code(code));
        }
    }

    fn finish(&mut self, now: Instant, i: usize, end: End, word: Word) {
        let mut l = self.drop_link(i);
        if let Word::Code(code) = word {
            l.conn.close(now, code.into(), Bytes::new());
        }
        if word != Word::Nothing {
            // `CONNECTION_CLOSE` is held back by a full window like data, and
            // nothing would ever empty that one again (quinn issue #2785)
            l.valve.get().open = true;
            l.flight = None; // or it would go out in its place
            if let Some(datagram) = l.transmit(now, &mut self.buf) {
                self.out.push_back(datagram.clone());
                if !l.streams.is_empty() && word != Word::Code(Code::ProfileLocked) {
                    self.kept.push(Kept {
                        ours: l.ours,
                        datagram,
                        cid: l.cid,
                        due: now + AGAIN,
                        gap: AGAIN * 2,
                        sent: Some(now),
                        until: now + DAY,
                    });
                }
            }
        }
        if l.ours || l.made || matches!(end, End::KeyRefused | End::Version) {
            self.events.push_back(Event::Ended { conn: l.id, end });
        }
    }

    // --------------------------------------------------------- the world

    /// A datagram of the contact on port 1.
    pub fn receive(&mut self, now: Instant, datagram: &[u8]) {
        // No plane sends one that long, and the reset that answers a packet of
        // no connection may be nearly as long as the packet.
        if datagram.len() > usize::from(self.settings.packet) {
            return;
        }
        self.heard = now;
        self.buf.clear();
        let e = self.endpoint.handle(
            now,
            CONTACT,
            None,
            None,
            BytesMut::from(datagram),
            &mut self.buf,
        );
        match e {
            Some(DatagramEvent::NewConnection(i)) => self.incoming(now, i),
            Some(DatagramEvent::ConnectionEvent(h, e)) => {
                if let Some(l) = self.links.iter_mut().find(|l| l.handle == h) {
                    let long = AGAIN.max(3 * l.conn.rtt());
                    let late = l.made && l.flies.since.is_some_and(|t| now >= t + long);
                    l.heard = now;
                    l.cid = short_cid(datagram).or(l.cid);
                    l.conn.handle_event(e);
                    if late {
                        l.after_outage(now);
                    }
                }
            }
            answer => {
                if let Some(DatagramEvent::Response(t)) = answer {
                    self.out.push_back(self.buf[..t.size].to_vec());
                }
                if let Some(cid) = short_cid(datagram) {
                    self.stray(now, cid);
                }
            }
        }
        self.drive(now);
    }

    /// A packet that belongs to no connection. Either the contact still has one
    /// that was ended here: then it has not got the `CONNECTION_CLOSE`, and gets
    /// it again. Or it is the stateless reset that answers one, with random
    /// bytes in place of an id: the contact has no such connection, and there
    /// is nothing left to tell it. Taken for a word of the contact, every
    /// datagram would bring a reset and every reset a datagram.
    fn stray(&mut self, now: Instant, cid: [u8; 8]) {
        if let Some(k) = self.kept.iter_mut().find(|k| k.cid == Some(cid)) {
            k.again(now);
        } else if let Some(i) = (0..self.kept.len()).max_by_key(|&i| self.kept[i].sent) {
            self.kept.remove(i);
        }
    }

    /// A frame of the contact on port 0. After an outage of which nobody told
    /// this side it is a reason to ask about what waits: by itself that would
    /// be sent again only later.
    pub fn heard(&mut self, now: Instant) {
        let quiet = now >= self.heard + AGAIN;
        self.heard = now;
        for k in &mut self.kept {
            k.again(now);
        }
        for l in &mut self.links {
            if quiet && l.made && l.counts.since.is_some() {
                l.ping(now);
            }
        }
    }

    /// The contact's `HELLO`: its node may have started anew, and then it knows
    /// none of these connections. One without a stream is asked about as well:
    /// the next stream would go out on it and be lost.
    pub fn hello(&mut self, now: Instant) {
        self.heard(now);
        for l in &mut self.links {
            if l.made {
                l.asks = true;
                l.ping(now);
            }
        }
    }

    /// `network.changed` (spec §7.8). The way is another one, and whatever was
    /// under way is lost. The `PING` does not count, for the contact's computer
    /// may be asleep, and a silent session has to outlast that.
    pub fn network_changed(&mut self, now: Instant) {
        for k in &mut self.kept {
            k.again(now);
        }
        for l in &mut self.links {
            l.conn.path_changed(now);
            if l.made && !l.streams.is_empty() {
                l.ping(now);
            }
        }
    }

    /// When [`Plane::on_timeout`] is to be called, if nothing happens before.
    pub fn timeout(&mut self) -> Option<Instant> {
        let last = self.kept.iter().filter_map(|k| k.sent).max();
        let mut next = self.kept.iter().map(|k| k.due.min(k.until)).min();
        if let (Some(n), Some(t)) = (next, last) {
            next = Some(n.max(t + AGAIN));
        }
        if !self.links.is_empty() {
            next = Some(next.map_or(self.heard + DAY, |n| n.min(self.heard + DAY)));
        }
        for l in &mut self.links {
            for t in [l.conn.poll_timeout(), l.due()].into_iter().flatten() {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        }
        next
    }

    pub fn on_timeout(&mut self, now: Instant) {
        for l in &mut self.links {
            if l.conn.poll_timeout().is_some_and(|t| t <= now) {
                l.conn.handle_timeout(now);
            }
        }
        self.drive(now);
    }

    /// The next datagram for the contact.
    pub fn transmit(&mut self, now: Instant) -> Option<Vec<u8>> {
        loop {
            if let Some(d) = self.out.pop_front().or_else(|| self.kept_due(now)) {
                return Some(d);
            }
            let n = self.links.len();
            for k in 0..n {
                let i = (self.turn + k) % n;
                if let Some(d) = self.links[i].transmit(now, &mut self.buf) {
                    self.turn = (i + 1) % n;
                    return Some(d);
                }
            }
            if !self.drive(now) {
                return None;
            }
        }
    }

    /// The kept datagrams that are due, one in ten seconds: the answer to one
    /// must not be taken for that to another.
    fn kept_due(&mut self, now: Instant) -> Option<Vec<u8>> {
        self.kept.retain(|k| now < k.until);
        if let Some(t) = self.kept.iter().filter_map(|k| k.sent).max()
            && now < t + AGAIN
        {
            return None;
        }
        let k = self
            .kept
            .iter_mut()
            .filter(|k| k.due <= now)
            .min_by_key(|k| k.due)?;
        k.due = now + k.gap;
        k.gap = (k.gap * 2).min(SELDOM);
        k.sent = Some(now);
        Some(k.datagram.clone())
    }

    /// The next event.
    pub fn poll(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    // ----------------------------------------------------------- inside

    /// Takes from every connection what it has to say, and ends those that are
    /// over. Whether there was anything.
    fn drive(&mut self, now: Instant) -> bool {
        let mut any = false;
        let mut i = 0;
        while i < self.links.len() {
            let (said, end) = self.listen(now, i);
            any |= said;
            let l = &mut self.links[i];
            let end = end.or_else(|| {
                let end = l.limits(now)?;
                let word = if end == End::Silent && !l.streams.is_empty() {
                    Word::Code(Code::Closed)
                } else {
                    Word::Nothing
                };
                Some((end, word))
            });
            if let Some((end, word)) = end {
                self.finish(now, i, end, word);
                any = true;
            } else if now >= self.heard + DAY {
                self.finish(now, i, End::Silent, Word::Nothing);
                any = true;
            } else {
                i += 1;
            }
        }
        any
    }

    fn listen(&mut self, now: Instant, i: usize) -> (bool, Option<(End, Word)>) {
        let mut any = false;
        loop {
            let l = &mut self.links[i];
            let mut more = false;
            while let Some(e) = l.conn.poll_endpoint_events() {
                more = true;
                if let Some(e) = self.endpoint.handle_event(l.handle, e) {
                    l.conn.handle_event(e);
                }
            }
            l.settle(now);
            while let Some(e) = l.conn.poll() {
                more = true;
                match e {
                    QuicEvent::Connected => {
                        l.made = true;
                        l.empty = Some(now);
                        let (conn, ours) = (l.id, l.ours);
                        self.events.push_back(Event::Connected { conn, ours });
                        // whoever began it has let go of the one before
                        self.kept.retain(|k| k.ours != ours);
                        for old in &mut self.links {
                            if old.ours == ours && old.id < conn {
                                old.over = Some(End::Replaced);
                            }
                        }
                        break;
                    }
                    QuicEvent::ConnectionLost { reason } => return (true, Some(why(&reason))),
                    QuicEvent::Stream(e) => l.stream(now, &e, &mut self.events),
                    _ => {}
                }
            }
            any |= more;
            if !more {
                return (any, None);
            }
        }
    }

    // ---------------------------------------------------------- streams

    /// A new stream on the connection that is there; [`Plane::connect`] makes
    /// one. The contact learns of it with the first bytes.
    pub fn open(&mut self, now: Instant) -> Result<Stream, NoStream> {
        let i = self.usable(now).ok_or(NoStream::NoConnection)?;
        let l = &mut self.links[i];
        let Some(id) = l.conn.streams().open(Dir::Bi) else {
            l.full = true;
            return Err(NoStream::Full);
        };
        l.enter(id);
        Ok(Stream { conn: l.id, id })
    }

    fn at(&mut self, s: Stream) -> Result<(&mut Link, StreamId), Gone> {
        let l = self.link(s.conn).ok_or(Gone)?;
        if l.streams.contains_key(&s.id) {
            Ok((l, s.id))
        } else {
            Err(Gone)
        }
    }

    /// How many of the bytes were taken. Fewer than given: the rest after
    /// [`Event::Writable`].
    pub fn write(&mut self, s: Stream, bytes: &[u8]) -> Result<usize, Gone> {
        let (l, id) = self.at(s)?;
        match l.conn.send_stream(id).write(bytes) {
            Ok(n) => Ok(n),
            Err(WriteError::Blocked) => Ok(0),
            Err(WriteError::Stopped(_) | WriteError::ClosedStream) => Err(Gone),
        }
    }

    /// Nothing more will be written. The other direction goes on.
    pub fn finish_writing(&mut self, s: Stream) -> Result<(), Gone> {
        let (l, id) = self.at(s)?;
        l.conn.send_stream(id).finish().map_err(|_| Gone)
    }

    /// Breaks off writing: what the contact has got is not the whole.
    pub fn cut(&mut self, now: Instant, s: Stream, code: Code) -> Result<(), Gone> {
        let (l, id) = self.at(s)?;
        let r = l.conn.send_stream(id).reset(code.into());
        l.done(id, true, false, now);
        r.map_err(|_| Gone)
    }

    /// Reads no more: the contact is told to stop.
    pub fn stop(&mut self, now: Instant, s: Stream, code: Code) -> Result<(), Gone> {
        let (l, id) = self.at(s)?;
        let r = l.conn.recv_stream(id).stop(code.into());
        l.done(id, false, true, now);
        r.map_err(|_| Gone)
    }

    /// The next bytes in their order, at most `most`. Reading out of order does
    /// not exist here (CVE-2026-142232).
    pub fn read(&mut self, now: Instant, s: Stream, most: usize) -> Result<Read, Gone> {
        let (l, id) = self.at(s)?;
        let found = {
            let mut r = l.conn.recv_stream(id);
            let mut chunks = r.read(true).map_err(|_| Gone)?;
            let found = match chunks.next(most) {
                Ok(Some(c)) => Read::Bytes(c.bytes),
                Ok(None) => Read::End,
                Err(ReadError::Blocked) => Read::Nothing,
                Err(ReadError::Reset(code)) => Read::Cut(code.into()),
            };
            let _ = chunks.finalize(); // `transmit` comes after this in any case
            found
        };
        if let Some(h) = l.streams.get_mut(&id) {
            h.told = false;
        }
        if matches!(found, Read::End | Read::Cut(_)) {
            l.done(id, false, true, now);
        }
        Ok(found)
    }

    /// Whether bytes of the contact are due on this stream: an answer to a
    /// request, the rest of a file. If nothing comes then, this side asks after
    /// a minute whether the contact still knows the connection. Without it (a
    /// program that thinks) silence is not looked into.
    pub fn expect(&mut self, now: Instant, s: Stream, due: bool) -> Result<(), Gone> {
        let (l, id) = self.at(s)?;
        if let Some(h) = l.streams.get_mut(&id).filter(|h| h.read) {
            h.due = due.then(|| h.due.unwrap_or(now));
        }
        Ok(())
    }

    /// Streams with a higher number go first; 0 at the beginning.
    pub fn prefer(&mut self, s: Stream, priority: i32) -> Result<(), Gone> {
        let (l, id) = self.at(s)?;
        l.conn
            .send_stream(id)
            .set_priority(priority)
            .map_err(|_| Gone)
    }

    // ---------------------------------------------------------- display

    /// Whether a stream could be opened now.
    #[must_use]
    pub fn connected(&self, now: Instant) -> bool {
        self.usable(now).is_some()
    }

    /// Open streams, of both sides.
    #[must_use]
    pub fn streams(&self) -> usize {
        self.links.iter().map(|l| l.streams.len()).sum()
    }

    #[must_use]
    pub fn traffic(&self, conn: ConnId) -> Option<Traffic> {
        let s = self.links.iter().find(|l| l.id == conn)?.conn.stats();
        Some(Traffic {
            sent: s.udp_tx.bytes,
            received: s.udp_rx.bytes,
            packets_sent: s.path.sent_packets,
            packets_lost: s.path.lost_packets,
            window: s.path.cwnd,
            round_trip: s.path.rtt,
        })
    }
}
