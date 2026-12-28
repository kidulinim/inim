//! Looking for a person by npub (ADR-024 "The seeker", patch D10): my
//! request lies in that person's box, kept there by [`crate::keeper`]. The
//! request carries a one-time invitation only that person may use; from the
//! moment it is used everything is an ordinary enrollment (module `enroll`).

use inim_transport_api::NetdbAction;
use inim_wire::contact::EnrollReq;
use inim_wire::request_box::{
    BoxRequest, Cell, DEFAULT_BOX_LIFETIME_S, MAX_BOX_LIFETIME_S, MAX_TEXT_BYTES, PLAIN_LEN,
    is_usable_npub, seal, slot_seeds,
};
use inim_wire::text::TextKind;
use zeroize::Zeroizing;

use super::enroll::{CLAIM_PENDING, InvitationSpec, clean_text, refused};
use super::{CrashPoint, Node, NodeEvent, random32};
use crate::db::{Db, SearchRow};
use crate::keeper::{Health, Keeper, KeeperEnv, KeeperOut};
use crate::{NodeError, Npub, Result};

/// People looked for at once (ADR-024): each is an invitation of its own on
/// the enrollment Destination, beside the eight that are handed out.
pub const MAX_SEARCHES: usize = 32;
/// How long the seeker's app also keeps a short record on Java floodfills
/// after a request is made and after [`Node::search_now`].
pub const LIVE_SEARCH_MS: u64 = 30 * 60_000;

pub(super) const SEARCH_FOUND: &str = "found";
const SEARCH_EXPIRED: &str = "expired";
const SEARCH_WITHDRAWN: &str = "withdrawn";

/// How a person is looked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOptions {
    /// Seconds until the request ends: 30 days unless chosen otherwise, at
    /// most 365 days.
    pub lifetime_s: u64,
    /// Shown to that person, unverified (text rule).
    pub name: Option<String>,
    /// A few words, unverified. Name and note together at most 488 bytes.
    pub note: Option<String>,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            lifetime_s: DEFAULT_BOX_LIFETIME_S,
            name: None,
            note: None,
        }
    }
}

/// What became of a search as it was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStart {
    /// The request with this id is on its way into the person's box.
    Placed([u8; 16]),
    /// That person had asked me already: its request is accepted.
    Accepted,
}

/// Where a search stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchState {
    /// The request is being put into the box, or no floodfill answers.
    Placing,
    /// It lies there, for days ahead too.
    Kept,
    /// It lies there for today only: the person finds it on days I am
    /// online.
    TodayOnly,
    /// The floodfills keep nothing: somebody blocks this person's box. The
    /// two can agree to be online together and use [`Node::search_now`].
    Blocked,
    /// The person answered, or became a contact another way.
    Found,
    /// The term is over: the user is asked whether to go on looking.
    Expired,
    Withdrawn,
}

/// One of my searches.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchView {
    pub id: [u8; 16],
    pub npub: Npub,
    pub state: SearchState,
    pub created_at: u64,
    pub expires_at: u64,
}

impl std::fmt::Debug for SearchView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SearchView {{ {:?} }}", self.state)
    }
}

fn state_of(s: &SearchRow) -> SearchState {
    match s.state.as_str() {
        SEARCH_FOUND => SearchState::Found,
        SEARCH_EXPIRED => SearchState::Expired,
        SEARCH_WITHDRAWN => SearchState::Withdrawn,
        _ => match s.health {
            Health::Placing => SearchState::Placing,
            Health::Kept => SearchState::Kept,
            Health::TodayOnly => SearchState::TodayOnly,
            Health::Blocked => SearchState::Blocked,
        },
    }
}

/// What a keeper needs, for one of my searches: cells are sealed as they are
/// asked for.
struct SearchEnv<'a> {
    token: &'a mut u64,
    owner: Npub,
    plain: Option<Zeroizing<[u8; PLAIN_LEN]>>,
    out: Vec<KeeperOut>,
}

/// Uniform in `0 … n - 1` (`n` is small: the bias of the remainder is
/// beyond notice).
pub(super) fn below(n: u32) -> u32 {
    let b = random32();
    let v = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
    (v % u64::from(n.max(1))) as u32
}

