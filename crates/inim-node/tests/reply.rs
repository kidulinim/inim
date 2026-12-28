//! An answer to a message (ADR-003 "An answer to a message"). Rows RP3 … RP5 of
//! docs/plans/p5-test-matrix.md; RP1 and RP2 are in src/reply.rs.
mod support;

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::SimNet;
use inim_node::{DeliveryState, NodeError, reply_tags, reply_to};
use support::*;

/// A text of `who` that answers `id`, not sent yet.
fn answer(net: &SimNet, who: &str, id: &str, text: &str) -> MarmotAppEvent {
    let mut tags = vec![vec!["salt".to_owned(), "0011223344556677".to_owned()]];
    tags.extend(reply_tags(id));
    MarmotAppEvent::new(hex::encode(net.npub(who)), net.now / 1000, 9, tags, text)
}

fn send(net: &mut SimNet, who: &str, g: &[u8], e: &MarmotAppEvent) -> Result<(), NodeError> {
    net.call(who, |n, now| n.send_app_event(g, e, now))
}

/// The text of `id` at `who`, and what it answers there: the text of that
/// message, `None` if it is not here.
fn shown(net: &mut SimNet, who: &str, g: &[u8], id: &str) -> (String, String, Option<String>) {
    let db = net.n(who).db();
    let read = |id: &str| {
        let m = db.message(g, id).expect("db")?.1;
        Some(MarmotAppEvent::decode(&m.payload).expect("event"))
    };
    let e = read(id).expect("the answer");
    let to = reply_to(&e).expect("an answer").to_owned();
    let there = read(&to).map(|m| m.content);
    (e.content, to, there)
}

fn delivered(net: &mut SimNet, who: &str, g: &[u8], id: &str) -> bool {
    let d = net.n(who).deliveries(g, id).expect("deliveries");
    !d.is_empty() && d.iter().all(|d| d.state == DeliveryState::Delivered)
}

/// RP3: answers to one's own message and to others', in a conversation of two
/// and in a group; an answer to an answer.
#[test]
fn rp3_there_and_back() {
    let names = ["alice", "bob", "carol"];
    let mut net = SimNet::new(&names, 5_801).expect("net");
    let two = found(&mut net, "alice", &["bob"], &[]);
    let three = found(&mut net, "carol", &["alice", "bob"], &[]);
    for (g, who) in [(&two, &names[..2]), (&three, &names[..])] {
        let mut last = say_now(&mut net, who[0], g, "at six?");
        let mut said = "at six?".to_owned();
        net.run_for(5_000).expect("run");
        for (k, w) in who.iter().chain(who).enumerate() {
            let e = answer(&net, w, &last, &format!("answer {k}"));
            send(&mut net, w, g, &e).expect("sent");
            net.run_for(5_000).expect("run");
            for at in who {
                let want = (format!("answer {k}"), last.clone(), Some(said.clone()));
                assert_eq!(shown(&mut net, at, g, &e.id), want, "{w} at {at}");
            }
            assert!(delivered(&mut net, w, g, &e.id), "{w}");
            (last, said) = (e.id.clone(), e.content.clone());
        }
        // the very same once more: nothing
        let n = rows(&mut net, who[0], g).len();
        let again = MarmotAppEvent::decode(
            &rows(&mut net, who[0], g)
                .iter()
                .rfind(|r| r.author == net.npub(who[0]))
                .expect("its own")
                .payload,
        )
        .expect("event");
        send(&mut net, who[0], g, &again).expect("nothing changes");
        assert_eq!(rows(&mut net, who[0], g).len(), n);
    }
}

