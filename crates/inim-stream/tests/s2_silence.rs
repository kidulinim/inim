//! S2: silence, a node that starts anew, networks that go and come back: when
//! a `PING` goes out, when a connection ends, and that both sides learn of it
//! (spec §7.11, "When a connection may start", 4 to 8). The scenes are those
//! of docs/plans/e13-plan.md §2; there they ran 300 times and more, here a few
//! times each. `INIM_STREAM_RUNS=300` repeats that.

mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use inim_stream::{Code, End, Event, NoStream};
use support::*;

const HOUR: u64 = 3600;

fn runs() -> u64 {
    let n = std::env::var("INIM_STREAM_RUNS").ok();
    n.and_then(|n| n.parse().ok()).unwrap_or(10)
}

/// For a row of numbers: median, 90 %, the worst.
fn row(name: &str, v: &mut [f64]) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    let at = |q: usize| v[(v.len() - 1) * q / 100];
    let r = (at(50), at(90), at(100));
    eprintln!(
        "{name}: {:.1} / {:.1} / {:.1} s of {}",
        r.0,
        r.1,
        r.2,
        v.len()
    );
    r
}

fn ended(w: &World, side: usize) -> Option<Duration> {
    let e = w.pairs[0][side].events.iter();
    e.rev()
        .find(|e| matches!(e.1, Event::Ended { .. }))
        .map(|e| e.0)
}

/// Datagrams of both sides so far.
fn packets(w: &World) -> u64 {
    w.pairs[0][GUEST].out + w.pairs[0][HOST].out
}

#[test]
fn without_a_stream_it_ends_unsaid_after_three_minutes() {
    let mut w = World::new(CLEAN, 1);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    w.plane(GUEST).finish_writing(id).expect("open");
    w.plane(HOST).finish_writing(there).expect("open");
    assert!(w.run_until(s(20), |w| w.plane(GUEST).streams() == 0));
    let at = w.now;
    w.run(s(20));
    let out = packets(&w);
    w.run(s(140));
    let now = w.clock();
    assert!(w.plane(GUEST).connected(now), "still good for a stream");
    w.run(s(165));
    let now = w.clock();
    // it would arrive when the host has let go of it
    assert_eq!(w.plane(GUEST).open(now), Err(NoStream::NoConnection));
    w.run(at + s(178));
    assert!(w.pairs[0][GUEST].ends().is_empty(), "but not over yet");
    w.run(at + s(183));
    for side in [GUEST, HOST] {
        assert_eq!(w.pairs[0][side].ends(), [End::Unused]);
    }
    w.run(s(HOUR));
    assert_eq!(packets(&w), out, "not a packet in all that time");
}

/// A stream opened at the last moment finds the connection there, on the worst
/// path and with the clock of the host started earliest.
#[test]
fn the_last_moment_for_a_new_stream() {
    for seed in 0..runs() {
        let mut w = World::new(BAD, seed);
        w.connect(0);
        let made = w.pairs[0][GUEST].events[0].0;
        w.run(made + s(149));
        w.request(0);
        assert!(w.pairs[0][HOST].ends().is_empty());
    }
}

#[test]
fn an_open_stream_may_be_silent_for_hours() {
    let mut w = World::new(CLEAN, 2);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    w.run(s(20));
    let out = packets(&w);
    w.run(s(9 * HOUR));
    assert_eq!(packets(&w), out, "nobody asks and nobody ends it");
    assert_eq!(w.plane(HOST).write(there, b"done"), Ok(4));
    w.run(w.now + s(2));
    assert_eq!(w.pairs[0][GUEST].read(id), 4);
    // the first byte after hours of silence is no reason to ask either
    assert!(packets(&w) <= out + 3, "{} packets", packets(&w) - out);
    // after a day without a word it is over, for both
    w.run(w.now + s(25 * HOUR));
    for side in [GUEST, HOST] {
        assert_eq!(w.pairs[0][side].ends(), [End::Silent]);
    }
    assert!(packets(&w) <= out + 4);
}

