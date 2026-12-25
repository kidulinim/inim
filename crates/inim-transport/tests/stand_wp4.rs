//! Phase 4 WP4 patch D2 on the fork stand (four loopback routers,
//! `e1-stand.sh`, started by `crates/ci/p4-stand.sh` on a fresh stand of its
//! own after WP3's): enrollment, rotation, the public contact link, offers
//! and a lane migration with real nodes and real routers — rows SD1 … SD11
//! of docs/plans/p4-test-matrix.md ("Patch D2"), the stand evidence of
//! AC-P4-D03, D04, D06, D08, AC-T-04, AC-T-05, AC-T-10 and AC-T-30 (owner
//! decision D10 of 2026-12-18). Profiles: Alice and Erin on `srv`, Bob,
//! Carol, Dave, Frank and Henry on `cli`, each an `inim-node` with
//! `inim-transport` (`stand_support`). A lookup "with a key" is made by a
//! fresh Destination of this test on the other router, holding that key in
//! its key ring (as WP3's TS14). It restarts no router. Ignored by default;
//! needs `INIM_STAND_SOCKDIR`, `INIM_STAND_WDIR` and, optionally,
//! `INIM_STAND_OUT` (for `p4-wp4.txt`), as `stand.rs`.
//! rows: SD1 SD2 SD3 SD4 SD5 SD6 SD7 SD8 SD9 SD10 SD11

mod stand_support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use inim_i2cp::client::I2cp;
use inim_i2cp::datagram::{self, PROTOCOL_DATAGRAM2};
use inim_i2cp::keys::{LocalKeys, x25519_generate, x25519_public};
use inim_i2cp::msg::{ToRouter, session_config};
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::db::OfferPolicy;
use inim_node::{InviteOptions, LinkOptions, Node, NodeError, NodeEvent, Npub, RevocationState};
use inim_transport::Transport;
use inim_transport_api::{
    ActionKind, DestHash, DestKeys, ENC_TYPE_X25519, EncKey, Event, LocalId, RemoteRef, Role,
    SecretEncKey,
};
use inim_wire::contact::{
    ContactCard, DestRef, EnrollReq, Invitation, InviteMode, Policy, StaticKey, npub_of,
};
use inim_wire::{Frame, FrameType};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

use stand_support::*;

const A: usize = 0;
const B: usize = 1;
const C: usize = 2;
const D: usize = 3;
const E: usize = 4;
const F: usize = 5;
const H: usize = 6;
/// The rows, in the order of the `//! rows:` line (p4-evidence.sh P11).
const ROWS: [&str; 11] = [
    "SD1", "SD2", "SD3", "SD4", "SD5", "SD6", "SD7", "SD8", "SD9", "SD10", "SD11",
];
/// SD5: the made-up inviters whose invitations fill Erin's lane 1 with her
/// own bootstrap keys, one short of full (ADR-025 "Capacity of a lane": an
/// imported invitation's bootstrap key takes a slot).
const FILLERS: usize = 77;
/// SD9: requests a link takes in an hour (`inim_node` `LINK_RATE_PER_HOUR`;
/// every request taken counts, a replacement too).
const LINK_RATE: usize = 20;
/// The made-up requesters (SD8 … SD10): X, blocked; `1 ..= LINK_RATE` and
/// `RATE_LAST`, the hour's requests at link 2; `R`, a replaced request at
/// link 1.
const X: usize = 0;
const RATE_LAST: usize = LINK_RATE + 1;
const R: usize = LINK_RATE + 2;
const FORGED: usize = LINK_RATE + 3;

type Row = Result<(bool, String), String>;

// ------------------------------------------------------------------- test

#[tokio::test(flavor = "current_thread")]
#[ignore = "needs the fork stand: crates/ci/p4-stand.sh"]
async fn stand_wp4() {
    let dir = env("INIM_STAND_SOCKDIR");
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    let tmp = std::env::temp_dir().join(format!("inim-p4-wp4-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmp");
    let extra = stand_options(&wdir);
    let cfg = |r: &str| config(&dir, r, &extra);
    let mut ps = vec![
        Profile::new("alice", &tmp, cfg("srv")),
        Profile::new("bob", &tmp, cfg("cli")),
        Profile::new("carol", &tmp, cfg("cli")),
        Profile::new("dave", &tmp, cfg("cli")),
        // started in SD5, after her lane is filled
        Profile::new("erin", &tmp, cfg("srv")),
        Profile::new("frank", &tmp, cfg("cli")),
        Profile::new("henry", &tmp, cfg("cli")),
    ];
    for (i, p) in ps.iter_mut().enumerate() {
        if i != E {
            p.start();
        }
    }
    let mut c = Ctx {
        ps,
        dir,
        extra,
        req: 1000,
        t_start: now_ms(),
        s: Shared::default(),
    };
    let mut out: BTreeMap<&str, (bool, String)> = BTreeMap::new();
    run(&mut c, &mut out).await;
    let mut rows = Rows::new("WP4");
    for id in ROWS {
        let (ok, detail) = out.remove(id).unwrap_or((false, "not reached".to_owned()));
        rows.row(id, ok, detail);
    }
    rows.write("p4-wp4.txt");
    for p in c.ps.iter_mut() {
        let s = p.tr.as_ref().map(Transport::stats).unwrap_or_default();
        println!("stats {}: {s:?}", p.name);
        p.stop();
    }
    drop(c.s.forged);
    let _ = std::fs::remove_dir_all(&tmp);
    let failed = rows.failed();
    assert!(failed.is_empty(), "failed rows: {failed:?}");
}

/// What the rows hand on to the rows after them.
#[derive(Default)]
struct Shared {
    /// SD1: Bob's one-time invitation from Alice.
    bob_inv: Option<[u8; 16]>,
    /// SD3: Alice's first link (id, URI) and Dave's request to it.
    link1: Option<([u8; 16], String)>,
    /// SD8: Alice's second link.
    link2: Option<([u8; 16], String)>,
    /// SD8 … SD10: the made-up requesters, each on a Destination of its own.
    forged: Vec<Forged>,
}

struct Ctx {
    ps: Vec<Profile>,
    dir: String,
    extra: BTreeMap<String, String>,
    /// The next lookup request id.
    req: u32,
    t_start: u64,
    s: Shared,
}

impl Ctx {
    fn next_req(&mut self) -> u32 {
        self.req += 1;
        self.req
    }
}

async fn run(c: &mut Ctx, out: &mut BTreeMap<&'static str, (bool, String)>) {
    let mut put = |id: &'static str, r: Row| {
        let v = r.unwrap_or_else(|e| (false, format!("not completed: {e}")));
        println!("WP4 {id} {} {}", if v.0 { "pass" } else { "fail" }, v.1);
        out.insert(id, v);
    };
    put("SD1", sd1(c).await);
    put("SD2", sd2(c).await);
    put("SD3", sd3(c).await);
    put("SD4", sd4(c).await);
    put("SD5", sd5(c).await);
    put("SD6", sd6(c).await);
    put("SD7", sd7(c).await);
    put("SD8", sd8(c).await);
    put("SD9", sd9(c).await);
    put("SD10", sd10(c).await);
    put("SD11", sd11(c));
}

// ---------------------------------------------------------------- helpers

fn err<T: std::fmt::Debug>(what: &str) -> impl FnOnce(T) -> String + '_ {
    move |e| format!("{what}: {e:?}")
}

fn in_state(p: &mut Profile, id: &[u8; 16], inviter: &Npub) -> Option<String> {
    p.n().enrollment_state(id, inviter).ok().flatten()
}

fn claim_state(p: &mut Profile, id: &[u8; 16], claimant: &Npub) -> Option<String> {
    p.n()
        .db()
        .claim(id, claimant)
        .ok()
        .flatten()
        .map(|c| c.state)
}

fn inv_remote(inv: &Invitation) -> RemoteRef {
    RemoteRef {
        signing: inv.dest.signing,
        crypto: inv.dest.crypto,
        padding: inv.dest.padding,
        statics: inv
            .statics
            .iter()
            .map(|s| EncKey {
                enc_type: s.enc_type,
                key: s.key,
            })
            .collect(),
    }
}

fn dest_ref(r: &RemoteRef) -> (DestRef, Vec<StaticKey>) {
    (
        DestRef {
            signing: r.signing,
            crypto: r.crypto,
            padding: r.padding,
        },
        r.statics
            .iter()
            .map(|s| StaticKey {
                enc_type: s.enc_type,
                key: s.key,
            })
            .collect(),
    )
}

fn random16() -> [u8; 16] {
    let r = random32();
    let mut o = [0; 16];
    o.copy_from_slice(&r[..16]);
    o
}

fn random_dest_keys() -> DestKeys {
    DestKeys {
        seed: Zeroizing::new(random32()),
        crypto: Zeroizing::new(random32()),
        padding: random32(),
        ls_keys: vec![SecretEncKey {
            enc_type: ENC_TYPE_X25519,
            key: Zeroizing::new(random32()),
        }],
    }
}

/// The id of `who`'s only Destination of a role, if any.
fn id_of(p: &mut Profile, f: impl Fn(&Role) -> bool) -> Option<LocalId> {
    p.ids_with_role(f).first().copied()
}

/// The hash of `who`'s local Destination `id`.
fn hash_of(p: &mut Profile, id: LocalId) -> Option<DestHash> {
    p.n()
        .local_destinations()
        .into_iter()
        .find(|(i, _, _)| *i == id)
        .map(|(_, _, h)| h)
}

