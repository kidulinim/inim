//! Whose a conversation is, out of the rows of the node and of what was written
//! down meanwhile (Phase 6 patch P6.3b, ADR-015 §4): row OW10 of
//! docs/plans/p6-test-matrix.md. How they come to be there:
//! `crates/inimd/src/agent_gate/own.rs`.

use inim_core::agents::{self, AgentId, Made, NewAgent};
use inim_core::origins::{self, Asked, Own, UnderWay};
use inim_core::storage::migrations::{self, MIGRATIONS};
use inim_core::{approvals, events, texts};
use rusqlite::{Connection, params};

/// When an agent began to ask for Bob (Unix seconds).
const T: i64 = 1_800_000_000;
const BOB: [u8; 32] = [0xb0; 32];
const ME: [u8; 32] = [0xaa; 32];
/// The enrollment that makes Bob a contact.
const ID: [u8; 16] = [1; 16];
/// Another way to him.
const OTHER: [u8; 16] = [2; 16];

fn db() -> Connection {
    let mut c = Connection::open_in_memory().expect("open");
    migrations::migrate(&mut c, MIGRATIONS, T as u64).expect("migrate");
    // the rows stand for what the node keeps, without all they belong to
    c.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
        .expect("pragma");
    c
}

fn agent(c: &Connection, name: &str) -> AgentId {
    let new = NewAgent {
        name: name.into(),
        sends_per_min: 20,
        expires_at: T as u64 + 1000,
        rights: vec![],
    };
    agents::create(c, T as u64, &new).expect("agent").0.id
}

fn made(c: &Connection, a: &AgentId, kind: Made, object: &[u8]) {
    agents::made(c, T as u64, a, kind, object).expect("made");
}

fn keyed(id: &[u8; 16]) -> Vec<u8> {
    [&id[..], &BOB[..]].concat()
}

/// A way between here and Bob, as a row of the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// He came to an invitation, or to a link, of mine.
    Invitation,
    Link,
    /// He came to a link and is, or was, a contact.
    Again,
    /// He looks for my npub.
    Box,
    /// I look for his.
    Search,
    /// I used an invitation of his.
    Request,
}

const WAYS: [Way; 6] = [
    Way::Invitation,
    Way::Link,
    Way::Again,
    Way::Box,
    Way::Search,
    Way::Request,
];

impl Way {
    /// What an agent has made whose way it is. The box is the owner's.
    fn made(self) -> Option<(Made, Vec<u8>)> {
        Some(match self {
            Way::Invitation => (Made::Invite, OTHER.to_vec()),
            Way::Link | Way::Again => (Made::Link, OTHER.to_vec()),
            Way::Box => return None,
            Way::Search => (Made::Search, OTHER.to_vec()),
            Way::Request => (Made::Request, keyed(&OTHER)),
        })
    }

