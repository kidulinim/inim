//! Phase 4 WP1 on the fork stand (four loopback routers, `e1-stand.sh`;
//! `crates/ci/p4-stand.sh` starts it). Ignored by default: it needs
//!
//! - `INIM_STAND_SOCKDIR`: the stand's socket directory (`srv-i2cp.sock`,
//!   `srv-ctl.sock`, `cli-i2cp.sock`, `cli-ctl.sock`);
//! - `INIM_KEYHELPER`: the stand's `e1-keyhelper` (builds the owner's
//!   Encrypted LeaseSet until `inim-els`, WP2, replaces it);
//! - optional `INIM_STAND_OUT`: directory for `p4-wp1.txt` (one line per row).
//!
//! Rows and criteria: `docs/plans/p4-test-matrix.md`, WP1.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use inim_i2cp::base::b64_encode;
use inim_i2cp::client::I2cp;
use inim_i2cp::control::{Control, Event};
use inim_i2cp::datagram::{self, PROTOCOL_DATAGRAM2, PROTOCOL_DATAGRAM3, Received};
use inim_i2cp::keys::{Destination, LocalKeys, x25519_generate, x25519_public};
use inim_i2cp::ls2::{create_leaseset2_body, now_secs};
use inim_i2cp::mapping;
use inim_i2cp::msg::{FromRouter, Lease, Lookup, ToRouter, session_config, session_status};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

const OPS: [&str; 15] = [
    "keyring.set",
    "keyring.remove",
    "allowlist.set",
    "allowlist.add",
    "allowlist.remove",
    "status",
    "subscribe",
    "unsubscribe",
    "transit.get",
    "transit.set",
    "router.subscribe",
    "router.unsubscribe",
    "netdb.put",
    "network.changed",
    "netdb.get",
];

fn env(k: &str) -> String {
    std::env::var(k)
        .unwrap_or_else(|_| panic!("{k} is not set (run through crates/ci/p4-stand.sh)"))
}

/// How a peer answers RequestVariableLeaseSet.
enum LsPolicy {
    /// Encrypted LeaseSet2 by `e1-keyhelper build-els` (DH client auth).
    Owner {
        helper: String,
        keysfile: PathBuf,
        auth_pubs_b64: String,
    },
    /// Plain unpublished LeaseSet2 built here.
    Client,
}

struct Peer {
    tag: &'static str,
    keys: LocalKeys,
    ls_priv: Zeroizing<[u8; 32]>,
    conn: I2cp<UnixStream>,
    session: u16,
    policy: LsPolicy,
    last_published: u32,
    leasesets: usize,
    inbox: Vec<Vec<u8>>,
    statuses: Vec<(u32, u8)>,
    replies: Vec<(u32, u8, Option<Destination>)>,
    session_statuses: Vec<u8>,
    /// DestroySession sent: the router then closes the connection.
    destroy_sent: bool,
    closed: bool,
}

impl Peer {
    fn take(
        &mut self,
        m: Result<FromRouter, inim_i2cp::Error>,
    ) -> Result<Option<FromRouter>, String> {
        match m {
            Ok(m) => Ok(Some(m)),
            Err(inim_i2cp::Error::Closed) if self.destroy_sent => {
                self.closed = true;
                Ok(None)
            }
            Err(e) => Err(format!("{} I2CP: {e}", self.tag)),
        }
    }