/// Waits for E3 of `id` at a version ≥ `v` since `since`.
async fn wait_e3(
    ps: &mut [Profile],
    who: usize,
    id: LocalId,
    v: u64,
    since: u64,
    secs: u64,
) -> bool {
    run_until(ps, secs, || {}, |ps| {
        ps[who].events_since(since).any(
            |e| matches!(e, Event::LeaseSetVerified { id: i, version } if *i == id && *version >= v),
        )
    })
    .await
}

/// A one-time invitation of `who`, handed over once its enrollment
/// Destination reported E3 for the list holding it: (id, URI, the
/// enrollment Destination's id).
async fn invitation(
    ps: &mut [Profile],
    who: usize,
    auto: bool,
) -> Result<([u8; 16], String, LocalId), String> {
    let o = InviteOptions {
        lifetime_s: 3600,
        auto_accept: auto,
        name: None,
    };
    let t = now_ms();
    let (id, uri) = ps[who]
        .n()
        .create_invitation(&o, now_ms())
        .map_err(err("create_invitation"))?;
    ps[who].flush();
    let enr = id_of(&mut ps[who], |r| matches!(r, Role::Enrollment))
        .ok_or("no enrollment Destination")?;
    let v = *ps[who]
        .a3
        .get(&enr)
        .ok_or("no A3 for the enrollment Destination")?;
    if !wait_e3(ps, who, enr, v, t, 180).await {
        return Err("no E3 for the invitation's list in 180 s".into());
    }
    Ok((id, uri, enr))
}

/// Both sides `established` and their 1:1 group on both sides.
async fn established(
    ps: &mut [Profile],
    inviter: usize,
    invitee: usize,
    id: &[u8; 16],
    secs: u64,
) -> bool {
    let a = ps[inviter].npub();
    let b = ps[invitee].npub();
    run_until(
        ps,
        secs,
        || {},
        |ps| {
            in_state(&mut ps[invitee], id, &a).as_deref() == Some("established")
                && claim_state(&mut ps[inviter], id, &b).as_deref() == Some("established")
                && ps[inviter].group_with(&b).is_some()
                && ps[invitee].group_with(&a).is_some()
        },
    )
    .await
}

/// The 1:1 groups of `x` with `y` (both members, nobody else).
fn groups_of_two(p: &mut Profile, other: &Npub) -> usize {
    let me = p.npub();
    let want: BTreeSet<Vec<u8>> = [me.to_vec(), other.to_vec()].into();
    let n = p.n();
    let Ok(gs) = n.host().storage.list_groups() else {
        return 0;
    };
    gs.iter()
        .filter(|g| {
            let ms: BTreeSet<Vec<u8>> = n
                .host()
                .engine
                .members(g)
                .map(|ms| ms.iter().map(|m| m.id.as_slice().to_vec()).collect())
                .unwrap_or_default();
            ms == want
        })
        .count()
}

/// `who`'s contact rows for `other`.
fn rows_for(p: &mut Profile, other: &Npub) -> usize {
    p.n()
        .db()
        .peer_lanes()
        .map(|rs| rs.iter().filter(|r| r.npub == *other).count())
        .unwrap_or(0)
}

/// The private bootstrap key `kAB` of `invitee`'s request for `id`: its
/// stored request carries it (the inviter holds it as its credential until
/// the rotation).
fn bootstrap_key(p: &mut Profile, id: &[u8; 16], inviter: &Npub) -> Result<[u8; 32], String> {
    let row = p
        .n()
        .db()
        .invite_in(id, inviter)
        .map_err(err("invite_in"))?
        .ok_or("no request row")?;
    Ok(EnrollReq::decode(&row.request)
        .map_err(err("request"))?
        .kab_priv)
}

fn rotation_state(p: &mut Profile, other: &Npub, dir: &str) -> Option<String> {
    p.n()
        .db()
        .rotations()
        .ok()?
        .into_iter()
        .find(|r| r.npub == *other && r.dir == dir)
        .map(|r| r.state)
}

/// A Destination of this test on `router`: no published LeaseSet, one
/// tunnel each way (the stand's two hops through the floodfills).
async fn session(
    dir: &str,
    router: &str,
    opts: &BTreeMap<String, String>,
    keys: LocalKeys,
    ls_priv: Zeroizing<[u8; 32]>,
) -> Result<Mallory, String> {
    let s = UnixStream::connect(format!("{dir}/{router}-i2cp.sock"))
        .await
        .map_err(err("i2cp socket"))?;
    let mut conn = I2cp::connect(s).await.map_err(err("i2cp"))?;
    let mut o = opts.clone();
    o.insert("i2cp.dontPublishLeaseSet".into(), "true".into());
    o.insert("inbound.quantity".into(), "1".into());
    o.insert("outbound.quantity".into(), "1".into());
    let cfg = session_config(&keys, &o, conn.router_date_ms()).map_err(err("session config"))?;
    let mut early = vec![];
    let session = conn
        .create_session(cfg, &mut early)
        .await
        .map_err(err("create session"))?;
    Ok(Mallory {
        keys,
        ls_priv,
        conn,
        session,
        last_published: 0,
        reply: None,
        answers: BTreeMap::new(),
        leased: false,
    })
}

/// Until the router asked `m` for its LeaseSet (its tunnels are up).
async fn tunnels(m: &mut Mallory, ps: &mut [Profile], secs: u64) -> bool {
    let mut waited = 0;
    while !m.leased && waited < secs {
        m.pump(1000).await;
        run_until(ps, 1, || {}, |_| false).await;
        waited += 2;
    }
    m.leased
}

/// Lookups of `remote`'s b33 by a fresh Destination on `router`: first with
/// each key of `fail` (two lookups each, every one answered and not
/// resolved), then with each key of `ok` (resolved within three).
async fn lookups(
    c: &mut Ctx,
    router: &str,
    remote: &RemoteRef,
    fail: &[(&str, [u8; 32])],
    ok: &[(&str, [u8; 32])],
) -> (bool, String) {
    let keys = match LocalKeys::generate() {
        Ok(k) => k,
        Err(e) => return (false, format!("keys {e:?}")),
    };
    let ls = match x25519_generate() {
        Ok(k) => k,
        Err(e) => return (false, format!("key {e:?}")),
    };
    let mut m = match session(&c.dir, router, &c.extra, keys, ls).await {
        Ok(m) => m,
        Err(e) => return (false, e),
    };
    let mut cc = match ctl(&c.dir, router).await {
        Ok(x) => x,
        Err(e) => return (false, format!("ctl {e}")),
    };
    if !tunnels(&mut m, &mut c.ps, 60).await {
        return (false, "probe without tunnels in 60 s".into());
    }
    let h = m.keys.destination().ident_hash();
    let b33 = remote.b33();
    let mut good = true;
    let mut detail = vec![];
    for (name, k) in fail {
        if let Err(e) = cc.keyring_set(&h, &remote.keyring_id(), k, &[]).await {
            return (false, format!("keyring {e:?}"));
        }
        let mut rs = vec![];
        for _ in 0..2 {
            let req = c.next_req();
            rs.push(lookup(&mut m, &mut c.ps, &b33, req).await);
        }
        good &= rs.iter().all(|r| r.is_some_and(|x| x != 0));
        detail.push(format!("{name} {rs:?}"));
    }
    for (name, k) in ok {
        if let Err(e) = cc.keyring_set(&h, &remote.keyring_id(), k, &[]).await {
            return (false, format!("keyring {e:?}"));
        }
        let mut rs = vec![];
        for _ in 0..3 {
            let req = c.next_req();
            let r = lookup(&mut m, &mut c.ps, &b33, req).await;
            rs.push(r);
            if r == Some(0) {
                break;
            }
        }
        good &= rs.last() == Some(&Some(0));
        detail.push(format!("{name} {rs:?}"));
    }
    (
        good,
        format!("lookups (Some(0) = resolved): {}", detail.join(", ")),
    )
}

// ---------------------------------------------------------------- forged

/// A requester made up by this test (SD8 … SD10): an npub with its secret
/// and a Destination of its own on `cli`, whose hash its card names, so its
/// requests pass the link's checks on arrival (the KeyPackage is checked
/// only on acceptance, which never comes).
struct Forged {
    secret: [u8; 32],
    npub: Npub,
    remote: RemoteRef,
    /// Its I2CP session, answered in the background (`pump`).
    m: Arc<tokio::sync::Mutex<Mallory>>,
    /// Keeps the session answering its router at every moment of the rows,
    /// whatever they wait for: i2pd ends a session that does not hand the
    /// LeaseSet it asked for within 10 s (`I2CP_LEASESET_CREATION_TIMEOUT`;
    /// D3's local stand run lost a requester so, SD9 then could not use it).
    pump: tokio::task::JoinHandle<()>,
    /// The resolved link Destinations: link hash → its Destination.
    to: BTreeMap<DestHash, inim_i2cp::Destination>,
}