/// A word on port 0 keeps a silent stream for another day.
#[test]
fn any_word_of_the_contact_counts_for_the_day() {
    let mut w = World::new(CLEAN, 3);
    w.connect(0);
    w.request(0);
    w.run(s(20 * HOUR));
    let now = w.clock();
    w.plane(HOST).heard(now);
    w.run(s(30 * HOUR));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Silent]);
    assert!(w.pairs[0][HOST].ends().is_empty());
}

/// One node starts anew during a silent stream; the other one gets its `HELLO`
/// ten seconds later.
#[test]
fn whoever_started_anew_says_that_it_knows_nothing() {
    for path in [USUAL, BAD] {
        for who in [GUEST, HOST] {
            let mut times = vec![];
            for seed in 0..runs() {
                let mut w = World::new(path, seed);
                w.connect(0);
                w.request(0);
                w.run(s(100));
                w.restart(0, who);
                w.run(s(110));
                let now = w.clock();
                w.plane(1 - who).hello(now);
                assert!(w.run_until(s(400), |w| ended(w, 1 - who).is_some()));
                assert_eq!(w.pairs[0][1 - who].ends(), [End::Unknown], "seed {seed}");
                times.push((w.now - s(110)).as_secs_f64());
            }
            let r = row(
                &format!("{}: started anew, side {who}", path.name),
                &mut times,
            );
            assert!(r.0 < 2.0 * path.trip && r.2 < 60.0, "{r:?}");
        }
    }
}

/// The same with a connection that has no stream just now: a new one must not
/// go out on it. And one that is still there stays, at the price of a question.
#[test]
fn a_hello_is_a_reason_to_ask_about_an_unused_connection() {
    for restarts in [true, false] {
        let mut w = World::new(CLEAN, 11);
        w.connect(0);
        w.run(s(20));
        if restarts {
            w.restart(0, HOST);
        }
        let (now, out) = (w.clock(), packets(&w));
        w.plane(GUEST).hello(now);
        w.run(s(23));
        let now = w.clock();
        assert_eq!(w.plane(GUEST).connected(now), !restarts);
        w.run(s(100));
        assert!(packets(&w) <= out + 4, "{} packets", packets(&w) - out);
    }
}

/// Another network: a silent connection without a stream says nothing.
#[test]
fn another_network_is_no_news_for_an_unused_connection() {
    let mut w = World::new(CLEAN, 12);
    w.connect(0);
    w.run(s(20));
    let out = packets(&w);
    let now = w.clock();
    w.plane(GUEST).network_changed(now);
    w.run(s(100));
    assert_eq!(packets(&w), out);
}

/// The network of both is away during a download, and both routers are told
/// when it is back.
#[test]
fn a_download_goes_on_after_an_outage_that_was_told() {
    for (path, long) in [(USUAL, 90), (BAD, 90), (USUAL, 150), (BAD, 150)] {
        let mut times = vec![];
        for seed in 0..runs() {
            let mut w = World::new(path, seed);
            w.connect(0);
            let id = w.request(0);
            w.serve(0, id, 100 << 20);
            let now = w.clock();
            w.plane(GUEST).expect(now, id, true).expect("open");
            let back = s(20 + long + seed % 10); // the time of the `PING`s is not that of the outage
            w.outage = Some((s(20), back));
            w.run(back);
            let before = w.pairs[0][GUEST].read(id);
            let now = w.clock();
            w.plane(GUEST).network_changed(now);
            w.plane(HOST).network_changed(now);
            let ok = w.run_until(back + s(200), |w| w.pairs[0][GUEST].read(id) > before);
            assert!(ok, "{} path, seed {seed}", path.name);
            times.push((w.now - back).as_secs_f64());
        }
        let r = row(&format!("{}: {long} s away, told", path.name), &mut times);
        assert!(r.0 < 4.0 * path.trip, "{r:?}");
    }
}

