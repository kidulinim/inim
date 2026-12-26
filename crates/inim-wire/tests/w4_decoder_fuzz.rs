//! W4: the decoders never panic and never accept a non-canonical frame.
//! Criteria: docs/plans/p3-test-matrix.md.

use inim_wire::{
    AckBody, EventBody, Frame, FrameType, HelloBody, KpResp, SyncAsk, SyncBucket, SyncFrom,
    SyncList, SyncOutcome, SyncReq, SyncResp, split,
};

fn xorshift(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

#[test]
fn w4_decoder_fuzz() {
    let mut seed = 0x1e10_0f0a_5eed_0004u64;
    // Seeds: valid frames of every type, small and fragmented.
    let mut corpus: Vec<Vec<u8>> = Vec::new();
    for t in FrameType::ALL {
        corpus.push(
            Frame::new(t, [3; 16], vec![0xa0])
                .encode()
                .expect("test data"),
        );
    }
    for f in split(FrameType::Event, [4; 16], &vec![7u8; 9000]).expect("test data") {
        corpus.push(f.encode().expect("test data"));
    }
    let ask = |ask| SyncReq {
        group: vec![1; 32],
        ask,
    };
    let bucket = |epoch, part| SyncBucket {
        epoch,
        part,
        print: [9; 8],
    };
    for b in [
        ask(SyncAsk::Compare {
            from: 1,
            epoch: 6,
            diag: [2; 8],
            have: vec![bucket(1, None), bucket(2, Some(0)), bucket(2, Some(9))],
            held: vec![[5; 16]; 3],
            after: Some((1, 40)),
        }),
        ask(SyncAsk::Send(vec![[6; 16]; 4])),
    ] {
        let b = b.encode().expect("test data");
        let f = Frame::new(FrameType::SyncReq, [5; 16], b);
        corpus.push(f.encode().expect("test data"));
    }
    let list = SyncList {
        epoch: 4,
        messages: vec![[1; 16]; 2],
        changes: vec![[2; 16]],
    };
    for from in [
        SyncFrom::Removed { epoch: 5 },
        SyncFrom::Member {
            epoch: 6,
            diag: [2; 8],
            way: (3, vec![[4; 8]; 4]),
        },
    ] {
        let b = SyncResp {
            q: [5; 16],
            lists: vec![list.clone()],
            outcome: SyncOutcome::More(7),
            from,
        };
        let b = b.encode().expect("test data");
        let f = Frame::new(FrameType::SyncResp, [6; 16], b);
        corpus.push(f.encode().expect("test data"));
    }
    let mut accepted = 0usize;
    let mut sync = 0usize;
    for round in 0..200_000u32 {
        let input: Vec<u8> = if round % 4 == 0 {
            let len = (xorshift(&mut seed) % 64) as usize;
            (0..len).map(|_| xorshift(&mut seed) as u8).collect()
        } else {
            let mut b = corpus[(xorshift(&mut seed) as usize) % corpus.len()].clone();
            let edits = 1 + xorshift(&mut seed) % 4;
            for _ in 0..edits {
                match xorshift(&mut seed) % 3 {
                    0 if !b.is_empty() => {
                        let i = (xorshift(&mut seed) as usize) % b.len();
                        b[i] = xorshift(&mut seed) as u8;
                    }
                    1 if !b.is_empty() => {
                        let i = (xorshift(&mut seed) as usize) % b.len();
                        b.truncate(i);
                    }
                    _ => {
                        let i = if b.is_empty() {
                            0
                        } else {
                            (xorshift(&mut seed) as usize) % b.len()
                        };
                        b.insert(i, xorshift(&mut seed) as u8);
                    }
                }
            }
            b
        };
        if let Ok(f) = Frame::decode(&input) {
            accepted += 1;
            // Accepted ⇒ canonical: re-encoding gives the input.
            assert_eq!(
                f.encode().expect("test data"),
                input,
                "accepted a non-canonical frame"
            );
            let _ = EventBody::decode(&f.body);
            let _ = AckBody::decode(&f.body);
            let _ = KpResp::decode(&f.body);
            let _ = HelloBody::decode(&f.body);
            // so are the bodies of sync: they decide what a member asks for
            if let Ok(b) = SyncReq::decode(&f.body) {
                sync += 1;
                assert_eq!(b.encode().expect("test data"), f.body);
            }
            if let Ok(b) = SyncResp::decode(&f.body) {
                sync += 1;
                assert_eq!(b.encode().expect("test data"), f.body);
            }
        }
        let _ = EventBody::decode(&input);
        let _ = AckBody::decode(&input);
        let _ = KpResp::decode(&input);
        let _ = HelloBody::decode(&input);
    }
    report(&format!(
        "W4 200000 inputs, {accepted} decoded as frames, {sync} of them with a body of sync (all canonical)"
    ));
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