impl Drop for Forged {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

/// How many of `forged` were asked for their LeaseSet (their tunnels up).
async fn leased(forged: &[Forged]) -> usize {
    let mut n = 0;
    for f in forged {
        if f.m.lock().await.leased {
            n += 1;
        }
    }
    n
}

impl Forged {
    async fn open(dir: &str, extra: &BTreeMap<String, String>) -> Result<Forged, String> {
        let dk = random_dest_keys();
        let secret = random32();
        let npub = npub_of(&secret).map_err(err("npub"))?;
        let ls = Zeroizing::new(*dk.x25519_ls_key().ok_or("no LeaseSet key")?);
        let m = session(dir, "cli", extra, dk.local_keys(), ls).await?;
        let m = Arc::new(tokio::sync::Mutex::new(m));
        let bg = Arc::clone(&m);
        let pump = tokio::spawn(async move {
            loop {
                bg.lock().await.pump(20).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        });
        Ok(Forged {
            secret,
            npub,
            remote: RemoteRef::of(&dk),
            m,
            pump,
            to: BTreeMap::new(),
        })
    }

    fn hash(&self) -> DestHash {
        self.remote.hash()
    }

    /// A signed request for the link `inv`, created at `t` (s); `tweak`
    /// changes its nonce and keys.
    fn request(&self, inv: &Invitation, t: u64, tweak: u8) -> Result<Vec<u8>, String> {
        let (dest, statics) = dest_ref(&self.remote);
        let mut card = ContactCard {
            npub: self.npub,
            dest,
            statics,
            features: Vec::new(),
            created_at: t,
            sig: [0; 64],
        };
        card.sign(&self.secret, &random32()).map_err(err("card"))?;
        let mut req = EnrollReq {
            id: inv.id,
            inviter: inv.npub,
            dest_hash: inv_remote(inv).hash(),
            card,
            kba_pub: x25519_public(&random32()),
            kab_priv: random32(),
            key_package: vec![tweak; 200],
            nonce: [tweak; 16],
            created_at: t,
            name: None,
            note: None,
            sig: [0; 64],
        };
        req.sign(&self.secret, &random32())
            .map_err(err("request"))?;
        let body = req.encode().map_err(err("encode"))?;
        Frame::new(FrameType::EnrollReq, random16(), body)
            .encode()
            .map_err(err("frame"))
    }

    /// Resolves the link `inv`'s Destination with its public key.
    async fn resolve(&mut self, c: &mut Ctx, inv: &Invitation) -> Result<(), String> {
        let r = inv_remote(inv);
        if self.to.contains_key(&r.hash()) {
            return Ok(());
        }
        let mut cc = ctl(&c.dir, "cli").await?;
        let mut m = self.m.lock().await;
        let h = m.keys.destination().ident_hash();
        cc.keyring_set(&h, &r.keyring_id(), &inv.key, &[])
            .await
            .map_err(err("keyring"))?;
        // A LeaseSet whose tunnels are of one age is missing for some 30 s
        // in ten minutes: a floodfill drops it 549 s after they were built
        // (51 s before the leases end), and the router builds the next ones
        // after 570 s or up to 15 s later. Ask until that is over.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            m.reply = None;
            let req = c.next_req();
            if lookup(&mut m, &mut c.ps, &r.b33(), req).await == Some(0)
                && let Some(d) = m.reply.clone()
            {
                self.to.insert(r.hash(), d);
                return Ok(());
            }
            if std::time::Instant::now() >= until {
                return Err("the link did not resolve".into());
            }
            m.pump(1_000).await;
        }
    }