    /// The states it can be in: whether it is open.
    fn states(self) -> &'static [(&'static str, bool)] {
        match self {
            Way::Invitation => &[
                ("pending", true),
                ("accepted", true),
                ("delivered", true),
                ("answered", false),
                ("closed", false),
                ("failed", false),
                ("established", false),
            ],
            Way::Link => &[
                ("pending", true),
                ("accepted", true),
                ("delivered", true),
                ("failed", false),
                ("established", false),
            ],
            Way::Again => &[("waits", true), ("decided", false)],
            Way::Box => &[("pending", true), ("used", false), ("rejected", false)],
            Way::Search => &[
                ("open", true),
                ("found", false),
                ("withdrawn", false),
                ("expired", false),
            ],
            Way::Request => &[
                ("requested", true),
                ("acknowledged", true),
                ("accepted", true),
                ("established", false),
                ("rejected", false),
                ("consumed", false),
                ("expired", false),
            ],
        }
    }

    /// Whether the node keeps when it ended.
    fn has_an_end(self) -> bool {
        !matches!(self, Way::Again | Way::Box)
    }

    /// It began then, and `state` is from then on.
    fn put(self, c: &Connection, id: &[u8; 16], state: &str, began: i64, since: i64) {
        let p = params![&id[..], &BOB[..], state, began, since];
        let sql = match self {
            Way::Invitation => {
                "INSERT INTO invite_claim (id, claimant, request, state, received_at, updated_at)
                 VALUES (?1, ?2, x'', ?3, ?4, ?5)"
            }
            Way::Link => {
                "INSERT INTO link_request (link_id, requester, request, state, received_at,
                                           updated_at)
                 VALUES (?1, ?2, x'', ?3, ?4, ?5)"
            }
            Way::Again => {
                "INSERT INTO asked_again (npub, created_at, link, id, request, received_at)
                 SELECT ?2, ?5, iif(?3 = 'waits', 1, NULL), iif(?3 = 'waits', ?1, NULL),
                        iif(?3 = 'waits', x'', NULL), ?4"
            }
            Way::Box => {
                "INSERT INTO box_request (npub, id, request, created_at, expires_at, state,
                                          received_at)
                 SELECT ?2, ?1, iif(?3 = 'pending', x'', NULL), ?5, 0, ?3, ?4"
            }
            Way::Search => {
                "INSERT INTO box_search (id, npub, request, created_at, expires_at, state, health,
                                         live_until, to_wipe, updated_at)
                 VALUES (?1, ?2, iif(?3 = 'open', x'', NULL), ?4, 0, ?3, 'kept', 0, 0, ?5)"
            }
            Way::Request => {
                "INSERT INTO invite_in (id, inviter, invitation, local_id, kab_pub, kba_priv,
                                        kp_ref, kp, request, req_frame, state, until, enroll_open,
                                        created_at, updated_at)
                 VALUES (?1, ?2, x'', 1, ?1, x'', x'', x'', x'', x'', ?3, 0, 0, ?4, ?5)"
            }
        };
        c.execute(sql, p).expect("a way");
    }
}

/// Bob is a contact now, by the enrollment `id` of `inviter`.
fn contact(c: &Connection, id: Option<&[u8; 16]>, inviter: &[u8; 32]) {
    c.execute("DELETE FROM peer_lane", []).expect("lane");
    c.execute(
        "INSERT INTO peer_lane (npub, local_id, card, client_key, credential, invite_id, inviter,
                                placed_at)
         VALUES (?1, 1, x'', ?1, ?1, ?2, iif(?2 IS NULL, NULL, ?3), 1)",
        params![&BOB[..], id.map(|i| &i[..]), &inviter[..]],
    )
    .expect("lane");
}

/// There is the conversation `group` with him; the one before is only read.
fn conversation(c: &Connection, group: u8) {
    c.execute("UPDATE conversation SET former = 1", [])
        .expect("former");
    c.execute(
        "INSERT INTO conversation (group_id, npub, since) VALUES (?1, ?2, ?3)",
        params![&[group][..], &BOB[..], T],
    )
    .expect("group");
}

/// The agents that are told: the event says which, and what they asked for.
fn tells(a: &UnderWay) -> (&'static str, String) {
    ("met", format!("{} {}", a.agent[0], a.id[0]))
}

/// Whose the conversations are that are new, one at most.
fn whose(c: &Connection) -> Option<AgentId> {
    let new = origins::settle(c, 1000 * T as u64, tells).expect("settle");
    origins::clean(c).expect("clean");
    assert!(new.own.len() <= 1);
    if let Some(o) = new.own.first() {
        assert_eq!(o.npub, BOB);
        assert!(origins::all(c).expect("all").contains(o));
    }
    new.own.first().map(|o| o.agent)
}

/// `a` asks for Bob: whether that is its own doing alone, so far.
fn asks(c: &Connection, a: &AgentId, how: Asked, id: &[u8; 16]) -> bool {
    let shared = origins::asks(c, T as u64, Some(a), &BOB).expect("asks");
    let (kind, object, way, state) = match how {
        Asked::Search => (Made::Search, id.to_vec(), Way::Search, "open"),
        Asked::Request => (Made::Request, keyed(id), Way::Request, "requested"),
    };
    way.put(c, id, state, T, T);
    made(c, a, kind, &object);
    let what = UnderWay {
        agent: *a,
        id: *id,
        npub: BOB,
    };
    origins::begun(c, T as u64, how, &what, shared).expect("begun");
    !shared
}

