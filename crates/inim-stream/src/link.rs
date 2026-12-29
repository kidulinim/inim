//! One connection, and what this crate has in place of QUIC's idle limit and
//! keepalive: when it asks whether the other side is still there, and when it
//! takes the connection for over (spec §7.11, "When a connection may start",
//! 4 to 8).

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use quinn_proto::{Connection, ConnectionHandle, StreamEvent, StreamId};

use crate::ceiling::{Place, Valve};
use crate::event::{ConnId, End, Event, Stream};

/// A connection ends when something that counts has not been acknowledged for
/// this long, and when it has had no open stream for this long.
const LAPSE: Duration = Duration::from_secs(180);
/// Whoever begins a connection gives it up when it is not made in this time.
/// Whoever is asked waits for [`LAPSE`]: the other side may have it already and
/// only the last flight be missing, and then every packet of it would be
/// answered with a reset.
const HANDSHAKE: Duration = Duration::from_secs(60);
/// Who waits for announced bytes asks after so much silence.
const ASK: Duration = Duration::from_secs(60);
/// `PING`s are repeated after this time; so much silence is an outage.
pub(crate) const AGAIN: Duration = Duration::from_secs(10);

/// The two directions of a stream, and whether its end is still to come.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Halves {
    write: bool,
    pub read: bool,
    /// Since when bytes are due, see [`crate::Plane::expect`].
    pub due: Option<Instant>,
    /// `Readable` was said and not looked at.
    pub told: bool,
}

/// One connection with the contact, begun by either side.
pub(crate) struct Link {
    pub id: ConnId,
    pub handle: ConnectionHandle,
    pub conn: Connection,
    pub valve: Arc<Valve>,
    pub ours: bool,
    /// The handshake is done.
    pub made: bool,
    pub streams: BTreeMap<StreamId, Halves>,
    /// Somebody was told that there is no room for a stream.
    pub full: bool,
    /// Since when it has no stream; at the beginning, when it was begun.
    pub empty: Option<Instant>,
    /// The last packet of the contact on it.
    pub heard: Instant,
    /// The connection id the contact uses for it.
    pub cid: Option<[u8; 8]>,
    /// Whatever asks for an acknowledgement, and what of it counts.
    pub flies: Waiting,
    pub counts: Waiting,
    /// The next `PING` that goes out counts.
    pub asks: bool,
    /// The last `PING` of this plane.
    pub pinged: Option<Instant>,
    /// Of a connection of this side: the last flight of the handshake and when
    /// it goes out again, until the contact says that it has it. Before that
    /// the contact can read nothing else and says nothing, and the library
    /// repeats it by its count of losses, on a bad path after 40 s and more.
    pub flight: Option<(Vec<u8>, Instant)>,
    /// Of a connection of this side: when it says something once the handshake
    /// is over, so that what came meanwhile is acknowledged with it. The library
    /// may have forgotten that: an acknowledgement of the handshake stops the
    /// timer of those of the data, and then nothing starts it before ten packets
    /// more have come (quinn-proto 0.11.19).
    pub settles: Option<Instant>,
    /// It is to end for this.
    pub over: Option<End>,
    pub _place: Place,
}

/// Frames sent so far, by what follows from them.
struct Frames {
    /// They count for the limit of [`LAPSE`]: bytes of a stream, the end or the
    /// breaking off of one, and the handshake.
    counting: u64,
    pings: u64,
    /// All that are acknowledged, these and those included.
    all: u64,
}

impl Frames {
    fn of(c: &Connection) -> Frames {
        let f = c.stats().frame_tx;
        let counting = f.stream + f.reset_stream + f.stop_sending + f.crypto;
        let rest = f.ack_frequency
            + f.immediate_ack
            + f.data_blocked
            + f.stream_data_blocked
            + f.streams_blocked_bidi
            + f.streams_blocked_uni
            + f.max_data
            + f.max_stream_data
            + f.max_streams_bidi
            + f.max_streams_uni
            + f.new_connection_id
            + f.retire_connection_id
            + u64::from(f.handshake_done);
        Frames {
            counting,
            pings: f.ping,
            all: counting + f.ping + rest,
        }
    }
}

/// Packets that wait for an acknowledgement.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Waiting {
    /// The newest of them was sent then.
    newest: Option<Instant>,
    /// Since when one of them has waited, or since the last acknowledgement
    /// that came meanwhile.
    pub since: Option<Instant>,
}

impl Waiting {
    fn sent(&mut self, now: Instant) {
        self.newest = Some(now);
        self.since.get_or_insert(now);
    }

    /// Something was acknowledged; the newest of it was sent at `arrived`.
    fn heard(&mut self, arrived: Instant, now: Instant) {
        if self.since.is_some() {
            self.since = (self.newest > Some(arrived)).then_some(now);
        }
    }
}

impl Link {
    /// Sends a `PING` with the next packet, above the window if that is full.
    /// QUIC repeats a lost one by itself, but ever more seldom: see
    /// [`Link::next_ping`].
    pub fn ping(&mut self, now: Instant) {
        self.conn.ping();
        self.valve.get().open = true;
        self.pinged = Some(now);
    }

    /// The first packet after an outage may acknowledge one from before it: the
    /// contact had it and could not say so. The library takes the length of the
    /// outage for a round trip then, holds nothing for lost for one and a half
    /// times as long and spreads its packets over it. On a model every fifth
    /// download stood for another 20 s for that, and after an hour's sleep of
    /// the contact's computer it would be hours. So it forgets that number, and
    /// the `PING` brings it a true one.
    pub fn after_outage(&mut self, now: Instant) {
        self.conn.path_changed(now);
        self.ping(now);
    }