    /// Sends `frame` to the link `inv`'s Destination.
    async fn send(&mut self, inv: &Invitation, frame: &[u8], nonce: u32) -> Result<(), String> {
        let r = inv_remote(inv);
        let d = self.to.get(&r.hash()).cloned().ok_or("not resolved")?;
        let mut m = self.m.lock().await;
        let dg = datagram::gzip_wrap(
            PROTOCOL_DATAGRAM2,
            0,
            0,
            &datagram::datagram2(&m.keys, &r.hash(), frame),
        );
        let session = m.session;
        m.conn
            .send(&ToRouter::SendMessage {
                session,
                to: d,
                payload: dg,
                nonce,
            })
            .await
            .map_err(err("send"))
    }
}

/// Runs the profiles for `secs` (the forged Destinations answer their
/// router in the background).
async fn keep(c: &mut Ctx, secs: u64) {
    run_until(&mut c.ps, secs, || {}, |_| false).await;
}

/// Sends `frame` from forged requester `i` to the link `inv` and waits
/// until `arrived` holds at Alice, sending it again after 20 s at most
/// twice (a copy that arrives is a duplicate, counted as one).
async fn deliver(
    c: &mut Ctx,
    i: usize,
    inv: &Invitation,
    frame: &[u8],
    mut arrived: impl FnMut(&mut Profile) -> bool,
) -> Result<bool, String> {
    let mut f = std::mem::take(&mut c.s.forged);
    let r = async {
        f[i].resolve(c, inv).await?;
        for attempt in 0..3u32 {
            let nonce = c.next_req();
            f[i].send(inv, frame, nonce).await?;
            for _ in 0..20 {
                run_until(&mut c.ps, 1, || {}, |_| false).await;
                if arrived(&mut c.ps[A]) {
                    return Ok(true);
                }
            }
            let _ = attempt;
        }
        Ok(false)
    }
    .await;
    c.s.forged = f;
    r
}

// -------------------------------------------------------------------- SD1

/// SD1 (AC-P4-D03): a one-time invitation under `ask` from Alice to Bob.
async fn sd1(c: &mut Ctx) -> Row {
    let (id, uri, enr) = invitation(&mut c.ps, A, false).await?;
    let inv = Invitation::from_uri(&uri).map_err(err("uri"))?;
    let er = inv_remote(&inv);
    // control: the invitation's key resolves its enrollment Destination
    let (ctrl_ok, ctrl) = lookups(c, "cli", &er, &[], &[("ik", inv.key)]).await;
    let ps = &mut c.ps;
    let a = ps[A].npub();
    let b = ps[B].npub();
    let (b_lane, _) = ps[B].lane();
    let t_use = now_ms();
    ps[B]
        .n()
        .use_invitation(&uri, None, None, now_ms())
        .map_err(err("use_invitation"))?;
    ps[B].flush();
    let v_kab = ps[B]
        .acts
        .iter()
        .find(|x| x.at >= t_use && x.kind == ActionKind::A3 && x.id == b_lane)
        .and_then(|x| x.version)
        .ok_or("no A3 of Bob's lane holding kAB")?;
    let queued = run_until(
        ps,
        300,
        || {},
        |ps| {
            ps[A]
                .n()
                .enrollment_requests()
                .is_ok_and(|rs| rs.iter().any(|r| r.id == id && r.npub == b && !r.link))
                && in_state(&mut ps[B], &id, &a).as_deref() == Some("acknowledged")
        },
    )
    .await;
    let t_e3 = ps[B]
        .seen
        .iter()
        .find(|(at, e)| {
            *at >= t_use
                && matches!(e, Event::LeaseSetVerified { id: i, version } if *i == b_lane && *version >= v_kab)
        })
        .map(|(at, _)| *at);
    let t_req = ps[B]
        .acts
        .iter()
        .find(|x| x.at >= t_use && x.kind == ActionKind::A7 && x.remote == Some(er.hash()))
        .map(|x| x.at);
    let after_e3 = matches!((t_e3, t_req), (Some(e), Some(r)) if r >= e);
    // a minute without a decision: no answer
    run_until(ps, 60, || {}, |_| false).await;
    let waited = in_state(&mut ps[B], &id, &a);
    let a_ok = ps[A].n().accept_request(&id, &b, now_ms()).is_ok();
    ps[A].flush();
    let est = established(ps, A, B, &id, 420).await;
    let t_ab = if est {
        talk(ps, A, B, "sd1", 300).await
    } else {
        None
    };
    let consumed = ps[A].n().invitation_state(&id).ok().flatten();
    // the invitation's key leaves the enrollment Destination's list
    let ik_pub = x25519_public(&inv.key);
    let off = run_until(
        ps,
        300,
        || {},
        |ps| {
            ps[A].acts.iter().any(|x| {
                x.at >= t_use
                    && x.kind == ActionKind::A3
                    && x.id == enr
                    && !x.keys.contains(&ik_pub)
            })
        },
    )
    .await;
    let v_off = ps[A]
        .acts
        .iter()
        .find(|x| {
            x.at >= t_use && x.kind == ActionKind::A3 && x.id == enr && !x.keys.contains(&ik_pub)
        })
        .and_then(|x| x.version)
        .unwrap_or(u64::MAX);
    let e3_off = off && wait_e3(ps, A, enr, v_off, t_use, 180).await;
    let (gone_ok, gone) = if e3_off {
        lookups(c, "cli", &er, &[("ik", inv.key)], &[]).await
    } else {
        (false, "not looked up".into())
    };
    c.s.bob_inv = est.then_some(id);
    Ok((
        ctrl_ok
            && queued
            && after_e3
            && waited.as_deref() == Some("acknowledged")
            && a_ok
            && est
            && t_ab.is_some()
            && consumed.as_deref() == Some("consumed")
            && e3_off
            && gone_ok,
        format!(
            "before use {ctrl}; request queued={queued}, first A7 to the enrollment Destination at {:?} ms, E3 of the list with kAB at {:?} ms (after={after_e3}); after 60 s bob {waited:?}; accepted={a_ok} established={est}; alice-bob {t_ab:?} s; invitation {consumed:?}; ik off the list with E3={e3_off}; after: {gone}",
            t_req.map(|t| t - t_use),
            t_e3.map(|t| t - t_use),
        ),
    ))
}

// -------------------------------------------------------------------- SD2

/// SD2 (AC-T-04): Alice's core stopped and started twice during Carol's
/// enrollment (`ask`): with the request pending, and right after accepting
/// it (before its answer could leave).
async fn sd2(c: &mut Ctx) -> Row {
    let ps = &mut c.ps;
    let (id, uri, enr) = invitation(ps, A, false).await?;
    let a = ps[A].npub();
    let cn = ps[C].npub();
    let (_, c_hash) = ps[C].lane();
    ps[C]
        .n()
        .use_invitation(&uri, None, None, now_ms())
        .map_err(err("use_invitation"))?;
    ps[C].flush();
    let pending = run_until(
        ps,
        300,
        || {},
        |ps| {
            claim_state(&mut ps[A], &id, &cn).as_deref() == Some("pending")
                && in_state(&mut ps[C], &id, &a).as_deref() == Some("acknowledged")
        },
    )
    .await;
    if !pending {
        return Err("Carol's request not pending at Alice in 300 s".into());
    }
    let a_lane = ps[A].n().lane1();
    // restart 1: the request pending
    ps[A].stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let t1 = now_ms();
    ps[A].start();
    let up1 = run_until(
        ps,
        240,
        || {},
        |ps| {
            [a_lane, enr]
                .iter()
                .all(|i| ps[A].events_since(t1).any(|e| e5(e, *i, true)))
        },
    )
    .await;
    let kept = claim_state(&mut ps[A], &id, &cn);
    let listed = ps[A]
        .n()
        .enrollment_requests()
        .is_ok_and(|rs| rs.iter().any(|r| r.id == id && r.npub == cn));
    // restart 2: right after the acceptance's actions were handed out
    let t_acc = now_ms();
    let a_ok = ps[A].n().accept_request(&id, &cn, now_ms()).is_ok();
    ps[A].flush();
    let at_stop = claim_state(&mut ps[A], &id, &cn);
    let answered = ps[A]
        .acts
        .iter()
        .filter(|x| x.at >= t_acc && x.kind == ActionKind::A7 && x.remote == Some(c_hash))
        .count();
    ps[A].stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let t2 = now_ms();
    ps[A].start();
    let up2 = run_until(
        ps,
        240,
        || {},
        |ps| ps[A].events_since(t2).any(|e| e5(e, a_lane, true)),
    )
    .await;
    let est = established(ps, A, C, &id, 420).await;
    let one = (rows_for(&mut ps[A], &cn), rows_for(&mut ps[C], &a));
    let groups = (
        groups_of_two(&mut ps[A], &cn),
        groups_of_two(&mut ps[C], &a),
    );
    let t_ac = if est {
        talk(ps, A, C, "sd2", 420).await
    } else {
        None
    };
    Ok((
        up1 && kept.as_deref() == Some("pending")
            && listed
            && a_ok
            && at_stop.as_deref() == Some("accepted")
            && answered == 0
            && up2
            && est
            && one == (1, 1)
            && groups == (1, 1)
            && t_ac.is_some(),
        format!(
            "restart with the request pending: e5_up={up1}, claim {kept:?}, listed={listed}; accepted={a_ok}, claim {at_stop:?} and A7 to carol's lane {answered} at the stop; restart: e5_up={up2}; established={est}; contact rows (alice, carol) {one:?}, 1:1 groups {groups:?}; alice-carol {t_ac:?} s"
        ),
    ))
}

// -------------------------------------------------------------------- SD3

/// SD3 (AC-P4-D08, AC-T-30): the link off by default; Dave and Frank queued
/// with no lane address of Alice's before acceptance; Dave accepted, Frank
/// rejected with nothing left.
async fn sd3(c: &mut Ctx) -> Row {
    let ps = &mut c.ps;
    let no_link = |p: &mut Profile| {
        p.n().links().is_ok_and(|l| l.is_empty())
            && !p
                .acts
                .iter()
                .any(|x| x.kind == ActionKind::A1 && matches!(x.role, Some(Role::Link { .. })))
    };
    let off = ps.iter_mut().filter(|p| p.node.is_some()).all(no_link);
    let t = now_ms();
    let (lid, luri) = ps[A]
        .n()
        .create_link(
            &LinkOptions {
                lifetime_s: None,
                name: None,
            },
            now_ms(),
        )
        .map_err(err("create_link"))?;
    ps[A].flush();
    let lk = id_of(
        &mut ps[A],
        |r| matches!(r, Role::Link { link_id } if *link_id == lid),
    )
    .ok_or("no link Destination")?;
    let v = *ps[A].a3.get(&lk).ok_or("no A3 for the link")?;
    if !wait_e3(ps, A, lk, v, t, 180).await {
        return Err("no E3 for the link's list in 180 s".into());
    }
    let inv = Invitation::from_uri(&luri).map_err(err("uri"))?;
    let lk_hash = inv_remote(&inv).hash();
    let a = ps[A].npub();
    let (dn, fnp) = (ps[D].npub(), ps[F].npub());
    let a_lane = ps[A].n().lane1();
    let before = (
        ps[A].n().clients_of(a_lane).map_err(err("clients"))?,
        ps[A].n().allowlist_of(a_lane).map_err(err("allowlist"))?,
    );
    let t_use = now_ms();
    for who in [D, F] {
        ps[who]
            .n()
            .use_invitation(&luri, None, None, now_ms())
            .map_err(err("use link"))?;
        ps[who].flush();
    }
    let queued = run_until(
        ps,
        300,
        || {},
        |ps| {
            let rs = ps[A].n().enrollment_requests().unwrap_or_default();
            [dn, fnp]
                .iter()
                .all(|n| rs.iter().any(|r| r.id == lid && r.npub == *n && r.link))
                && in_state(&mut ps[D], &lid, &a).as_deref() == Some("acknowledged")
                && in_state(&mut ps[F], &lid, &a).as_deref() == Some("acknowledged")
        },
    )
    .await;
    let waiting = ps[A]
        .n()
        .links()
        .ok()
        .and_then(|l| l.into_iter().find(|x| x.id == lid))
        .map(|x| x.waiting);
    // a minute: nothing answered, nothing of Alice's but the link
    run_until(ps, 60, || {}, |_| false).await;
    let still = (
        in_state(&mut ps[D], &lid, &a),
        in_state(&mut ps[F], &lid, &a),
    );
    let only_link = [D, F].iter().all(|w| {
        ps[*w].acts.iter().all(|x| {
            x.at < t_use
                || !matches!(x.kind, ActionKind::A5 | ActionKind::A7)
                || x.remote == Some(lk_hash)
        })
    });
    let no_card = rows_for(&mut ps[D], &a) == 0 && rows_for(&mut ps[F], &a) == 0;
    // Dave accepted
    let acc = ps[A].n().accept_request(&lid, &dn, now_ms()).is_ok();
    ps[A].flush();
    let est = established(ps, A, D, &lid, 420).await;
    let (_, a_lane_hash) = ps[A].lane();
    let card_lane = contact(&mut ps[D], &a)
        .map(|x| x.remote.hash() == a_lane_hash)
        .unwrap_or(false);
    let t_ad = if est {
        talk(ps, A, D, "sd3", 300).await
    } else {
        None
    };
    // Frank rejected
    let (_, f_hash) = ps[F].lane();
    let t_rej = now_ms();
    let rej = ps[A].n().reject_request(&lid, &fnp, now_ms()).is_ok();
    ps[A].flush();
    let gone = claim_state(&mut ps[A], &lid, &fnp).is_none()
        && !ps[A]
            .n()
            .enrollment_requests()
            .is_ok_and(|rs| rs.iter().any(|r| r.npub == fnp));
    let a6 = ps[A]
        .acts
        .iter()
        .filter(|x| {
            x.at >= t_rej && x.kind == ActionKind::A6 && x.id == lk && x.remote == Some(f_hash)
        })
        .count();
    run_until(ps, 60, || {}, |_| false).await;
    let f_after = in_state(&mut ps[F], &lid, &a);
    let after = (
        ps[A].n().clients_of(a_lane).map_err(err("clients"))?,
        ps[A].n().allowlist_of(a_lane).map_err(err("allowlist"))?,
    );
    let f_static = contact_static_of(&mut ps[F]);
    let d_key = contact(&mut ps[A], &dn).map(|x| x.client_key).ok();
    let mut grown = before.0.clone();
    grown.extend(d_key);
    grown.sort();
    let mut now_list = after.0.clone();
    now_list.sort();
    let untouched = d_key.is_some()
        && grown == now_list
        && before.1.iter().all(|k| after.1.contains(k))
        && !f_static.is_some_and(|s| after.1.contains(&s));
    let active = ps[A]
        .n()
        .links()
        .ok()
        .and_then(|l| l.into_iter().find(|x| x.id == lid))
        .map(|x| x.state);
    c.s.link1 = Some((lid, luri));
    Ok((
        off && queued
            && waiting == Some(2)
            && still == (Some("acknowledged".into()), Some("acknowledged".into()))
            && only_link
            && no_card
            && acc
            && est
            && card_lane
            && t_ad.is_some()
            && rej
            && gone
            && a6 == 1
            && f_after.as_deref() == Some("acknowledged")
            && untouched
            && active.as_deref() == Some("active"),
        format!(
            "no link before (every profile)={off}; queued={queued} waiting {waiting:?}; after 60 s {still:?}; before acceptance only the link Destination named={only_link}, no card of alice={no_card}; dave accepted={acc} established={est}, his card names alice's lane 1={card_lane}, alice-dave {t_ad:?} s; frank rejected={rej}: request gone={gone}, A6 at the link {a6}, frank after 60 s {f_after:?}; alice's lane 1: list {}→{} keys (dave's added), allowlist kept and without frank={untouched}; link {active:?}",
            before.0.len(),
            after.0.len()
        ),
    ))
}

/// The LeaseSet key of `p`'s lane 1, as it opened it.
fn contact_static_of(p: &mut Profile) -> Option<[u8; 32]> {
    p.seen_lane_key()
}

// -------------------------------------------------------------------- SD4

/// SD4 (AC-P4-D04): the rotation after a one-time invitation (Bob) and
/// after a link (Dave): on the real routers the bootstrap key no longer
/// reads the owner's lane, the new key does.
async fn sd4(c: &mut Ctx) -> Row {
    let bob_inv = c.s.bob_inv.ok_or("needs SD1")?;
    let (lid, _) = c.s.link1.clone().ok_or("needs SD3")?;
    let mut good = true;
    let mut detail = vec![];
    for (who, id) in [(B, bob_inv), (D, lid)] {
        let a = c.ps[A].npub();
        let x = c.ps[who].npub();
        let done = run_until(
            &mut c.ps,
            300,
            || {},
            |ps| {
                rotation_state(&mut ps[A], &x, "out").as_deref() == Some("done")
                    && rotation_state(&mut ps[who], &a, "in").as_deref() == Some("confirmed")
            },
        )
        .await;
        let kab = bootstrap_key(&mut c.ps[who], &id, &a)?;
        let new = contact(&mut c.ps[A], &x)?.credential;
        let (x_lane, x_hash) = c.ps[who].lane();
        let a3s: Vec<Vec<[u8; 32]>> = c.ps[who]
            .acts
            .iter()
            .filter(|y| y.kind == ActionKind::A3 && y.id == x_lane)
            .map(|y| y.keys.clone())
            .collect();
        let (kab_pub, new_pub) = (x25519_public(&kab), x25519_public(&new));
        let replaced = a3s.windows(2).any(|w| {
            w[0].contains(&kab_pub)
                && !w[1].contains(&kab_pub)
                && w[1].contains(&new_pub)
                && w[0].len() == w[1].len()
        });
        let both = a3s
            .iter()
            .any(|k| k.contains(&kab_pub) && k.contains(&new_pub));
        let remote = contact(&mut c.ps[A], &x)?.remote;
        if remote.hash() != x_hash {
            return Err(format!(
                "alice's card of {} is not its lane 1",
                c.ps[who].name
            ));
        }
        let (l_ok, l) = lookups(c, "srv", &remote, &[("kAB", kab)], &[("new key", *new)]).await;
        let t = talk(&mut c.ps, A, who, "sd4", 300).await;
        good &= done && replaced && !both && l_ok && t.is_some();
        detail.push(format!(
            "{}: alice done, {} confirmed={done}; its A3 replaced kAB by the new key, same size={replaced}, a list with both={both}; {l}; alice-{} {t:?} s",
            c.ps[who].name, c.ps[who].name, c.ps[who].name
        ));
    }
    Ok((good, detail.join("; ")))
}

// -------------------------------------------------------------------- SD5

/// SD5 (AC-T-05, ADR-025 "Capacity of a lane"): Erin's lane 1 holds 77 of
/// her own bootstrap keys (invitations of made-up inviters she used, never
/// answered) and then Bob's `kAB`: 78 keys, full. Bob's rotation replaces
/// `kAB` in one list of 78; a message Bob sends inside the window (after
/// Erin handed the new list, before Bob's switch) is delivered once; then
/// `kAB` no longer reads her lane and the new key does.
async fn sd5(c: &mut Ctx) -> Row {
    // the fillers, while her node runs without its transport
    {
        let p = &mut c.ps[E];
        p.node = Some(Node::open(&p.opts, now_ms()).map_err(err("open erin"))?);
        for _ in 0..FILLERS {
            let secret = random32();
            let dk = random_dest_keys();
            let (dest, statics) = dest_ref(&RemoteRef::of(&dk));
            let mut inv = Invitation {
                mode: InviteMode::Once,
                npub: npub_of(&secret).map_err(err("npub"))?,
                id: random16(),
                dest,
                statics,
                key: random32(),
                expires_at: Some(now_ms() / 1000 + 7200),
                policy: Policy::Ask,
                name: None,
                sig: [0; 64],
            };
            inv.sign(&secret, &random32()).map_err(err("sign"))?;
            let uri = inv.to_uri().map_err(err("uri"))?;
            p.n()
                .use_invitation(&uri, None, None, now_ms())
                .map_err(err("filler"))?;
        }
        p.node = None;
    }
    let t0 = now_ms();
    c.ps[E].start();
    let ps = &mut c.ps;
    let e_lane = ps[E].n().lane1();
    let filled = ps[E].n().clients_of(e_lane).map_err(err("clients"))?.len();
    let up = run_until(
        ps,
        240,
        || {},
        |ps| ps[E].events_since(t0).any(|e| e5(e, e_lane, true)),
    )
    .await;
    // Bob's one-time invitation (auto-accept): her 78th key
    let (id, uri, _) = invitation(ps, B, true).await?;
    let bn = ps[B].npub();
    let en = ps[E].npub();
    let t_use = now_ms();
    ps[E]
        .n()
        .use_invitation(&uri, None, None, now_ms())
        .map_err(err("use_invitation"))?;
    ps[E].flush();
    let kab = bootstrap_key(&mut ps[E], &id, &bn)?;
    let kab_pub = x25519_public(&kab);
    let text = "sd5: bob to erin inside the window".to_owned();
    let mut sent: Option<u64> = None;
    let mut t_rot: Option<u64> = None;
    let mut v_rot: Option<u64> = None;
    let rotated = run_until(
        ps,
        600,
        || {},
        |ps| {
            if t_rot.is_none() {
                let a3 = ps[E].acts.iter().find(|x| {
                    x.at >= t_use
                        && x.kind == ActionKind::A3
                        && x.id == e_lane
                        && x.keys.len() == 78
                        && !x.keys.contains(&kab_pub)
                });
                t_rot = a3.map(|x| x.at);
                v_rot = a3.and_then(|x| x.version);
                if t_rot.is_some()
                    && let Some(g) = ps[B].group_with(&en)
                {
                    let s = now_ms() / 1000;
                    if ps[B].n().send_text(&g, &text, s, now_ms()).is_ok() {
                        sent = Some(now_ms());
                    }
                    ps[B].flush();
                }
            }
            t_rot.is_some()
        },
    )
    .await;
    let est = established(ps, B, E, &id, 300).await;
    // the new list verified at Erin, then Bob's switch
    let e3_rot = match v_rot {
        Some(v) => wait_e3(ps, E, e_lane, v, t_use, 180).await,
        None => false,
    };
    let t_e3_rot = v_rot.and_then(|v| {
        ps[E]
            .seen
            .iter()
            .find(|(at, e)| {
                *at >= t_use
                    && matches!(e, Event::LeaseSetVerified { id: i, version } if *i == e_lane && *version >= v)
            })
            .map(|(at, _)| *at)
    });
    let e_hash = hash_of(&mut ps[E], e_lane).ok_or("erin's lane hash")?;
    let switched = match t_rot {
        Some(r) => {
            run_until(
                ps,
                300,
                || {},
                |ps| {
                    ps[B]
                        .acts
                        .iter()
                        .any(|x| x.at > r && x.kind == ActionKind::A5 && x.remote == Some(e_hash))
                },
            )
            .await
        }
        None => false,
    };
    let b_done = rotation_state(&mut ps[B], &en, "out");
    let delivered = if let Some(g) = ps[E].group_with(&bn) {
        let g2 = g.clone();
        run_until(ps, 300, || {}, |ps| texts_have(ps, E, &g2, &text) >= 1).await;
        texts_have(ps, E, &g, &text)
    } else {
        0
    };
    let t_switch = t_rot.and_then(|r| {
        ps[B]
            .acts
            .iter()
            .find(|x| x.at > r && x.kind == ActionKind::A5 && x.remote == Some(e_hash))
            .map(|x| x.at)
    });
    let inside = matches!((t_rot, sent, t_switch), (Some(r), Some(s), Some(w)) if r <= s && s < w);
    let a3: Vec<usize> = ps[E]
        .acts
        .iter()
        .filter(|x| x.kind == ActionKind::A3 && x.id == e_lane)
        .map(|x| x.keys.len())
        .collect();
    let max = a3.iter().copied().max().unwrap_or(0);
    let full = ps[E]
        .acts
        .iter()
        .find(|x| {
            x.at >= t_use && x.kind == ActionKind::A3 && x.id == e_lane && x.keys.contains(&kab_pub)
        })
        .map(|x| (x.keys.len(), x.version));
    let e3_full = match full {
        Some((78, Some(v))) => wait_e3(ps, E, e_lane, v, t_use, 1).await,
        _ => false,
    };
    let e8_erin = ps[E]
        .events_since(t0)
        .filter(|e| matches!(e, Event::Refused { .. }))
        .count();
    let new = contact(&mut ps[B], &en)?.credential;
    let remote = contact(&mut ps[B], &en)?.remote;
    run_until(ps, 5, || {}, |_| false).await;
    let (l_ok, l) = lookups(c, "cli", &remote, &[("kAB", kab)], &[("new key", *new)]).await;
    let t_be = talk(&mut c.ps, B, E, "sd5", 300).await;
    Ok((
        filled == FILLERS
            && up
            && full.is_some_and(|(n, _)| n == 78)
            && e3_full
            && rotated
            && est
            && e3_rot
            && switched
            && b_done.as_deref() == Some("done")
            && inside
            && delivered == 1
            && max == 78
            && e8_erin == 0
            && l_ok
            && t_be.is_some(),
        format!(
            "erin's lane 1 with {filled} filler keys, up={up}; with bob's kAB: {full:?} (keys, version), E3={e3_full}; rotation A3 of 78 keys without kAB={rotated} at {:?} ms, its E3 at {:?} ms; established={est}; bob's send at {:?} ms, his switch (A5) at {:?} ms, his rotation {b_done:?}: inside the window={inside}, delivered {delivered}×; erin's lists at most {max} keys, E8 at erin {e8_erin}; {l}; bob-erin {t_be:?} s",
            t_rot.map(|t| t - t_use),
            t_e3_rot.map(|t| t - t_use),
            sent.map(|t| t - t_use),
            t_switch.map(|t| t - t_use)
        ),
    ))
}

// -------------------------------------------------------------------- SD6

/// SD7 (AC-P4-D06): offers in a group Alice founds with Bob and Carol
/// (`ask`) and Dave (`never`): no credential reads a lane before its owner
/// accepted; after both accepted Bob and Carol reach each other directly;
/// Dave authorizes nobody.
async fn sd7(c: &mut Ctx) -> Row {
    let ps = &mut c.ps;
    let (bn, cn, dn) = (ps[B].npub(), ps[C].npub(), ps[D].npub());
    for (w, p) in [
        (B, OfferPolicy::Ask),
        (C, OfferPolicy::Ask),
        (D, OfferPolicy::Never),
    ] {
        ps[w]
            .n()
            .set_offer_policy(p, now_ms())
            .map_err(err("policy"))?;
    }
    let op = ps[A]
        .n()
        .create_group("sd7", &[bn, cn, dn], &[], now_ms())
        .map_err(err("create_group"))?;
    ps[A].flush();
    let mut group: Option<Vec<u8>> = None;
    run_until(
        ps,
        300,
        || {},
        |ps| {
            if group.is_none() {
                group = ps[A].nev.iter().find_map(|e| match e {
                    NodeEvent::GroupCreated { op: o, group } if *o == op => Some(group.clone()),
                    _ => None,
                });
            }
            group.is_some()
        },
    )
    .await;
    let group = group.ok_or("the group not created in 300 s")?;
    let pending = |p: &mut Profile| -> Vec<Npub> {
        p.n()
            .pending_offers()
            .unwrap_or_default()
            .into_iter()
            .map(|(n, _)| n)
            .collect()
    };
    let held = run_until(
        ps,
        900,
        || {},
        |ps| {
            pending(&mut ps[B]) == vec![cn]
                && pending(&mut ps[C]) == vec![bn]
                && ps[D].n().stat("offer_refused_policy") >= 2
        },
    )
    .await;
    let name = |n: &Npub| -> &'static str {
        if *n == bn {
            "bob"
        } else if *n == cn {
            "carol"
        } else if *n == dn {
            "dave"
        } else {
            "other"
        }
    };
    let held_d = (
        pending(&mut ps[B]).iter().map(name).collect::<Vec<_>>(),
        pending(&mut ps[C]).iter().map(name).collect::<Vec<_>>(),
        ps[D].n().stat("offer_refused_policy"),
    );
    let offer = |p: &mut Profile, to: &Npub| -> Option<([u8; 32], RemoteRef)> {
        let k = p
            .n()
            .db()
            .offers_out()
            .ok()?
            .into_iter()
            .find(|o| o.npub == *to)?
            .key;
        let card = p
            .n()
            .db()
            .offers_in()
            .ok()?
            .into_iter()
            .find(|o| o.npub == *to)?
            .card;
        Some((*k, card_ref(&ContactCard::decode(&card).ok()?)))
    };
    // Bob's credential for Carol's lane and Carol's lane; the reverse
    let (b_key, c_lane) = offer(&mut ps[B], &cn).ok_or("no offer rows at bob")?;
    let (c_key, b_lane) = offer(&mut ps[C], &bn).ok_or("no offer rows at carol")?;
    let d_out = ps[D].n().db().offers_out().map(|o| o.len()).unwrap_or(99);
    // before any acceptance (a fresh probe on srv for each lane)
    let (n1, l1) = lookups(c, "srv", &c_lane, &[("bob's", b_key)], &[]).await;
    let ps = &mut c.ps;
    let t_b = now_ms();
    let acc_b = ps[B].n().accept_offer(&cn, now_ms()).is_ok();
    ps[B].flush();
    let b_side = rows_for(&mut ps[B], &cn) == 1 && rows_for(&mut ps[C], &bn) == 0;
    let (bl_id, _) = ps[B].lane();
    let b_lane_id = ps[B].n().lane_of(&cn).unwrap_or(bl_id);
    let v = ps[B].a3.get(&b_lane_id).copied().unwrap_or(0);
    let e3b = wait_e3(ps, B, b_lane_id, v, t_b, 180).await;
    // after Bob's acceptance only Carol's credential reads Bob's lane
    let (n2, l2) = lookups(c, "srv", &b_lane, &[], &[("carol's", c_key)]).await;
    let (n3, l3) = lookups(c, "srv", &c_lane, &[("bob's", b_key)], &[]).await;
    let ps = &mut c.ps;
    let t_c = now_ms();
    let acc_c = ps[C].n().accept_offer(&bn, now_ms()).is_ok();
    ps[C].flush();
    let peers = run_until(
        ps,
        300,
        || {},
        |ps| rows_for(&mut ps[B], &cn) == 1 && rows_for(&mut ps[C], &bn) == 1,
    )
    .await;
    let c_lane_id = ps[C].n().lane_of(&bn).unwrap_or(ps[C].n().lane1());
    let v = ps[C].a3.get(&c_lane_id).copied().unwrap_or(0);
    let e3c = wait_e3(ps, C, c_lane_id, v, t_c, 180).await;
    let (n4, l4) = lookups(c, "srv", &c_lane, &[], &[("bob's", b_key)]).await;
    // a message each way in the group, carried directly
    let ps = &mut c.ps;
    let t_m = now_ms();
    let (tb, tc) = (
        "sd7: bob in the group".to_owned(),
        "sd7: carol in the group".to_owned(),
    );
    let s = now_ms() / 1000;
    let sb = ps[B].n().send_text(&group, &tb, s, now_ms()).is_ok();
    let sc = ps[C].n().send_text(&group, &tc, s, now_ms()).is_ok();
    ps[B].flush();
    ps[C].flush();
    let got = run_until(
        ps,
        420,
        || {},
        |ps| texts_have(ps, C, &group, &tb) >= 1 && texts_have(ps, B, &group, &tc) >= 1,
    )
    .await;
    let once = texts_have(ps, C, &group, &tb) == 1 && texts_have(ps, B, &group, &tc) == 1;
    let b_at_c = contact(&mut ps[C], &bn).map(|x| x.remote.hash()).ok();
    let c_at_b = contact(&mut ps[B], &cn).map(|x| x.remote.hash()).ok();
    let direct = |p: &Profile, h: Option<DestHash>| {
        p.events_since(t_m)
            .filter(|e| matches!(e, Event::Datagram { from, .. } if Some(*from) == h))
            .count()
    };
    let (dc, db) = (direct(&ps[C], b_at_c), direct(&ps[B], c_at_b));
    // Dave: never
    let d_keys: BTreeSet<[u8; 32]> = ps[D]
        .ids_with_role(|r| matches!(r, Role::Lane { .. }))
        .into_iter()
        .flat_map(|i| ps[D].n().clients_of(i).unwrap_or_default())
        .collect();
    let offered_d: Vec<[u8; 32]> = [B, C]
        .iter()
        .filter_map(|w| {
            ps[*w]
                .n()
                .db()
                .offers_out()
                .ok()?
                .into_iter()
                .find(|o| o.npub == dn)
                .map(|o| x25519_public(&o.key))
        })
        .collect();
    let dave_none = pending(&mut ps[D]).is_empty()
        && rows_for(&mut ps[D], &bn) == 0
        && rows_for(&mut ps[D], &cn) == 0
        && !offered_d.is_empty()
        && offered_d.iter().all(|k| !d_keys.contains(k));
    Ok((
        held && d_out == 0
            && n1
            && acc_b
            && b_side
            && e3b
            && n2
            && n3
            && acc_c
            && peers
            && e3c
            && n4
            && sb
            && sc
            && got
            && once
            && dc >= 1
            && db >= 1
            && dave_none,
        format!(
            "held offers (bob, carol, dave's refused) {held_d:?} ok={held}, dave's offers out {d_out}; before acceptance carol's lane {l1}; bob accepted={acc_b} (only bob's side={b_side}, E3={e3b}): bob's lane {l2}, carol's lane {l3}; carol accepted={acc_c}, peers={peers}, E3={e3c}: carol's lane {l4}; group messages delivered={got} once={once}, datagrams straight from the other's lane at carol {dc}, at bob {db}; dave authorized nobody={dave_none} ({} keys offered to him)",
            offered_d.len()
        ),
    ))
}

