//! The log of events (ADR-015 §10). The node writes its events into the
//! profile's database, each with what it reports, in the form [`rows`] gives
//! them; inimd adds a few of its own, and hands the log out (`wait_events`).
//!
//! While the profile is locked the database is closed, and all that is known
//! of the log is where it ends ([`End`]).

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use inim_core::agents::AgentId;
use inim_core::events::{self as kept, Connection, Event, Log};
use inim_core::{Core, CoreError, texts};
use inim_ipc::{MAX_EVENTS, MAX_WAIT_MS, RpcError, WaitEventsParams};
use inim_node::{EventRow, MakeRow};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::agent_gate::shown;
use crate::agents::{View, for_an_agent, view_now};
use crate::node_api::event_json;
use crate::node_host::now_ms;
use crate::server::{Daemon, with_core_t};
use crate::texts::message_id;

#[cfg(test)]
mod tests;

/// Rows read with one hold of the core's lock.
const PIECE: usize = 500;
/// Something may have changed that no event tells of: read the lists again.
const RESYNC: &str = "resync";
/// Between two `resync`.
const RESYNC_EVERY: Duration = Duration::from_secs(60);

// ---- the form ------------------------------------------------------------------

/// What the node writes of each event. Called in the middle of its
/// transactions: it only looks at the event.
pub fn rows() -> MakeRow {
    Arc::new(|e| {
        let v = event_json(e);
        let conversation = v["group"].as_str().and_then(|g| hex::decode(g).ok());
        let (kind, body) = parts(v)?;
        Some(EventRow {
            kind,
            conversation,
            body,
        })
    })
}

/// An event's type, and what else it says.
fn parts(mut event: Value) -> Option<(String, String)> {
    let kind = event.as_object_mut()?.remove("type")?;
    Some((kind.as_str()?.to_owned(), event.to_string()))
}

/// The event as the API shows it: with its number and its time. `None`: a
/// row that is not of this form.
pub fn whole(e: &Event) -> Option<Value> {
    let mut v: Value = serde_json::from_str(&e.body).ok()?;
    let o = v.as_object_mut()?;
    o.insert("type".into(), json!(e.kind));
    o.insert("id".into(), json!(e.seq));
    o.insert("at".into(), json!(e.at));
    Some(v)
}

// ---- the log ---------------------------------------------------------------------

#[derive(Debug)]
pub struct EventLog {
    core: Arc<Mutex<Core>>,
    /// Somebody may have something to read.
    pub notify: Notify,
    end: Mutex<Option<End>>,
}

/// Where the log ended when inimd last wrote into it. That is its end when
/// the profile locks: the last event of a run is `node.stopped`.
#[derive(Debug, Clone)]
struct End {
    run: String,
    last: u64,
    stopped: Option<Stopped>,
}

/// How a run of the node ended.
#[derive(Debug)]
pub struct Stop {
    pub reason: &'static str,
    /// It ended by itself, and everything it did has its event; else the next
    /// run begins with `resync`.
    pub clean: bool,
}

/// The last event, if it says that the node stopped, and the number of the
/// one before it: who is there or beyond has heard everything else.
#[derive(Debug, Clone)]
struct Stopped {
    before: u64,
    event: Value,
}

impl EventLog {
    pub fn new(core: Arc<Mutex<Core>>) -> EventLog {
        EventLog {
            core,
            notify: Notify::new(),
            end: Mutex::new(None),
        }
    }

    /// Writes with `f` and wakes who waits. Whether it is written.
    fn write(
        &self,
        c: &Core,
        what: &str,
        f: impl FnOnce(&Connection, u64) -> Result<Option<Stopped>, CoreError>,
    ) -> bool {
        let wrote = || {
            let conn = c.for_agents()?;
            let stopped = f(conn, now_ms())?;
            Ok::<_, CoreError>((kept::log(conn)?, stopped))
        };
        match wrote() {
            Ok((log, stopped)) => {
                if let Ok(mut end) = self.end.lock() {
                    *end = Some(End {
                        run: hex::encode(log.id),
                        last: log.last,
                        stopped,
                    });
                }
                self.notify.notify_waiters();
                true
            }
            Err(error) => {
                tracing::error!(%error, "the event log: {what} is not written");
                false
            }
        }
    }

