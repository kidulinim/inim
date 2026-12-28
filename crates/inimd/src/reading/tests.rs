//! Rows SF9 and SF11 of docs/plans/p6-test-matrix.md, in the world of
//! `world.rs`; the page itself: row MP1, `inim-node/tests/persistence.rs`.

use inim_core::agents::AgentId;
use inim_ipc::MAX_LINE;

use super::*;
use crate::world::*;

/// Who reads: the owner of Alice's profile, or an agent.
type By = Option<AgentId>;

impl World {
    fn read(&mut self, by: By, method: &str, p: Value) -> Answer {
        match by {
            None => self.owner(method, p),
            Some(a) => self.agent(&a, method, p),
        }
    }

    /// The conversation page by page, by `limit` a page, back from its end or
    /// (`on`) on from its beginning; between two pages `meanwhile` happens.
    fn pages(
        &mut self,
        by: By,
        conv: &str,
        limit: u32,
        on: bool,
        mut meanwhile: impl FnMut(&mut World),
    ) -> Vec<Vec<Value>> {
        let way = if on { "after" } else { "before" };
        let mut p = json!({"conv": conv, "limit": limit});
        if on {
            p["after"] = json!(0);
        }
        let mut pages = Vec::new();
        loop {
            let r = self.read(by, "messages.list", p.clone());
            let long = line(r.clone()).len();
            assert!(long < MAX_LINE, "{long} bytes in a line");
            let v = r.expect("a page");
            let l = v["messages"].as_array().expect("list").clone();
            assert!(l.len() <= limit as usize);
            assert!(l.is_sorted_by_key(|m| m["place"].as_u64()));
            let edge = if on { l.last() } else { l.first() };
            pages.push(l.clone());
            if v["next"].is_null() {
                return pages;
            }
            assert_eq!(v["next"], edge.expect("one")["place"]);
            assert_ne!(v["next"], p[way], "the same page again");
            p[way] = v["next"].clone();
            meanwhile(self);
        }
    }

    /// The ids of the conversation as they are stored, the oldest first.
    fn stored(&self, conv: &str, service: bool) -> Vec<String> {
        let c = self.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        let mut st = conn
            .prepare(
                "SELECT app_event_id FROM messages
                 WHERE lower(hex(group_id)) = ?1 AND (?2 OR kind <> ?3) ORDER BY seq",
            )
            .expect("prepare");
        let p = (conv, service, INIM_APP_KIND as i64);
        let rows = st.query_map(p, |r| r.get(0)).expect("rows");
        rows.map(|r| r.expect("row")).collect()
    }
}

fn ids(pages: &[Vec<Value>]) -> Vec<String> {
    let all = pages.iter().flatten();
    all.map(|m| m["app_event_id"].as_str().expect("id").to_owned())
        .collect()
}

/// SF9: whatever the page, the pages are the conversation: every message
/// once, back and on, for the owner and for an agent, which is not shown what
/// the nodes write each other and gets full pages all the same.
#[test]
fn sf9_page_by_page() {
    let mut w = World::with_contacts(&["bob", "carol"], 901);
    let bob = w.npub("bob");
    let a = w.token("reader", &[("read", &bob)], 20);
    let conv = w.conversations("alice", "bob").remove(0);
    let g = hex::decode(&conv).expect("hex");
    // (Bob's clock is a day slow: what counts is when a text came)
    for k in 0..27 {
        let p = json!({"to": bob, "text": format!("alice {k}")});
        w.owner("send_message", p).expect("sent");
        w.net
            .call("bob", |n, now| {
                n.send_text(&g, &format!("bob {k}"), now / 1000 - 86_400, now)
            })
            .expect("sent");
        w.run(MIN);
    }
    let all = w.stored(&conv, true);
    let read = w.stored(&conv, false);
    assert!(all.len() > read.len() && read.len() == 54);
    for (by, want) in [(None, &all), (Some(a), &read)] {
        for limit in [1, 2, 7, 50, 200] {
            let mut back = w.pages(by, &bob, limit, false, |_| ());
            back.reverse();
            let on = w.pages(by, &conv, limit, true, |_| ());
            assert_eq!((&ids(&back), &ids(&on)), (want, want), "{limit}");
            let full = want.len().div_ceil(limit as usize);
            assert_eq!((back.len(), on.len()), (full, full), "{limit}");
        }
        // without a limit fifty; nothing asks for none, or for all
        let mut long = |p: Value| {
            let v = w.read(by, "messages.list", p).expect("a page");
            v["messages"].as_array().expect("list").len()
        };
        assert_eq!(long(json!({"conv": bob})), 50);
        assert_eq!(long(json!({"conv": bob, "limit": 0})), 1);
        assert_eq!(long(json!({"conv": bob, "limit": 100_000})), want.len());
        assert_eq!(long(json!({"conv": bob, "before": 0})), 0);
        assert_eq!(long(json!({"conv": bob, "after": (1u64 << 53) - 1})), 0);
        let both = json!({"conv": bob, "before": 9, "after": 1});
        let r = w.read(by, "messages.list", both);
        assert_eq!(refusal(&r).0, "invalid_params");
    }
    // the owner may leave those of the nodes out
    let p = json!({"conv": bob, "limit": 200, "service": false});
    let v = w.owner("messages.list", p).expect("a page");
    let l = v["messages"].as_array().expect("list").clone();
    assert_eq!(ids(&[l]), read);
}