fn change(c: &Connection, sql: &str) {
    assert!(c.execute(sql, []).expect("change") > 0, "{sql}");
}

fn number(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).expect("number")
}

/// How many things are under way, and how many of them shared.
fn under_way(c: &Connection) -> (i64, i64) {
    (
        number(c, "SELECT count(*) FROM agent_asked"),
        number(c, "SELECT count(*) FROM agent_asked WHERE shared = 1"),
    )
}

/// OW10: what an agent alone has brought about is its own: by its invitation,
/// its link, its search, or its request. Not what only looks like it, and not
/// what nobody has written down.
#[test]
fn ow10_its_own_doing() {
    for (kind, came, inviter, its) in [
        (Made::Invite, Some(Way::Invitation), ME, true),
        (Made::Link, Some(Way::Link), ME, true),
        (Made::Search, None, ME, true),
        (Made::Request, None, BOB, true),
        // an invitation of Bob's with the id of one of mine
        (Made::Invite, Some(Way::Invitation), BOB, false),
        (Made::Search, None, BOB, false),
        (Made::Request, None, ME, false),
    ] {
        let c = db();
        let a = agent(&c, "a");
        match (kind, came) {
            (Made::Search, _) => assert!(asks(&c, &a, Asked::Search, &ID)),
            (Made::Request, _) => assert!(asks(&c, &a, Asked::Request, &ID)),
            (kind, came) => {
                made(&c, &a, kind, &ID);
                came.expect("a way").put(&c, &ID, "accepted", T, T);
            }
        }
        assert_eq!(whose(&c), None);
        assert_eq!(under_way(&c), (1, 0), "{kind:?}");
        contact(&c, Some(&ID), &inviter);
        assert_eq!(whose(&c), None, "no conversation yet");
        conversation(&c, 1);
        assert_eq!(whose(&c), its.then_some(a), "{kind:?} {inviter:?}");
        assert_eq!(under_way(&c), (0, 0), "{kind:?}: over");
        // decided once
        assert_eq!(whose(&c), None);
        assert_eq!(origins::all(&c).expect("all").len(), usize::from(its));
    }
    // that the agent made the search is known, but not that it asked: a crash
    let c = db();
    let a = agent(&c, "a");
    Way::Search.put(&c, &ID, "found", T, T);
    made(&c, &a, Made::Search, &ID);
    contact(&c, Some(&ID), &ME);
    conversation(&c, 1);
    assert_eq!(whose(&c), None);
}

/// OW10: any other way to that person makes it the owner's, if it was open at
/// some time meanwhile, whatever it reads now, and whoever's it is: the owner's
/// or another agent's. One that had ended before does not, nor one of the
/// agent itself.
#[test]
fn ow10_another_way() {
    let mut n = 0;
    for way in WAYS {
        for (state, open) in way.states() {
            for (began, ended, meanwhile) in [
                (T - 100, T - 1, *open),
                (T - 100, T, *open || way.has_an_end()),
                (T, T, *open || way != Way::Again),
                (T + 5, T + 9, *open || way != Way::Again),
            ] {
                for of in ["the owner", "another", "itself"] {
                    let c = db();
                    let (a, b) = (agent(&c, "a"), agent(&c, "b"));
                    let what = format!("{way:?} {state} {began} {ended} of {of}");
                    let Some((kind, object)) = way.made().or_else(|| {
                        let any = (Made::Invite, vec![9; 16]);
                        (of == "the owner").then_some(any)
                    }) else {
                        continue;
                    };
                    match of {
                        "another" => made(&c, &b, kind, &object),
                        "itself" => made(&c, &a, kind, &object),
                        _ => {}
                    }
                    // there is one open search for a person
                    let (how, inviter) = match way {
                        Way::Search => (Asked::Request, BOB),
                        _ => (Asked::Search, ME),
                    };
                    assert!(asks(&c, &a, how, &ID), "{what}");
                    way.put(&c, &OTHER, state, began, ended);
                    assert_eq!(whose(&c), None);
                    contact(&c, Some(&ID), &inviter);
                    conversation(&c, 1);
                    let shared = meanwhile && of != "itself";
                    assert_eq!(whose(&c), (!shared).then_some(a), "{what}");
                    n += 1;
                }
            }
        }
    }
    println!("OW10: {n} cases of another way");
}

