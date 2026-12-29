//! Rows TU2 … TU13 of docs/plans/p4-test-matrix.md (WP3 patch 1b) and TU14
//! (patch 2): the core alone, the router played by the test.

use super::*;
use inim_i2cp::mapping;
use inim_i2cp::msg::session_status;
use inim_transport_api::{EncKey, SecretEncKey};

const T0: u64 = 1_800_000_000_000; // ms; 2027-01-15 08:00:00 UTC

fn keys(b: u8) -> DestKeys {
    DestKeys {
        seed: Zeroizing::new([b; 32]),
        crypto: Zeroizing::new([b.wrapping_add(1); 32]),
        padding: [b.wrapping_add(2); 32],
        ls_keys: vec![SecretEncKey {
            enc_type: ENC_TYPE_X25519,
            key: Zeroizing::new([b.wrapping_add(3); 32]),
        }],
    }
}

fn remote(b: u8) -> RemoteRef {
    RemoteRef::of(&keys(b))
}

fn client(b: u8) -> [u8; 32] {
    x25519_public(&[b; 32])
}

/// The test plays the router and the task.
struct H {
    core: Core,
    now: u64,
    events: Vec<Event>,
    i2cp: Vec<ToRouter>,
    ctl: VecDeque<(u64, CtlOp)>,
    connects: usize,
    disconnects: usize,
    closed: bool,
    session: u16,
}

impl H {
    fn new(role: Role) -> H {
        H {
            core: Core::new(7, role, keys(1), BTreeMap::new()),
            now: T0,
            events: vec![],
            i2cp: vec![],
            ctl: VecDeque::new(),
            connects: 0,
            disconnects: 0,
            closed: false,
            session: 0,
        }
    }

    fn feed(&mut self, i: Input) {
        for o in self.core.handle(self.now, i) {
            match o {
                Output::Connect => self.connects += 1,
                Output::Disconnect => self.disconnects += 1,
                Output::I2cp(m) => self.i2cp.push(m),
                Output::Ctl { tok, op } => self.ctl.push_back((tok, op)),
                Output::Event(e) => self.events.push(e),
                Output::Closed => self.closed = true,
            }
        }
    }

    fn act(&mut self, a: Action) {
        self.feed(Input::Action(a));
    }

    fn tick_at(&mut self, t: u64) {
        self.now = t;
        self.feed(Input::Tick);
    }

    /// Answers the oldest control operation; returns it.
    fn answer(&mut self, a: CtlAnswer) -> CtlOp {
        let (tok, op) = self.ctl.pop_front().expect("a control operation");
        self.feed(Input::Ctl { tok, answer: a });
        op
    }

    fn take_i2cp(&mut self) -> Vec<ToRouter> {
        std::mem::take(&mut self.i2cp)
    }

    fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Connects, creates the session, answers subscribe and every
    /// keyring.set of the restoration.
    fn connect(&mut self) {
        self.tick_at(self.now);
        assert!(self.connects > 0, "connect asked");
        self.feed(Input::Connected {
            router_date_ms: self.now,
        });
        let created = self
            .take_i2cp()
            .into_iter()
            .any(|m| matches!(m, ToRouter::CreateSession(_)));
        assert!(created, "CreateSession");
        self.session += 1;
        self.feed(Input::Router(FromRouter::SessionStatus {
            session: self.session,
            status: session_status::CREATED,
        }));
        assert!(matches!(
            self.answer(CtlAnswer::Subscribed { ls_published: None }),
            CtlOp::Subscribe
        ));
        while let Some((_, CtlOp::KeyringSet { .. })) = self.ctl.front() {
            self.answer(CtlAnswer::Done);
        }
    }

    fn leases(&self, secs: u64) -> Vec<Lease> {
        vec![Lease {
            gateway: [9; 32],
            tunnel_id: 1,
            end_ms: self.now + secs * 1000,
        }]
    }

    /// The router asks for a LeaseSet; returns the `published` handed over.
    fn request_ls(&mut self) -> Option<u32> {
        let l = self.leases(600);
        self.feed(Input::Router(FromRouter::RequestVariableLeaseSet {
            session: self.session,
            leases: l,
        }));
        self.handed_over()
    }

    fn handed_over(&mut self) -> Option<u32> {
        let n = self
            .take_i2cp()
            .into_iter()
            .filter(|m| matches!(m, ToRouter::CreateLeaseSet2 { .. }))
            .count();
        (n > 0).then(|| self.core.last_published.expect("published"))
    }

    /// The router took the LeaseSet: the read-back after LS_CHECK_MS.
    fn accept_ls(&mut self, p: u32) {
        self.tick_at(self.now + LS_CHECK_MS);
        assert!(matches!(
            self.answer(CtlAnswer::Subscribed {
                ls_published: Some(p)
            }),
            CtlOp::Subscribe
        ));
    }

