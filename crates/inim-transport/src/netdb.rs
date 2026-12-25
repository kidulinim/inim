//! The request box's records in I2P's network database (ADR-024): A8 and A9
//! of ADR-025, answered by E10 and E11, over the fork's `netdb.put` and
//! `netdb.get` (F-13).
//!
//! These belong to no Destination and wait for none. An operation is one
//! control-channel connection of its own, so that one that takes long holds
//! up no other; the router builds a pair of tunnels of its own for each. At
//! most [`PARALLEL`] run at once, as the router allows; the others wait in
//! order.
//!
//! **Every action is answered, once, in time.** The node gives up on an
//! answer after 90 s (`inim_node::keeper::ANSWER_MS`). An action that has no
//! router within [`WAIT`] of its coming is not begun, and one that was begun
//! ends within the client's limit of an operation (62 s): together 86 s. What
//! has no answer by then, or never can have one, is answered with zeros
//! ([`Answer`]); a node takes that for "nobody was reached" and tries again
//! later. The router's answer for each slot is passed on as it comes.
//!
//! The router moves bytes only: the outer layer, its keys and its signature
//! are made and checked here (`inim_els::record`). Seeds, hashes and payloads
//! are neither logged nor counted by name: either of the first two says whose
//! box is looked at.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use inim_els::OsRandom;
use inim_els::record::{self, LAST_DAY, SlotDay};
use inim_i2cp::Error;
use inim_i2cp::control::{Control, NetdbEnd, NetdbPart};
use inim_transport_api::{
    FloodfillKind, MAX_FETCH_SEEDS, NETDB_PAYLOAD, NetdbAction, NetdbCopy, NetdbEvent,
};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::{Config, Stats, bump};

/// Operations at work at once: the router runs no more.
pub const PARALLEL: usize = 8;
/// From an action's coming to its beginning, a connection to the router
/// included.
pub const WAIT: Duration = Duration::from_secs(24);
/// Between two attempts to reach a router that is not there (it is starting,
/// or starting again).
const RETRY: Duration = Duration::from_secs(1);
/// Most floodfills of one action (`netdb.put`, `netdb.get`).
const MAX_FLOODFILLS: u8 = 8;

/// The answers an action still has to get. What is missing when it is
/// dropped, for whatever reason, is answered with zeros.
struct Answer {
    token: u64,
    /// `None`: E10. Else E11 for this day.
    day: Option<u32>,
    /// By slot (E10: one): not answered yet.
    left: Vec<bool>,
    events: mpsc::UnboundedSender<NetdbEvent>,
    stats: Stats,
}

impl Answer {
    fn to(a: &NetdbAction, events: &mpsc::UnboundedSender<NetdbEvent>, stats: &Stats) -> Answer {
        let (day, n) = match a {
            NetdbAction::Publish { .. } => (None, 1),
            // a slot number is a byte
            NetdbAction::Fetch { day, seeds, .. } => (Some(*day), seeds.len().min(256)),
        };
        Answer {
            token: a.token(),
            day,
            left: vec![true; n],
            events: events.clone(),
            stats: stats.clone(),
        }
    }

    /// The first answer for a slot counts.
    fn take(&mut self, slot: usize) -> bool {
        self.left.get_mut(slot).is_some_and(std::mem::take)
    }

    fn sent(&mut self, sent: u64) {
        if self.take(0) {
            let _ = self.events.send(NetdbEvent::Published {
                token: self.token,
                sent: byte(sent),
            });
        }
    }

    fn fetched(&mut self, slot: usize, copies: Vec<NetdbCopy>, asked: u64, none: u64) {
        let (Some(day), true) = (self.day, self.take(slot)) else {
            return;
        };
        let _ = self.events.send(NetdbEvent::Fetched {
            token: self.token,
            slot: slot as u8,
            day,
            copies,
            asked: byte(asked),
            answered_none: byte(none),
        });
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        for slot in 0..self.left.len() {
            if !self.left[slot] {
                continue;
            }
            bump(&self.stats, "netdb_zeros", 1);
            if self.day.is_some() {
                self.fetched(slot, Vec::new(), 0, 0);
            } else {
                self.sent(0);
            }
        }
    }
}

fn byte(n: u64) -> u8 {
    u8::try_from(n).unwrap_or(u8::MAX)
}

fn kind_name(k: FloodfillKind) -> &'static str {
    match k {
        FloodfillKind::I2pd => "i2pd",
        FloodfillKind::Java => "java",
    }
}

/// What the router would refuse, and a payload that would make a record of
/// another length than every INIM LeaseSet has.
fn well_formed(a: &NetdbAction) -> bool {
    match a {
        NetdbAction::Publish {
            payload,
            floodfills,
            ..
        } => payload.len() == NETDB_PAYLOAD && (1..=MAX_FLOODFILLS).contains(floodfills),
        NetdbAction::Fetch {
            seeds,
            day,
            floodfills,
            ..
        } => {
            (1..=MAX_FETCH_SEEDS).contains(&seeds.len())
                && (1..seeds.len()).all(|i| !seeds[..i].contains(&seeds[i]))
                && *day <= LAST_DAY
                && (1..=MAX_FLOODFILLS).contains(floodfills)
        }
    }
}