    /// The same for who has not the core in hand.
    fn write_alone(
        &self,
        what: &str,
        f: impl FnOnce(&Connection, u64) -> Result<Option<Stopped>, CoreError>,
    ) -> bool {
        match self.core.lock() {
            Ok(c) => self.write(&c, what, f),
            Err(_) => {
                tracing::error!("the event log: {what} is not written: the core is poisoned");
                false
            }
        }
    }

    /// Any event, for the tests.
    #[cfg(test)]
    pub fn push(&self, event: Value) -> bool {
        let (kind, body) = parts(event).expect("an event");
        self.write_alone(&kind, |c, now| {
            kept::write(c, now, (&kind, &body)).map(|_| None)
        })
    }

    /// Asks everybody to read the lists again. Whether that is written.
    pub fn read_again(&self, why: &str) -> bool {
        let why = json!({ "reason": why }).to_string();
        self.write_alone(RESYNC, |c, now| {
            kept::write(c, now, (RESYNC, &why)).map(|_| None)
        })
    }

    /// A run of the node begins: before it opens, for from then on something
    /// may change.
    pub fn run_begins(&self) {
        let why = json!({ "reason": "unclean_stop" }).to_string();
        self.write_alone("the begin of a run", |c, now| {
            kept::run_begins(c, now, (RESYNC, &why)).map(|_| None)
        });
    }

    /// The node has opened.
    pub fn started(&self, npub: &str) {
        let who = json!({ "npub": npub }).to_string();
        self.write_alone("the node has started", |c, now| {
            kept::runs(c, now, ("node.started", &who)).map(|()| None)
        });
    }

    /// The node cannot run, or not go on.
    pub fn failed(&self, detail: &str) {
        let why = json!({ "detail": detail }).to_string();
        self.write_alone("the node has failed", |c, now| {
            kept::write_news(c, now, ("node.failed", &why)).map(|()| None)
        });
    }

    /// The node has stopped. When the profile locks for that, both with one
    /// hold of the core's lock: whoever hears of it finds the profile locked.
    /// When that cannot be written, nobody knows any more where the log ends.
    pub fn stopped(&self, c: &Core, stop: &Stop) {
        let written = self.write(c, "the node has stopped", |c, at| {
            let (kind, body) = ("node.stopped", json!({ "reason": stop.reason }).to_string());
            let seq = match stop.clean {
                true => kept::run_ends(c, at, (kind, &body))?,
                false => kept::write(c, at, (kind, &body))?,
            };
            let before = kept::up_to(c, seq - 1, 1)?;
            let event = Event {
                seq,
                at,
                kind: kind.into(),
                body,
            };
            Ok(whole(&event).map(|event| Stopped {
                before: before.first().map_or(0, |e| e.seq),
                event,
            }))
        });
        if !written && let Ok(mut end) = self.end.lock() {
            *end = None;
        }
    }

    /// Drops what is too old. Whether there is more of it.
    pub fn drop_old(&self) -> bool {
        let Ok(c) = self.core.lock() else {
            return false;
        };
        match c
            .for_agents()
            .and_then(|conn| kept::drop_old(conn, now_ms()))
        {
            Ok(n) => n == kept::DROPPED_AT_ONCE,
            Err(e) => {
                tracing::error!(error = %e, "old events are not dropped");
                false
            }
        }
    }

