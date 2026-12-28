//! S1: connections and streams of two planes on a clean path: what the
//! interface promises.

mod support;

use inim_stream::{Budget, Code, End, Event, NoStream, Places, Plane, Read, Settings, Unreachable};
use support::*;

#[test]
fn connects_with_one_packet_each_way_before_the_first_byte() {
    let mut w = World::new(CLEAN, 1);
    w.connect(0);
    let conn = w.pairs[0][GUEST].events[0];
    assert!(matches!(conn.1, Event::Connected { ours: true, .. }));
    // one round trip for the guest, half of one more for the host
    assert!(conn.0 < std::time::Duration::from_millis(1100), "{conn:?}");
    let host = w.pairs[0][HOST].events[0];
    assert!(matches!(host.1, Event::Connected { ours: false, .. }));
    let id = w.request(0);
    w.serve(0, id, 100_000);
    assert!(w.run_until(s(60), |w| w.pairs[0][GUEST].sinks[&id].1.is_some()));
    assert_eq!(w.pairs[0][GUEST].sinks[&id], (100_000, Some(Read::End)));
}

#[test]
fn the_first_flight_is_one_datagram() {
    let mut w = World::new(CLEAN, 1);
    let now = w.clock();
    w.plane(GUEST).connect(now).expect("begun");
    let first = w.plane(GUEST).transmit(now).expect("a datagram");
    assert_eq!(first.len(), 1773, "padded, and one");
    assert!(w.plane(GUEST).transmit(now).is_none());
    // asking again begins nothing
    w.plane(GUEST).connect(now).expect("the same");
    assert!(w.plane(GUEST).transmit(now).is_none());
}

#[test]
fn each_direction_has_its_own_end() {
    let mut w = World::new(CLEAN, 2);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    w.plane(GUEST).finish_writing(id).expect("open");
    assert!(w.run_until(s(20), |w| w.pairs[0][HOST].sinks[&there].1
        == Some(Read::End)));
    // the host still writes, long after
    w.run(s(30));
    assert_eq!(w.plane(HOST).write(there, b"later"), Ok(5));
    w.plane(HOST).finish_writing(there).expect("open");
    assert!(w.run_until(s(40), |w| w.pairs[0][GUEST].sinks[&id].1 == Some(Read::End)));
    assert_eq!(w.pairs[0][GUEST].read(id), 5);
    w.run(s(40));
    assert_eq!((w.plane(GUEST).streams(), w.plane(HOST).streams()), (0, 0));
    assert!(w.plane(GUEST).write(id, b"x").is_err(), "it is gone");
}

/// `Readable` comes again whenever there is something new after "nothing now",
/// and once for as long as nobody looks.
#[test]
fn what_is_new_is_said_once() {
    let mut w = World::new(CLEAN, 11);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    w.pairs[0][GUEST].sinks.clear(); // this test reads by itself
    let said = |w: &World| {
        let e = w.pairs[0][GUEST].events.iter();
        e.filter(|e| e.1 == Event::Readable(id)).count()
    };
    for round in 1..4 {
        for _ in 0..3 {
            assert_eq!(w.plane(HOST).write(there, b"abc"), Ok(3));
            w.run(w.now + s(2));
            assert_eq!(said(&w), round);
        }
        let now = w.clock();
        let mut got = 0;
        while let Ok(Read::Bytes(b)) = w.plane(GUEST).read(now, id, 5) {
            assert!(b.len() <= 5);
            got += b.len();
        }
        assert_eq!(got, 9);
    }
}

/// A cut stream must never look like a whole one.
#[test]
fn a_cut_stream_says_so() {
    let mut w = World::new(CLEAN, 3);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    assert_eq!(w.plane(HOST).write(there, &[1; 5000]), Ok(5000));
    w.run(w.now + s(3));
    let now = w.clock();
    w.plane(HOST)
        .cut(now, there, Code::RuleChanged)
        .expect("open");
    w.run(w.now + s(3));
    assert_eq!(w.pairs[0][GUEST].sinks[&id], (5000, Some(Read::Cut(4))));
}

#[test]
fn who_reads_no_more_stops_the_writer() {
    let mut w = World::new(CLEAN, 4);
    w.connect(0);
    let id = w.request(0);
    w.serve(0, id, 50 << 20);
    w.run(s(10));
    let now = w.clock();
    w.pairs[0][GUEST].sinks.clear();
    w.plane(GUEST).stop(now, id, Code::Closed).expect("open");
    w.run(s(14));
    let there = w.theirs(0, id);
    let told = w.pairs[0][HOST].events.iter().map(|e| e.1);
    assert!(told.into_iter().any(|e| e == Event::Stopped(there, 0)));
    assert!(w.pairs[0][HOST].sources.is_empty(), "it has stopped");
    let sent = w.pairs[0][HOST].out;
    w.run(s(60));
    assert!(w.pairs[0][HOST].out < sent + 200, "and nothing more flows");
}