/// The same, and nobody is told: the provider's network, a router at home.
#[test]
fn and_after_one_that_was_not() {
    for (path, long, median) in [(USUAL, 90, 14.0), (BAD, 90, 20.0), (USUAL, 150, 14.0)] {
        let mut times = vec![];
        for seed in 0..runs() {
            let mut w = World::new(path, seed);
            w.connect(0);
            let id = w.request(0);
            w.serve(0, id, 100 << 20);
            let now = w.clock();
            w.plane(GUEST).expect(now, id, true).expect("open");
            let back = s(20 + long + seed % 10); // the time of the `PING`s is not that of the outage
            w.outage = Some((s(20), back));
            w.run(back);
            let before = w.pairs[0][GUEST].read(id);
            let out = packets(&w);
            assert!(out > 0);
            let ok = w.run_until(back + s(200), |w| w.pairs[0][GUEST].read(id) > before);
            assert!(ok, "{} path, seed {seed}", path.name);
            times.push((w.now - back).as_secs_f64());
        }
        let r = row(&format!("{}: {long} s away, untold", path.name), &mut times);
        assert!(r.0 < median, "{r:?}");
    }
}

/// The first word of the contact on port 0 after a silence brings the question
/// at once, and the next words bring no more of them.
#[test]
fn a_word_after_a_silence_is_a_reason_to_ask() {
    let mut w = World::new(CLEAN, 16);
    w.connect(0);
    let id = w.request(0);
    w.serve(0, id, 100 << 20);
    w.outage = Some((s(20), s(1000)));
    w.run(s(75));
    for (more, at) in [(1, 0), (0, 100), (0, 200)] {
        w.run(s(75) + Duration::from_millis(at));
        let (now, out) = (w.clock(), w.pairs[0][HOST].out);
        w.plane(HOST).heard(now);
        w.settle();
        assert_eq!(w.pairs[0][HOST].out, out + more, "{at} ms");
    }
}

/// An ssh session without input. The guest's computer sleeps for an hour, and
/// meanwhile the host's network changes. Then the guest wakes and types.
#[test]
fn a_silent_session_outlasts_a_contact_asleep() {
    for path in [USUAL, BAD] {
        for seed in 0..runs() {
            let mut w = World::new(path, seed);
            w.connect(0);
            let id = w.request(0);
            let there = w.theirs(0, id);
            w.run(s(100));
            w.outage = Some((s(100), s(3700)));
            w.run(s(700));
            let now = w.clock();
            w.plane(HOST).network_changed(now);
            w.run(s(3700));
            let now = w.clock();
            w.plane(GUEST).network_changed(now);
            w.run(s(3710));
            assert_eq!(w.plane(GUEST).write(id, b"ls\n"), Ok(3), "seed {seed}");
            let ok = w.run_until(s(3790), |w| w.pairs[0][HOST].read(there) == 10);
            assert!(ok, "{} path, seed {seed}", path.name);
        }
    }
}

/// What came to the guest while the handshake was still going on is
/// acknowledged soon after it, so the host waits for nothing when the network
/// goes away. The library forgot that in one connection of four on this path,
/// by chance, hence so many of them.
#[test]
fn what_came_during_the_handshake_is_acknowledged() {
    for n in 0..40 {
        let mut w = World::new(BAD, 8);
        w.connect(0);
        w.request(0);
        w.run(s(100));
        w.outage = Some((s(100), s(3700)));
        w.run(s(600));
        let ends = w.pairs[0][HOST].ends();
        assert!(ends.is_empty(), "connection {n}: {ends:?}");
    }
}