    /// The log's id and its last number, for the owner's `info`.
    pub fn place(&self, c: &Core) -> Value {
        if let Ok(log) = c.for_agents().and_then(kept::log) {
            return json!({ "run": hex::encode(log.id), "last": log.last });
        }
        let end = self.end.lock().ok().and_then(|e| e.clone());
        json!({ "run": end.as_ref().map(|e| &e.run), "last": end.as_ref().map(|e| e.last) })
    }

    /// What is known of the end when the database could not be read for `e`;
    /// `None`: there is no database yet. Else the error stands.
    fn while_closed(&self, e: &RpcError) -> Option<Option<End>> {
        match e.app_code() {
            Some("not_initialized") => Some(None),
            Some("locked") => self.end.lock().ok().and_then(|e| e.clone()).map(Some),
            _ => None,
        }
    }
}

// ---- resync ------------------------------------------------------------------------

/// Whether `resync` is owed: a step of the node failed, or an event could not
/// be written. No more than one a minute, whatever goes wrong.
#[derive(Debug, Default)]
pub struct Owed {
    why: Option<&'static str>,
    last: Option<Instant>,
}

impl Owed {
    pub fn note(&mut self, why: &'static str) {
        self.why.get_or_insert(why);
    }

    /// When it is to be written, if it is owed.
    pub fn when(&self, now: Instant) -> Option<Instant> {
        self.why?;
        Some(self.last.map_or(now, |t| (t + RESYNC_EVERY).max(now)))
    }

    /// Writes it if it is time. What cannot be written is owed on.
    pub fn pay(&mut self, now: Instant, write: impl FnOnce(&str) -> bool) {
        if self.when(now).is_some_and(|t| t <= now) {
            self.last = Some(now);
            self.settle(write);
        }
    }

    /// Writes it if it is owed, at any time: the run ends. Whether nothing is
    /// owed any more.
    pub fn settle(&mut self, write: impl FnOnce(&str) -> bool) -> bool {
        self.why = self.why.filter(|why| !write(why));
        self.why.is_none()
    }
}

// ---- wait_events ---------------------------------------------------------------------

/// An answer in the making. `run` and `next` come from the caller, and are
/// what it goes on with.
#[derive(Debug, Default)]
struct Page {
    run: Option<String>,
    reset: bool,
    gap: bool,
    events: Vec<Value>,
    next: u64,
}

impl Page {
    /// Whether the caller's place is one of another log: then it is at the
    /// beginning of this one.
    fn is_elsewhere(&mut self, log: &Log) -> bool {
        let id = hex::encode(log.id);
        let elsewhere = self.run.as_ref().is_some_and(|r| *r != id) || self.next > log.last;
        self.run = Some(id);
        if elsewhere {
            self.reset = true;
            self.next = 0;
        }
        elsewhere
    }

    /// The owner's program goes on while the profile is locked. To one that
    /// has heard everything before it the end of the log is known; an empty
    /// answer to one that is behind would say that there is nothing.
    fn go_on_closed(&mut self, end: Option<End>, e: RpcError) -> Result<(), RpcError> {
        let Some(end) = end else {
            // no log yet
            self.reset |= self.next > 0 || self.run.is_some();
            (self.run, self.next) = (None, 0);
            return Ok(());
        };
        // a place in another log, or one that this log never gave
        if self.run.as_ref().is_some_and(|r| *r != end.run) || self.next > end.last {
            return Err(e);
        }
        if self.next < end.last {
            let stopped = end.stopped.filter(|s| s.before <= self.next);
            self.events.push(stopped.ok_or(e)?.event);
            self.next = end.last;
        }
        self.run = Some(end.run);
        Ok(())
    }

    fn json(self) -> Value {
        json!({
            "run": self.run,
            "reset": self.reset,
            "gap": self.gap,
            "events": self.events,
            "next": self.next,
        })
    }
}

/// Which rows to read.
#[derive(Clone, Copy)]
enum Rows {
    After(u64),
    /// Backwards.
    UpTo(u64),
}