// -------------------------------------------------------------------- SD7

/// SD6 (AC-T-10): Carol migrates her lane 1 (before SD7's offers, whose
/// unanswered offer to Dave would keep her lane busy: ADR-005 C2 note 1); Alice's router admits the new
/// Destination by its LeaseSet key (her allowlist unchanged) and her node
/// binds it from Carol's `card.update`.
async fn sd6(c: &mut Ctx) -> Row {
    let ps = &mut c.ps;
    let cn = ps[C].npub();
    let a = ps[A].npub();
    let old = contact(&mut ps[A], &cn)?.remote.hash();
    let (c_lane, c_old) = ps[C].lane();
    if old != c_old {
        return Err("alice's card of carol is not carol's lane 1".into());
    }
    let a_id = ps[A].n().lane_of(&cn).ok_or("carol has no lane at alice")?;
    let a_hash = hash_of(&mut ps[A], a_id).ok_or("alice's lane hash")?;
    let allow0 = ps[A].n().allowlist_of(a_id).map_err(err("allowlist"))?;
    let st0 = {
        let mut s = ctl(&c.dir, "srv").await?;
        s.status(&a_hash).await.map_err(err("status"))?
    };
    let (k_upd, k_unk) = (
        ps[A].n().stat("card_updated"),
        ps[A].n().stat("unknown_event"),
    );
    let ls_key = ps[C].seen_lane_key();
    let mut new_id = None;
    let mut busy = 0;
    for _ in 0..60 {
        match ps[C].n().migrate_lane(1, now_ms()) {
            Ok(i) => {
                new_id = Some(i);
                break;
            }
            Err(NodeError::Refused("lane_busy")) => {
                busy += 1;
                run_until(ps, 10, || {}, |_| false).await;
            }
            Err(e) => return Err(format!("migrate_lane {e:?}")),
        }
    }
    let t_m = now_ms();
    ps[C].flush();
    let new_id = new_id.ok_or("lane busy for 600 s")?;
    let new = ps[C]
        .dest_hash
        .get(&new_id)
        .copied()
        .ok_or("no A1 for the new id")?;
    let a2_old = ps[C]
        .acts
        .iter()
        .any(|x| x.at >= t_m && x.kind == ActionKind::A2 && x.id == c_lane);
    let same_key = ps[C].ls_pub.get(&new_id).copied() == ls_key;
    let bound = run_until(
        ps,
        600,
        || {},
        |ps| contact(&mut ps[A], &cn).is_ok_and(|x| x.remote.hash() == new),
    )
    .await;
    let t_ac = talk(ps, A, C, "sd6", 420).await;
    let from_new = ps[A]
        .events_since(t_m)
        .filter(|e| matches!(e, Event::Datagram { from, .. } if *from == new))
        .count();
    let from_old = ps[A]
        .events_since(t_m + 5000)
        .filter(|e| matches!(e, Event::Datagram { from, .. } if *from == old))
        .count();
    let allow1 = ps[A].n().allowlist_of(a_id).map_err(err("allowlist"))?;
    let st1 = {
        let mut s = ctl(&c.dir, "srv").await?;
        s.status(&a_hash).await.map_err(err("status"))?
    };
    let d_upd = ps[A].n().stat("card_updated") - k_upd;
    let d_unk = ps[A].n().stat("unknown_event") - k_unk;
    let _ = a;
    Ok((
        a2_old
            && same_key
            && bound
            && t_ac.is_some()
            && from_new >= 1
            && from_old == 0
            && allow0 == allow1
            && st0.allowlist_keys == st1.allowlist_keys
            && d_upd == 1
            && d_unk >= 1,
        format!(
            "migrated after {busy} busy answers: old id closed (A2)={a2_old}, new Destination with the same LeaseSet key={same_key}; alice's card of carol names it={bound}; alice-carol {t_ac:?} s; at alice datagrams from the new Destination {from_new}, from the old one {from_old}; alice's allowlist unchanged (node)={}, router allowlist keys {}→{}; card_updated +{d_upd}, unknown_event +{d_unk}",
            allow0 == allow1,
            st0.allowlist_keys,
            st1.allowlist_keys
        ),
    ))
}