/// The host's network is away for longer than a connection lives; the guest
/// waits for the rest of a file and asks.
#[test]
fn whoever_waits_for_a_file_learns_that_the_host_gave_up() {
    for path in [USUAL, BAD] {
        let mut times = vec![];
        for seed in 0..runs() {
            let mut w = World::new(path, seed);
            w.connect(0);
            let id = w.request(0);
            w.serve(0, id, 100 << 20);
            let now = w.clock();
            w.plane(GUEST).expect(now, id, true).expect("open");
            w.outage = Some((s(40), s(250)));
            assert!(w.run_until(s(900), |w| ended(w, GUEST).is_some()));
            if w.pairs[0][GUEST].ends() == [End::Silent] {
                continue; // something of its own had been lost just before
            }
            assert_eq!(w.pairs[0][HOST].ends(), [End::Silent], "seed {seed}");
            times.push(w.now.as_secs_f64() - 250.0);
        }
        assert!(times.len() as u64 >= runs() * 8 / 10, "{}", times.len());
        let r = row(&format!("{}: the host gave up", path.name), &mut times);
        assert!(r.2 < 130.0, "{r:?}");
    }
}

/// The host's node starts anew and says nothing. Whoever waits for announced
/// bytes asks after a minute; whoever waits for a program does not, since a
/// program may think for as long as it likes.
#[test]
fn only_who_waits_for_announced_bytes_asks() {
    for due in [true, false] {
        let mut w = World::new(CLEAN, 13);
        w.connect(0);
        let id = w.request(0);
        w.run(s(10));
        let now = w.clock();
        w.plane(GUEST).expect(now, id, due).expect("open");
        let out = packets(&w);
        w.restart(0, HOST);
        w.run(s(60));
        assert!(w.pairs[0][GUEST].ends().is_empty());
        w.run(s(75));
        assert_eq!(w.pairs[0][GUEST].ends(), vec![End::Unknown; due.into()]);
        w.run(s(1000));
        assert!(due || packets(&w) < out, "it has asked");
        assert_eq!(w.pairs[0][GUEST].ends().len(), usize::from(due));
    }
}

/// And if nobody answers the question, the three minutes begin with it.
#[test]
fn a_question_without_an_answer_ends_it() {
    let mut w = World::new(CLEAN, 17);
    w.connect(0);
    let id = w.request(0);
    w.run(s(10));
    let now = w.clock();
    w.plane(GUEST).expect(now, id, true).expect("open");
    w.outage = Some((s(10), s(1000)));
    w.run(s(240));
    assert!(w.pairs[0][GUEST].ends().is_empty());
    w.run(s(251));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Silent]);
}

/// Something is unacknowledged for three minutes: over, and not before.
#[test]
fn three_minutes_without_an_answer() {
    let mut w = World::new(CLEAN, 14);
    w.connect(0);
    let id = w.request(0);
    w.run(s(10));
    w.outage = Some((s(10), s(1000)));
    assert_eq!(w.plane(GUEST).write(id, b"x"), Ok(1));
    w.run(s(188));
    assert!(w.pairs[0][GUEST].ends().is_empty());
    w.run(s(191));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Silent]);
    // and no more than one packet in ten seconds of it, with what QUIC repeats
    assert!(w.pairs[0][GUEST].out < 45, "{}", w.pairs[0][GUEST].out);
}

/// How the host may learn that the guest can be reached again.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Word {
    /// `network.changed`
    Network,
    /// a frame of the guest on port 0
    Frame,
    None,
}