/// RP4: what cannot be answered is refused, and nothing is written or sent.
#[test]
fn rp4_refused() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 5_802).expect("net");
    let ab = found(&mut net, "alice", &["bob"], &[]);
    let ac = found(&mut net, "alice", &["carol"], &[]);
    let there = say_now(&mut net, "alice", &ac, "with Carol");
    let here = say_now(&mut net, "bob", &ab, "with Bob");
    // a payload of INIM's own in this conversation is no text
    let p = MarmotAppEvent::new(
        hex::encode(net.npub("alice")),
        net.now / 1000,
        INIM_APP_KIND,
        vec![vec!["d".into(), "nobody.knows".into()]],
        "x",
    );
    send(&mut net, "alice", &ab, &p).expect("sent");
    net.run_for(10_000).expect("run");
    let n = rows(&mut net, "alice", &ab).len();
    let log = net.log.len();
    for id in [&there, &p.id, &"ab".repeat(32)] {
        let e = answer(&net, "alice", id, "to what?");
        let r = send(&mut net, "alice", &ab, &e);
        assert!(
            matches!(r, Err(NodeError::Refused("no_such_message"))),
            "{id}: {r:?}"
        );
    }
    net.run_for(2_000).expect("run");
    assert_eq!(rows(&mut net, "alice", &ab).len(), n, "nothing written");
    let sent = net.log[log..].iter().filter(|s| s.from == 0).count();
    assert_eq!(sent, 0, "nothing sent");
    let e = answer(&net, "alice", &here, "to this");
    send(&mut net, "alice", &ab, &e).expect("sent");
    // `e` and `q` of a payload of another kind are its own affair
    let mut tags = vec![vec!["d".to_owned(), "nobody.knows".to_owned()]];
    tags.extend(reply_tags(&"cd".repeat(32)));
    let who = hex::encode(net.npub("alice"));
    let p = MarmotAppEvent::new(who, net.now / 1000, INIM_APP_KIND, tags, "y");
    send(&mut net, "alice", &ab, &p).expect("sent");
}

/// RP5: the message it answers is not here: it joined later, or it was taken
/// back. The answer is a text like every other, and the reference stays.
#[test]
fn rp5_not_here() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 5_803).expect("net");
    let g = found(&mut net, "alice", &["bob"], &["bob"]);
    let old = say_now(&mut net, "bob", &g, "before Carol");
    net.run_for(10_000).expect("run");
    let c = net.npub("carol");
    net.call("alice", |n, now| n.invite(&g, &[c], now))
        .expect("invite");
    assert!(net.settle(600_000).expect("settle"));
    let e = answer(&net, "alice", &old, "yes");
    send(&mut net, "alice", &g, &e).expect("sent");
    net.run_for(10_000).expect("run");
    let yes = |there: Option<&str>| ("yes".to_owned(), old.clone(), there.map(str::to_owned));
    assert_eq!(shown(&mut net, "bob", &g, &e.id), yes(Some("before Carol")));
    assert_eq!(shown(&mut net, "carol", &g, &e.id), yes(None));
    assert!(delivered(&mut net, "alice", &g, &e.id), "everybody has it");

    // Alice answers a text of hers that waits, and takes that one back
    let i = net.idx("bob");
    net.crash(i);
    let i = net.idx("carol");
    net.crash(i);
    net.call("alice", |n, now| n.rename(&g, "held", now))
        .expect("rename");
    let gone = say_now(&mut net, "alice", &g, "never mind");
    let e = answer(&net, "alice", &gone, "or do");
    send(&mut net, "alice", &g, &e).expect("sent");
    net.call("alice", |n, now| n.cancel_message(&g, &gone, now))
        .expect("taken back");
    assert!(
        net.n("alice")
            .db()
            .message(&g, &gone)
            .expect("db")
            .is_none()
    );
    // what is written already stays as it is; nothing new answers it
    send(&mut net, "alice", &g, &e).expect("nothing changes");
    let late = answer(&net, "alice", &gone, "late");
    let r = send(&mut net, "alice", &g, &late);
    assert!(
        matches!(r, Err(NodeError::Refused("no_such_message"))),
        "{r:?}"
    );
    for w in ["bob", "carol"] {
        let i = net.idx(w);
        net.start(i).expect("start");
    }
    net.run_for(600_000).expect("run");
    let want = ("or do".to_owned(), gone, None);
    for w in ["alice", "bob", "carol"] {
        assert_eq!(shown(&mut net, w, &g, &e.id), want, "{w}");
    }
    assert!(delivered(&mut net, "alice", &g, &e.id));
}