// -------------------------------------------------------------------- SD8

/// SD8 (AC-P4-D08, AC-T-30): a blocked requester is dropped on every link,
/// a blocked contact (Bob) is revoked, and the link keeps working for
/// others (Henry).
async fn sd8(c: &mut Ctx) -> Row {
    let (lid1, luri1) = c.s.link1.clone().ok_or("needs SD3")?;
    let inv1 = Invitation::from_uri(&luri1).map_err(err("uri"))?;
    // the second link
    let t = now_ms();
    let (lid2, luri2) = c.ps[A]
        .n()
        .create_link(
            &LinkOptions {
                lifetime_s: None,
                name: None,
            },
            now_ms(),
        )
        .map_err(err("create_link"))?;
    c.ps[A].flush();
    let lk2 = id_of(
        &mut c.ps[A],
        |r| matches!(r, Role::Link { link_id } if *link_id == lid2),
    )
    .ok_or("no second link Destination")?;
    let v = *c.ps[A].a3.get(&lk2).ok_or("no A3 for link 2")?;
    if !wait_e3(&mut c.ps, A, lk2, v, t, 180).await {
        return Err("no E3 for link 2 in 180 s".into());
    }
    let inv2 = Invitation::from_uri(&luri2).map_err(err("uri"))?;
    c.s.link2 = Some((lid2, luri2));
    // the made-up requesters of SD8 … SD10
    for _ in 0..FORGED {
        let f = Forged::open(&c.dir, &c.extra).await?;
        c.s.forged.push(f);
    }
    let mut waited = 0;
    while leased(&c.s.forged).await < FORGED && waited < 120 {
        keep(c, 2).await;
        waited += 2;
    }
    let leased = leased(&c.s.forged).await;
    // X requests link 1: queued
    let xn = c.s.forged[X].npub;
    let x_hash = c.s.forged[X].hash();
    let fr_x = c.s.forged[X].request(&inv1, now_ms() / 1000, 1)?;
    let q = deliver(c, X, &inv1, &fr_x, |p| {
        p.n().db().claim(&lid1, &xn).ok().flatten().is_some()
    })
    .await?;
    let lk1 = id_of(
        &mut c.ps[A],
        |r| matches!(r, Role::Link { link_id } if *link_id == lid1),
    )
    .ok_or("no link 1 Destination")?;
    // blocked: deleted, its credential cleared at link 1
    let t_x = now_ms();
    let bx = c.ps[A].n().block(&xn, now_ms()).is_ok();
    c.ps[A].flush();
    let x_gone = claim_state(&mut c.ps[A], &lid1, &xn).is_none();
    let a6_x = c.ps[A]
        .acts
        .iter()
        .filter(|y| {
            y.at >= t_x && y.kind == ActionKind::A6 && y.id == lk1 && y.remote == Some(x_hash)
        })
        .count();
    // ... and dropped on link 2 (a new session: the node drops it,
    // `enroll_blocked`); a new request of X's at link 1 is dropped by the
    // node or already by the router, whose sessions with X the A6 closed
    // (fork patch 0001): either way nothing is stored
    let k_bl = c.ps[A].n().stat("enroll_blocked");
    let fr_x2 = c.s.forged[X].request(&inv2, now_ms() / 1000, 2)?;
    let d2 = deliver(c, X, &inv2, &fr_x2, move |p| {
        p.n().stat("enroll_blocked") > k_bl
    })
    .await?;
    let k_bl2 = c.ps[A].n().stat("enroll_blocked");
    let fr_x3 = c.s.forged[X].request(&inv1, now_ms() / 1000 + 1, 3)?;
    let d1 = deliver(c, X, &inv1, &fr_x3, move |p| {
        p.n().stat("enroll_blocked") > k_bl2
    })
    .await?;
    let x_none = claim_state(&mut c.ps[A], &lid1, &xn).is_none()
        && claim_state(&mut c.ps[A], &lid2, &xn).is_none()
        && !c.ps[A]
            .n()
            .enrollment_requests()
            .is_ok_and(|rs| rs.iter().any(|r| r.npub == xn));
    // Bob, a contact, blocked: revoked
    let bn = c.ps[B].npub();
    let a = c.ps[A].npub();
    let b_at_a = contact(&mut c.ps[A], &bn)?;
    let a_at_b = contact(&mut c.ps[B], &a)?;
    // the order from the call on by position, not by time: an ACK handed
    // just before it can carry the same millisecond (as in stand.rs, TS13)
    let n_b = c.ps[A].acts.len();
    let bb = c.ps[A].n().block(&bn, now_ms()).is_ok();
    c.ps[A].flush();
    let order: Vec<ActionKind> = c.ps[A]
        .acts_from(n_b)
        .iter()
        .filter(|y| y.id == b_at_a.local_id)
        .map(|y| y.kind)
        .take(3)
        .collect();
    let a6_bob = c.ps[A]
        .acts_from(n_b)
        .iter()
        .any(|y| y.kind == ActionKind::A6 && y.remote == Some(b_at_a.remote.hash()));
    let confirmed = run_until(
        &mut c.ps,
        180,
        || {},
        |ps| {
            ps[A]
                .n()
                .revocation_status(&bn)
                .ok()
                .flatten()
                .is_some_and(|s| s.state == RevocationState::RouterConfirmed)
        },
    )
    .await;
    let listed = c.ps[A]
        .n()
        .blocklist()
        .is_ok_and(|l| l.contains(&bn) && l.contains(&xn));
    let (l_ok, l) = lookups(
        c,
        "cli",
        &a_at_b.remote,
        &[("bob's", *a_at_b.credential)],
        &[],
    )
    .await;
    // Henry: the link keeps working
    let hn = c.ps[H].npub();
    c.ps[H]
        .n()
        .use_invitation(&luri1, None, None, now_ms())
        .map_err(err("henry uses link 1"))?;
    c.ps[H].flush();
    let hq = run_until(
        &mut c.ps,
        300,
        || {},
        |ps| claim_state(&mut ps[A], &lid1, &hn).as_deref() == Some("pending"),
    )
    .await;
    let ha = c.ps[A].n().accept_request(&lid1, &hn, now_ms()).is_ok();
    c.ps[A].flush();
    let he = established(&mut c.ps, A, H, &lid1, 420).await;
    let th = if he {
        talk(&mut c.ps, A, H, "sd8", 300).await
    } else {
        None
    };
    Ok((
        leased == FORGED
            && q
            && bx
            && x_gone
            && a6_x == 1
            && d2
            && x_none
            && bb
            && order == [ActionKind::A4, ActionKind::A6, ActionKind::A3]
            && a6_bob
            && confirmed
            && listed
            && l_ok
            && hq
            && ha
            && he
            && th.is_some(),
        format!(
            "made-up requesters with tunnels {leased}/{FORGED}; X queued at link 1={q}, blocked={bx}: request gone={x_gone}, A6 at link 1 {a6_x}; X's request to link 2 dropped (enroll_blocked)={d2}, its new request to link 1 reached the node (and was dropped)={d1}, nothing of X stored={x_none}; bob blocked={bb}: alice's lane actions {order:?}, A6 for bob's lane={a6_bob}, router_confirmed={confirmed}, both on the blocklist={listed}; alice's lane with bob's credential: {l}; henry queued={hq} accepted={ha} established={he}, alice-henry {th:?} s"
        ),
    ))
}