/// OW10: what is open when somebody asks is seen then, before the node lets
/// that person in: the owner asking makes shared whatever agents have under
/// way, and an agent what another one has. Asking once more does not make it
/// the agent's own again; asking anew when it is over does.
#[test]
fn ow10_asking() {
    for way in WAYS {
        let c = db();
        let a = agent(&c, "a");
        way.put(&c, &OTHER, way.states()[0].0, T - 100, T - 100);
        assert!(!asks(&c, &a, Asked::Request, &ID), "{way:?} is open");
    }
    // Bob waits at a's invitation when the owner asks for him
    let c = db();
    let (a, b) = (agent(&c, "a"), agent(&c, "b"));
    made(&c, &a, Made::Invite, &ID);
    Way::Invitation.put(&c, &ID, "pending", T - 100, T - 100);
    assert!(origins::asks(&c, T as u64, None, &BOB).expect("asks"));
    assert_eq!(under_way(&c), (1, 1));
    // nobody else asks for him in the meantime, and it stays so
    assert_eq!(whose(&c), None);
    contact(&c, Some(&ID), &ME);
    conversation(&c, 1);
    assert_eq!(whose(&c), None);

    // at a's invitation when b asks for him
    let c = db();
    made(&c, &a, Made::Invite, &ID);
    Way::Invitation.put(&c, &ID, "pending", T - 100, T - 100);
    assert!(!asks(&c, &b, Asked::Search, &OTHER));
    assert_eq!(under_way(&c), (2, 2));

    // once more by the same request
    let c = db();
    let a = agent(&c, "a");
    Way::Link.put(&c, &OTHER, "pending", T - 100, T - 100);
    assert!(!asks(&c, &a, Asked::Request, &ID));
    change(&c, "DELETE FROM link_request");
    let shared = origins::asks(&c, T as u64 + 9, Some(&a), &BOB).expect("asks");
    assert!(shared, "it is the same that is under way");
    let what = UnderWay {
        agent: a,
        id: ID,
        npub: BOB,
    };
    origins::begun(&c, T as u64 + 9, Asked::Request, &what, false).expect("begun");
    assert_eq!(under_way(&c), (1, 1));
    change(&c, "UPDATE invite_in SET state = 'rejected'");
    assert_eq!(whose(&c), None);
    assert_eq!(under_way(&c), (0, 0), "over");
    assert!(asks(&c, &a, Asked::Search, &[3; 16]), "anew");
}

/// OW10: the search reads `found` and the invitation `consumed` as soon as
/// there is a contact. What is written down has to last until there is the
/// conversation, and goes when it comes to nothing.
#[test]
fn ow10_when_it_is_over() {
    // the agent's search, while the owner's request to Bob is open
    let begins = || {
        let c = db();
        let a = agent(&c, "a");
        assert!(asks(&c, &a, Asked::Search, &ID));
        Way::Request.put(&c, &OTHER, "requested", T + 1, T + 1);
        assert_eq!(whose(&c), None);
        assert_eq!(under_way(&c), (1, 1));
        c
    };
    let c = begins();
    contact(&c, Some(&ID), &ME);
    change(&c, "UPDATE box_search SET state = 'found', request = NULL");
    change(&c, "DELETE FROM invite_in");
    for _ in 0..3 {
        assert_eq!(whose(&c), None);
        assert_eq!(under_way(&c), (1, 1), "found, and no conversation yet");
    }
    conversation(&c, 1);
    assert_eq!(whose(&c), None);
    assert_eq!(under_way(&c), (0, 0));
    for (state, there) in [("open", true), ("withdrawn", false), ("expired", false)] {
        let c = begins();
        let sql = format!("UPDATE box_search SET state = '{state}', request = NULL");
        change(&c, &sql);
        assert_eq!(whose(&c), None);
        assert_eq!(under_way(&c).0, i64::from(there), "{state}");
    }
    // his answer to the search has come, and he is no contact yet
    let c = begins();
    Way::Invitation.put(&c, &ID, "pending", T + 2, T + 2);
    change(&c, "UPDATE box_search SET state = 'found', request = NULL");
    assert_eq!(whose(&c), None);
    assert_eq!(under_way(&c), (1, 1));
    change(&c, "UPDATE invite_claim SET state = 'failed'");
    assert_eq!(whose(&c), None);
    assert_eq!(under_way(&c), (0, 0));
}

