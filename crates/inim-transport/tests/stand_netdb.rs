//! A8, A9, E10 and E11 over real routers (Phase 4 WP3 patch 7): rows
//! TN1 … TN8 of docs/plans/p4-test-matrix.md, on WP3's stand after
//! `stand_wp3`, with the same variables (`stand.rs`). No node: a transport
//! on `srv` puts records into slots of nobody's box, one on `cli` reads
//! them. Report: `p4-wp3n.txt`.

mod stand_support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use inim_els::OsRandom;
use inim_els::record::{SlotDay, seal};
use inim_i2cp::control::NetdbEnd;
use inim_node::keeper::ANSWER_MS;
use inim_transport::Transport;
use inim_transport::netdb::WAIT;
use inim_transport_api::{FloodfillKind, NETDB_PAYLOAD, NetdbAction, NetdbCopy, NetdbEvent};
use inim_wire::request_box::slot_seeds;

use stand_support::*;

const STAND_CTL_LOG: &str = "wp3-stand-ctl.log";
const DAY_S: u32 = 86_400;
const I2PD: FloodfillKind = FloodfillKind::I2pd;
const JAVA: FloodfillKind = FloodfillKind::Java;

/// One side: a transport and the tokens of its actions.
struct Side {
    t: Transport,
    token: u64,
}

/// The answers to one action, and the seconds until the last came.
struct Answered {
    events: Vec<NetdbEvent>,
    secs: f64,
}

impl Answered {
    /// E10's number; `None` if that is not what came.
    fn sent(&self) -> Option<u8> {
        match &self.events[..] {
            [NetdbEvent::Published { sent, .. }] => Some(*sent),
            _ => None,
        }
    }

    /// (copies, asked, none) of a slot, if it has exactly one E11.
    fn slot(&self, n: u8) -> Option<(&[NetdbCopy], u8, u8)> {
        let mut v = self.events.iter().filter_map(|e| match e {
            NetdbEvent::Fetched {
                slot,
                copies,
                asked,
                answered_none,
                ..
            } if *slot == n => Some((&copies[..], *asked, *answered_none)),
            _ => None,
        });
        match (v.next(), v.next()) {
            (Some(x), None) => Some(x),
            _ => None,
        }
    }

    /// Slot `n` holds exactly `want` on both floodfills.
    fn holds(&self, n: u8, want: &NetdbCopy) -> bool {
        self.slot(n).is_some_and(|(c, asked, none)| {
            c == std::slice::from_ref(want) && (asked, none) == (2, 0)
        })
    }

    /// Both floodfills say they hold nothing for slot `n`.
    fn empty(&self, n: u8) -> bool {
        self.slot(n)
            .is_some_and(|(c, asked, none)| c.is_empty() && (asked, none) == (2, 2))
    }

    fn zeros(&self) -> bool {
        self.events.iter().all(|e| match e {
            NetdbEvent::Published { sent, .. } => *sent == 0,
            NetdbEvent::Fetched {
                copies,
                asked,
                answered_none,
                ..
            } => copies.is_empty() && *asked == 0 && *answered_none == 0,
        })
    }

    /// Per slot: copies / asked / none.
    fn numbers(&self) -> String {
        let mut v: Vec<String> = self
            .events
            .iter()
            .map(|e| match e {
                NetdbEvent::Published { sent, .. } => format!("sent {sent}"),
                NetdbEvent::Fetched {
                    slot,
                    copies,
                    asked,
                    answered_none,
                    ..
                } => format!("{slot}:{}/{asked}/{answered_none}", copies.len()),
            })
            .collect();
        v.sort();
        format!("[{}] {:.1} s", v.join(" "), self.secs)
    }
}

impl Side {
    fn new(dir: &str, router: &str) -> Side {
        Side {
            t: Transport::spawn(config(dir, router, &BTreeMap::new())),
            token: 0,
        }
    }