// -------------------------------------------------------------------- SD9

/// SD9 (AC-P4-D08, AC-T-30 "limits hold"): made-up requesters, each on a
/// Destination of its own: at link 2, 20 requests in the hour are queued
/// and the 21st is dropped; at link 1, a newer request of a queued npub
/// replaces it and the same request again is a duplicate.
async fn sd9(c: &mut Ctx) -> Row {
    let (lid1, luri1) = c.s.link1.clone().ok_or("needs SD3")?;
    let (lid2, luri2) = c.s.link2.clone().ok_or("needs SD8")?;
    if c.s.forged.len() < FORGED {
        return Err("needs SD8's requesters".into());
    }
    let inv1 = Invitation::from_uri(&luri1).map_err(err("uri"))?;
    let inv2 = Invitation::from_uri(&luri2).map_err(err("uri"))?;
    let stat = |c: &mut Ctx, s: &str| c.ps[A].n().stat(s);
    let waiting = |c: &mut Ctx, lid: [u8; 16]| {
        c.ps[A]
            .n()
            .links()
            .ok()
            .and_then(|l| l.into_iter().find(|x| x.id == lid))
            .map(|x| x.waiting)
            .unwrap_or(0)
    };
    // link 2: requesters 1 … 20 queued, the 21st dropped
    let mut queued = vec![];
    for i in 1..=LINK_RATE {
        let ni = c.s.forged[i].npub;
        let r = c.s.forged[i].request(&inv2, now_ms() / 1000, i as u8)?;
        if !deliver(c, i, &inv2, &r, move |p| {
            p.n().db().claim(&lid2, &ni).ok().flatten().is_some()
        })
        .await?
        {
            queued.push(format!("{i} not queued"));
        }
    }
    let w20 = waiting(c, lid2);
    let n21 = c.s.forged[RATE_LAST].npub;
    let k_rate = stat(c, "link_rate");
    let r21 = c.s.forged[RATE_LAST].request(&inv2, now_ms() / 1000, 21)?;
    let dropped = deliver(c, RATE_LAST, &inv2, &r21, move |p| {
        p.n().stat("link_rate") > k_rate
    })
    .await?;
    let none21 = claim_state(&mut c.ps[A], &lid2, &n21).is_none();
    let w21 = waiting(c, lid2);
    // link 1: R queued, replaced by a newer request, then the same again
    let nr = c.s.forged[R].npub;
    let w0 = waiting(c, lid1);
    let t = now_ms() / 1000;
    let r1 = c.s.forged[R].request(&inv1, t, 41)?;
    let q1 = deliver(c, R, &inv1, &r1, move |p| {
        p.n().db().claim(&lid1, &nr).ok().flatten().is_some()
    })
    .await?;
    let k_rep = stat(c, "link_request_replaced");
    let r1b = c.s.forged[R].request(&inv1, t + 1, 42)?;
    let rep = deliver(c, R, &inv1, &r1b, move |p| {
        p.n().stat("link_request_replaced") > k_rep
    })
    .await?;
    let stored = c.ps[A]
        .n()
        .db()
        .claim(&lid1, &nr)
        .ok()
        .flatten()
        .and_then(|cl| Some(cl.request == Frame::decode(&r1b).ok()?.body))
        .unwrap_or(false);
    let k_dup = stat(c, "enroll_duplicate");
    let dup = deliver(c, R, &inv1, &r1b, move |p| {
        p.n().stat("enroll_duplicate") > k_dup
    })
    .await?;
    let w1 = waiting(c, lid1);
    Ok((
        queued.is_empty()
            && w20 == LINK_RATE
            && dropped
            && none21
            && w21 == LINK_RATE
            && q1
            && rep
            && stored
            && dup
            && w1 == w0 + 1,
        format!(
            "link 2: requesters 1 … {LINK_RATE} queued (missing {queued:?}), waiting {w20}; the {RATE_LAST}st dropped (link_rate)={dropped}, no claim={none21}, waiting {w21}; link 1: a request queued={q1}, a newer one of the same npub replaced it={rep} (the stored one is the newer={stored}), the same again a duplicate={dup}, waiting {w0}→{w1}"
        ),
    ))
}

