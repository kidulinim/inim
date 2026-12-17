//! N6: the invitation URI `inim://i/<base64url>` — round trip, strict
//! parsing, sizes. Criteria: docs/plans/p4-test-matrix.md, WP4.

mod support;

use inim_wire::contact::{b64url_decode, b64url_encode};
use support::{T0, check_uri, fixtures, uri_cases};

fn report(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_P3_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("report file");
        writeln!(f, "{line}").expect("write report");
    }
}

#[test]
fn n6_invitation_uri() {
    // base64url: every length round-trips, the canonical form only.
    for len in 0..64usize {
        let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
        let s = b64url_encode(&data);
        if len == 0 {
            assert!(b64url_decode(&s).is_err(), "empty is refused");
        } else {
            assert_eq!(b64url_decode(&s).expect("round trip"), data);
        }
    }
    let f = fixtures();
    let mut n = 0;
    for c in uri_cases(&f) {
        let got = check_uri(&c.uri, T0);
        assert_eq!(
            got.as_ref().err().map(|e| e.category()),
            c.category,
            "{}: {got:?}",
            c.name
        );
        n += 1;
    }
    let once = f.invite_once.encode().expect("invitation");
    let link = f.invite_link.encode().expect("invitation");
    report(&format!(
        "N6 sizes: one-time invitation {} B CBOR, {} chars URI; link (with a name) {} B, {} chars; {n} URI cases as expected",
        once.len(),
        f.invite_once.to_uri().expect("uri").len(),
        link.len(),
        f.invite_link.to_uri().expect("uri").len(),
    ));
}
