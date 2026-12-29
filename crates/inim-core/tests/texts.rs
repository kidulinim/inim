//! What is remembered of texts sent through the API, in the database (Phase 6
//! patch P6.2a, ADR-015 §11): rows ON6 and ON10 of
//! docs/plans/p6-test-matrix.md.

use inim_core::agents::{self, AgentId, NewAgent};
use inim_core::storage::migrations::{self, MIGRATIONS};
use inim_core::texts::{self, KEY_LIFE_S, NewText};
use rusqlite::Connection;

const NOW: u64 = 1_800_000_000;

fn db() -> (Connection, AgentId) {
    let mut c = Connection::open_in_memory().expect("open");
    c.pragma_update(None, "foreign_keys", true).expect("pragma");
    migrations::migrate(&mut c, MIGRATIONS, NOW).expect("migrate");
    let new = NewAgent {
        name: "a".into(),
        sends_per_min: 1,
        expires_at: NOW + 1,
        rights: vec![],
    };
    let (a, _) = agents::create(&c, NOW, &new).expect("agent");
    (c, a.id)
}

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .expect("count")
}

fn text<'a>(by: Option<&'a AgentId>, key: Option<&'a str>, message: &'a [u8; 32]) -> NewText<'a> {
    NewText {
        by,
        key,
        conversation: &[1; 16],
        peer: Some(&[2; 32]),
        message,
        text: "zq-text",
        reply_to: None,
    }
}

/// ON6: to the second; and ended keys go, a hundred with each text.
#[test]
fn on6_seven_days_to_the_second() {
    let (c, a) = db();
    for by in [None, Some(&a)] {
        let id = [by.map_or(3, |_| 4); 32];
        texts::begin(&c, NOW, &text(by, Some("k"), &id)).expect("begin");
        let last = NOW + KEY_LIFE_S - 1;
        let k = texts::key_use(&c, last, by, "k").expect("look");
        assert_eq!(k.expect("the last second").message, id);
        let k = texts::key_use(&c, last + 1, by, "k").expect("look");
        assert!(k.is_none());
    }
    assert_eq!(KEY_LIFE_S, 7 * 24 * 3600);

    let (c, _) = db();
    for k in 0..250u8 {
        texts::begin(&c, NOW, &text(None, Some(&k.to_string()), &[k; 32])).expect("begin");
    }
    let later = NOW + KEY_LIFE_S;
    let left: Vec<i64> = (0..4u8)
        .map(|k| {
            let key = format!("new {k}");
            texts::begin(&c, later, &text(None, Some(&key), &[250 + k; 32])).expect("begin");
            count(&c, "text_keys")
        })
        .collect();
    assert_eq!(left, [151, 52, 3, 4]);

    // an ended key used again, before its row went: whose the old text was is
    // still known
    let (c, a) = db();
    for k in 0..102u8 {
        let by = (k == 101).then_some(&a);
        texts::begin(&c, NOW, &text(by, Some(&k.to_string()), &[k; 32])).expect("begin");
    }
    texts::begin(&c, later, &text(Some(&a), Some("101"), &[200; 32])).expect("begin");
    let k = texts::key_use(&c, later, Some(&a), "101").expect("look");
    assert_eq!(k.expect("used again").message, [200; 32]);
    for old in [[101; 32], [200; 32]] {
        assert_eq!(texts::written_by(&c, &old).expect("look"), Some(a));
    }
}

/// ON10: nothing of a text is there but its hash, and that goes when the text
/// is taken back; a row is there whole or not at all.
#[test]
fn on10_what_is_kept_of_a_text() {
    let (c, a) = db();
    let id = [5; 32];
    texts::begin(&c, NOW, &text(Some(&a), Some("k"), &id)).expect("begin");
    let hashes = |c: &Connection| -> Vec<Vec<u8>> {
        let mut st = c
            .prepare("SELECT text_hash FROM text_keys WHERE text_hash IS NOT NULL")
            .expect("prepare");
        let rows = st.query_map([], |r| r.get(0)).expect("rows");
        rows.map(|r| r.expect("hash")).collect()
    };
    use sha2::{Digest, Sha256};
    let want = Sha256::digest(b"INIM/sent-text/v1zq-text").to_vec();
    assert_eq!(hashes(&c), [want]);
    let all: String = c
        .query_row(
            "SELECT hex(actor) || hex(key) || hex(conversation) || hex(peer) || hex(k.message)
                 || hex(text_hash) || hex(taken) || hex(k.at) || hex(agent)
             FROM text_keys k JOIN agent_texts USING (message)",
            [],
            |r| r.get(0),
        )
        .expect("all");
    assert!(!all.contains("7A71"), "a part of the text: {all}");
    assert_eq!(texts::written_by(&c, &id).expect("look"), Some(a));
    texts::forget(&c, &id).expect("forget");
    assert!(hashes(&c).is_empty());
    assert_eq!(texts::written_by(&c, &id).expect("look"), None);
    let k = texts::key_use(&c, NOW, Some(&a), "k").expect("look");
    assert!(k.expect("spent").taken);

    // an agent that is none
    let r = texts::begin(&c, NOW, &text(Some(&[9; 8]), Some("n"), &[6; 32]));
    assert!(r.is_err());
    assert_eq!((count(&c, "text_keys"), count(&c, "agent_texts")), (1, 0));
}

/// RP7: of an answer the message it answers is kept too, and of a text that
/// answers none what was kept of it before there were answers.
#[test]
fn rp7_what_is_kept() {
    let (c, _) = db();
    let to = [7; 32];
    let plain = text(None, Some("p"), &[3; 32]);
    texts::begin(&c, NOW, &plain).expect("begin");
    let answer = NewText {
        reply_to: Some(&to),
        ..text(None, Some("a"), &[4; 32])
    };
    texts::begin(&c, NOW, &answer).expect("begin");
    let kept = |key: &str| -> String {
        let sql = "SELECT lower(hex(text_hash)) FROM text_keys WHERE key = ?1";
        c.query_row(sql, [key], |r| r.get(0)).expect("hash")
    };
    assert_eq!(
        kept("p"),
        "76aef278bef3172b7c0645dac897d3e1ffcfe94f75ce4a8bb19c0ae616ef7e7f"
    );
    assert_eq!(
        kept("a"),
        "82f70b338e744701390ea6f76d440ae096ac9579458805b87ca56d9c9530dee8"
    );
    for (key, right) in [("p", None), ("a", Some(&to))] {
        let k = texts::key_use(&c, NOW, None, key).expect("look");
        let k = k.expect("the key");
        for other in [None, Some(&to), Some(&[8; 32])] {
            assert_eq!(
                k.is_for("zq-text", other),
                other == right,
                "{key} {other:?}"
            );
            assert!(!k.is_for("zq-texu", other));
        }
    }
}