/// A program of the host answers while the host's network is away, for longer
/// than a connection lives. The guest cannot know that bytes are due and does
/// not ask: only the host can tell it. Seconds until it knows, and the packets
/// of both sides in the hour after that.
fn untold_guest(path: Path, seed: u64, away: u64, word: Word) -> (f64, u64) {
    let mut w = World::new(path, seed);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    w.run(s(80));
    w.outage = Some((s(80), s(80 + away)));
    assert_eq!(w.plane(HOST).write(there, b"an answer"), Ok(9));
    w.run(s(80 + away));
    assert_eq!(w.pairs[0][HOST].ends(), [End::Silent]);
    assert!(w.pairs[0][GUEST].ends().is_empty());
    let now = w.clock();
    match word {
        Word::Network => w.plane(HOST).network_changed(now),
        Word::Frame => w.plane(HOST).heard(now),
        Word::None => {}
    }
    let long = w.now + s(24 * HOUR);
    assert!(
        w.run_until(long, |w| ended(w, GUEST).is_some()),
        "seed {seed}"
    );
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Closed(0)]);
    let took = w.now.as_secs_f64() - 80.0 - away as f64;
    let out = packets(&w);
    // frames go on, as between two who talk
    for _ in 0..360 {
        w.run(w.now + s(10));
        let now = w.clock();
        w.plane(HOST).heard(now);
        w.plane(GUEST).heard(now);
    }
    (took, packets(&w) - out)
}

#[test]
fn a_guest_who_does_not_ask_is_told_and_then_left_alone() {
    for path in [USUAL, BAD] {
        for (word, median) in [(Word::Network, 2.0), (Word::Frame, 2.0), (Word::None, 90.0)] {
            let (mut times, mut most) = (vec![], 0);
            for seed in 0..runs() {
                let (t, n) = untold_guest(path, seed, 290, word);
                times.push(t);
                most = most.max(n);
            }
            let r = row(
                &format!("{}: host gave up, {word:?}", path.name),
                &mut times,
            );
            assert!(r.0 <= median * path.trip, "{r:?}");
            assert!(most <= 8, "{most} packets in the hour after it knew");
        }
    }
}

/// The guest's packet is on its way at the moment the host gives up. It still
/// has the connection, so it has not got the end of it: its packet must not
/// stop the host from telling it.
#[test]
fn a_late_packet_does_not_stop_the_telling() {
    let mut w = World::new(CLEAN, 5);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    w.run(s(30));
    // the way to the guest is dead, the one back is not
    w.meddle = Some(Box::new(
        |_, _, side, d| {
            if side == HOST { vec![] } else { vec![d] }
        },
    ));
    assert_eq!(w.plane(HOST).write(there, b"an answer"), Ok(9));
    w.run(s(30) + Duration::from_millis(179_800));
    assert_eq!(w.plane(GUEST).write(id, b"x"), Ok(1));
    w.plane(GUEST).finish_writing(id).expect("open");
    w.run(s(212));
    assert_eq!(w.pairs[0][HOST].ends(), [End::Silent]);
    assert!(w.pairs[0][GUEST].ends().is_empty());
    let sent = w.pairs[0][HOST].out;
    // nothing of the guest's any more, so nothing would bring it a reset
    w.meddle = Some(Box::new(
        |_, _, side, d| {
            if side == GUEST { vec![] } else { vec![d] }
        },
    ));
    assert!(w.run_until(s(1000), |w| ended(w, GUEST).is_some()));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Closed(0)]);
    assert!(w.pairs[0][HOST].out > sent);
}

/// A contact that never comes back is told 32 times in a day and then no more;
/// one that writes on port 0 and does not take it, every ten seconds at most.
#[test]
fn the_last_word_becomes_rare_and_ends() {
    let gone = |code| {
        let mut w = World::new(CLEAN, 15);
        w.connect(0);
        w.request(0);
        w.run(s(30));
        w.outage = Some((s(30), s(1_000_000)));
        let now = w.clock();
        w.plane(HOST).close(now, code);
        w.settle();
        w
    };
    let mut w = gone(Code::RuleChanged);
    let out = w.pairs[0][HOST].out;
    let sent = |w: &World| w.pairs[0][HOST].out - out;
    // after 10, 30, 70, 150, 310, 630, 1270 and 2550 s, and then every hour
    w.run(s(31 + 2550));
    assert_eq!(sent(&w), 8);
    w.run(s(30 + 24 * HOUR));
    let day = sent(&w);
    assert!((28..=34).contains(&day), "{day}");
    w.run(s(30 + 100 * HOUR));
    assert_eq!(sent(&w), day);

    let mut w = gone(Code::RuleChanged);
    let out = w.pairs[0][HOST].out;
    for n in 1..=100 {
        w.run(s(30 + n));
        let now = w.clock();
        w.plane(HOST).heard(now);
    }
    assert!((8..=10).contains(&(w.pairs[0][HOST].out - out)));
}