/// The log and a piece of it. Both with one hold of the core's lock, so that
/// nothing is dropped between the two.
struct Piece {
    log: Log,
    rows: Vec<Event>,
    /// The numbers of those that tell the agent what it did itself.
    own: BTreeSet<u64>,
}

/// Whether the event tells the agent of a text that it wrote itself: one that
/// answers whatever is written here would else answer itself. Of a text that
/// was taken back before it left nobody can say any more who wrote it.
fn is_its_own(conn: &Connection, id: &AgentId, e: &Event) -> Result<bool, CoreError> {
    if e.kind != "message.queued" {
        return Ok(false);
    }
    let body: Value = serde_json::from_str(&e.body).unwrap_or_default();
    let text = body["app_event_id"].as_str().and_then(message_id);
    let by = text.map(|t| texts::written_by(conn, &t)).transpose()?;
    Ok(by.flatten().as_ref() == Some(id))
}

/// Who reads: the owner sees everything, an agent what its rights reach.
struct Reader<'a> {
    d: &'a Arc<Daemon>,
    agent: Option<&'a AgentId>,
}

impl Reader<'_> {
    /// What the agent may do at this moment.
    async fn view(&self) -> Result<Option<View>, RpcError> {
        match self.agent {
            Some(id) => view_now(self.d, id).await.map(Some),
            None => Ok(None),
        }
    }

    /// The time an agent takes is its time (ADR-015 §7).
    fn used(&self, t: Duration) {
        if let Some(id) = self.agent {
            self.d.agents.used_node(id, t, self.d.agents.clock());
        }
    }

    async fn piece(&self, which: Rows) -> Result<Piece, RpcError> {
        let agent = self.agent.map(|id| (*id, self.d.agents.clone()));
        let (piece, told, took) = with_core_t(self.d, move |c| {
            let t = Instant::now();
            let conn = c.for_agents()?;
            // of whom the conversations came that these events are about
            let told = agent.as_ref().map(|(_, a)| a.settle(c)).transpose()?;
            let told = told.is_some_and(|new| new.told);
            let log = kept::log(conn)?;
            let rows = match which {
                Rows::After(n) => kept::after(conn, n, PIECE)?,
                Rows::UpTo(n) => kept::up_to(conn, n, PIECE)?,
            };
            let mut own = BTreeSet::new();
            if let Some((id, _)) = &agent {
                for e in &rows {
                    if is_its_own(conn, id, e)? {
                        own.insert(e.seq);
                    }
                }
            }
            Ok((Piece { log, rows, own }, told, t.elapsed()))
        })
        .await?;
        self.used(took);
        if told {
            self.d.events.notify.notify_waiters();
        }
        Ok(piece)
    }

    /// The event, if the caller may see it.
    fn seen(&self, e: &Event, v: Option<&View>, own: &BTreeSet<u64>) -> Option<Value> {
        if own.contains(&e.seq) {
            return None;
        }
        let all = whole(e)?;
        match (self.agent, v) {
            (Some(id), Some(v)) => shown(&all, v, |kind, o| self.d.agents.made_by(id, kind, o)),
            _ => Some(all),
        }
    }

    /// Goes on from `a.next` until there are `limit` events, or none any
    /// more. When the agent's token ends (Unix seconds).
    async fn go_on(&self, a: &mut Page, limit: usize) -> Result<Option<u64>, RpcError> {
        loop {
            let Piece { log, rows, own } = match self.piece(Rows::After(a.next)).await {
                Ok(p) => p,
                Err(e) if self.agent.is_some() => return Err(for_an_agent(e)),
                Err(e) => {
                    return match self.d.events.while_closed(&e) {
                        Some(end) => a.go_on_closed(end, e).map(|()| None),
                        None => Err(e),
                    };
                }
            };
            if a.is_elsewhere(&log) {
                continue;
            }
            // after the reading: what is shown is what the agent may see now
            let v = self.view().await?;
            let ends = v.as_ref().map(|v| v.ends);
            if a.next < log.dropped {
                a.gap = true;
                a.next = log.dropped;
            }
            let t = Instant::now();
            for e in &rows {
                a.next = e.seq;
                a.events.extend(self.seen(e, v.as_ref(), &own));
                if a.events.len() == limit {
                    break;
                }
            }
            self.used(t.elapsed());
            if a.events.len() == limit || rows.len() < PIECE {
                return Ok(ends);
            }
        }
    }

    /// The last `n` events the caller may see, and the end of the log.
    async fn last(&self, n: usize) -> Result<Page, RpcError> {
        let mut a = Page::default();
        let mut out = VecDeque::new();
        let mut up_to = if n == 0 { 0 } else { u64::MAX };
        loop {
            let Piece { log, rows, own } = match self.piece(Rows::UpTo(up_to)).await {
                Ok(p) => p,
                Err(e) if self.agent.is_some() => return Err(for_an_agent(e)),
                Err(e) => {
                    // where it ends is known, not what is in it
                    let end = self.d.events.while_closed(&e);
                    let end = end.filter(|end| n == 0 || end.is_none()).ok_or(e)?;
                    a.next = end.as_ref().map_or(0, |e| e.last);
                    a.run = end.map(|e| e.run);
                    return Ok(a);
                }
            };
            let v = self.view().await?;
            if a.run.is_none() {
                // an event may have come between the two readings
                a.next = rows.first().map_or(log.last, |e| e.seq.max(log.last));
                a.run = Some(hex::encode(log.id));
            }
            let t = Instant::now();
            for e in &rows {
                if out.len() == n {
                    break;
                }
                up_to = e.seq - 1;
                if let Some(e) = self.seen(e, v.as_ref(), &own) {
                    out.push_front(e);
                }
            }
            self.used(t.elapsed());
            if out.len() == n || rows.len() < PIECE {
                a.events = out.into();
                return Ok(a);
            }
        }
    }
}