/// Whoever does not read holds up the writer and not the others.
#[test]
fn an_unread_stream_holds_up_itself_alone() {
    let mut w = World::new(CLEAN, 5);
    w.connect(0);
    let (a, b) = (w.request(0), w.request(0));
    w.pairs[0][GUEST].sinks.remove(&a);
    w.serve(0, a, 8 << 20);
    w.run(s(30));
    let there = w.theirs(0, a);
    let left = w.pairs[0][HOST].sources[&there];
    assert_eq!(
        (8 << 20) - left,
        1 << 20,
        "as much as the guest takes unread"
    );
    w.serve(0, b, 300_000);
    assert!(w.run_until(s(60), |w| w.pairs[0][GUEST].sinks[&b].1.is_some()));
    w.pairs[0][GUEST].sinks.insert(a, (0, None));
    assert!(w.run_until(s(200), |w| w.pairs[0][GUEST].sinks[&a].1.is_some()));
    assert_eq!(w.pairs[0][GUEST].read(a), 8 << 20);
}

#[test]
fn sixty_four_streams_and_no_more() {
    let mut w = World::new(CLEAN, 6);
    w.connect(0);
    let now = w.clock();
    let ids: Vec<_> = (0..64)
        .map(|_| w.plane(GUEST).open(now).expect("room"))
        .collect();
    assert_eq!(w.plane(GUEST).open(now), Err(NoStream::Full));
    for id in &ids {
        w.plane(GUEST).write(*id, b"x").expect("open");
        w.plane(GUEST).finish_writing(*id).expect("open");
    }
    w.run(s(10));
    let now = w.clock();
    assert_eq!(w.pairs[0][HOST].opened.len(), 64);
    // as soon as some are over there is room again, and that is said
    for id in std::mem::take(&mut w.pairs[0][HOST].opened) {
        w.plane(HOST).finish_writing(id).expect("open");
    }
    for id in &ids {
        w.pairs[0][GUEST].sinks.insert(*id, (0, None));
    }
    w.run(s(20));
    assert!(w.pairs[0][GUEST].events.iter().any(|e| e.1 == Event::Room));
    assert!(w.plane(GUEST).open(now).is_ok());
}

/// Both begin at once, before either knows of the other.
#[test]
fn two_connections_at_once_do_no_harm() {
    let mut w = World::new(CLEAN, 7);
    let now = w.clock();
    w.plane(GUEST).connect(now).expect("begun");
    w.plane(HOST).connect(now).expect("begun");
    w.run(s(5));
    for side in [GUEST, HOST] {
        assert_eq!(w.pairs[0][side].events.len(), 2, "both are made, for both");
        assert!(w.pairs[0][side].ends().is_empty());
    }
    let id = w.request(0);
    w.serve(0, id, 10_000);
    assert!(w.run_until(s(20), |w| w.pairs[0][GUEST].sinks[&id].1.is_some()));
}

#[test]
fn another_key_is_refused_on_either_side() {
    for wrong in [GUEST, HOST] {
        let mut w = World::new(CLEAN, 8);
        let (g, h, x) = (key(100), key(200), key(3));
        let lane = Budget::new(384 << 10);
        // the guest calls with a key the host does not know, or expects a key
        // the host does not have
        let side = if wrong == GUEST {
            w.side(x, h.public(), lane)
        } else {
            w.side(g, x.public(), lane)
        };
        w.pairs[0][GUEST] = side;
        let now = w.clock();
        w.plane(GUEST).connect(now).expect("begun");
        w.run(s(100));
        for side in [GUEST, HOST] {
            assert_eq!(w.pairs[0][side].ends(), [End::KeyRefused], "{wrong} {side}");
        }
        assert!(w.pairs[0][HOST].opened.is_empty());
        assert!(
            !w.pairs[0][HOST]
                .events
                .iter()
                .any(|e| matches!(e.1, Event::Connected { .. }))
        );
    }
}

#[test]
fn a_profile_has_so_many_connections() {
    let mut w = World::new(CLEAN, 9);
    let now = w.clock();
    let places = Places::new(1);
    let lane = Budget::new(384 << 10);
    let (g, h) = (key(100), key(200));
    let plane = |me: &inim_stream::StreamKey, to: &inim_stream::StreamKey| {
        let set = Settings::default();
        Plane::new(me, &to.public(), set, lane.clone(), places.clone(), now).expect("plane")
    };
    let mut other = plane(&key(5), &key(6));
    other.connect(now).expect("the one place");
    w.pairs[0][HOST].plane = plane(&h, &g);
    assert_eq!(w.plane(HOST).connect(now), Err(Unreachable::Full));
    w.plane(GUEST).connect(now).expect("begun");
    w.run(s(5));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Full]);
    drop(other);
    w.connect(0);
}

/// The one with which a rule is changed, the profile locked, a key replaced.
#[test]
fn closing_says_why_and_nothing_else() {
    let mut w = World::new(CLEAN, 10);
    w.connect(0);
    let id = w.request(0);
    let now = w.clock();
    w.plane(HOST).close(now, Code::ProfileLocked);
    w.run(w.now + s(3));
    assert_eq!(w.pairs[0][HOST].ends(), [End::Here(Code::ProfileLocked)]);
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Closed(5)]);
    assert!(w.plane(GUEST).write(id, b"x").is_err());
    let out = (w.pairs[0][GUEST].out, w.pairs[0][HOST].out);
    w.run(s(200_000));
    assert_eq!(out, (w.pairs[0][GUEST].out, w.pairs[0][HOST].out));
}