    fn put(
        &mut self,
        seed: &[u8; 32],
        at: u32,
        expires: u16,
        body: &[u8],
        kind: FloodfillKind,
    ) -> NetdbAction {
        self.token += 1;
        NetdbAction::Publish {
            token: self.token,
            seed: *seed,
            published: at,
            expires,
            payload: body.to_vec(),
            kind,
            floodfills: 4,
        }
    }

    fn get(&mut self, seeds: &[[u8; 32]], day: u32, kind: FloodfillKind) -> NetdbAction {
        self.token += 1;
        NetdbAction::Fetch {
            token: self.token,
            seeds: seeds.to_vec(),
            day,
            kind,
            floodfills: 4,
        }
    }

    /// Hands the actions over at once and waits until each is answered, at
    /// most as long as the node does.
    async fn all(&mut self, actions: Vec<NetdbAction>) -> Vec<Answered> {
        let from = Instant::now();
        let mut left: BTreeMap<u64, (usize, usize)> = actions
            .iter()
            .enumerate()
            .map(|(i, a)| match a {
                NetdbAction::Publish { token, .. } => (*token, (i, 1)),
                NetdbAction::Fetch { token, seeds, .. } => (*token, (i, seeds.len())),
            })
            .collect();
        let mut out: Vec<Answered> = actions
            .iter()
            .map(|_| Answered {
                events: vec![],
                secs: f64::INFINITY,
            })
            .collect();
        self.t.apply_netdb(actions);
        let limit = tokio::time::Instant::now() + Duration::from_millis(ANSWER_MS);
        while !left.is_empty() {
            let Ok(Some(e)) = tokio::time::timeout_at(limit, self.t.next_netdb_event()).await
            else {
                break;
            };
            // one too many, or of nothing asked, is kept where it shows
            let Some((i, n)) = left.get_mut(&e.token()) else {
                out[0].events.push(e);
                continue;
            };
            out[*i].events.push(e.clone());
            *n -= 1;
            if *n == 0 {
                out[*i].secs = from.elapsed().as_secs_f64();
                left.remove(&e.token());
            }
        }
        out
    }

    async fn one(&mut self, a: NetdbAction) -> Answered {
        self.all(vec![a]).await.remove(0)
    }
}

fn body() -> Vec<u8> {
    let mut v = Vec::with_capacity(NETDB_PAYLOAD + 32);
    while v.len() < NETDB_PAYLOAD {
        v.extend_from_slice(&random32());
    }
    v.truncate(NETDB_PAYLOAD);
    v
}