    /// Up and with an accepted LeaseSet (E5 up).
    fn up(&mut self) {
        self.connect();
        let p = self.request_ls().expect("LeaseSet");
        self.accept_ls(p);
        assert!(
            self.take_events()
                .contains(&Event::DestinationState { id: 7, up: true }),
            "E5 up"
        );
    }

    fn cred(&mut self, r: &RemoteRef) {
        self.act(Action::SetCredential {
            id: 7,
            remote: r.clone(),
            key: Zeroizing::new([5; 32]),
        });
        assert!(matches!(
            self.answer(CtlAnswer::Done),
            CtlOp::KeyringSet { .. }
        ));
    }

    fn allow(&mut self, version: Version, statics: Vec<[u8; 32]>) {
        self.act(Action::SetAllowlist {
            id: 7,
            version,
            statics,
        });
        while let Some((_, op)) = self.ctl.front() {
            match op {
                CtlOp::AllowlistAdd(_) => {
                    self.answer(CtlAnswer::Done);
                }
                CtlOp::AllowlistRemove(_) => {
                    self.answer(CtlAnswer::AllowlistRemoved { revoked: 0 });
                }
                _ => break,
            }
        }
    }

    fn send(&mut self, to: DestHash, kind: Kind, bytes: &[u8]) {
        self.act(Action::Send {
            id: 7,
            to,
            kind,
            bytes: bytes.to_vec(),
        });
    }

    /// The pending lookup of `b33`: its request id.
    fn lookup_of(&mut self, b33: &str) -> u32 {
        let mut id = None;
        self.i2cp.retain(|m| match m {
            ToRouter::HostLookup {
                request_id,
                query: Lookup::Name(n),
                ..
            } if n == b33 => {
                id = Some(*request_id);
                false
            }
            _ => true,
        });
        id.expect("HostLookup of the remote's b33")
    }

    fn reply(&mut self, req: u32, dest: Option<Destination>) {
        let result = if dest.is_some() { 0 } else { 1 };
        self.feed(Input::Router(FromRouter::HostReply {
            session: self.session,
            request_id: req,
            result,
            dest,
        }));
    }

    fn sent_to(&mut self) -> Vec<(DestHash, Vec<u8>)> {
        self.take_i2cp()
            .into_iter()
            .filter_map(|m| match m {
                ToRouter::SendMessage { to, payload, .. } => Some((to.ident_hash(), payload)),
                _ => None,
            })
            .collect()
    }
}

