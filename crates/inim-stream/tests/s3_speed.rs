//! S3: how fast, and what waits behind it. The rows of docs/plans/e13-plan.md
//! that compare the ways of congestion control are printed by
//! `cargo test --release -p inim-stream --test s3_speed -- --ignored --nocapture`.

mod support;

use inim_stream::{Congestion, Settings};
use support::*;

/// So many guests load from one host for `secs` seconds. KB/s of all together
/// from the tenth second on; seconds at the bottleneck, median and 90 %; share
/// of the packets that found no room there; the slowest guest against the
/// fastest.
fn load(path: Path, cc: Congestion, seed: u64, guests: u8, secs: u64) -> [f64; 5] {
    let settings = Settings {
        congestion: cc,
        ..Settings::default()
    };
    let mut w = World::with(path, seed, guests, settings);
    let mut ids = vec![];
    for p in 0..usize::from(guests) {
        w.connect(p);
        let id = w.request(p);
        ids.push(id);
    }
    for (p, id) in ids.iter().enumerate() {
        w.serve(p, *id, 1 << 30);
    }
    let start = w.now + s(10);
    w.run(start);
    let read = |w: &World| -> Vec<usize> {
        let all = ids.iter().enumerate();
        all.map(|(p, id)| w.pairs[p][GUEST].read(*id)).collect()
    };
    let (before, room) = (read(&w), w.dropped());
    let mut waits = vec![];
    for k in 0..secs * 4 {
        w.run(start + std::time::Duration::from_millis(250 * k));
        waits.push(w.waiting());
    }
    waits.sort_by(f64::total_cmp);
    let after = read(&w);
    let got: Vec<f64> = after
        .iter()
        .zip(&before)
        .map(|(a, b)| (a - b) as f64)
        .collect();
    let (d, n) = w.dropped();
    let most = got.iter().copied().fold(1.0, f64::max);
    let least = got.iter().copied().fold(f64::INFINITY, f64::min);
    [
        got.iter().sum::<f64>() / secs as f64 / 1e3,
        waits[waits.len() / 2],
        waits[waits.len() * 9 / 10],
        (d - room.0) as f64 / (n - room.1).max(1) as f64,
        least / most,
    ]
}

fn mean(rows: &[[f64; 5]]) -> [f64; 5] {
    std::array::from_fn(|i| rows.iter().map(|r| r[i]).sum::<f64>() / rows.len() as f64)
}

#[test]
#[ignore = "prints a table"]
fn table_of_the_ways_to_control_congestion() {
    let runs = std::env::var("INIM_STREAM_RUNS").ok();
    let runs: u64 = runs.and_then(|n| n.parse().ok()).unwrap_or(8);
    eprintln!("| Path, guests | | KB/s | waits (median / 90 %) | no room | slowest : fastest |");
    for path in [GOOD, USUAL, BAD, SLOW] {
        for guests in [1, 2, 5] {
            for cc in [Congestion::Rounds, Congestion::Bbr, Congestion::Cubic] {
                let rows: Vec<_> = (0..runs).map(|n| load(path, cc, n, guests, 120)).collect();
                let [speed, mid, high, lost, fair] = mean(&rows);
                eprintln!(
                    "| {}, {guests} | {cc:?} | {speed:.1} | {mid:.2} / {high:.2} s | {:.1} % | {fair:.2} |",
                    path.name,
                    lost * 100.0
                );
            }
        }
    }
}

/// The own way against the numbers the table gave, with room for chance. What
/// it is for is the third row: a slow path does not fill up.
#[test]
fn as_fast_as_the_path_and_without_filling_it() {
    for (path, speed, waits) in [
        (GOOD, 300.0, [0.15, 0.3]),
        (USUAL, 115.0, [0.4, 0.8]),
        (SLOW, 17.0, [2.3, 4.5]),
    ] {
        let rows: Vec<_> = (0..5)
            .map(|n| load(path, Congestion::Rounds, n, 1, 90))
            .collect();
        let r = mean(&rows);
        let ok = r[0] > speed && r[1] < waits[0] && r[2] < waits[1];
        assert!(ok, "{}: {r:?}", path.name);
    }
}

/// Two on a slow path: neither takes the other's queue for a part of the way.
#[test]
fn two_guests_do_not_fill_a_slow_path_either() {
    let rows: Vec<_> = (0..3)
        .map(|n| load(SLOW, Congestion::Rounds, n, 2, 90))
        .collect();
    let r = mean(&rows);
    assert!(r[0] > 17.0 && r[1] < 4.5, "{r:?}");
}

