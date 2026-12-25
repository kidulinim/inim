//! The log of events in the database (Phase 6 patch P6.2b, ADR-015 §10):
//! rows EL2 (how a run ended) and EL5 (what is kept, and for how long) of
//! docs/plans/p6-test-matrix.md. The profile from before, EL13: `agents.rs`.

use inim_core::events::{self, DROPPED_AT_ONCE, KEPT, KEPT_MS};
use inim_core::storage::migrations::{self, MIGRATIONS};
use rusqlite::Connection;

/// Unix milliseconds.
const NOW: u64 = 1_800_000_000_000;

fn db() -> Connection {
    let mut c = Connection::open_in_memory().expect("open");
    migrations::migrate(&mut c, MIGRATIONS, NOW / 1000).expect("migrate");
    c
}

fn write(c: &Connection, at: u64) -> u64 {
    events::write(c, at, ("t", "{}")).expect("write")
}

/// The numbers that are there, and up to which they were dropped.
fn there(c: &Connection) -> (Vec<u64>, u64) {
    let e = events::after(c, 0, 10).expect("events");
    let dropped = events::log(c).expect("log").dropped;
    (e.iter().map(|e| e.seq).collect(), dropped)
}

/// EL5: thirty days to the millisecond, no more than 100 000, a thousand at
/// a time, and none before one that is older.
#[test]
fn el5_thirty_days() {
    assert_eq!(KEPT_MS, 30 * 24 * 3600 * 1000);
    let c = db();
    for at in [NOW, NOW + 1, NOW + 2] {
        write(&c, at);
    }
    let drop = |now| events::drop_old(&c, now).expect("drop");
    assert_eq!(
        (drop(NOW + KEPT_MS - 1), there(&c)),
        (0, (vec![1, 2, 3], 0))
    );
    assert_eq!((drop(NOW + KEPT_MS), there(&c)), (1, (vec![2, 3], 1)));
    // the clock went back
    write(&c, NOW);
    assert_eq!((drop(NOW + KEPT_MS), there(&c)), (0, (vec![2, 3, 4], 1)));
    assert_eq!((drop(NOW + KEPT_MS + 2), there(&c)), (3, (vec![], 4)));
    assert_eq!(events::log(&c).expect("log").last, 4);
    assert_eq!(write(&c, 0), 5, "no number is given twice");
    assert_eq!(drop(u64::MAX), 1);

    let c = db();
    let tx = c.unchecked_transaction().expect("tx");
    for _ in 0..KEPT {
        write(&c, NOW);
    }
    tx.commit().expect("commit");
    let drop = |now| events::drop_old(&c, now).expect("drop");
    assert_eq!(drop(NOW), 0);
    write(&c, NOW);
    assert_eq!((drop(NOW), there(&c).0[0]), (1, 2));
    assert_eq!(drop(NOW), 0);
    // how many there are is what the numbers say: one that a refused request
    // took along counts
    c.execute("DELETE FROM events WHERE seq = 5000", [])
        .expect("refused");
    for _ in 0..2_500 {
        write(&c, NOW);
    }
    let n: Vec<usize> = (0..4).map(|_| drop(NOW)).collect();
    assert_eq!(n, [DROPPED_AT_ONCE, DROPPED_AT_ONCE, 500, 0]);
    let (first, dropped) = there(&c);
    assert_eq!((first[0], dropped), (2_502, 2_501));
}

/// EL2 and EL14, in the database: `unsure` is said of a run that ended
/// without a word, once until the node has run again; and what the last event
/// says already is not said again.
#[test]
fn el2_how_a_run_ended() {
    let c = db();
    let begins = || events::run_begins(&c, NOW, ("unsure", "{}")).expect("begin");
    let runs = || events::runs(&c, NOW, ("started", "{}")).expect("it runs");
    let ends = || events::run_ends(&c, NOW, ("stopped", "{}")).expect("end");
    let failed = |why| events::write_news(&c, NOW, ("failed", why)).expect("write");
    assert_eq!(begins(), None, "the first of all");
    runs();
    ends();
    assert_eq!(begins(), None, "after one that ended as it should");
    runs();
    assert_eq!(begins(), Some(4), "after one that did not");
    runs();
    assert_eq!(begins(), Some(6), "nor this one");
    for _ in 0..3 {
        // it did not get so far as to run
        failed("{}");
        assert_eq!(begins(), None, "that was said");
    }
    failed(r#"{"why":2}"#);
    runs();
    ends();
    assert_eq!(begins(), None);
    failed("{}");
    assert_eq!(begins(), Some(12), "after one that never ran");
    let kinds: Vec<String> = events::after(&c, 3, 20)
        .expect("events")
        .into_iter()
        .map(|e| e.kind)
        .collect();
    let want = "unsure started unsure failed failed started stopped failed unsure";
    assert_eq!(kinds.join(" "), want);
}