/// Carries out the node's actions until the node drops its end; what is
/// under way then is given up.
pub(crate) async fn serve(
    cfg: Arc<Config>,
    mut actions: mpsc::UnboundedReceiver<Vec<NetdbAction>>,
    events: mpsc::UnboundedSender<NetdbEvent>,
    stats: Stats,
) {
    let mut queue: VecDeque<(Instant, NetdbAction, Answer)> = VecDeque::new();
    let mut running: JoinSet<()> = JoinSet::new();
    loop {
        while running.len() < PARALLEL
            && let Some((until, a, answer)) = queue.pop_front()
        {
            running.spawn(carry_out(cfg.clone(), until, a, answer));
        }
        let first = queue.front().map(|(until, _, _)| *until);
        tokio::select! {
            batch = actions.recv() => {
                let Some(batch) = batch else {
                    return;
                };
                let until = Instant::now() + WAIT;
                for a in batch {
                    let answer = Answer::to(&a, &events, &stats);
                    if well_formed(&a) {
                        queue.push_back((until, a, answer));
                    } else {
                        bump(&stats, "netdb_bad_action", 1);
                    }
                }
            }
            // a task that panicked has dropped its `Answer` as well
            Some(_) = running.join_next(), if !running.is_empty() => {}
            _ = tokio::time::sleep_until(first.unwrap_or_else(Instant::now)), if first.is_some() => {
                let now = Instant::now();
                while queue.front().is_some_and(|(until, _, _)| *until <= now) {
                    queue.pop_front();
                    bump(&stats, "netdb_not_begun", 1);
                }
            }
        }
    }
}

/// A connection to the router's control channel, by `until`.
async fn connect(cfg: &Config, until: Instant) -> Option<Control<UnixStream>> {
    loop {
        let attempt = async {
            let s = UnixStream::connect(&cfg.control).await.ok()?;
            Control::connect(s).await.ok()
        };
        match tokio::time::timeout_at(until, attempt).await {
            Ok(Some(c)) => return Some(c),
            Ok(None) if Instant::now() + RETRY < until => tokio::time::sleep(RETRY).await,
            _ => return None,
        }
    }
}

async fn carry_out(cfg: Arc<Config>, until: Instant, a: NetdbAction, mut answer: Answer) {
    let stats = answer.stats.clone();
    let Some(mut ctl) = connect(&cfg, until).await else {
        bump(&stats, "netdb_no_router", 1);
        return;
    };
    let mut sent = None;
    let end = match &a {
        NetdbAction::Publish { .. } => put(&mut ctl, &a, &stats).await.map(|(n, end)| {
            sent = Some(n);
            end
        }),
        NetdbAction::Fetch { .. } => get(&mut ctl, &a, &mut answer).await,
    };
    bump(
        &stats,
        match end {
            Ok(NetdbEnd::Done) => "netdb_done",
            Ok(NetdbEnd::NoTunnels) => "netdb_no_tunnels",
            Ok(NetdbEnd::NoFloodfills) => "netdb_no_floodfills",
            Ok(NetdbEnd::Timeout) => "netdb_timeout",
            Ok(NetdbEnd::Busy) => "netdb_busy",
            Ok(NetdbEnd::Other) => "netdb_other_end",
            Err(Error::Refused(_)) => "netdb_refused",
            // the router went away, said nothing, or something else
            Err(_) => "netdb_lost",
        },
        1,
    );
    // counted first: who gets the event finds its end among the counters
    if let Some(n) = sent {
        answer.sent(n);
    }
}

/// A8: to how many floodfills the record was sent.
async fn put(
    ctl: &mut Control<UnixStream>,
    a: &NetdbAction,
    stats: &Stats,
) -> Result<(u64, NetdbEnd), Error> {
    let NetdbAction::Publish {
        seed,
        published,
        expires,
        payload,
        kind,
        floodfills,
        ..
    } = a
    else {
        return Ok((0, NetdbEnd::Other));
    };
    bump(stats, "netdb_put", 1);
    let (record, _) = record::seal(seed, *published, *expires, payload, &mut OsRandom)
        .map_err(|_| Error::Protocol("the record could not be made"))?;
    let (sent, end) = ctl
        .netdb_put(&record, kind_name(*kind), *floodfills)
        .await?;
    bump(stats, "netdb_sent", sent);
    Ok((sent, end))
}

/// A9.
async fn get(
    ctl: &mut Control<UnixStream>,
    a: &NetdbAction,
    answer: &mut Answer,
) -> Result<NetdbEnd, Error> {
    let NetdbAction::Fetch {
        seeds,
        day,
        kind,
        floodfills,
        ..
    } = a
    else {
        return Ok(NetdbEnd::Other);
    };
    bump(&answer.stats, "netdb_get", 1);
    let slots: Vec<SlotDay> = seeds
        .iter()
        .map(|s| SlotDay::new(s, *day))
        .collect::<Result<_, _>>()
        .map_err(|_| Error::Protocol("the slots have no such day"))?;
    let keys: Vec<[u8; 32]> = slots.iter().map(SlotDay::store_hash).collect();
    ctl.netdb_get(&keys, *day, kind_name(*kind), *floodfills, |p| {
        let Some(i) = keys.iter().position(|k| *k == p.key) else {
            return; // nothing we asked for
        };
        let NetdbPart {
            copies,
            asked,
            none,
            ..
        } = p;
        let all = copies.len();
        // one that is not signed with the slot's key is a floodfill's own
        // invention: neither a copy nor "none"
        let copies: Vec<NetdbCopy> = copies
            .iter()
            .filter_map(|c| slots[i].open(c).ok())
            .map(|r| NetdbCopy {
                published: r.published,
                payload: r.payload,
            })
            .collect();
        bump(&answer.stats, "netdb_copies", copies.len() as u64);
        bump(
            &answer.stats,
            "netdb_copies_not_opened",
            (all - copies.len()) as u64,
        );
        answer.fetched(i, copies, asked, none);
    })
    .await
}