/// SF9: what comes, and what is taken back, while somebody reads page by page
/// makes nobody miss a message or see one twice.
#[test]
fn sf9_while_it_changes() {
    let mut w = World::with_contacts(&["bob"], 902);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let conv = w.conversations("alice", "bob").remove(0);
    let say = |w: &mut World, what: &str| {
        for (who, to) in [("alice", &bob), ("bob", &alice)] {
            let p = json!({"to": to, "text": format!("{who} {what}")});
            w.of(who, "send_message", p).expect("sent");
        }
        w.run(MIN);
    };
    for k in 0..12 {
        say(&mut w, &k.to_string());
    }
    // three that never leave, and are gone once they are taken back
    let waiting = |w: &mut World| -> Vec<String> {
        w.hold("bob", &conv);
        let send = |k| {
            let p = json!({"to": bob, "text": format!("never {k}")});
            let v = w.owner("send_message", p).expect("queued");
            v["app_event_id"].as_str().expect("id").to_owned()
        };
        (0..3).map(send).collect()
    };
    let take_back = |w: &mut World, id: &str| {
        let p = json!({"conv": conv, "app_event_id": id});
        let v = w.owner("messages.withdraw", p).expect("taken back");
        assert_eq!(v["gone"], true);
    };

    // back: they are the first page, and the place it goes on from is gone
    let mut unsent = waiting(&mut w);
    let before = w.stored(&conv, true);
    let mut turns = 0;
    let pages = w.pages(None, &conv, 3, false, |w| {
        turns += 1;
        match unsent.pop() {
            Some(id) => take_back(w, &id),
            None if turns == 4 => w.back("bob"),
            None => say(w, &format!("while it is read {turns}")),
        }
    });
    let sorted = |mut l: Vec<String>| {
        l.sort();
        l
    };
    assert_eq!(sorted(ids(&pages)), sorted(before), "what was there");
    assert!(turns > 6);

    // on: what has come meanwhile is on the last pages; the last one read is
    // taken back, and what comes after it is found from its place
    w.run(HOUR);
    let mut more = 0;
    let pages = w.pages(None, &conv, 5, true, |w| {
        if more < 5 {
            more += 1;
            say(w, &format!("more {more}"));
        }
    });
    assert_eq!(ids(&pages), w.stored(&conv, true));
    let unsent = waiting(&mut w);
    let end = |w: &mut World, after: &Value| {
        let p = json!({"conv": conv, "after": after});
        w.owner("messages.list", p).expect("a page")["messages"].clone()
    };
    let last = pages.last().and_then(|p| p.last()).expect("one")["place"].clone();
    let l = end(&mut w, &last);
    assert_eq!(ids(&[l.as_array().expect("list").clone()]), unsent);
    let last = l[2]["place"].clone();
    for id in &unsent {
        take_back(&mut w, id);
    }
    w.back("bob");
    say(&mut w, "at the end");
    w.run(HOUR);
    let l = end(&mut w, &last);
    let texts: Vec<&str> = l
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|m| m["text"].as_str())
        .collect();
    assert_eq!(texts, ["alice at the end", "bob at the end"]);
}