impl KeeperEnv for SearchEnv<'_> {
    fn token(&mut self) -> u64 {
        *self.token += 1;
        *self.token
    }

    fn below(&mut self, n: u32) -> u32 {
        below(n)
    }

    fn cell(&mut self, _day: u32, _copy: u8) -> Option<Cell> {
        let plain = self.plain.as_ref()?;
        let sealed = seal(plain, &self.owner, &random32(), &random32()).ok()?;
        Cell::request(&sealed).ok()
    }

    fn out(&mut self, o: KeeperOut) {
        self.out.push(o);
    }
}

impl Node {
    /// Looks for a person by npub (ADR-024): leaves my request in its box
    /// and keeps it there until that person answers, I withdraw it or its
    /// term ends. If that person's own request waits for my decision, it is
    /// accepted instead. A search for the same person that is still open is
    /// replaced.
    pub fn search(&mut self, npub: &Npub, o: &SearchOptions, now: u64) -> Result<SearchStart> {
        self.search_for(npub, o, false, now)
    }

    /// [`Self::search`] for a person that is a contact already and has me no
    /// more. Nothing changes until it answers; then it takes the place of the
    /// contact I have, whose conversation is only read from then on (Phase 5
    /// patch P5.5).
    pub fn search_again(
        &mut self,
        npub: &Npub,
        o: &SearchOptions,
        now: u64,
    ) -> Result<SearchStart> {
        self.search_for(npub, o, true, now)
    }

    fn search_for(
        &mut self,
        npub: &Npub,
        o: &SearchOptions,
        again: bool,
        now: u64,
    ) -> Result<SearchStart> {
        self.begin(now)?;
        let now_s = now / 1000;
        if *npub == self.npub {
            return Err(NodeError::Refused("own_npub"));
        }
        if !is_usable_npub(npub) {
            return Err(NodeError::Refused("npub_invalid"));
        }
        if o.lifetime_s == 0 || o.lifetime_s > MAX_BOX_LIFETIME_S {
            return Err(NodeError::Refused("search_lifetime"));
        }
        if self.db.is_blocked(npub)? {
            return Err(NodeError::Refused("blocked"));
        }
        let contact = self.db.is_active_peer(npub)?;
        if contact && !again {
            return Err(NodeError::Refused("already_contact"));
        }
        let again = again && contact;
        let name = clean_text(o.name.as_deref(), TextKind::Name)?;
        let note = clean_text(o.note.as_deref(), TextKind::Note)?;
        if name.as_ref().map_or(0, String::len) + note.as_ref().map_or(0, String::len)
            > MAX_TEXT_BYTES
        {
            return Err(NodeError::Refused("text_too_long"));
        }
        if self.accept_waiting(npub, again, now)? {
            self.refresh_enroll_wake()?;
            self.pump(now)?;
            return Ok(SearchStart::Accepted);
        }
        let searches = self.db.searches()?;
        let before = searches
            .iter()
            .find(|s| s.npub == *npub && s.request.is_some())
            .map(|s| s.id);
        let open = searches.iter().filter(|s| s.request.is_some()).count();
        if before.is_none() && open >= MAX_SEARCHES {
            return Err(NodeError::Refused("searches_full"));
        }
        let created_at = self.next_request_time(npub, now_s)?;
        let expires_at = created_at + o.lifetime_s;
        let owner = *npub;
        if let Some(old) = &before {
            // The newer request takes its place.
            self.end_search(old, SEARCH_WITHDRAWN, now)?;
        }
        let id = {
            let spec = InvitationSpec {
                expires_at,
                auto_accept: true,
                name: None,
            };
            let secret = self.secret();
            self.new_invitation(&spec, now, |c, inv| {
                let mut r = BoxRequest {
                    npub: inv.npub,
                    id: inv.id,
                    dest: inv.dest,
                    statics: inv.statics.clone(),
                    key: inv.key,
                    created_at,
                    expires_at,
                    name: name.clone(),
                    note: note.clone(),
                    ext: Default::default(),
                    sig: [0; 64],
                };
                r.sign(&secret, &owner, &random32())
                    .map_err(|e| refused(&e))?;
                let bytes = r.encode().map_err(|e| refused(&e))?;
                Db::insert_search(
                    c,
                    &SearchRow {
                        id: inv.id,
                        npub: owner,
                        request: Some(Zeroizing::new(bytes)),
                        created_at,
                        expires_at,
                        state: String::new(),
                        health: Health::Placing,
                        checked_day: None,
                        live_until: now + LIVE_SEARCH_MS,
                        to_wipe: false,
                        again,
                    },
                    now_s,
                )
            })?
        };
        self.bump(if before.is_some() {
            "search_renewed"
        } else {
            "search_started"
        });
        self.hit(CrashPoint::SearchAfterPersisted)?;
        self.load_keeper(&id)?;
        self.with_keeper(&id, now, |k, now, env| {
            k.live(now, now + LIVE_SEARCH_MS, env);
            k.start(now, env);
        })?;
        self.plan_searches(now)?;
        self.pump(now)?;
        Ok(SearchStart::Placed(id))
    }

