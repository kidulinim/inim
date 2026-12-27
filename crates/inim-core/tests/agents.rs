//! Agents in the profile's database (Phase 6 patch P6.1, ADR-015): rows AG1
//! (the token), AG14 (how much of an agent's log is kept) and AG22 (a profile
//! from before; with it ON13 and EL13) of docs/plans/p6-test-matrix.md. The
//! daemon's part of AG1: `crates/inimd/tests/agents.rs`.

use std::collections::BTreeSet;

use inim_core::agents::{
    self, AgentId, DEFAULT_LIFE_S, MAX_AGENTS, MAX_RIGHTS, Made, NewAgent, NewRight, Scope,
    TokenCheck,
};
use inim_core::audit::{self, AGENT_ROWS, Outcome};
use inim_core::storage::{MIGRATIONS, migrations};
use inim_core::{Core, CoreConfig, CoreError, InitRequest, InitUnlock, ProfilePaths};
use inim_core::{events, origins};
use rusqlite::Connection;
use rusqlite::types::Value;
use sha2::{Digest, Sha256};

const NOW: u64 = 1_800_000_000;

/// An unlocked profile with a key file.
fn profile(dir: &std::path::Path) -> Core {
    let p = dir.join("p");
    inim_core::profile::ensure_private_dir(&p).expect("dir");
    let mut c = Core::open(ProfilePaths::new(&p), CoreConfig::default()).expect("open");
    c.initialize(InitRequest {
        unlock: InitUnlock::KeyFile(dir.join("p.kek")),
        lock_timeout_s: None,
    })
    .expect("initialize");
    c
}

fn new(name: &str) -> NewAgent {
    NewAgent {
        name: name.into(),
        sends_per_min: 20,
        expires_at: NOW + DEFAULT_LIFE_S,
        rights: vec![],
    }
}

fn right(capability: &str, scope: Scope) -> NewRight {
    NewRight {
        capability: capability.into(),
        scope,
        ask: false,
        npub: None,
        expires_at: None,
    }
}

fn reason<T: std::fmt::Debug>(r: Result<T, CoreError>) -> &'static str {
    match r {
        Err(CoreError::Refused(why)) => why,
        other => panic!("expected refused, got {other:?}"),
    }
}

fn tables(c: &Connection) -> Vec<String> {
    let mut st = c
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .expect("prepare");
    let names = st.query_map([], |r| r.get(0)).expect("query");
    names.map(|n| n.expect("name")).collect()
}

/// Every value of every table.
fn everything(c: &Connection) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for t in tables(c) {
        let mut st = c
            .prepare(&format!("SELECT * FROM \"{t}\""))
            .expect("prepare");
        let n = st.column_count();
        let mut rows = st.query([]).expect("query");
        while let Some(r) = rows.next().expect("row") {
            for i in 0..n {
                out.push(match r.get::<_, Value>(i).expect("value") {
                    Value::Text(t) => t.into_bytes(),
                    Value::Blob(b) => b,
                    _ => continue,
                });
            }
        }
    }
    out
}