/// SF9 (R-26 of p6-plan): whatever somebody writes, the conversation can be
/// read: the pages are as short as they have to be.
#[test]
fn sf9_long_texts() {
    let mut w = World::with_contacts(&["bob"], 903);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let a = w.token("reader", &[("read", &bob)], 20);
    // one that takes six bytes a character in JSON, and the longest there are
    let mut texts: Vec<String> = (0..6)
        .map(|k| format!("{k}{}", "x".repeat(200_000)))
        .collect();
    texts.push("\u{1}".repeat(40_000));
    texts.push("\"".repeat(120_000));
    texts.extend((0..20).map(|k| format!("short {k}")));
    for t in &texts {
        w.of("bob", "send_message", json!({"to": alice, "text": t}))
            .expect("sent");
        w.run(MIN);
    }
    w.run(HOUR);
    for by in [None, Some(a)] {
        for on in [true, false] {
            let mut pages = w.pages(by, &bob, 200, on, |_| ());
            if !on {
                pages.reverse();
            }
            let got: Vec<&str> = pages
                .iter()
                .flatten()
                .filter_map(|m| m["text"].as_str())
                .collect();
            assert!(got == texts, "{} texts", got.len());
            assert!(pages.len() >= 8, "{} pages", pages.len());
            // the short ones are together
            let most = pages.iter().map(Vec::len).max();
            assert!(most >= Some(20), "{most:?}");
        }
    }
}

/// SF11: `messages.get`: the message an event names, by its id and that of its
/// conversation, as the page shows it.
#[test]
fn sf11_one_message() {
    let mut w = World::with_contacts(&["bob", "carol"], 904);
    let (alice, bob, carol) = (w.npub("alice"), w.npub("bob"), w.npub("carol"));
    let a = w.token("reader", &[("read", &bob)], 20);
    let since = w.last_event();
    for (who, to) in [("bob", &alice), ("carol", &alice), ("alice", &bob)] {
        w.of(who, "send_message", json!({"to": to, "text": who}))
            .expect("sent");
    }
    w.run(10 * MIN);
    let heard = w.events_after(since);
    let of = |npub: &str| {
        let e = heard
            .iter()
            .find(|e| e["type"] == "message" && e["author"] == npub);
        e.expect("an event").clone()
    };
    let (his, hers) = (of(&bob), of(&carol));
    let get = |conv: &Value, id: &Value| json!({"conv": conv, "app_event_id": id});
    for by in [None, Some(a)] {
        // what the page has
        let l = w.read(by, "messages.list", json!({"conv": bob}));
        let l = l.expect("a page")["messages"].as_array().cloned();
        for m in l.expect("list") {
            for conv in [&json!(bob), &his["group"]] {
                let p = get(conv, &m["app_event_id"]);
                let v = w.read(by, "messages.get", p).expect("one");
                assert_eq!(v, json!({"group": his["group"], "message": m}));
            }
        }
        // what an event names
        let p = get(&his["group"], &his["app_event_id"]);
        let v = w.read(by, "messages.get", p).expect("one");
        assert_eq!(v["message"]["text"], "bob");
        assert_eq!(v["message"]["untrusted"], true);
        // of another conversation, of none, and what is no id
        for id in [&hers["app_event_id"], &json!("00".repeat(32)), &json!("zz")] {
            let r = w.read(by, "messages.get", get(&json!(bob), id));
            assert_eq!(refusal(&r).0, "not_found", "{id}");
        }
    }
    let p = get(&hers["group"], &hers["app_event_id"]);
    let r = w.agent(&a, "messages.get", p.clone());
    assert_eq!(refusal(&r), (DENIED, Some("read")));
    w.owner("messages.get", p).expect("the owner's");
    // what the nodes write each other is there for the owner alone
    let conv = w.conversations("alice", "bob").remove(0);
    let texts = w.stored(&conv, false);
    let mut service = w.stored(&conv, true);
    service.retain(|m| !texts.contains(m));
    let p = get(&json!(bob), &json!(service.first().expect("one")));
    let v = w.owner("messages.get", p.clone()).expect("the owner's");
    assert_eq!(v["message"]["kind"], INIM_APP_KIND);
    let r = w.agent(&a, "messages.get", p);
    assert_eq!(refusal(&r).0, "not_found");
}