    /// My searches, the ended ones included, oldest first.
    pub fn searches(&self) -> Result<Vec<SearchView>> {
        Ok(self
            .db
            .searches()?
            .iter()
            .map(|s| SearchView {
                id: s.id,
                npub: s.npub,
                state: state_of(s),
                created_at: s.created_at,
                expires_at: s.expires_at,
            })
            .collect())
    }

    /// "Look now": both sit at their screens. For half an hour the request
    /// also goes to Java floodfills, and a box that kept nothing is tried
    /// again.
    pub fn search_now(&mut self, id: &[u8; 16], now: u64) -> Result<()> {
        self.begin(now)?;
        let Some(s) = self.db.search(id)?.filter(|s| s.request.is_some()) else {
            return Err(NodeError::Refused("no_open_search"));
        };
        let until = now + LIVE_SEARCH_MS;
        self.db.tx(|c| Db::set_search_live(c, id, until))?;
        let again = s.health != Health::Kept;
        self.with_keeper(id, now, |k, now, env| {
            k.live(now, until, env);
            if again {
                k.start(now, env);
            }
        })?;
        self.pump(now)
    }

    /// Stops looking for a person: the invitation in my request ends as a
    /// revoked one does, and my cells are taken out of the box.
    pub fn withdraw_search(&mut self, id: &[u8; 16], now: u64) -> Result<()> {
        self.begin(now)?;
        let open = self.db.search(id)?.is_some_and(|s| s.request.is_some());
        if !open {
            return Err(NodeError::Refused("no_open_search"));
        }
        self.end_search(id, SEARCH_WITHDRAWN, now)?;
        self.check_enrollment_close(now)?;
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    /// Ends an open search whose invitation nobody used.
    pub(super) fn end_search(
        &mut self,
        id: &[u8; 16],
        state: &'static str,
        now: u64,
    ) -> Result<()> {
        let Some(o) = self.db.invite_out(id)? else {
            return Ok(());
        };
        self.db.tx(|c| Db::end_search(c, id, state, now / 1000))?;
        self.settle_outstanding(&o, state != SEARCH_EXPIRED, now)?;
        self.bump(match state {
            SEARCH_FOUND => "search_met",
            SEARCH_EXPIRED => "search_expired",
            _ => "search_withdrawn",
        });
        self.search_over(id, now)
    }

    /// The term of one of my searches is over (its invitation's expiry).
    pub(super) fn expire_search(&mut self, id: &[u8; 16], now: u64) -> Result<()> {
        self.end_search(id, SEARCH_EXPIRED, now)
    }

    /// `npub` is a contact now, by whatever way: I look for it no more.
    pub(super) fn search_met(&mut self, npub: &Npub, now: u64) -> Result<()> {
        if let Some(s) = self.db.open_search(npub)? {
            self.end_search(&s.id, SEARCH_FOUND, now)?;
            self.check_enrollment_close(now)?;
        }
        Ok(())
    }

    /// A search ended (stored): its cells are wiped, the application is
    /// told.
    pub(super) fn search_over(&mut self, id: &[u8; 16], now: u64) -> Result<()> {
        let Some(s) = self.db.search(id)? else {
            return Ok(());
        };
        self.tell(NodeEvent::SearchChanged {
            id: *id,
            npub: s.npub,
            state: state_of(&s),
        });
        if s.to_wipe && s.state != SEARCH_EXPIRED {
            if !self.boxes.keepers.contains_key(id) {
                self.load_keeper(id)?;
            }
            self.with_keeper(id, now, |k, now, env| k.wipe(now, env))
        } else {
            // Nothing lies anywhere; an expired request ends by itself.
            self.db.tx(|c| Db::search_wiped(c, id))?;
            self.boxes.keepers.remove(id);
            Ok(())
        }
    }

    /// Whether I look for `npub`: as good as an open request to it, a
    /// consent to it as a contact.
    pub(super) fn looks_for(&self, npub: &Npub) -> Result<bool> {
        Ok(self.db.open_search(npub)?.is_some())
    }

    // ------------------------------------------------------------ keepers

    /// The keeper of a search as it was stored.
    pub(super) fn load_keeper(&mut self, id: &[u8; 16]) -> Result<()> {
        let Some(s) = self.db.search(id)? else {
            return Ok(());
        };
        let k = Keeper::new(
            slot_seeds(&s.npub),
            s.expires_at,
            self.db.box_cells(id)?,
            s.health,
            s.checked_day,
        );
        let k = if s.request.is_none() { k.over() } else { k };
        self.boxes.keepers.insert(*id, k);
        Ok(())
    }

    /// Runs `f` on the keeper of a search; what it says is stored before its
    /// actions are handed out.
    pub(super) fn with_keeper(
        &mut self,
        id: &[u8; 16],
        now: u64,
        f: impl FnOnce(&mut Keeper, u64, &mut dyn KeeperEnv),
    ) -> Result<()> {
        let Some(mut k) = self.boxes.keepers.remove(id) else {
            return Ok(());
        };
        let Some(s) = self.db.search(id)? else {
            return Ok(());
        };
        let plain = match &s.request {
            Some(b) => Some(Zeroizing::new(
                BoxRequest::decode(b)
                    .and_then(|r| r.pack())
                    .map_err(|e| refused(&e))?,
            )),
            None => None,
        };
        let mut env = SearchEnv {
            token: &mut self.boxes.token,
            owner: s.npub,
            plain,
            out: Vec::new(),
        };
        f(&mut k, now, &mut env);
        let out = env.out;
        let wiped = k.is_wiped();
        self.boxes.keepers.insert(*id, k);
        let mut actions: Vec<NetdbAction> = Vec::new();
        let (mut health, mut checked) = (None, false);
        self.db.tx(|c| {
            for o in out {
                match o {
                    KeeperOut::Placed(p) => Db::put_box_cell(c, id, &p)?,
                    KeeperOut::Gone { day, copy } => Db::delete_box_cell(c, id, day, copy)?,
                    KeeperOut::Checked { day } => {
                        Db::set_search_checked(c, id, day)?;
                        checked = true;
                    }
                    KeeperOut::Health(h) => {
                        Db::set_search_health(c, id, h)?;
                        health = Some(h);
                    }
                    KeeperOut::Wiped => Db::search_wiped(c, id)?,
                    KeeperOut::Netdb(a) => actions.push(a),
                }
            }
            Ok(())
        })?;
        if !actions.is_empty() {
            self.boxes.others_at = Some(now);
        }
        for a in actions {
            self.boxes.ask(a, false, now);
        }
        if wiped {
            self.boxes.keepers.remove(id);
            self.bump("search_wiped");
        }
        if checked {
            self.plan_searches(now)?;
        }
        if health.is_some()
            && let Some(s) = self.db.search(id)?.filter(|s| s.request.is_some())
        {
            self.bump(match s.health {
                Health::Blocked => "search_blocked",
                Health::TodayOnly => "search_today_only",
                _ => "search_kept",
            });
            self.tell(NodeEvent::SearchChanged {
                id: *id,
                npub: s.npub,
                state: state_of(&s),
            });
        }
        Ok(())
    }

    /// Whether a request of `npub` for one of my invitations or links waits
    /// for me, or one in my box.
    pub(super) fn waits_for_me(&self, npub: &Npub) -> Result<bool> {
        Ok(self
            .db
            .claims()?
            .iter()
            .any(|c| c.claimant == *npub && c.state == CLAIM_PENDING)
            || self
                .db
                .box_requests()?
                .iter()
                .any(|r| r.npub == *npub && r.request.is_some()))
    }

    /// My open request to `npub`, if there is one: its invitation, and since
    /// when it answers for what `npub` wrote. For one from my box that is
    /// the time of the request it answered: a newer one of `npub` took its
    /// place there, whenever I accepted.
    pub(super) fn asked_at(&self, npub: &Npub) -> Result<Option<([u8; 16], u64)>> {
        let Some(r) = self.open_request(npub)? else {
            return Ok(None);
        };
        let t = match self.db.box_request(npub, &r.id)? {
            Some(x) => x.created_at,
            None => {
                EnrollReq::decode(&r.request)
                    .map_err(|e| refused(&e))?
                    .created_at
            }
        };
        Ok(Some((r.id, t)))
    }
}