/// OW10: whoever had something under way with that person is told when the
/// conversation is there and not theirs, once for each; the event goes with
/// the conversation. The agent whose own it is hears of no such thing.
#[test]
fn ow10_who_is_told() {
    let told = |c: &Connection| -> Vec<String> {
        let l = events::after(c, 0, 100).expect("events").into_iter();
        l.filter(|e| e.kind == "met").map(|e| e.body).collect()
    };
    let c = db();
    let (a, b) = (agent(&c, "a"), agent(&c, "b"));
    assert!(asks(&c, &a, Asked::Search, &ID));
    contact(&c, Some(&ID), &ME);
    conversation(&c, 1);
    assert_eq!(whose(&c), Some(a));
    assert_eq!(told(&c), Vec::<String>::new());

    let c = db();
    asks(&c, &a, Asked::Search, &ID);
    asks(&c, &a, Asked::Request, &OTHER);
    asks(&c, &b, Asked::Request, &[3; 16]);
    contact(&c, Some(&ID), &ME);
    assert_eq!(whose(&c), None);
    assert_eq!(told(&c), Vec::<String>::new(), "not before");
    conversation(&c, 1);
    assert_eq!(whose(&c), None);
    let of = |a: &AgentId, id: u8| format!("{} {id}", a[0]);
    let mut want = [of(&a, 1), of(&a, 2), of(&b, 3)];
    let mut got = told(&c);
    want.sort();
    got.sort();
    assert_eq!(got, want);
    assert_eq!(whose(&c), None);
    assert_eq!(told(&c).len(), 3, "once");
    let its = "SELECT count(*) FROM events WHERE type = 'met' AND conversation = x'01'";
    assert_eq!(number(&c, its), 3);

    // somebody met in a group is a contact without a conversation
    let c = db();
    assert!(asks(&c, &a, Asked::Search, &ID));
    contact(&c, None, &ME);
    assert_eq!(whose(&c), None);
    assert_eq!(told(&c), [of(&a, 1)]);
    assert_eq!(under_way(&c), (0, 0));
}

/// OW10: a contact of the owner's stays the owner's, whoever brings them again,
/// until the owner removes them.
#[test]
fn ow10_the_owners_contact() {
    let c = db();
    let a = agent(&c, "a");
    made(&c, &a, Made::Link, &ID);
    let comes = |c: &Connection, group: u8, by: &[u8; 16]| {
        c.execute("DELETE FROM link_request", []).expect("before");
        Way::Link.put(c, by, "accepted", T, T);
        contact(c, Some(by), &ME);
        assert_eq!(whose(c), None);
        conversation(c, group);
        whose(c)
    };
    assert_eq!(comes(&c, 1, &OTHER), None, "the owner's link");
    assert_eq!(
        comes(&c, 2, &ID),
        None,
        "the agent's, but he is the owner's"
    );
    assert_eq!(comes(&c, 3, &ID), None);
    origins::removed(&c, &BOB).expect("removed");
    assert_eq!(comes(&c, 4, &ID), Some(a));
    // the agent's stays so by its link; by the owner's it is the owner's, and
    // from then on
    assert_eq!(comes(&c, 5, &ID), Some(a));
    assert_eq!(comes(&c, 6, &OTHER), None);
    assert_eq!(comes(&c, 7, &ID), None);
    let its: Vec<Vec<u8>> = origins::all(&c)
        .expect("all")
        .into_iter()
        .map(|o: Own| o.group)
        .collect();
    assert_eq!(its, [[4], [5]], "what it had stays its own");

    // met in a group: no enrollment, and no row until the conversation closes
    let c = db();
    made(&c, &a, Made::Link, &ID);
    contact(&c, None, &ME);
    assert_eq!(whose(&c), None);
    change(
        &c,
        "INSERT INTO conversation (group_id, npub, former, since)
         SELECT x'01', npub, 1, 1 FROM peer_lane",
    );
    assert_eq!(comes(&c, 2, &ID), None);
    assert_eq!(number(&c, "SELECT count(*) FROM conversation_origin"), 2);
}