/// AG1 (AC-P6-D05): the token and what is kept of it.
#[test]
fn ag1_token_in_the_database() {
    let t = tempfile::tempdir().expect("tmp");
    let mut core = profile(t.path());
    let c = core.for_owner().expect("db");
    let (a, token) = agents::create(c, NOW, &new("one")).expect("one");
    let (b, other) = agents::create(c, NOW, &new("two")).expect("two");
    let parts: Vec<&str> = token.expose().split('.').collect();
    let [prefix, id, secret] = parts[..] else {
        panic!("three parts")
    };
    assert_eq!((prefix, id.len(), secret.len()), ("inim-agent-v1", 16, 64));
    assert_eq!(id, hex::encode(a.id));
    assert!(
        format!("{id}{secret}")
            .bytes()
            .all(|b| b"0123456789abcdef".contains(&b))
    );
    assert_ne!(a.id, b.id);
    assert_ne!(Some(secret), other.expose().rsplit('.').next());

    // the secret is nowhere, its hash is
    let raw = hex::decode(secret).expect("hex");
    for v in everything(c) {
        let has = |x: &[u8]| v.windows(x.len()).any(|w| w == x);
        assert!(
            !has(secret.as_bytes()) && !has(&raw),
            "the secret is stored"
        );
    }
    let stored: Vec<u8> = c
        .query_row(
            "SELECT secret_hash FROM agent_tokens WHERE id = ?1",
            [&a.id[..]],
            |r| r.get(0),
        )
        .expect("row");
    let hash = Sha256::digest([&b"INIM/agent-token/v1"[..], &a.id, &raw].concat());
    assert_eq!(stored, hash.as_slice());

    // who holds what
    let check = |c: &Connection, at: u64, t: &str| agents::check(c, at, t).expect("check");
    let good = token.expose();
    assert_eq!(check(c, NOW, good), TokenCheck::Good(a.id));
    let refused = |reason| TokenCheck::Refused { id: a.id, reason };
    let mixed = format!("{prefix}.{id}.{}", "0".repeat(64));
    assert_eq!(check(c, NOW, &mixed), refused("secret"));
    let strange = format!("{prefix}.{}.{secret}", "0".repeat(16));
    assert_eq!(check(c, NOW, &strange), TokenCheck::Unknown);
    assert_eq!(check(c, NOW, "inim-agent-v1"), TokenCheck::Unknown);
    let end = NOW + DEFAULT_LIFE_S;
    assert_eq!(check(c, end - 1, good), TokenCheck::Good(a.id));
    assert_eq!(check(c, end, good), refused("expired"));

    // a new end, also after the old one
    agents::renew(c, &a.id, end + 100).expect("renew");
    assert_eq!(check(c, end + 99, good), TokenCheck::Good(a.id));
    agents::revoke(c, NOW, &a.id).expect("revoke");
    assert_eq!(check(c, NOW, good), refused("revoked"));
    assert_eq!(reason(agents::renew(c, &a.id, end)), "agent_revoked");
    assert_eq!(reason(agents::revoke(c, NOW, &a.id)), "agent_revoked");
    let r = right("read", Scope::All);
    assert_eq!(reason(agents::grant(c, NOW, &a.id, &r)), "agent_revoked");
    assert_eq!(reason(agents::revoke(c, NOW, &[0; 8])), "no_such_agent");

    // names: one live token each
    assert_eq!(
        reason(agents::create(c, NOW, &new(" two "))),
        "agent_name_taken"
    );
    agents::create(c, NOW, &new("one")).expect("its holder was revoked");

    // no more than 64 live ones, and 256 rights each
    for k in 2..MAX_AGENTS {
        agents::create(c, NOW, &new(&format!("agent {k}"))).expect("up to 64");
    }
    assert_eq!(
        reason(agents::create(c, NOW, &new("one more"))),
        "agents_full"
    );
    for _ in 0..MAX_RIGHTS {
        agents::grant(c, NOW, &b.id, &r).expect("up to 256");
    }
    assert_eq!(
        reason(agents::grant(c, NOW, &b.id, &r)),
        "agent_rights_full"
    );
    let many = NewAgent {
        rights: vec![r; MAX_RIGHTS + 1],
        ..new("greedy")
    };
    assert_eq!(reason(agents::create(c, NOW, &many)), "agent_rights_full");
}

/// Rights are given and taken one by one, and stay what they were over a
/// restart.
#[test]
fn ag1_rights_over_a_restart() {
    let t = tempfile::tempdir().expect("tmp");
    let mut core = profile(t.path());
    let give = NewAgent {
        rights: vec![
            NewRight {
                npub: Some([7; 32]),
                ..right("read", Scope::Conversation(vec![1, 2, 3]))
            },
            right("send", Scope::All),
            NewRight {
                expires_at: Some(NOW + 10),
                ..right("admin", Scope::None)
            },
        ],
        ..new("one")
    };
    let c = core.for_owner().expect("db");
    let (one, _) = agents::create(c, NOW, &give).expect("one");
    let (two, _) = agents::create(c, NOW, &new("two")).expect("two");
    assert_eq!(
        agents::load(c, false).expect("load"),
        [one.clone(), two.clone()]
    );
    let more = agents::grant(c, NOW + 1, &two.id, &right("search", Scope::None)).expect("grant");
    // an agent has no other's rights
    let r = agents::revoke_right(c, NOW + 2, &two.id, one.rights[0].id);
    assert_eq!(reason(r), "no_such_right");
    agents::revoke_right(c, NOW + 2, &one.id, one.rights[0].id).expect("revoke");
    agents::made(c, NOW, &one.id, Made::Invite, &[5; 16]).expect("made");
    agents::made(c, NOW, &two.id, Made::Request, &[6; 48]).expect("made");
    agents::made(c, NOW, &one.id, Made::Request, &[6; 48]).expect("asked again");
    agents::made(c, NOW, &one.id, Made::Search, &[8; 16]).expect("made");
    agents::forget_made(c, Made::Search, &[8; 16]).expect("the owner's now");
    drop(core);

    let mut core =
        Core::open(ProfilePaths::new(t.path().join("p")), CoreConfig::default()).expect("open");
    core.unlock(inim_core::UnlockSecret::KeyFileFromHeader)
        .expect("unlock");
    let c = core.for_agents().expect("db");
    let live = agents::load(c, false).expect("load");
    assert_eq!(live[0].rights, one.rights[1..]);
    assert_eq!(live[1].rights, [more]);
    assert!(live[0].rights[1].holds(NOW + 9) && !live[0].rights[1].holds(NOW + 10));
    let all = agents::load(c, true).expect("load");
    assert_eq!(all[0].rights[0].revoked_at, Some(NOW + 2));
    let mut made = agents::all_made(c).expect("made");
    made.sort_by_key(|m| m.1.clone());
    let own = |k, o: &[u8]| (k, o.to_vec(), one.id);
    assert_eq!(
        made,
        [own(Made::Invite, &[5; 16]), own(Made::Request, &[6; 48])]
    );
}