fn copy(published: u32, payload: &[u8]) -> NetdbCopy {
    NetdbCopy {
        published,
        payload: payload.to_vec(),
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "needs the fork stand: crates/ci/p4-stand.sh"]
async fn stand_wp3n() {
    let dir = env("INIM_STAND_SOCKDIR");
    let script = env("INIM_STAND_SCRIPT");
    let _ = PathBuf::from(env("INIM_STAND_WDIR"));
    let mut rows = Rows::new("WP3");
    let (mut a, mut b) = (Side::new(&dir, "srv"), Side::new(&dir, "cli"));
    let r = run(&mut a, &mut b, &mut rows, &dir, &script).await;
    rows.write("p4-wp3n.txt");
    for (who, s) in [("srv", &a), ("cli", &b)] {
        println!("stats {who}: {:?}", s.t.stats());
    }
    if let Err(e) = r {
        panic!("{e}");
    }
    let failed = rows.failed();
    assert!(failed.is_empty(), "failed rows: {failed:?}");
}

async fn run(
    a: &mut Side,
    b: &mut Side,
    rows: &mut Rows,
    dir: &str,
    script: &str,
) -> Result<(), String> {
    // the box of nobody
    let seeds = slot_seeds(&random32());
    let today = (now_ms() / 1000) as u32 / DAY_S;
    // as the core puts them: 23:00 UTC of their day, the longest term
    let late = |day: u32| day * DAY_S + 23 * 3_600;

    // the exploratory tunnels of both routers: WP3's rows have just used
    // them, or the routers have just begun
    let from = Instant::now();
    let mut tries = 0;
    let warm = loop {
        tries += 1;
        let g = b.get(&seeds[..1], today, I2PD);
        let p = a.get(&seeds[..1], today, I2PD);
        let (g, p) = (b.one(g).await, a.one(p).await);
        if g.empty(0) && p.empty(0) {
            break true;
        }
        if from.elapsed() > Duration::from_secs(300) {
            break false;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    println!(
        "both routers reach both floodfills: {warm}, after {tries} tries, {:.0} s",
        from.elapsed().as_secs_f64()
    );

    // TN1: a record for today
    let first = body();
    let p = a.put(&seeds[0], late(today), u16::MAX, &first, I2PD);
    let e10 = a.one(p).await;
    rows.row(
        "TN1",
        e10.sent() == Some(2),
        format!("E10 {}", e10.numbers()),
    );

    // TN2: the whole box read from the other router
    let g = b.get(&seeds, today, I2PD);
    let e11 = b.one(g).await;
    let others = (1..8).filter(|i| e11.empty(*i)).count();
    rows.row(
        "TN2",
        e11.events.len() == 8 && e11.holds(0, &copy(late(today), &first)) && others == 7,
        format!(
            "slot:copies/asked/none {}; the same bytes {}",
            e11.numbers(),
            e11.holds(0, &copy(late(today), &first))
        ),
    );

    // TN3: a later one takes its place, an earlier one does not
    let (second, stale) = (body(), body());
    let p = a.put(&seeds[0], late(today) + 1, u16::MAX, &second, I2PD);
    let e1 = a.one(p).await;
    let p = b.put(&seeds[0], late(today) - 1, u16::MAX, &stale, I2PD);
    let e2 = b.one(p).await;
    let g = b.get(&seeds[..1], today, I2PD);
    let e11 = b.one(g).await;
    rows.row(
        "TN3",
        e1.sent() == Some(2)
            && e2.sent() == Some(2)
            && e11.holds(0, &copy(late(today) + 1, &second)),
        format!(
            "later {}, earlier {}, read {}",
            e1.numbers(),
            e2.numbers(),
            e11.numbers()
        ),
    );

    // TN4: a week ahead, under that day's key only
    let ahead = body();
    let p = a.put(&seeds[1], late(today + 7), u16::MAX, &ahead, I2PD);
    let e10 = a.one(p).await;
    let g = [
        b.get(&seeds[1..2], today + 7, I2PD),
        b.get(&seeds[1..2], today, I2PD),
    ];
    let e11 = b.all(g.to_vec()).await;
    rows.row(
        "TN4",
        e10.sent() == Some(2) && e11[0].holds(0, &copy(late(today + 7), &ahead)) && e11[1].empty(0),
        format!(
            "put {}, read on its day {}, today {}",
            e10.numbers(),
            e11[0].numbers(),
            e11[1].numbers()
        ),
    );

    // TN5: what others may put: another length; another time under today's
    // key is the node's to judge, a wrong signature is no copy. The longest
    // term, as above: with ten minutes from 23:00 UTC on they had run out at
    // 23:10, and no floodfill has a record that has run out (INIM's run
    // 52020755074 came to this row at 23:23)
    let mut c = ctl(dir, "srv").await?;
    let k = SlotDay::new(&seeds[2], today).map_err(|e| e.to_string())?;
    let (short, _) = seal(&seeds[2], late(today), u16::MAX, b"short", &mut OsRandom)
        .map_err(|e| e.to_string())?;
    let (mut bad, _) = seal(&seeds[3], late(today), u16::MAX, &body(), &mut OsRandom)
        .map_err(|e| e.to_string())?;
    bad[1_000] ^= 1;
    let p1 = c
        .netdb_put(&short, "i2pd", 4)
        .await
        .map_err(|e| e.to_string())?;
    let p2 = c
        .netdb_put(&bad, "i2pd", 4)
        .await
        .map_err(|e| e.to_string())?;
    let g = b.get(&seeds[2..4], today, I2PD);
    let e11 = b.one(g).await;
    let bad_out = e11
        .slot(1)
        .is_some_and(|(c, asked, _)| c.is_empty() && asked == 2);
    rows.row(
        "TN5",
        p1 == (2, NetdbEnd::Done)
            && p2 == (2, NetdbEnd::Done)
            && k.open(&short).is_ok()
            && e11.holds(0, &copy(late(today), b"short"))
            && bad_out,
        format!("put {p1:?} {p2:?}, read {}", e11.numbers()),
    );

    // TN6: a kind of floodfill there is none of on the stand
    let now = (now_ms() / 1000) as u32;
    let acts = vec![
        a.put(&seeds[4], now, 840, &body(), JAVA),
        a.get(&seeds, now / DAY_S, JAVA),
    ];
    let e = a.all(acts).await;
    // (the last slot of an E11 is there before the router has said how the
    // reading ended, so before that is counted)
    let ends = |a: &Side| a.t.stats().get("netdb_no_floodfills").copied().unwrap_or(0);
    let limit = Instant::now() + Duration::from_secs(5);
    while ends(a) < 2 && Instant::now() < limit {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let n = ends(a);
    rows.row(
        "TN6",
        e[0].sent() == Some(0) && e[1].events.len() == 8 && e[1].zeros() && n == 2,
        format!(
            "put {}, read {}, ends no_floodfills {n}",
            e[0].numbers(),
            e[1].numbers()
        ),
    );

    // TN7: twelve at once from one node, as many as keeper and box make
    let mut acts = vec![];
    let mine = body();
    for s in &seeds[4..] {
        acts.push(b.put(s, late(today + 1), u16::MAX, &mine, I2PD));
    }
    for i in 0..8 {
        acts.push(b.get(&seeds[i..=i], today + (i as u32 % 2) * 7, I2PD));
    }
    let e = b.all(acts).await;
    let put = e[..4].iter().filter(|x| x.sent() == Some(2)).count();
    let got = e[4..]
        .iter()
        .filter(|x| x.slot(0).is_some_and(|(_, asked, _)| asked == 2))
        .count();
    let last = e.iter().map(|x| x.secs).fold(0.0, f64::max);
    let once = e.iter().all(|x| x.events.len() == 1);
    let busy = b.t.stats().get("netdb_busy").copied().unwrap_or(0);
    let g = b.get(&seeds[4..], today + 1, I2PD);
    let e11 = b.one(g).await;
    let kept = (0..4)
        .filter(|i| e11.holds(*i, &copy(late(today + 1), &mine)))
        .count();
    rows.row(
        "TN7",
        put == 4 && got == 8 && once && busy == 0 && kept == 4,
        format!("4 put: {put}, 8 read: {got}, each answered once {once}, the last after {last:.1} s, busy {busy}; then kept {kept} of 4"),
    );

    // TN8: the reader's router goes away and comes back
    stand(STAND_CTL_LOG, script, &["halt", "cli", "kill"]);
    let g = b.get(&seeds[..2], today, I2PD);
    let away = b.one(g).await;
    let in_time = away.secs <= WAIT.as_secs_f64() + 2.0;
    stand(STAND_CTL_LOG, script, &["relaunch", "cli"]);
    let from = Instant::now();
    let want = copy(late(today) + 1, &second);
    let mut tries = 0;
    let back = loop {
        tries += 1;
        let g = b.get(&seeds[..1], today, I2PD);
        let e = b.one(g).await;
        if e.slot(0)
            .is_some_and(|(c, _, _)| c == std::slice::from_ref(&want))
        {
            break true;
        }
        if from.elapsed() > Duration::from_secs(300) {
            break false;
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    };
    let slots: BTreeSet<u8> = away
        .events
        .iter()
        .filter_map(|e| match e {
            NetdbEvent::Fetched { slot, .. } => Some(*slot),
            _ => None,
        })
        .collect();
    rows.row(
        "TN8",
        away.zeros() && slots.len() == 2 && away.events.len() == 2 && in_time && back,
        format!(
            "without a router {}; after its start the record read again {back}: {tries} tries, {:.0} s",
            away.numbers(),
            from.elapsed().as_secs_f64()
        ),
    );
    Ok(())
}