    async fn handle(&mut self, m: FromRouter) -> Result<(), String> {
        match m {
            FromRouter::RequestVariableLeaseSet { leases, .. } => self.answer(&leases).await,
            FromRouter::MessagePayload { payload, .. } => {
                self.inbox.push(payload);
                Ok(())
            }
            FromRouter::MessageStatus { nonce, status, .. } => {
                self.statuses.push((nonce, status));
                Ok(())
            }
            FromRouter::HostReply {
                request_id,
                result,
                dest,
                ..
            } => {
                self.replies.push((request_id, result, dest));
                Ok(())
            }
            FromRouter::SessionStatus { status, .. } => {
                self.session_statuses.push(status);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// ADR-018 C-3: `published` strictly increasing.
    async fn next_published(&self) -> u32 {
        while now_secs() <= self.last_published {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        now_secs()
    }

    async fn answer(&mut self, leases: &[Lease]) -> Result<(), String> {
        let body: Zeroizing<Vec<u8>> = match &self.policy {
            LsPolicy::Client => {
                let p = self.next_published().await;
                self.last_published = p;
                create_leaseset2_body(&self.keys, &self.ls_priv, leases, p)
                    .map_err(|e| e.to_string())?
            }
            LsPolicy::Owner {
                helper,
                keysfile,
                auth_pubs_b64,
            } => {
                let _ = self.next_published().await;
                let lh: String = leases.iter().map(|l| hex::encode(l.to_bytes())).collect();
                let out = std::process::Command::new(helper)
                    .arg("build-els")
                    .arg(keysfile)
                    .arg(hex::encode(&self.ls_priv[..]))
                    .arg(if lh.is_empty() { "-".to_owned() } else { lh })
                    .arg(auth_pubs_b64)
                    .output()
                    .map_err(|e| format!("keyhelper: {e}"))?;
                if !out.status.success() {
                    return Err("keyhelper build-els failed".into());
                }
                let b = Zeroizing::new(
                    hex::decode(String::from_utf8_lossy(&out.stdout).trim())
                        .map_err(|_| "keyhelper output")?,
                );
                // outer layer after the store type: blinded sig type 2, key 32, published 4
                self.last_published = u32::from_be_bytes([b[35], b[36], b[37], b[38]]);
                b
            }
        };
        self.conn
            .send(&ToRouter::CreateLeaseSet2 {
                session: self.session,
                body: body.to_vec(),
            })
            .await
            .map_err(|e| e.to_string())?;
        self.leasesets += 1;
        Ok(())
    }

    async fn send_dg(
        &mut self,
        to: &Destination,
        protocol: u8,
        data: &[u8],
        nonce: u32,
    ) -> Result<(), String> {
        let payload = datagram::gzip_wrap(protocol, 0, 0, data);
        self.conn
            .send(&ToRouter::SendMessage {
                session: self.session,
                to: to.clone(),
                payload,
                nonce,
            })
            .await
            .map_err(|e| e.to_string())
    }

    /// Received datagrams of protocol 19/20, parsed; others skipped.
    fn received(&self) -> Vec<Received> {
        let own = self.keys.destination().ident_hash();
        self.inbox
            .iter()
            .filter_map(|p| datagram::gzip_unwrap(p).ok())
            .filter_map(|u| datagram::parse(u.protocol, &u.data, &own).ok())
            .collect()
    }
}

struct World {
    owner: Peer,
    client: Peer,
    sctl: Control<UnixStream>,
    cctl: Control<UnixStream>,
    sev: Vec<Event>,
    cev: Vec<Event>,
    rows: Vec<String>,
}

enum Got {
    Owner(Result<FromRouter, inim_i2cp::Error>),
    Client(Result<FromRouter, inim_i2cp::Error>),
    Sev(Result<Event, inim_i2cp::Error>),
    Cev(Result<Event, inim_i2cp::Error>),
    Idle,
}

impl World {
    /// Services all four connections until `cond` holds or `budget` ends.
    async fn pump(
        &mut self,
        budget: Duration,
        cond: impl Fn(&World) -> bool,
    ) -> Result<bool, String> {
        let end = Instant::now() + budget;
        loop {
            if cond(self) {
                return Ok(true);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            let World {
                owner,
                client,
                sctl,
                cctl,
                ..
            } = self;
            let got = tokio::select! {
                m = owner.conn.recv(), if !owner.closed => Got::Owner(m),
                m = client.conn.recv(), if !client.closed => Got::Client(m),
                e = sctl.next_event() => Got::Sev(e),
                e = cctl.next_event() => Got::Cev(e),
                _ = tokio::time::sleep(left.min(Duration::from_millis(500))) => Got::Idle,
            };
            match got {
                Got::Owner(m) => {
                    if let Some(m) = self.owner.take(m)? {
                        self.owner.handle(m).await?;
                    }
                }
                Got::Client(m) => {
                    if let Some(m) = self.client.take(m)? {
                        self.client.handle(m).await?;
                    }
                }
                Got::Sev(e) => self.sev.push(e.map_err(|e| format!("srv control: {e}"))?),
                Got::Cev(e) => self.cev.push(e.map_err(|e| format!("cli control: {e}"))?),
                Got::Idle => {}
            }
        }
    }

    fn row(&mut self, id: &str, ok: bool, detail: String) -> Result<(), String> {
        let line = format!("WP1 {id} {} {detail}", if ok { "PASS" } else { "FAIL" });
        println!("{line}");
        self.rows.push(line);
        if ok {
            Ok(())
        } else {
            Err(format!("{id} failed"))
        }
    }

    fn sev_count(&self, name: &str) -> usize {
        self.sev.iter().filter(|e| e.name == name).count()
    }

    async fn lookup(
        &mut self,
        name: &str,
        request_id: u32,
    ) -> Result<Option<(u8, Option<Destination>)>, String> {
        let n = self.client.replies.len();
        self.client
            .conn
            .send(&ToRouter::HostLookup {
                session: self.client.session,
                request_id,
                timeout_ms: 8000,
                query: Lookup::Name(name.to_owned()),
            })
            .await
            .map_err(|e| e.to_string())?;
        let got = self
            .pump(Duration::from_secs(30), |w| w.client.replies.len() > n)
            .await?;
        Ok(got.then(|| {
            let (_, r, d) = self.client.replies[n].clone();
            (r, d)
        }))
    }
}

async fn i2cp(path: &str) -> I2cp<UnixStream> {
    I2cp::connect(UnixStream::connect(path).await.expect("I2CP socket"))
        .await
        .expect("I2CP handshake")
}

async fn ctl(path: &str) -> Control<UnixStream> {
    Control::connect(UnixStream::connect(path).await.expect("control socket"))
        .await
        .expect("control hello")
}

async fn open(conn: &mut I2cp<UnixStream>, keys: &LocalKeys, opts: &[(&str, &str)]) -> u16 {
    let cfg = session_config(
        keys,
        &mapping::from_pairs(opts.iter().copied()),
        conn.router_date_ms(),
    )
    .expect("session config");
    let mut early = Vec::new();
    conn.create_session(cfg, &mut early)
        .await
        .expect("CreateSession")
}

#[test]
#[ignore = "needs the fork stand: crates/ci/p4-stand.sh"]
fn keyhelper_live() {
    let helper = env("INIM_KEYHELPER");
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/vectors/gen-keyhelper-vectors.sh"
    );
    let out = std::process::Command::new("bash")
        .arg(script)
        .arg(&helper)
        .output()
        .expect("vector script");
    assert!(out.status.success(), "vector script failed");
    common::check(&String::from_utf8(out.stdout).expect("utf8"));
    println!("WP1 S0 PASS fresh keyhelper vectors match");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the fork stand: crates/ci/p4-stand.sh"]
async fn stand_wp1() {
    let dir = env("INIM_STAND_SOCKDIR");
    let helper = env("INIM_KEYHELPER");
    let tmp = std::env::temp_dir().join(format!("inim-p4-wp1-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmp");

    let owner_keys = LocalKeys::generate().expect("keys");
    let client_keys = LocalKeys::generate().expect("keys");
    let owner_ls = x25519_generate().expect("key");
    let client_ls = x25519_generate().expect("key");
    let auth = x25519_generate().expect("key");
    let keysfile = tmp.join("owner.keys");
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&keysfile)
            .expect("keys file");
        f.write_all(&owner_keys.to_i2pd_keys()).expect("write keys");
    }
    let o_hash = owner_keys.destination().ident_hash();
    let c_hash = client_keys.destination().ident_hash();
    let o_static = x25519_public(&owner_ls);
    let c_static = x25519_public(&client_ls);

    let sctl = ctl(&format!("{dir}/srv-ctl.sock")).await;
    let cctl = ctl(&format!("{dir}/cli-ctl.sock")).await;
    let mut oconn = i2cp(&format!("{dir}/srv-i2cp.sock")).await;
    let mut cconn = i2cp(&format!("{dir}/cli-i2cp.sock")).await;
    let osess = open(
        &mut oconn,
        &owner_keys,
        &[
            ("inim.requireClientAuthLeaseSet", "true"),
            ("inim.allowlist", "true"),
            ("inim.requireDatagramSender", "true"),
        ],
    )
    .await;
    let csess = open(
        &mut cconn,
        &client_keys,
        &[
            ("i2cp.dontPublishLeaseSet", "true"),
            ("inim.requireDatagramSender", "true"),
        ],
    )
    .await;

    let mut w = World {
        owner: Peer {
            tag: "owner",
            keys: owner_keys,
            ls_priv: owner_ls,
            conn: oconn,
            session: osess,
            policy: LsPolicy::Owner {
                helper: helper.clone(),
                keysfile: keysfile.clone(),
                auth_pubs_b64: b64_encode(&x25519_public(&auth)),
            },
            last_published: 0,
            leasesets: 0,
            inbox: vec![],
            statuses: vec![],
            replies: vec![],
            session_statuses: vec![],
            destroy_sent: false,
            closed: false,
        },
        client: Peer {
            tag: "client",
            keys: client_keys,
            ls_priv: client_ls,
            conn: cconn,
            session: csess,
            policy: LsPolicy::Client,
            last_published: 0,
            leasesets: 0,
            inbox: vec![],
            statuses: vec![],
            replies: vec![],
            session_statuses: vec![],
            destroy_sent: false,
            closed: false,
        },
        sctl,
        cctl,
        sev: vec![],
        cev: vec![],
        rows: vec![],
    };
    let r = run(&mut w, o_hash, c_hash, o_static, c_static, &auth).await;
    if let Ok(out) = std::env::var("INIM_STAND_OUT") {
        let _ = std::fs::write(
            PathBuf::from(out).join("p4-wp1.txt"),
            w.rows.join("\n") + "\n",
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = r {
        panic!("{e}");
    }
}

async fn run(
    w: &mut World,
    o_hash: [u8; 32],
    c_hash: [u8; 32],
    o_static: [u8; 32],
    c_static: [u8; 32],
    auth: &[u8; 32],
) -> Result<(), String> {
    let e = |x: inim_i2cp::Error| x.to_string();

    // S1: both control channels answer hello with the fourteen operations
    let mut want: Vec<&str> = OPS.to_vec();
    want.sort_unstable();
    let mut s_ops: Vec<&str> = w.sctl.ops().iter().map(String::as_str).collect();
    let mut c_ops: Vec<&str> = w.cctl.ops().iter().map(String::as_str).collect();
    s_ops.sort_unstable();
    c_ops.sort_unstable();
    let ok = s_ops == want && c_ops == want;
    w.row(
        "S1",
        ok,
        format!(
            "ops srv={} cli={} impl={:?}",
            s_ops.len(),
            c_ops.len(),
            w.sctl.router()
        ),
    )?;

    // both sessions exist and nothing was pumped yet: subscribe first, so
    // every change from here on is an event (the snapshot gives the state)
    let snap = w.sctl.subscribe(&o_hash, &[]).await.map_err(e)?;
    let csnap = w.cctl.subscribe(&c_hash, &[]).await.map_err(e)?;
    let snap_ready = |m: &inim_cbor::Map| {
        m.get(&inim_cbor::Key::from("ready"))
            .and_then(inim_cbor::Value::as_bool)
    };

    // S2: owner session on srv: allowlist the client's static key,
    // Encrypted LeaseSet (keyhelper) handed over, ready, published, verified
    let allowed = w
        .sctl
        .allowlist_add(&o_hash, &[c_static])
        .await
        .map_err(e)?;
    let t0 = Instant::now();
    let ok = w
        .pump(Duration::from_secs(180), |w| {
            w.owner.leasesets >= 1
                && w.sev.iter().any(|e| {
                    e.name == "ready"
                        && e.get("ready").and_then(inim_cbor::Value::as_bool) == Some(true)
                })
                && w.sev_count("leaseset_verified") >= 1
        })
        .await?;
    w.row(
        "S2",
        ok && allowed == 1,
        format!(
            "snapshot_ready={:?} allowed={allowed} leasesets={} published_ev={} verified_ev={} verify_failed_ev={} t={}s",
            snap_ready(&snap),
            w.owner.leasesets,
            w.sev_count("leaseset_published"),
            w.sev_count("leaseset_verified"),
            w.sev_count("leaseset_verify_failed"),
            t0.elapsed().as_secs()
        ),
    )?;

    // S3: client session on cli: the plain LeaseSet2 built in Rust is taken
    // (the router asks again on every tunnel change) and the session is ready
    let ok = w
        .pump(Duration::from_secs(60), |w| w.client.leasesets >= 1)
        .await?;
    let ready_ev = |w: &World| {
        w.cev.iter().any(|e| {
            e.name == "ready" && e.get("ready").and_then(inim_cbor::Value::as_bool) == Some(true)
        })
    };
    let ok = ok && w.pump(Duration::from_secs(30), ready_ev).await?;
    w.row(
        "S3",
        ok,
        format!(
            "client leasesets={} snapshot_ready={:?} cli_events={}",
            w.client.leasesets,
            snap_ready(&csnap),
            w.cev.len()
        ),
    )?;

    // S4: b33 lookup: before keyring.set fail closed (result != 0), after it
    // the owner's Destination
    let b33 = w.owner.keys.destination().b33(true);
    let before = w.lookup(&b33, 0x5734_0001).await?;
    w.cctl
        .keyring_set(
            &c_hash,
            &w.owner.keys.destination().keyring_id(),
            auth,
            &[o_static],
        )
        .await
        .map_err(e)?;
    let mut after = None;
    for i in 0..3u32 {
        after = w.lookup(&b33, 0x5734_0002 + i).await?;
        if matches!(after, Some((0, Some(_)))) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    let found = matches!(&after, Some((0, Some(d))) if d == w.owner.keys.destination());
    w.row(
        "S4",
        matches!(before, Some((r, None)) if r != 0) && found,
        format!(
            "before={:?} after_result={:?}",
            before.map(|b| b.0),
            after.as_ref().map(|a| a.0)
        ),
    )?;
    let owner_dest = w.owner.keys.destination().clone();
    let client_dest = w.client.keys.destination().clone();

    // S5: client -> owner Datagram2 (signed over the owner's hash), verified
    // here; session_up (in) for the client's static key on srv
    let mut sends = 0;
    let mut ok = false;
    for i in 0..3u32 {
        let d2 = datagram::datagram2(&w.client.keys, &o_hash, format!("wp1-d2-{i}").as_bytes());
        w.client
            .send_dg(&owner_dest, PROTOCOL_DATAGRAM2, &d2, 100 + i)
            .await?;
        sends += 1;
        ok = w
            .pump(Duration::from_secs(20), |w| {
                w.owner.received().iter().any(|r| matches!(r, Received::Datagram2 { from, .. } if from == w.client.keys.destination()))
            })
            .await?;
        if ok {
            break;
        }
    }
    let up = w.pump(Duration::from_secs(10), |w| {
        w.sev.iter().any(|e| {
            e.name == "session_up"
                && e.get("static").and_then(inim_cbor::Value::as_bytes) == Some(&c_static[..])
                && e.get("dir").and_then(inim_cbor::Value::as_text) == Some("in")
        })
    });
    let up = up.await?;
    w.row(
        "S5",
        ok && up,
        format!(
            "sends={sends} received={ok} session_up_in={up} statuses={:?}",
            w.client.statuses
        ),
    )?;

    // S6: owner -> client Datagram3 (bound by the client's router)
    w.owner
        .send_dg(
            &client_dest,
            PROTOCOL_DATAGRAM3,
            &datagram::datagram3(&o_hash, b"wp1-d3-o"),
            200,
        )
        .await?;
    let ok = w
        .pump(Duration::from_secs(30), |w| {
            w.client.received().iter().any(|r| matches!(r, Received::Datagram3 { from_hash, payload } if *from_hash == o_hash && payload == b"wp1-d3-o"))
        })
        .await?;
    w.row("S6", ok, format!("client inbox={}", w.client.inbox.len()))?;

    // S7: forged Datagram3 (fromhash of a Destination the owner's router does
    // not know) dropped; a genuine one sent after it delivered
    let stranger = LocalKeys::generate().map_err(e)?.destination().ident_hash();
    w.client
        .send_dg(
            &owner_dest,
            PROTOCOL_DATAGRAM3,
            &datagram::datagram3(&stranger, b"wp1-forged"),
            300,
        )
        .await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    w.client
        .send_dg(
            &owner_dest,
            PROTOCOL_DATAGRAM3,
            &datagram::datagram3(&c_hash, b"wp1-d3-c"),
            301,
        )
        .await?;
    let ok = w
        .pump(Duration::from_secs(30), |w| {
            w.owner.received().iter().any(|r| matches!(r, Received::Datagram3 { from_hash, payload } if *from_hash == c_hash && payload == b"wp1-d3-c"))
        })
        .await?;
    w.pump(Duration::from_secs(5), |_| false).await?;
    let forged = w
        .owner
        .received()
        .iter()
        .any(|r| matches!(r, Received::Datagram3 { payload, .. } if payload == b"wp1-forged"));
    w.row(
        "S7",
        ok && !forged,
        format!("genuine={ok} forged_delivered={forged}"),
    )?;

    // S8: status of the owner's Destination
    let st = w.sctl.status(&o_hash).await.map_err(e)?;
    w.row(
        "S8",
        st.ready && st.allowlist_enabled && st.allowlist_keys == 1 && st.ecies_sessions >= 1,
        format!("{st:?}"),
    )?;

    // S9: revocation: allowlist.remove closes the client's session
    // (session_down revoked); the next Datagram2 is not delivered in 30 s
    let (allowed, revoked, (before, after)) = w
        .sctl
        .allowlist_remove(&o_hash, &[c_static])
        .await
        .map_err(e)?;
    let down = w
        .pump(Duration::from_secs(10), |w| {
            w.sev.iter().any(|e| {
                e.name == "session_down"
                    && e.get("static").and_then(inim_cbor::Value::as_bytes) == Some(&c_static[..])
                    && e.get("reason").and_then(inim_cbor::Value::as_text) == Some("revoked")
            })
        })
        .await?;
    let n = w.owner.inbox.len();
    let d2 = datagram::datagram2(&w.client.keys, &o_hash, b"wp1-after-revoke");
    w.client
        .send_dg(&owner_dest, PROTOCOL_DATAGRAM2, &d2, 400)
        .await?;
    let leaked = w
        .pump(Duration::from_secs(30), |w| w.owner.inbox.len() > n)
        .await?;
    w.row(
        "S9",
        allowed == 0 && revoked >= 1 && before >= 1 && after < before && down && !leaked,
        format!("allowed={allowed} revoked={revoked} ecies_sessions={before}->{after} session_down_revoked={down} delivered_after={leaked}"),
    )?;

    // S10: keyring.remove on cli; router-level transit.get; unsubscribe
    let (removed, _) = w
        .cctl
        .keyring_remove(&c_hash, &w.owner.keys.destination().keyring_id())
        .await
        .map_err(e)?;
    let t = w.cctl.transit_get().await.map_err(e)?;
    let has = [
        "enabled",
        "share",
        "max_tunnels",
        "transit_tunnels",
        "congestion",
    ]
    .iter()
    .all(|k| t.contains_key(&inim_cbor::Key::from(*k)));
    w.sctl.unsubscribe(&o_hash).await.map_err(e)?;
    w.cctl.unsubscribe(&c_hash).await.map_err(e)?;
    w.row(
        "S10",
        removed && has,
        format!("keyring_removed={removed} transit_fields={has}"),
    )?;

    // S11: DestroySession on both, SessionStatus destroyed
    for p in [&mut w.owner, &mut w.client] {
        p.destroy_sent = true;
        p.conn
            .send(&ToRouter::DestroySession { session: p.session })
            .await
            .map_err(e)?;
    }
    let ok = w
        .pump(Duration::from_secs(10), |w| {
            w.owner
                .session_statuses
                .contains(&session_status::DESTROYED)
                && w.client
                    .session_statuses
                    .contains(&session_status::DESTROYED)
        })
        .await?;
    let closed = w
        .pump(Duration::from_secs(5), |w| {
            w.owner.closed && w.client.closed
        })
        .await?;
    w.row(
        "S11",
        ok,
        format!(
            "owner={:?} client={:?} connections_closed_by_router={closed}",
            w.owner.session_statuses, w.client.session_statuses
        ),
    )?;
    Ok(())
}