/// AG14, the part about keeping: the last 10 000 rows of an agent; it pushes
/// out no row of anybody else.
#[test]
fn ag14_the_last_rows_of_an_agent() {
    let t = tempfile::tempdir().expect("tmp");
    let core = profile(t.path());
    let c = core.for_agents().expect("db");
    let (busy, quiet): (AgentId, AgentId) = ([1; 8], [2; 8]);
    let count = |actor: &str| -> (i64, Option<String>) {
        c.query_row(
            "SELECT count(*), min(CASE WHEN action LIKE 'n%' THEN action END)
             FROM audit_log WHERE actor = ?1",
            [actor],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("count")
    };
    audit::record_agent(c, NOW, &quiet, "first", Outcome::Ok, None).expect("row");
    let owners = count("owner").0;
    assert!(owners > 0, "initialize is there");
    let tx = c.unchecked_transaction().expect("tx");
    for k in 0..AGENT_ROWS + 50 {
        audit::record_agent(c, NOW, &busy, &format!("n{k:05}"), Outcome::Ok, None).expect("row");
        if k % 1000 == 0 {
            audit::record(c, NOW, "owner's", Outcome::Ok, None).expect("row");
        }
    }
    tx.commit().expect("commit");
    let left = count(&audit::agent_actor(&busy));
    assert_eq!(left, (AGENT_ROWS, Some("n00050".into())));
    assert_eq!(count(&audit::agent_actor(&quiet)).0, 1);
    assert_eq!(count("owner").0, owners + 11);
}

/// One more row in every table but the list of migrations, whatever its
/// columns are; of the checks only the types are kept.
fn fill(c: &Connection) {
    c.execute_batch("PRAGMA ignore_check_constraints = ON; PRAGMA foreign_keys = OFF;")
        .expect("pragma");
    for t in tables(c).iter().filter(|t| *t != HISTORY) {
        let mut st = c
            .prepare(&format!("PRAGMA table_info(\"{t}\")"))
            .expect("prepare");
        let values: Vec<&str> = st
            .query_map([], |r| {
                Ok(match r.get::<_, String>(2)?.as_str() {
                    "INTEGER" => "77",
                    "TEXT" => "'x'",
                    "BLOB" => "x'0102'",
                    other => panic!("{t}: a column of type {other}"),
                })
            })
            .expect("columns")
            .map(|v| v.expect("column"))
            .collect();
        c.execute(
            &format!("INSERT INTO \"{t}\" VALUES ({})", values.join(", ")),
            [],
        )
        .unwrap_or_else(|e| panic!("{t}: {e}"));
    }
}

const HISTORY: &str = "schema_migrations";

/// AG22: a profile of each earlier version becomes one with agents, and
/// loses nothing.
#[test]
fn ag22_existing_profile() {
    opens("agents", |c| {
        for t in ["agent_made", "agent_permissions", "agent_tokens"] {
            assert_eq!(count(c, t), 0, "{t}");
        }
    });
}

/// ON13: and so it does one that remembers what was sent.
#[test]
fn on13_existing_profile() {
    opens("texts", |c| {
        for t in ["agent_texts", "text_keys"] {
            assert_eq!(count(c, t), 0, "{t}");
        }
    });
}

/// EL13: one with a log of events: that has an id, and goes on where it was.
#[test]
fn el13_existing_profile() {
    let mut ids = BTreeSet::new();
    opens("event_log", |c| {
        let log = events::log(c).expect("log");
        // `fill` gives the only event the number 77
        let there = events::after(c, 0, 10).expect("events");
        let last = there.last().map_or(0, |e| e.seq);
        assert_eq!((there.len() as u64 * 77, last), (last, log.last));
        assert_eq!(log.dropped, 0);
        let running = "SELECT running FROM event_log";
        assert_eq!(c.query_row(running, [], |r| r.get(0)), Ok(0));
        ids.insert(log.id);
    });
    let versions = MIGRATIONS.iter().position(|m| m.name == "event_log");
    assert_eq!(
        Some(ids.len()),
        versions,
        "one for each profile, and it stays"
    );
}

/// AP15: one with rights: none of them asks, and nothing waits.
#[test]
fn ap15_existing_profile() {
    opens("approvals", |c| {
        assert_eq!(count(c, "approvals"), 0);
        // from version 13 on `fill` made a right
        let asks = "SELECT count(*) FROM agent_permissions WHERE ask <> 0";
        assert_eq!(c.query_row(asks, [], |r| r.get(0)), Ok(0));
    });
}

/// OW9: one with agents: two of its tables are written anew, and everything
/// in them is what it was; the numbers of the rights go on. The conversations
/// there are are the owner's, though an agent made the invitation.
#[test]
fn ow9_existing_profile() {
    opens("own_conversations", |c| {
        assert_eq!(count(c, "conversation_origin"), count(c, "conversation"));
        assert_eq!(origins::all(c).expect("own"), []);
    });
    let before = MIGRATIONS
        .iter()
        .position(|m| m.name == "own_conversations")
        .expect("the migration");
    let mut c = Connection::open_in_memory().expect("open");
    migrations::migrate(&mut c, &MIGRATIONS[..before], NOW).expect("the old profile");
    let asks = NewRight {
        ask: true,
        expires_at: Some(NOW + 9),
        ..right("send", Scope::All)
    };
    let rights = vec![
        right("read", Scope::Conversation(vec![7; 32])),
        asks,
        right("admin", Scope::None),
    ];
    let a = NewAgent {
        rights,
        ..new("one")
    };
    let (one, _) = agents::create(&c, NOW, &a).expect("agent");
    let last = one.rights[2].id;
    agents::revoke_right(&c, NOW + 1, &one.id, last).expect("revoked");
    agents::made(&c, NOW, &one.id, Made::Invite, &[5; 16]).expect("made");
    // Bob is a contact, by that invitation; Carol has been removed
    c.execute_batch(
        "PRAGMA foreign_keys = OFF;
         INSERT INTO peer_lane (npub, local_id, card, client_key, credential, invite_id, inviter,
                                placed_at)
         VALUES (zeroblob(32), 1, x'', zeroblob(32), zeroblob(32),
                 x'05050505050505050505050505050505', zeroblob(32), 1);
         INSERT INTO conversation (group_id, npub, former, since)
         VALUES (x'01', zeroblob(32), 1, 1), (x'02', zeroblob(32), 0, 2),
                (x'03', randomblob(32), 0, 3);",
    )
    .expect("contacts");
    let was = (agents::load(&c, true), agents::all_made(&c));
    let was = (was.0.expect("load"), was.1.expect("made"));
    migrations::migrate(&mut c, MIGRATIONS, NOW + 2).expect("the new one");
    assert_eq!(agents::load(&c, true).expect("load"), was.0);
    assert_eq!(agents::all_made(&c).expect("made"), was.1);
    let own = agents::grant(&c, NOW, &one.id, &right("read", Scope::Own)).expect("grant");
    assert_eq!(own.id, last + 1);
    let live = agents::load(&c, false).expect("load");
    assert_eq!(live[0].rights.last(), Some(&own));
    assert!(!agents::auto_accept(&c).expect("policy"), "off at first");

    let nobody = |_: &origins::UnderWay| unreachable!("nothing was under way");
    let new = origins::settle(&c, 1000 * NOW, nobody).expect("settle");
    assert_eq!(new, origins::Settled::default());
    let sql = "SELECT count(*) FROM conversation_origin WHERE agent IS NULL";
    assert_eq!(c.query_row(sql, [], |r| r.get(0)), Ok(3));
    let sql = "SELECT npub = zeroblob(32) FROM owners_contact";
    assert_eq!(c.query_row(sql, [], |r| r.get(0)), Ok(true));
    assert_eq!(count(&c, "owners_contact"), 1, "not who was removed");
}

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| {
        r.get(0)
    })
    .expect("count")
}

/// The migration `name` leaves every row of a profile of each earlier version
/// where it is, and what it adds is as `new` has it; so it is when the
/// profile is opened once more.
fn opens(name: &str, mut new: impl FnMut(&Connection)) {
    let at = MIGRATIONS
        .iter()
        .position(|m| m.name == name)
        .expect("the migration");
    for from in 1..=at {
        let mut c = Connection::open_in_memory().expect("open");
        migrations::migrate(&mut c, &MIGRATIONS[..from], NOW).expect("the old profile");
        fill(&c);
        let old: Vec<(String, i64)> = tables(&c)
            .into_iter()
            .map(|t| {
                let n = count(&c, &t);
                (t, n)
            })
            .filter(|(t, _)| t != HISTORY)
            .collect();
        assert!(old.iter().all(|(t, n)| *n > 0 || panic!("{t} is empty")));
        for _ in 0..2 {
            migrations::migrate(&mut c, &MIGRATIONS[..=at], NOW).expect("the new one");
            new(&c);
            for (t, n) in &old {
                assert_eq!(count(&c, t), *n, "{t} from version {from}");
            }
        }
    }
}