// ------------------------------------------------------------------- SD10

/// SD10 (AC-P4-D08, AC-T-30): a revoked link reaches nothing.
async fn sd10(c: &mut Ctx) -> Row {
    let (lid1, luri1) = c.s.link1.clone().ok_or("needs SD3")?;
    if c.s.forged.len() < FORGED {
        return Err("needs SD8's requesters".into());
    }
    let inv = Invitation::from_uri(&luri1).map_err(err("uri"))?;
    let lk1 = id_of(
        &mut c.ps[A],
        |r| matches!(r, Role::Link { link_id } if *link_id == lid1),
    )
    .ok_or("no link 1 Destination")?;
    let n_rv = c.ps[A].acts.len();
    let rv = c.ps[A].n().revoke_link(&lid1, now_ms()).is_ok();
    c.ps[A].flush();
    // by position, not by time (as in SD8)
    let acts: Vec<ActionKind> = c.ps[A]
        .acts_from(n_rv)
        .iter()
        .filter(|x| x.id == lk1)
        .map(|x| x.kind)
        .collect();
    let state = c.ps[A]
        .n()
        .links()
        .ok()
        .and_then(|l| l.into_iter().find(|x| x.id == lid1))
        .map(|x| x.state);
    // the 21st requester of link 2 (never stored anywhere) tries link 1
    let i = RATE_LAST;
    let ni = c.s.forged[i].npub;
    let hi = c.s.forged[i].hash();
    let k_rev = c.ps[A].n().stat("link_revoked");
    let r = c.s.forged[i].request(&inv, now_ms() / 1000, 31)?;
    let t_s = now_ms();
    // its LeaseSet may still be at the floodfills (then the request goes
    // out and nobody takes it) or gone (then nothing can be sent)
    let (resolved, arrived) = match deliver(c, i, &inv, &r, |p| {
        p.n().db().claim(&lid1, &ni).ok().flatten().is_some()
    })
    .await
    {
        Ok(a) => (true, a),
        Err(e) if e.contains("did not resolve") => (false, false),
        Err(e) => return Err(e),
    };
    keep(c, 30).await;
    let at_alice = c.ps[A]
        .events_since(t_s)
        .filter(|e| matches!(e, Event::Datagram { from, .. } if *from == hi))
        .count();
    let d_rev = c.ps[A].n().stat("link_revoked") - k_rev;
    Ok((
        rv && acts == [ActionKind::A2]
            && state.as_deref() == Some("revoked")
            && !arrived
            && at_alice == 0
            && d_rev == 0,
        format!(
            "revoked={rv}: link 1 actions {acts:?}, state {state:?}; afterwards its LeaseSet resolved={resolved}, a request to it arrived={arrived}, datagrams at alice from its sender {at_alice}, link_revoked +{d_rev}"
        ),
    ))
}

// ------------------------------------------------------------------- SD11

/// SD11: the transport's contract over the whole run.
fn sd11(c: &mut Ctx) -> Row {
    let k = Contract::of(&c.ps, c.t_start);
    Ok((k.clean(), k.detail()))
}
