//! N4 (AC-T-01 at the object level): valid / tampered / expired ContactCard
//! and Invitation — accepted / rejected / rejected — and the time limits at
//! their boundaries. Criteria: docs/plans/p4-test-matrix.md, WP4.

mod support;

use support::{check_all, fixtures, refusals, validity};

#[test]
fn n4_validity() {
    let f = fixtures();
    let mut accepted = 0;
    let mut rejected = 0;
    for c in validity(&f).into_iter().chain(
        refusals(&f)
            .into_iter()
            .filter(|c| matches!(c.category, Some("expired" | "future"))),
    ) {
        let got = check_all(c.kind, &c.bytes, c.now);
        assert_eq!(
            got.as_ref().err().map(|e| e.category()),
            c.category,
            "{}: {got:?}",
            c.name
        );
        if c.category.is_none() {
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    assert!(accepted >= 9 && rejected >= 10, "{accepted} / {rejected}");
    println!("N4: {accepted} accepted, {rejected} rejected as expected (AC-T-01)");
}