/// The profile is locked or the contact removed: nothing is kept.
#[test]
fn a_locked_profile_keeps_nothing() {
    for (code, kept) in [(Code::ProfileLocked, false), (Code::RuleChanged, true)] {
        let mut w = World::new(CLEAN, 6);
        w.connect(0);
        w.request(0);
        w.run(s(30));
        w.outage = Some((s(30), s(35)));
        let now = w.clock();
        w.plane(HOST).close(now, code);
        w.run(s(600));
        assert_eq!(
            w.pairs[0][GUEST].ends().len(),
            usize::from(kept),
            "{code:?}"
        );
    }
}

/// With the window full of packets that nobody acknowledges, the last word
/// still goes out.
#[test]
fn a_full_window_does_not_hold_back_the_end() {
    let even = Path { loss: 0.0, ..USUAL };
    let mut w = World::new(even, 7);
    w.connect(0);
    let id = w.request(0);
    w.serve(0, id, 100 << 20);
    w.run(s(30));
    w.outage = Some((s(30), s(31)));
    w.run(s(31));
    let now = w.clock();
    let out = w.pairs[0][HOST].out;
    w.plane(HOST).close(now, Code::RuleChanged);
    w.settle();
    assert_eq!(w.pairs[0][HOST].out, out + 1);
    w.run(s(60));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Closed(4)]);
}

/// Two sides that both know nothing answer each other's resets, each one
/// shorter than the last. One in five seconds keeps that short.
#[test]
fn two_who_know_nothing_do_not_talk_about_it() {
    let mut w = World::new(CLEAN, 8);
    w.connect(0);
    let id = w.request(0);
    w.serve(0, id, 10_000);
    w.run(s(20));
    w.restart(0, HOST);
    w.plane(GUEST).write(id, &[7; 1500]).expect("open");
    w.settle();
    w.restart(0, GUEST);
    w.run(s(HOUR));
    assert!(packets(&w) <= 3, "{} packets", packets(&w));
}

/// The contact starts anew and calls again: what it had begun before is over,
/// and its streams with it.
#[test]
fn a_new_connection_replaces_the_one_before() {
    let mut w = World::new(CLEAN, 9);
    w.connect(0);
    let id = w.request(0);
    let there = w.theirs(0, id);
    w.run(s(30));
    w.restart(0, GUEST);
    let now = w.clock();
    w.plane(GUEST).connect(now).expect("begun");
    w.run(s(35));
    assert_eq!(w.pairs[0][HOST].ends(), [End::Replaced]);
    assert!(w.plane(HOST).write(there, b"x").is_err());
    let now = w.clock();
    assert!(w.plane(HOST).connected(now));
}

/// Nobody is there.
#[test]
fn a_call_without_an_answer_ends_after_a_minute() {
    let mut w = World::new(CLEAN, 10);
    w.outage = Some((s(0), s(HOUR)));
    let now = w.clock();
    w.plane(GUEST).connect(now).expect("begun");
    w.run(s(59));
    assert!(w.pairs[0][GUEST].ends().is_empty());
    w.run(s(61));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::NoAnswer]);
    let out = packets(&w);
    assert!(out <= 8, "{out} packets");
    w.run(s(HOUR));
    assert_eq!(packets(&w), out);
}