/// OW10: what there is about a conversation goes with it, in the transaction
/// that deletes its messages, and nothing about another one.
#[test]
fn ow10_deleted_with_it() {
    let c = db();
    let a = agent(&c, "a");
    for g in [1u8, 2] {
        asks(&c, &a, Asked::Search, &[g; 16]);
        contact(&c, Some(&[g; 16]), &ME);
        change(&c, "UPDATE box_search SET state = 'found', request = NULL");
        conversation(&c, g);
        assert_eq!(whose(&c), Some(a));
        for (k, key) in [(0, None), (100, Some("k"))] {
            let id = [g + k; 32];
            let key = key.map(|k| format!("{k}{g}"));
            let text = texts::NewText {
                message: &id,
                conversation: &[g],
                peer: Some(&BOB),
                by: Some(&a),
                key: key.as_deref(),
                text: "hello",
                reply_to: None,
            };
            texts::begin(&c, T as u64, &text).expect("text");
            c.execute(
                "INSERT INTO messages (group_id, app_event_id, author, direction, kind, created_at,
                                       payload, state, stored_at)
                 VALUES (?1, lower(hex(?2)), ?3, 'out', 9, 0, x'', 'sent', 0)",
                params![&[g][..], &id[..], &ME[..]],
            )
            .expect("message");
        }
        c.execute(
            "INSERT INTO approvals (agent, method, capability, conversation, params, state,
                                    created_at, expires_at)
             VALUES (?1, 'send_message', 'send', ?2, '{}', 'open', 0, 0)",
            params![&a[..], &[g][..]],
        )
        .expect("call");
    }
    let rows = || {
        [
            "agent_texts",
            "text_keys",
            "approvals",
            "conversation_origin",
        ]
        .map(|t| number(&c, &format!("SELECT count(*) FROM {t}")))
    };
    let delete = || {
        texts::forget_all(&c, &[1]).expect("texts");
        approvals::forget(&c, &[1]).expect("calls");
        origins::forget(&c, &[1]).expect("origin");
        c.execute("DELETE FROM messages WHERE group_id = ?1", [&[1u8][..]])
            .expect("messages");
    };
    assert_eq!(rows(), [4, 2, 2, 2]);
    c.execute_batch("BEGIN").expect("begin");
    delete();
    c.execute_batch("ROLLBACK").expect("back");
    assert_eq!(rows(), [4, 2, 2, 2], "all in the caller's transaction");
    c.execute_batch("BEGIN").expect("begin");
    delete();
    c.execute_batch("COMMIT").expect("commit");
    assert_eq!(rows(), [2, 1, 1, 1]);
    for (t, column) in [
        ("text_keys", "conversation"),
        ("approvals", "conversation"),
        ("conversation_origin", "group_id"),
    ] {
        let sql = format!("SELECT count(*) FROM {t} WHERE {column} = x'02'");
        assert_eq!(number(&c, &sql), 1, "{t}");
    }
    let left = "SELECT count(*) FROM agent_texts WHERE hex(message) LIKE '02%' OR
                                                        hex(message) LIKE '66%'";
    assert_eq!(number(&c, left), 2);
}