fn refusals(ev: &[Event]) -> Vec<(ActionKind, Option<Version>, Refusal)> {
    ev.iter()
        .filter_map(|e| match e {
            Event::Refused {
                action,
                version,
                reason,
                ..
            } => Some((*action, *version, reason.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn small_order_points_are_refused() {
    use x25519_dalek::{PublicKey, StaticSecret};
    for k in SMALL_ORDER {
        let shared = StaticSecret::from([0x42; 32]).diffie_hellman(&PublicKey::from(k));
        assert_eq!(shared.as_bytes(), &[0u8; 32], "a small-order point");
        assert!(!usable_x25519(&k));
    }
    assert!(usable_x25519(&client(1)));
    let mut top = client(1);
    top[31] |= 0x80;
    assert!(!usable_x25519(&top));
}

// TU2
#[test]
fn connect_create_restore_up() {
    let mut h = H::new(Role::Lane { n: 1 });
    assert_eq!(h.core.next_deadline(), Some(0), "connect at once");
    h.act(Action::SetAllowlist {
        id: 7,
        version: 1,
        statics: vec![[0x11; 32]],
    });
    h.tick_at(T0);
    assert_eq!(h.connects, 1);
    h.feed(Input::Connected { router_date_ms: T0 });
    let cfg = match h.take_i2cp().pop() {
        Some(ToRouter::CreateSession(c)) => c,
        other => panic!("{other:?}"),
    };
    let (opts, _) = mapping::decode(&cfg[391..]).expect("options");
    assert_eq!(opts["inim.allowlist"], "true");
    assert_eq!(opts["inim.pinRemoteKeys"], "true");
    assert!(
        !opts.contains_key("inim.allowlist.key.000"),
        "A4 not applied yet: not in the options"
    );
    h.session = 1;
    h.feed(Input::Router(FromRouter::SessionStatus {
        session: 1,
        status: session_status::CREATED,
    }));
    assert!(matches!(h.ctl.front(), Some((_, CtlOp::Subscribe))));
    assert!(h.events.is_empty(), "no E5 before a LeaseSet is taken");
    h.answer(CtlAnswer::Subscribed { ls_published: None });
    // A4 waited for the session; now it goes
    assert!(matches!(h.ctl.front(), Some((_, CtlOp::AllowlistAdd(k))) if k == &vec![[0x11; 32]]));
    h.answer(CtlAnswer::Done);
    assert_eq!(
        h.take_events(),
        vec![Event::AllowlistApplied {
            id: 7,
            version: 1,
            sessions_closed: 0
        }]
    );
    let p = h.request_ls().expect("LeaseSet handed over");
    assert!(h.events.is_empty(), "E5 waits for the read-back");
    h.accept_ls(p);
    assert_eq!(
        h.take_events(),
        vec![Event::DestinationState { id: 7, up: true }]
    );
}

// TU3
#[test]
fn order_of_decision_4() {
    let mut h = H::new(Role::Lane { n: 1 });
    let r = remote(20);
    h.up();
    h.allow(1, r.x25519_statics());
    h.cred(&r);
    // A4 in flight holds the A7 behind it; A3 does not
    h.act(Action::SetAllowlist {
        id: 7,
        version: 2,
        statics: [r.x25519_statics(), vec![[0x22; 32]]].concat(),
    });
    assert!(matches!(h.ctl.front(), Some((_, CtlOp::AllowlistAdd(_)))));
    h.send(r.hash(), Kind::D3, b"after A4");
    assert!(h.take_i2cp().is_empty(), "the send waits for A4's answer");
    h.answer(CtlAnswer::Done);
    let req = h.lookup_of(&r.b33());
    let _ = req;
    // A3 then A7: the send goes at once although A3's confirmation is far
    h.act(Action::SetClients {
        id: 7,
        version: 1,
        keys: vec![client(1)],
    });
    h.send(r.hash(), Kind::D3, b"after A3");
    let out = h.take_i2cp();
    assert!(
        out.iter()
            .any(|m| matches!(m, ToRouter::CreateLeaseSet2 { .. }))
    );
    // the second send joins the lookup in flight (sends do not wait for each other)
    h.reply(req, Some(r.destination()));
    assert_eq!(h.sent_to().len(), 2);
    // A5 in flight holds the send behind it
    let r2 = remote(30);
    h.act(Action::SetCredential {
        id: 7,
        remote: r2.clone(),
        key: Zeroizing::new([6; 32]),
    });
    h.send(r.hash(), Kind::D3, b"after A5");
    assert!(
        !h.i2cp
            .iter()
            .any(|m| matches!(m, ToRouter::HostLookup { .. }))
    );
    h.answer(CtlAnswer::Done);
    assert!(
        h.i2cp
            .iter()
            .any(|m| matches!(m, ToRouter::HostLookup { .. }))
    );
}

// TU4
#[test]
fn send_checks_in_order() {
    let mut h = H::new(Role::Lane { n: 1 });
    let r = remote(20);
    let stranger = remote(40);
    h.up();
    h.cred(&r);
    // E8 too large, E8 unknown remote
    h.send(r.hash(), Kind::D2, &vec![0; MAX_DATAGRAM + 1]);
    h.send(stranger.hash(), Kind::D2, b"x");
    assert_eq!(
        refusals(&h.take_events()),
        vec![
            (ActionKind::A7, None, Refusal::TooLarge),
            (ActionKind::A7, None, Refusal::UnknownRemote)
        ]
    );
    // E2: the lane's allowlist lacks the remote's key, before any lookup
    h.send(r.hash(), Kind::D2, b"x");
    assert_eq!(
        h.take_events(),
        vec![Event::SendRefused {
            id: 7,
            to: r.hash()
        }]
    );
    assert!(h.take_i2cp().is_empty(), "no lookup for a refused send");
    h.allow(1, r.x25519_statics());
    h.take_events();
    // lookup by the b33, never by the hash; then E6 by hash
    h.send(r.hash(), Kind::D2, b"x");
    let req = h.lookup_of(&r.b33());
    h.reply(req, Some(stranger.destination()));
    assert_eq!(
        h.take_events(),
        vec![Event::PeerKeyMismatch {
            id: 7,
            remote_hash: r.hash()
        }]
    );
    assert!(h.sent_to().is_empty(), "nothing sent");
    // the right Destination: a Datagram2 signed over the remote's hash
    h.send(r.hash(), Kind::D2, b"hello");
    let req = h.lookup_of(&r.b33());
    h.reply(req, Some(r.destination()));
    let sent = h.sent_to();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, r.hash());
    let u = datagram::gzip_unwrap(&sent[0].1).expect("gzip");
    assert_eq!(u.protocol, PROTOCOL_DATAGRAM2);
    match datagram::parse(u.protocol, &u.data, &r.hash()).expect("verifies over the remote's hash")
    {
        Received::Datagram2 { from, payload } => {
            assert_eq!(from.ident_hash(), *h.core.hash());
            assert_eq!(payload, b"hello");
        }
        other => panic!("{other:?}"),
    }
    // the allowlist changes while a lookup runs: E2 when it returns
    h.send(r.hash(), Kind::D2, b"x");
    let req = h.lookup_of(&r.b33());
    h.allow(2, vec![]);
    h.take_events();
    h.reply(req, Some(r.destination()));
    assert_eq!(
        h.take_events(),
        vec![Event::SendRefused {
            id: 7,
            to: r.hash()
        }]
    );
    assert!(h.sent_to().is_empty());
    h.allow(3, r.x25519_statics());
    h.take_events();
    // a failed lookup holds the remote off for a while
    h.send(r.hash(), Kind::D3, b"x");
    let req = h.lookup_of(&r.b33());
    h.reply(req, None);
    h.send(r.hash(), Kind::D3, b"x");
    assert!(h.take_i2cp().is_empty(), "held off");
    h.now += LOOKUP_HOLDOFF_MS;
    h.send(r.hash(), Kind::D3, b"x");
    h.lookup_of(&r.b33());
    // down: dropped, not reported
    h.feed(Input::Lost);
    h.take_events();
    h.send(r.hash(), Kind::D3, b"x");
    assert!(h.take_i2cp().is_empty() && h.take_events().is_empty());
    assert_eq!(h.core.stats.get("send_dropped_down"), Some(&1));
}

// TU5
#[test]
fn outbound_refused_is_e6_or_e2() {
    let mut h = H::new(Role::Enrollment);
    let r = remote(20);
    h.up();
    h.cred(&r);
    let wrong = refused_ev(r.hash(), [0x33; 32], "pinned");
    h.feed(Input::CtlEvent(wrong.clone()));
    h.feed(Input::CtlEvent(wrong));
    assert_eq!(
        h.take_events(),
        vec![Event::PeerKeyMismatch {
            id: 7,
            remote_hash: r.hash()
        }],
        "E6 once"
    );
    // its own key refused by the allowlist: E2
    let own = refused_ev(r.hash(), r.x25519_statics()[0], "allowlist");
    h.feed(Input::CtlEvent(own));
    assert_eq!(
        h.take_events(),
        vec![Event::SendRefused {
            id: 7,
            to: r.hash()
        }]
    );
    // another remote: nothing (not ours)
    h.feed(Input::CtlEvent(refused_ev(
        [0x44; 32], [0x33; 32], "pinned",
    )));
    assert!(h.take_events().is_empty());
    // a new credential for it reopens the report
    h.cred(&r);
    h.feed(Input::CtlEvent(refused_ev(r.hash(), [0x33; 32], "pinned")));
    assert_eq!(h.take_events().len(), 1);
}

fn refused_ev(remote: [u8; 32], static_key: [u8; 32], reason: &str) -> CtlEvent {
    CtlEvent::OutboundRefused {
        remote,
        static_key,
        reason: reason.to_owned(),
    }
}

// TU6
#[test]
fn versions_and_e3() {
    let mut h = H::new(Role::Lane { n: 1 });
    h.up();
    h.act(Action::SetClients {
        id: 7,
        version: 3,
        keys: vec![client(1)],
    });
    let p3 = h.handed_over().expect("republished on A3");
    h.now += 1000;
    h.act(Action::SetClients {
        id: 7,
        version: 2,
        keys: vec![],
    });
    assert!(h.handed_over().is_none(), "an older version is ignored");
    h.act(Action::SetClients {
        id: 7,
        version: 5,
        keys: vec![client(1), client(2)],
    });
    let p5 = h.handed_over().expect("republished");
    assert!(p5 > p3);
    h.now += 1000; // a hand-over would not wait for the next second
    h.act(Action::SetClients {
        id: 7,
        version: 5,
        keys: vec![client(3)],
    });
    assert!(
        h.handed_over().is_none(),
        "the same version again is ignored"
    );
    h.feed(Input::CtlEvent(CtlEvent::Verified { published: p3 }));
    h.feed(Input::CtlEvent(CtlEvent::Verified { published: p3 }));
    h.feed(Input::CtlEvent(CtlEvent::Verified { published: p5 }));
    h.feed(Input::CtlEvent(CtlEvent::Verified { published: p3 }));
    assert_eq!(
        h.take_events(),
        vec![
            Event::LeaseSetVerified { id: 7, version: 3 },
            Event::LeaseSetVerified { id: 7, version: 5 }
        ],
        "the highest version, once each, never lower"
    );
    // A4 ≤ the applied version: answered without the router
    h.allow(4, vec![[0x11; 32]]);
    h.take_events();
    h.act(Action::SetAllowlist {
        id: 7,
        version: 4,
        statics: vec![],
    });
    assert!(h.ctl.is_empty() && h.take_events().is_empty());
    // after a reconnection E3 comes again for the same version
    h.feed(Input::Lost);
    h.take_events();
    h.now += 2 * RECONNECT_MIN_MS;
    h.connect();
    let p = h.request_ls().expect("LeaseSet of the new session");
    h.feed(Input::CtlEvent(CtlEvent::Verified { published: p }));
    assert!(
        h.take_events()
            .contains(&Event::LeaseSetVerified { id: 7, version: 5 })
    );
}

// TU7
#[test]
fn a_refused_leaseset() {
    let mut h = H::new(Role::Lane { n: 1 });
    h.up();
    h.act(Action::SetClients {
        id: 7,
        version: 2,
        keys: vec![client(1)],
    });
    let p = h.handed_over().expect("handed over");
    // the router did not take it: once more with a newer published
    h.tick_at(h.now + LS_CHECK_MS);
    h.answer(CtlAnswer::Subscribed {
        ls_published: Some(p - 10),
    });
    let p2 = h.handed_over().expect("handed over once more");
    assert!(p2 > p);
    assert!(refusals(&h.events).is_empty());
    // refused again: E8 and E5 down; no older list instead
    h.tick_at(h.now + LS_CHECK_MS);
    h.answer(CtlAnswer::Subscribed {
        ls_published: Some(p - 10),
    });
    let ev = h.take_events();
    assert_eq!(
        refusals(&ev),
        vec![(ActionKind::A3, Some(2), Refusal::LeaseSetRefused)]
    );
    assert!(ev.contains(&Event::DestinationState { id: 7, up: false }));
    h.now += 1000;
    assert!(h.request_ls().is_none(), "blocked until a newer A3");
    h.act(Action::SetClients {
        id: 7,
        version: 3,
        keys: vec![client(1)],
    });
    let p3 = h.handed_over().expect("a newer list goes");
    h.accept_ls(p3);
    assert!(
        h.take_events()
            .contains(&Event::DestinationState { id: 7, up: true })
    );
}

// TU8
#[test]
fn a3_keys_checked() {
    let mut h = H::new(Role::Lane { n: 1 });
    h.up();
    let many: Vec<[u8; 32]> = (0..=MAX_CLIENT_KEYS as u8)
        .map(|b| client(b.wrapping_add(1)))
        .collect();
    let mut top = client(1);
    top[31] |= 0x80;
    let own = x25519_public(keys(1).x25519_ls_key().expect("ls key"));
    let cases: Vec<(Version, Vec<[u8; 32]>, Refusal)> = vec![
        (2, many, Refusal::TooManyKeys),
        (3, vec![top], Refusal::BadKey),
        (4, vec![SMALL_ORDER[2]], Refusal::BadKey),
        (5, vec![client(1), client(1)], Refusal::BadKey),
        (6, vec![own], Refusal::BadKey),
    ];
    for (v, k, want) in cases {
        h.act(Action::SetClients {
            id: 7,
            version: v,
            keys: k,
        });
        assert_eq!(
            refusals(&h.take_events()),
            vec![(ActionKind::A3, Some(v), want)]
        );
        assert!(h.handed_over().is_none(), "nothing published");
    }
    h.act(Action::SetClients {
        id: 7,
        version: 7,
        // seeds 101 … 178: none is the Destination's own LeaseSet key
        keys: (101..101 + MAX_CLIENT_KEYS as u8).map(client).collect(),
    });
    assert!(h.handed_over().is_some(), "78 usable keys are published");
}

// TU9
#[test]
fn reconnection_applies_the_desired_state() {
    let mut h = H::new(Role::Lane { n: 1 });
    let r = remote(20);
    h.up();
    h.allow(1, r.x25519_statics());
    h.cred(&r);
    h.take_events();
    // an A4 in flight when the router goes away runs again afterwards
    h.act(Action::SetAllowlist {
        id: 7,
        version: 2,
        statics: vec![],
    });
    assert!(matches!(
        h.ctl.front(),
        Some((_, CtlOp::AllowlistRemove(_)))
    ));
    h.ctl.clear();
    h.feed(Input::Lost);
    assert_eq!(
        h.take_events(),
        vec![Event::DestinationState { id: 7, up: false }]
    );
    assert_eq!(h.disconnects, 1);
    assert!(h.core.next_deadline() >= Some(h.now + RECONNECT_MIN_MS));
    h.now += RECONNECT_MIN_MS;
    h.tick_at(h.now);
    h.feed(Input::Connected {
        router_date_ms: h.now,
    });
    let cfg = match h.take_i2cp().pop() {
        Some(ToRouter::CreateSession(c)) => c,
        other => panic!("{other:?}"),
    };
    let (opts, _) = mapping::decode(&cfg[391..]).expect("options");
    assert_eq!(
        opts.get("inim.allowlist.key.000").map(String::as_str),
        Some(inim_i2cp::base::b64_encode(&r.x25519_statics()[0]).as_str()),
        "the applied allowlist is in the new session's options"
    );
    h.session += 1;
    h.feed(Input::Router(FromRouter::SessionStatus {
        session: h.session,
        status: session_status::CREATED,
    }));
    h.answer(CtlAnswer::Subscribed { ls_published: None });
    // the credential again, before anything else
    match h.answer(CtlAnswer::Done) {
        CtlOp::KeyringSet {
            blinded, statics, ..
        } => {
            assert_eq!(blinded, r.keyring_id());
            assert_eq!(statics, r.x25519_statics());
        }
        other => panic!("{other:?}"),
    }
    // then the A4 that was in flight
    assert!(matches!(
        h.answer(CtlAnswer::AllowlistRemoved { revoked: 0 }),
        CtlOp::AllowlistRemove(_)
    ));
    assert_eq!(
        h.take_events(),
        vec![Event::AllowlistApplied {
            id: 7,
            version: 2,
            sessions_closed: 0
        }]
    );
    let p = h.request_ls().expect("LeaseSet");
    h.accept_ls(p);
    assert_eq!(
        h.take_events(),
        vec![Event::DestinationState { id: 7, up: true }]
    );
}

// TU10
#[test]
fn credentials_set_and_cleared() {
    let mut h = H::new(Role::Link { link_id: [1; 16] });
    h.up();
    let mut none = remote(20);
    none.statics = vec![EncKey {
        enc_type: 0,
        key: [1; 32],
    }];
    let mut many = remote(21);
    many.statics = (0..=MAX_CREDENTIAL_STATICS as u8)
        .map(|b| EncKey {
            enc_type: ENC_TYPE_X25519,
            key: client(b + 1),
        })
        .collect();
    for (r, want) in [(none, Refusal::NoX25519Key), (many, Refusal::TooManyKeys)] {
        h.act(Action::SetCredential {
            id: 7,
            remote: r,
            key: Zeroizing::new([5; 32]),
        });
        assert_eq!(
            refusals(&h.take_events()),
            vec![(ActionKind::A5, None, want)]
        );
        assert!(h.ctl.is_empty());
    }
    let r = remote(22);
    h.cred(&r);
    // A6: keyring.remove, its counts in E9; a parked send to it is dropped
    h.send(r.hash(), Kind::D3, b"x");
    let req = h.lookup_of(&r.b33());
    h.act(Action::ClearCredential {
        id: 7,
        remote_hash: r.hash(),
    });
    match h.answer(CtlAnswer::KeyringRemoved {
        removed: true,
        before: 3,
        after: 1,
    }) {
        CtlOp::KeyringRemove { blinded } => assert_eq!(blinded, r.keyring_id()),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        h.take_events(),
        vec![Event::CredentialCleared {
            id: 7,
            remote_hash: r.hash(),
            existed: true,
            sessions_closed: 2
        }]
    );
    h.reply(req, Some(r.destination()));
    assert!(h.sent_to().is_empty(), "nothing to a cleared remote");
    // A6 for a remote unknown here: E9 at once, no router operation
    h.act(Action::ClearCredential {
        id: 7,
        remote_hash: r.hash(),
    });
    assert!(h.ctl.is_empty());
    assert_eq!(
        h.take_events(),
        vec![Event::CredentialCleared {
            id: 7,
            remote_hash: r.hash(),
            existed: false,
            sessions_closed: 0
        }]
    );
    // A4 on a role without F-4
    h.act(Action::SetAllowlist {
        id: 7,
        version: 1,
        statics: vec![],
    });
    assert_eq!(
        refusals(&h.take_events()),
        vec![(ActionKind::A4, Some(1), Refusal::NoAllowlist)]
    );
}

// TU11
#[test]
fn incoming_datagrams() {
    let mut h = H::new(Role::Lane { n: 1 });
    h.up();
    let me = *h.core.hash();
    let other = keys(50).local_keys();
    let d2 = datagram::gzip_wrap(
        PROTOCOL_DATAGRAM2,
        0,
        0,
        &datagram::datagram2(&other, &me, b"two"),
    );
    let d3 = datagram::gzip_wrap(
        PROTOCOL_DATAGRAM3,
        0,
        0,
        &datagram::datagram3(&[0x66; 32], b"three"),
    );
    let wrong = datagram::gzip_wrap(
        PROTOCOL_DATAGRAM2,
        0,
        0,
        &datagram::datagram2(&other, &[0x77; 32], b"for someone else"),
    );
    for p in [d2, d3, wrong, b"not gzip".to_vec()] {
        h.feed(Input::Router(FromRouter::MessagePayload {
            session: h.session,
            message_id: 1,
            payload: p,
        }));
    }
    assert_eq!(
        h.take_events(),
        vec![
            Event::Datagram {
                id: 7,
                from: other.destination().ident_hash(),
                kind: Kind::D2,
                bytes: b"two".to_vec()
            },
            Event::Datagram {
                id: 7,
                from: [0x66; 32],
                kind: Kind::D3,
                bytes: b"three".to_vec()
            }
        ]
    );
    assert_eq!(h.core.stats.get("datagram_dropped"), Some(&2));
}

// TU12
#[test]
fn republished_after_midnight() {
    let mut h = H::new(Role::Lane { n: 1 });
    // 10 s before 00:00 UTC
    let midnight = (T0 / 86_400_000 + 1) * 86_400_000;
    h.now = midnight - 10_000;
    h.up();
    let before = h.core.last_published.expect("published");
    assert_eq!(h.core.next_deadline(), Some(midnight + MIDNIGHT_DELAY_MS));
    h.tick_at(midnight + MIDNIGHT_DELAY_MS);
    let after = h.handed_over().expect("republished in the new day");
    assert!(u64::from(after) * 1000 >= midnight && after > before);
}

// TU13
#[test]
fn close_and_timeouts() {
    // CreateSession refused (a duplicate while the router ends the old one):
    // reconnect with backoff
    let mut h = H::new(Role::Enrollment);
    h.tick_at(T0);
    h.feed(Input::Connected { router_date_ms: T0 });
    h.feed(Input::Router(FromRouter::SessionStatus {
        session: 0xFFFF,
        status: session_status::INVALID,
    }));
    assert_eq!(h.core.next_deadline(), Some(T0 + RECONNECT_MIN_MS));
    // no answer to CreateSession: lost after the timeout
    h.tick_at(T0 + RECONNECT_MIN_MS);
    h.feed(Input::Connected {
        router_date_ms: h.now,
    });
    h.take_i2cp();
    h.tick_at(h.now + CREATE_TIMEOUT_MS);
    assert_eq!(h.core.stats.get("create_timeout"), Some(&1));
    // a send before the first session waits for it (A1)
    let mut h = H::new(Role::Enrollment);
    let r = remote(20);
    h.act(Action::SetCredential {
        id: 7,
        remote: r.clone(),
        key: Zeroizing::new([5; 32]),
    });
    h.send(r.hash(), Kind::D3, b"x");
    assert!(
        h.take_i2cp().is_empty() && h.ctl.is_empty(),
        "both wait for the session"
    );
    // up() answers the queued keyring.set; the send follows it
    h.up();
    assert!(h.core.creds.contains_key(&r.hash()));
    assert_eq!(
        h.core.stats.get("lookups"),
        Some(&1),
        "then the send's lookup"
    );
    // A2: DestroySession, E5 down, closed; nothing after it
    h.act(Action::CloseDestination { id: 7 });
    assert!(h.closed);
    assert!(
        h.take_i2cp()
            .iter()
            .any(|m| matches!(m, ToRouter::DestroySession { .. }))
    );
    assert!(
        h.take_events()
            .contains(&Event::DestinationState { id: 7, up: false })
    );
    h.send(r.hash(), Kind::D3, b"x");
    assert_eq!(
        refusals(&h.take_events()),
        vec![(ActionKind::A7, None, Refusal::UnknownId)]
    );
}

/// TU16: A2 while the router is away, or has never been there. What waits for it
/// is given up, and the Destination ends at once: the router may not come back.
#[test]
fn a2_does_not_wait_for_the_router() {
    for lost in [false, true] {
        let mut h = H::new(Role::Lane { n: 1 });
        if lost {
            h.connect();
            h.feed(Input::Lost);
        }
        h.act(Action::SetAllowlist {
            id: 7,
            version: 1,
            statics: vec![[9; 32]],
        });
        h.act(Action::SetCredential {
            id: 7,
            remote: remote(20),
            key: Zeroizing::new([5; 32]),
        });
        h.send(remote(20).hash(), Kind::D3, b"x");
        assert!(!h.closed && !h.core.queue.is_empty());
        h.act(Action::CloseDestination { id: 7 });
        assert!(h.closed && h.core.queue.is_empty(), "lost {lost}");
        assert!(h.core.creds.is_empty());
    }
}

fn refused_remotes(ev: &[Event]) -> Vec<(ActionKind, Refusal, Option<DestHash>)> {
    ev.iter()
        .filter_map(|e| match e {
            Event::Refused {
                action,
                reason,
                remote,
                ..
            } => Some((*action, reason.clone(), *remote)),
            _ => None,
        })
        .collect()
}

// TU14: E8 names the remote of a refused A5, A6 or A7, none for A3 and A4
#[test]
fn remote_in_refusals() {
    let mut h = H::new(Role::Lane { n: 1 });
    h.up();
    // A5: refused by its content
    let mut none = remote(20);
    none.statics = vec![EncKey {
        enc_type: 0,
        key: [1; 32],
    }];
    let mut many = remote(21);
    many.statics = (0..=MAX_CREDENTIAL_STATICS as u8)
        .map(|b| EncKey {
            enc_type: ENC_TYPE_X25519,
            key: client(b + 1),
        })
        .collect();
    for (r, want) in [
        (none.clone(), Refusal::NoX25519Key),
        (many.clone(), Refusal::TooManyKeys),
    ] {
        let hash = r.hash();
        h.act(Action::SetCredential {
            id: 7,
            remote: r,
            key: Zeroizing::new([5; 32]),
        });
        assert_eq!(
            refused_remotes(&h.take_events()),
            vec![(ActionKind::A5, want, Some(hash))]
        );
    }
    // A5: refused by the router
    let r = remote(22);
    h.act(Action::SetCredential {
        id: 7,
        remote: r.clone(),
        key: Zeroizing::new([5; 32]),
    });
    h.answer(CtlAnswer::Refused("unknown_destination".into()));
    assert_eq!(
        refused_remotes(&h.take_events()),
        vec![(
            ActionKind::A5,
            Refusal::Control("unknown_destination".into()),
            Some(r.hash())
        )]
    );
    // A6: refused by the router
    h.cred(&r);
    h.act(Action::ClearCredential {
        id: 7,
        remote_hash: r.hash(),
    });
    h.answer(CtlAnswer::Refused("keyring".into()));
    assert_eq!(
        refused_remotes(&h.take_events()),
        vec![(
            ActionKind::A6,
            Refusal::Control("keyring".into()),
            Some(r.hash())
        )]
    );
    // A3 and A4: no remote
    h.act(Action::SetClients {
        id: 7,
        version: 1,
        keys: (1..=MAX_CLIENT_KEYS as u8 + 1).map(client).collect(),
    });
    h.act(Action::SetAllowlist {
        id: 7,
        version: 1,
        statics: vec![client(5)],
    });
    h.answer(CtlAnswer::Refused("allowlist".into()));
    assert_eq!(
        refused_remotes(&h.take_events()),
        vec![
            (ActionKind::A3, Refusal::TooManyKeys, None),
            (ActionKind::A4, Refusal::Control("allowlist".into()), None)
        ]
    );
    // A7: too large, unknown remote, then on a closed Destination
    let stranger = remote(40);
    h.send(r.hash(), Kind::D2, &vec![0; MAX_DATAGRAM + 1]);
    h.send(stranger.hash(), Kind::D2, b"x");
    h.act(Action::CloseDestination { id: 7 });
    h.take_events();
    h.send(r.hash(), Kind::D2, b"x");
    let got = refused_remotes(&h.events);
    assert_eq!(
        got,
        vec![(ActionKind::A7, Refusal::UnknownId, Some(r.hash()))],
        "after A2"
    );
}

// TU15: the router no longer knows a session that stands: it is opened again,
// and what was asked is done; once a minute, then it is refused
#[test]
fn a_session_the_router_does_not_know() {
    let unknown = || CtlAnswer::Refused("unknown_dest".into());
    let mut h = H::new(Role::Lane { n: 1 });
    let r = remote(20);
    h.up();
    h.cred(&r);
    h.take_events();
    // a revocation
    h.act(Action::ClearCredential {
        id: 7,
        remote_hash: r.hash(),
    });
    let gone = h.disconnects;
    assert!(matches!(h.answer(unknown()), CtlOp::KeyringRemove { .. }));
    assert_eq!(h.disconnects, gone + 1);
    assert_eq!(
        h.take_events(),
        vec![Event::DestinationState { id: 7, up: false }],
        "down, and no refusal"
    );
    h.now += 2 * RECONNECT_MIN_MS;
    h.connect(); // sets the credentials there are, this one too
    let op = h.answer(CtlAnswer::KeyringRemoved {
        removed: true,
        before: 1,
        after: 0,
    });
    assert!(matches!(op, CtlOp::KeyringRemove { .. }), "again: {op:?}");
    assert!(h.take_events().iter().any(
        |e| matches!(e, Event::CredentialCleared { remote_hash, .. } if *remote_hash == r.hash())
    ));
    // it still does not know it: refused now, the session stays
    h.cred(&remote(21));
    h.take_events();
    let gone = h.disconnects;
    let clear = Action::ClearCredential {
        id: 7,
        remote_hash: remote(21).hash(),
    };
    h.act(clear.clone());
    h.answer(unknown());
    assert_eq!(
        refused_remotes(&h.take_events()),
        vec![(
            ActionKind::A6,
            Refusal::Control("unknown_dest".into()),
            Some(remote(21).hash())
        )]
    );
    assert_eq!(h.disconnects, gone);
    // a minute after the first time: opened again
    h.now += UNKNOWN_DEST_MS;
    h.act(clear);
    h.answer(unknown());
    assert_eq!(h.disconnects, gone + 1);
    assert_eq!(h.core.stats.get("session_unknown"), Some(&2));
    // any other refusal is one
    h.take_events();
    h.now += 4 * RECONNECT_MIN_MS;
    h.connect();
    h.answer(CtlAnswer::Refused("keyring".into()));
    assert_eq!(refused_remotes(&h.take_events()).len(), 1);
}