/// The first call is lost and so is its first repetition. The guest has a
/// connection when it has sent its last flight. That one is lost as well, with
/// everything else for `away`: when the host has the connection too.
fn lost_flight(seed: u64, away: Duration) -> f64 {
    let path = Path { loss: 0.0, ..BAD };
    let made = |w: &mut World, side: usize| {
        let ok = w.run_until(w.now + s(170), |w| {
            let now = w.clock();
            w.plane(side).connected(now)
        });
        assert!(ok, "seed {seed}: {:?}", w.pairs[0][side].ends());
        w.now
    };
    let call = || {
        let mut w = World::new(path, seed);
        let mut first = 3;
        w.meddle = Some(Box::new(move |_, _, side, d| {
            if side == GUEST && first > 0 {
                first -= 1;
                return vec![];
            }
            vec![d]
        }));
        w
    };
    let mut w = call();
    let now = w.clock();
    w.plane(GUEST).connect(now).expect("begun");
    let at = made(&mut w, GUEST);
    // the same once more, with the outage at that moment
    let mut w = call();
    w.outage = Some((at.saturating_sub(Duration::from_millis(1)), at + away));
    let now = w.clock();
    w.plane(GUEST).connect(now).expect("begun");
    assert_eq!(made(&mut w, GUEST), at);
    let there = made(&mut w, HOST);
    w.request(0);
    assert!(w.pairs[0].iter().all(|x| x.ends().is_empty()));
    (there - at).as_secs_f64()
}

/// Closed in the very moment in which the last flight would go out again: the
/// host learns of the end and not of the beginning.
#[test]
fn a_closed_connection_does_not_repeat_its_last_flight() {
    let mut w = World::new(CLEAN, 1);
    let now = w.clock();
    w.plane(GUEST).connect(now).expect("begun");
    assert!(w.run_until(s(20), |w| {
        let now = w.clock();
        w.plane(GUEST).connected(now)
    }));
    w.outage = Some((w.now, w.now + s(9)));
    let now = w.clock();
    w.plane(GUEST).open(now).expect("a stream");
    let now = w.clock() + s(10);
    w.plane(GUEST).close(now, Code::RuleChanged);
    let mut sizes = vec![];
    while let Some(d) = w.plane(GUEST).transmit(now) {
        sizes.push(d.len());
    }
    assert!(sizes.iter().all(|n| *n < 200), "{sizes:?}");
}

#[test]
fn the_last_flight_is_not_waited_for_long() {
    let mut v: Vec<f64> = (0..runs()).map(|n| lost_flight(n, s(1))).collect();
    let (_, _, worst) = row("last flight lost", &mut v);
    assert!(worst < 20.0, "{worst} s");
}

#[test]
fn and_a_host_that_waits_for_it_does_not_give_up_after_a_minute() {
    let mut v: Vec<f64> = (0..runs()).map(|n| lost_flight(n, s(70))).collect();
    let (_, _, worst) = row("last flight lost for 70 s", &mut v);
    assert!(worst < 90.0, "{worst} s");
}

/// What goes out again is the last flight, and not a packet from before the
/// host's answer that is older than ten seconds.
#[test]
fn nothing_older_goes_out_in_its_place() {
    for trip in 10..58 {
        let path = Path {
            trip: f64::from(trip),
            ..CLEAN
        };
        let mut w = World::new(path, 1);
        let all = Rc::new(RefCell::new(vec![]));
        let sent = all.clone();
        w.meddle = Some(Box::new(move |_, _, side, d| {
            if side == GUEST {
                sent.borrow_mut().push(d.clone());
            }
            vec![d]
        }));
        let now = w.clock();
        w.plane(GUEST).connect(now).expect("begun");
        assert!(w.run_until(s(60), |w| {
            let now = w.clock();
            w.plane(GUEST).connected(now)
        }));
        w.run(w.now + s(5));
        let mut v = all.borrow().clone();
        let n = v.len();
        v.sort();
        v.dedup();
        assert_eq!(v.len(), n, "one of them went out twice, {trip} s");
    }
}