/// `wait_events`, for the owner or for an agent: what comes after its place,
/// waiting for it up to `timeout_ms`. Nobody's activity: a program that only
/// follows events does not keep the profile unlocked.
pub async fn wait(
    d: &Arc<Daemon>,
    agent: Option<&AgentId>,
    p: WaitEventsParams,
) -> Result<Value, RpcError> {
    let reader = Reader { d, agent };
    let alone = p.since == 0 && p.run.is_none() && p.limit.is_none();
    if p.last.is_some_and(|n| !alone || n > MAX_EVENTS) {
        return Err(RpcError::invalid_params(format!(
            "last is 0 … {MAX_EVENTS}, without since, run and limit"
        )));
    }
    if let Some(id) = agent {
        d.agents.has_node_time(id, d.agents.clock())?;
    }
    if let Some(n) = p.last {
        return reader.last(n as usize).await.map(Page::json);
    }
    let limit = p.limit.unwrap_or(500).clamp(1, MAX_EVENTS) as usize;
    let timeout = Duration::from_millis(p.timeout_ms.unwrap_or(0).min(MAX_WAIT_MS));
    let deadline = Instant::now() + timeout;
    let mut a = Page {
        run: p.run,
        next: p.since,
        ..Page::default()
    };
    loop {
        // before the reading: what comes after it wakes
        let woken = d.events.notify.notified();
        let ends = reader.go_on(&mut a, limit).await?;
        let news = a.reset || a.gap || !a.events.is_empty();
        if news || Instant::now() >= deadline {
            return Ok(a.json());
        }
        // not beyond the end of the token
        let left = ends.map(|t| t.saturating_sub(inim_core::core::now_unix()));
        let until = left.map_or(deadline, |s| {
            deadline.min(Instant::now() + Duration::from_secs(s))
        });
        let _ = tokio::time::timeout_at(until.into(), woken).await;
    }
}
