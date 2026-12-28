//! S4: what a broken or hostile way can bring. The peer of a plane is always
//! the contact, for the router lets nobody else through (spec §7.6), so this is
//! about a contact, or its router, that sends anything whatever.

mod support;

use inim_stream::{End, Read};
use rand::rngs::StdRng;
use rand::{Rng, RngExt, SeedableRng};
use support::*;

fn noise(rng: &mut StdRng) -> Vec<u8> {
    let n = rng.random_range(0..1800);
    let mut d = vec![0; n];
    rng.fill_bytes(&mut d);
    d
}

/// A datagram as it may be after a way that spoils it.
fn spoil(rng: &mut StdRng, d: &[u8], others: &[Vec<u8>]) -> Vec<u8> {
    let mut d = d.to_vec();
    match rng.random_range(0..6) {
        0 => {
            for _ in 0..rng.random_range(1..4) {
                let i = rng.random_range(0..d.len());
                d[i] ^= 1 << rng.random_range(0..8);
            }
        }
        1 => d.truncate(rng.random_range(0..d.len())),
        2 => d.extend(noise(rng)),
        3 => {
            // the head of one and the tail of another
            let o = &others[rng.random_range(0..others.len())];
            let i = rng.random_range(0..d.len().min(o.len()));
            d.truncate(i);
            d.extend(&o[i..]);
        }
        4 => d = noise(rng),
        // an old one again
        _ => d.clone_from(&others[rng.random_range(0..others.len())]),
    }
    d
}

/// One datagram of four is followed by a spoiled one, from the first packet of
/// the handshake to the last of a connection: nothing panics, nothing wrong is
/// read, and the transfer ends as if nothing had been.
#[test]
fn spoiled_datagrams_change_nothing() {
    for seed in 0..20 {
        let mut w = World::new(USUAL, seed);
        let mut seen: Vec<Vec<u8>> = vec![];
        w.meddle = Some(Box::new(move |rng, _, _, d| {
            seen.push(d.clone());
            let mut all = vec![d];
            if rng.random::<f64>() < 0.25 {
                all.push(spoil(rng, &all[0], &seen));
            }
            all
        }));
        w.connect(0);
        let id = w.request(0);
        w.pairs[0][GUEST].patterned = true;
        w.serve(0, id, 400_000);
        let ok = w.run_until(w.now + s(120), |w| w.pairs[0][GUEST].sinks[&id].1.is_some());
        assert!(ok, "seed {seed}");
        assert_eq!(w.pairs[0][GUEST].sinks[&id], (400_000, Some(Read::End)));
        assert!(
            w.pairs[0].iter().all(|x| x.ends().is_empty()),
            "seed {seed}"
        );
    }
}

/// Nothing but noise, at a plane without a connection, one that calls, one
/// that is connected and one that keeps a last word.
#[test]
fn noise_does_nothing() {
    let mut rng = StdRng::seed_from_u64(1);
    let mut w = World::new(CLEAN, 1);
    let mut out = 0;
    for stage in 0..4 {
        match stage {
            1 => {
                let now = w.clock();
                w.plane(GUEST).connect(now).expect("begun");
            }
            2 => {
                w.connect(0);
                w.request(0);
            }
            3 => {
                let now = w.clock();
                w.plane(HOST).close(now, inim_stream::Code::RuleChanged);
            }
            _ => {}
        }
        for _ in 0..2000 {
            let now = w.clock();
            for side in [GUEST, HOST] {
                let d = noise(&mut rng);
                w.plane(side).receive(now, &d);
                while w.plane(side).transmit(now).is_some() {
                    out += 1;
                }
            }
        }
    }
    assert!(out < 60, "{out} datagrams for 16 000 of noise");
}

/// The answer to a packet of no connection is a reset of any length below that
/// of the packet. A plane may send 1773 bytes and no more, so what is longer
/// than that gets none.
#[test]
fn nothing_longer_than_a_packet_is_answered() {
    let mut w = World::new(CLEAN, 1);
    let mut now = w.clock();
    let (mut some, mut most) = (0, 0);
    for n in (500..=1773).chain(1774..9000).step_by(20) {
        now += std::time::Duration::from_secs(6);
        let mut d = vec![7; n];
        d[0] = 0x40; // of a connection that is made
        w.plane(HOST).receive(now, &d);
        while let Some(d) = w.plane(HOST).transmit(now) {
            assert!(n <= 1773, "{} bytes to {n}", d.len());
            some += 1;
            most = most.max(d.len());
        }
    }
    assert!(some > 60 && most < 1773, "{some} answers up to {most}");
}

/// The contact calls and calls, each time as if for the first time.
#[test]
fn a_flood_of_calls_costs_one_handshake_a_second() {
    let mut w = World::new(CLEAN, 2);
    let mut answers = 0;
    let mut now = w.clock();
    for _ in 0..1000 {
        now += std::time::Duration::from_millis(10);
        // a new call of the guest: everything new but the keys
        w.restart(0, GUEST);
        w.plane(GUEST).connect(now).expect("begun");
        let first = w.plane(GUEST).transmit(now).expect("a datagram");
        w.plane(HOST).receive(now, &first);
        while w.plane(HOST).transmit(now).is_some() {
            answers += 1;
        }
    }
    assert!(answers <= 11 * 4, "{answers} datagrams in ten seconds");
    assert!(w.pairs[0][HOST].plane.poll().is_none(), "and no word of it");
}

/// Every datagram three times, and in any order: once is enough for anything.
#[test]
fn repeated_datagrams_do_nothing_again() {
    let mut w = World::new(USUAL, 3);
    w.meddle = Some(Box::new(|_, _, _, d| vec![d.clone(), d.clone(), d]));
    w.connect(0);
    let id = w.request(0);
    w.pairs[0][GUEST].patterned = true;
    w.serve(0, id, 200_000);
    assert!(w.run_until(s(200), |w| w.pairs[0][GUEST].sinks[&id].1.is_some()));
    assert_eq!(w.pairs[0][GUEST].read(id), 200_000);
    assert!(w.pairs[0].iter().all(|x| x.ends().is_empty()));
    let now = w.clock();
    w.plane(HOST).close(now, inim_stream::Code::Limit);
    w.run(w.now + s(10));
    assert_eq!(w.pairs[0][GUEST].ends(), [End::Closed(3)]);
}