/// Five contacts load at once: the lane has one ceiling, nothing is lost for
/// want of room, and nobody gets nothing.
#[test]
fn five_guests_share_the_lane() {
    let r = load(USUAL, Congestion::Rounds, 1, 5, 60);
    assert!(r[0] > 140.0 && r[3] < 0.005 && r[4] > 0.5, "{r:?}");
}

/// Never more than 384 KiB on the way from the lane, whatever the way is like.
#[test]
fn the_ceilings_hold() {
    let endless = Path { rate: 1e9, ..CLEAN };
    let mut w = World::with(endless, 1, 5, Settings::default());
    let mut ids = vec![];
    for p in 0..5 {
        w.connect(p);
        ids.push(w.request(p));
    }
    w.serve(0, ids[0], 1 << 30);
    w.run(w.now + s(30));
    let flow = |w: &mut World| {
        // one round trip is a second, so this is what is on the way
        let sent = |w: &World| w.pairs.iter().map(|p| p[HOST].out_bytes).sum::<u64>();
        let (t, a) = (w.now, sent(w));
        w.run(t + s(20));
        (sent(w) - a) / 20
    };
    // a round trip is a little longer than a second, for the acknowledgement
    // waits: 237 426 bytes on average, standard deviation 1 130 (300 numbers)
    let one = flow(&mut w);
    assert!((225 << 10..=262 << 10).contains(&one), "one: {one}");
    for (p, id) in ids.iter().enumerate().skip(1) {
        w.serve(p, *id, 1 << 30);
    }
    w.run(w.now + s(30));
    let all = flow(&mut w);
    assert!((330 << 10..=400 << 10).contains(&all), "five: {all}");
}

/// A page beside a download of the same contact, which began long before, takes
/// hardly longer than alone (on the model 2.5 against 2.4 s, median of 120).
#[test]
fn a_small_request_does_not_wait_for_a_large_one() {
    let mut times = vec![];
    for seed in 0..4 {
        let mut w = World::new(USUAL, seed);
        w.connect(0);
        let large = w.request(0);
        w.serve(0, large, 1 << 30);
        w.run(s(60));
        for _ in 0..12 {
            let t = w.now;
            let id = w.request(0);
            w.serve(0, id, 37_000);
            assert!(w.run_until(t + s(60), |w| w.pairs[0][GUEST].sinks[&id].1.is_some()));
            times.push((w.now - t).as_secs_f64());
            w.run(w.now + s(5));
        }
    }
    times.sort_by(f64::total_cmp);
    // where nothing of it was lost, a quarter of them at least
    assert!(times[12] < 3.0, "{times:?}");
}

/// What is preferred goes first: an ssh session beside a download.
#[test]
fn the_preferred_stream_goes_first() {
    let mut w = World::new(CLEAN, 5);
    w.connect(0);
    let (a, b) = (w.request(0), w.request(0));
    let (x, y) = (w.theirs(0, a), w.theirs(0, b));
    w.plane(HOST).prefer(y, 1).expect("open");
    w.serve(0, a, 3 << 20);
    w.serve(0, b, 600_000);
    assert!(w.run_until(s(60), |w| w.pairs[0][GUEST].sinks[&b].1.is_some()));
    let other = w.pairs[0][GUEST].read(a);
    assert!(other < 100_000, "{other} bytes of {x:?} went before");
}

/// Tunnels are built anew, and the way is another one: slower than it was, and
/// then faster again. Neither may be remembered for long.
#[test]
fn what_the_path_was_is_forgotten() {
    let mut w = World::new(USUAL, 4);
    w.connect(0);
    let id = w.request(0);
    w.serve(0, id, 1 << 30);
    w.run(s(90));
    w.path = Path {
        rate: 40e3,
        room: 12.0,
        ..USUAL
    };
    w.run(s(150));
    let mut waits = vec![];
    for k in 0..240 {
        w.run(s(150) + std::time::Duration::from_millis(250 * k));
        waits.push(w.waiting());
    }
    waits.sort_by(f64::total_cmp);
    assert!(waits[120] < 3.5, "{} s of queue", waits[120]);
    w.path = USUAL;
    w.run(s(270));
    let before = w.pairs[0][GUEST].read(id);
    w.run(s(330));
    let speed = (w.pairs[0][GUEST].read(id) - before) / 60;
    assert!(speed > 100_000, "{speed} bytes per second");
}