    pub fn transmit(&mut self, now: Instant, buf: &mut Vec<u8>) -> Option<Vec<u8>> {
        if self.conn.stats().frame_rx.handshake_done > 0 && self.flight.take().is_some() {
            // (sooner it would go without: the library adds an acknowledgement
            // once in a round trip and a bit)
            self.settles = Some(now + self.conn.rtt() + Duration::from_secs(1));
        }
        if let Some((d, due)) = &mut self.flight
            && now >= *due
        {
            *due = now + AGAIN;
            return Some(d.clone());
        }
        buf.clear();
        let before = Frames::of(&self.conn);
        let crypto = self.conn.stats().frame_tx.crypto;
        let size = self.conn.poll_transmit(now, 1, buf)?.size;
        let after = Frames::of(&self.conn);
        if self.ours && self.made && self.conn.stats().frame_tx.crypto > crypto {
            self.flight = Some((buf[..size].to_vec(), now + AGAIN));
        }
        if after.all > before.all {
            self.flies.sent(now);
        }
        let asked = self.asks && after.pings > before.pings;
        if after.counting > before.counting || asked {
            self.asks &= !asked;
            self.counts.sent(now);
        }
        Some(buf[..size].to_vec())
    }

    /// Looks at what the last acknowledgements were for.
    pub fn settle(&mut self, now: Instant) {
        let Some(arrived) = self.valve.get().arrived.take() else {
            return;
        };
        self.flies.heard(arrived, now);
        self.counts.heard(arrived, now);
    }

    pub fn stream(&mut self, now: Instant, e: &StreamEvent, events: &mut VecDeque<Event>) {
        let conn = self.id;
        match *e {
            StreamEvent::Opened { dir } => {
                while let Some(id) = self.conn.streams().accept(dir) {
                    self.enter(id);
                    events.push_back(Event::Opened(Stream { conn, id }));
                }
            }
            StreamEvent::Readable { id } => {
                if let Some(h) = self.streams.get_mut(&id)
                    && h.read
                    && !h.told
                {
                    h.told = true;
                    events.push_back(Event::Readable(Stream { conn, id }));
                }
            }
            StreamEvent::Writable { id } => {
                if self.streams.get(&id).is_some_and(|h| h.write) {
                    events.push_back(Event::Writable(Stream { conn, id }));
                }
            }
            StreamEvent::Finished { id } => {
                events.push_back(Event::Delivered(Stream { conn, id }));
                self.done(id, true, false, now);
            }
            StreamEvent::Stopped { id, error_code } => {
                let _ = self.conn.send_stream(id).reset(error_code); // as RFC 9000 §3.5 wants
                events.push_back(Event::Stopped(Stream { conn, id }, error_code.into()));
                self.done(id, true, false, now);
            }
            StreamEvent::Available { .. } => {
                if std::mem::take(&mut self.full) {
                    events.push_back(Event::Room);
                }
            }
        }
    }

    pub fn done(&mut self, id: StreamId, write: bool, read: bool, now: Instant) {
        if let Some(h) = self.streams.get_mut(&id) {
            h.write &= !write;
            h.read &= !read;
            if read {
                h.due = None;
            }
            if !h.write && !h.read {
                self.streams.remove(&id);
                if self.streams.is_empty() {
                    self.empty = Some(now);
                }
            }
        }
    }

    pub fn enter(&mut self, id: StreamId) {
        self.empty = None;
        self.streams.insert(
            id,
            Halves {
                write: true,
                read: true,
                due: None,
                told: false,
            },
        );
    }

    /// Since when it has waited for announced bytes.
    fn expects(&self) -> Option<Instant> {
        self.streams.values().filter_map(|h| h.due).min()
    }

    /// When a `PING` is due if nothing comes until then, and whether it counts.
    fn next_ping(&self) -> Option<(Instant, bool)> {
        if !self.made {
            return None;
        }
        let last = self.pinged.map_or(self.heard, |p| p.max(self.heard));
        if let Some(t) = self.counts.since {
            Some((last.max(t) + AGAIN, false))
        } else {
            self.expects().map(|t| (last.max(t) + ASK, true))
        }
    }

    /// How long a handshake may take.
    fn patience(&self) -> Duration {
        if self.ours { HANDSHAKE } else { LAPSE }
    }

    /// The first of this plane's own limits, which stand in place of the
    /// library's idle limit and its keepalive.
    pub fn due(&self) -> Option<Instant> {
        let ends = if self.made {
            self.empty.map(|t| t + LAPSE)
        } else {
            self.empty.map(|t| t + self.patience())
        };
        let ping = self.next_ping().map(|(t, _)| t);
        let flight = self.flight.as_ref().map(|f| f.1);
        let counts = self.counts.since.map(|t| t + LAPSE);
        [ends, counts, ping, flight, self.settles]
            .into_iter()
            .flatten()
            .min()
    }

    /// Whether it is over by one of these limits; sends the `PING`s that are due.
    pub fn limits(&mut self, now: Instant) -> Option<End> {
        if self.over.is_some() {
            return self.over;
        }
        if !self.made {
            return self
                .empty
                .is_some_and(|t| now >= t + self.patience())
                .then_some(End::NoAnswer);
        }
        if self.counts.since.is_some_and(|t| now >= t + LAPSE) {
            return Some(End::Silent);
        }
        if self.empty.is_some_and(|t| now >= t + LAPSE) {
            return Some(End::Unused);
        }
        if self.settles.is_some_and(|t| now >= t) {
            self.settles = None;
            self.ping(now);
        }
        if let Some((t, counts)) = self.next_ping()
            && now >= t
        {
            self.asks |= counts;
            self.ping(now);
        }
        None
    }
}
