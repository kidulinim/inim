//! W2: fragmentation and reassembly. Criteria: docs/plans/p3-test-matrix.md.

use inim_wire::frag::{max_fragment_body, max_single_body};
use inim_wire::{
    FRAME_SIZE, FrameType, Insert, MAX_FRAGMENTS, Reassembler, ReassemblyLimits, WireError, split,
};

fn body(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 + 3) as u8).collect()
}

fn xorshift(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

#[test]
fn w2_fragments() {
    let single = max_single_body();
    let piece = max_fragment_body();
    report(&format!(
        "W2 largest unfragmented body {single} B, fragment body {piece} B, max body {} B",
        piece * MAX_FRAGMENTS
    ));
    let sizes = [0, 1, single, single + 1, 34_529, piece * MAX_FRAGMENTS];
    let mut seed = 0x5eed_0002u64;
    for &n in &sizes {
        let b = body(n);
        let frames = split(FrameType::Event, [9; 16], &b).expect("split");
        let expect_frags = if n <= single { 1 } else { n.div_ceil(piece) };
        assert_eq!(frames.len(), expect_frags, "{n} B");
        for f in &frames {
            let enc = f.encode().expect("encode");
            assert!(enc.len() <= FRAME_SIZE, "{n} B: frame of {} B", enc.len());
        }
        if frames.len() == 1 {
            assert!(frames[0].frag.is_none());
            continue;
        }
        // Any order, with duplicates.
        let mut order: Vec<usize> = (0..frames.len()).collect();
        for i in (1..order.len()).rev() {
            let j = (xorshift(&mut seed) % (i as u64 + 1)) as usize;
            order.swap(i, j);
        }
        let mut r: Reassembler<u8> = Reassembler::new(ReassemblyLimits::default());
        let mut done = None;
        for (step, &i) in order.iter().enumerate() {
            if step == 1 {
                // a duplicate changes nothing
                assert_eq!(
                    r.insert(&1, &frames[order[0]], 0),
                    Insert::Partial(vec![order[0] as u16])
                );
            }
            let out = r.insert(&1, &frames[i], 0);
            match out {
                Insert::Complete(c) => done = Some(c),
                Insert::Partial(have) => assert_eq!(have.len(), step + 1),
                Insert::Refused(why) => panic!("{n} B refused: {why}"),
            }
        }
        assert_eq!(done.expect("complete"), b, "{n} B");
        assert_eq!(r.total_bytes(), 0);
        // A missing fragment leaves it incomplete.
        let mut r2: Reassembler<u8> = Reassembler::new(ReassemblyLimits::default());
        for f in &frames[1..] {
            assert!(matches!(r2.insert(&1, f, 0), Insert::Partial(_)));
        }
        assert_eq!(r2.in_progress(), 1);
    }
    // 65 fragments: refused.
    assert_eq!(
        split(FrameType::Event, [9; 16], &body(piece * MAX_FRAGMENTS + 1))
            .expect_err("must be refused"),
        WireError::FrameTooLarge
    );
    // Mismatched count for the same id: refused.
    let a = split(FrameType::Event, [1; 16], &body(single + 1)).expect("test data");
    let b3 = split(FrameType::Event, [1; 16], &body(piece * 2 + 1)).expect("test data");
    assert_eq!(a.len(), 2);
    assert_eq!(b3.len(), 3);
    let mut r: Reassembler<u8> = Reassembler::new(ReassemblyLimits::default());
    assert!(matches!(r.insert(&1, &a[0], 0), Insert::Partial(_)));
    assert!(matches!(r.insert(&1, &b3[1], 0), Insert::Refused(_)));

    // Limits: 8 frames per peer, memory, timeout.
    let mut r: Reassembler<u8> = Reassembler::new(ReassemblyLimits::default());
    for k in 0..8u8 {
        let fs = split(FrameType::Event, [k; 16], &body(single + 1)).expect("test data");
        assert!(matches!(r.insert(&1, &fs[0], 0), Insert::Partial(_)));
    }
    let fs = split(FrameType::Event, [99; 16], &body(single + 1)).expect("test data");
    assert!(
        matches!(r.insert(&1, &fs[0], 0), Insert::Refused(_)),
        "9th frame for a peer"
    );
    assert!(
        matches!(r.insert(&2, &fs[0], 0), Insert::Partial(_)),
        "another peer is not limited"
    );
    assert_eq!(r.expire(120_001), 9, "120 s idle → dropped");
    assert_eq!(r.total_bytes(), 0);
    let mut small: Reassembler<u8> = Reassembler::new(ReassemblyLimits {
        per_peer: 8,
        total_bytes: piece + 10,
        timeout_ms: 120_000,
    });
    let fs = split(FrameType::Event, [5; 16], &body(piece * 3)).expect("test data");
    assert!(matches!(small.insert(&1, &fs[0], 0), Insert::Partial(_)));
    assert!(
        matches!(small.insert(&1, &fs[1], 0), Insert::Refused(_)),
        "memory limit"
    );
}

/// Prints a measurement and appends it to `INIM_P3_REPORT` when set (CI
/// evidence, as the node tests do).
fn report(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_P3_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("P3 report file");
        writeln!(f, "{line}").expect("write P3 report");
    }
}
