//! E0-2 (1:1, group, identity binding) and E0-5 (no Nostr routing, no URLs).
//! Criteria: docs/plans/e0-test-matrix.md.

mod support;

use inim_mls::cgka_traits::engine::{CgkaEngine, GroupEvent, SendIntent};
use support::{Net, assert_no_nostr_routing, assert_no_urls, bus_blobs};

#[test]
fn e0_2a_one_to_one() {
    let mut net = Net::new(&["alice", "bob"]);
    let gid = net.found("alice", &["bob"], &[]);
    assert!(
        net.p("bob")
            .events
            .iter()
            .any(|e| matches!(e, GroupEvent::GroupJoined { .. })),
        "bob joined"
    );
    for i in 0..3u64 {
        net.say("alice", &gid, 100 + i, &format!("a{i}"));
        net.say("bob", &gid, 200 + i, &format!("b{i}"));
        net.deliver_all();
    }
    net.settle(&gid);
    let alice_hex = hex::encode(net.id("alice").as_slice());
    let bob_hex = hex::encode(net.id("bob").as_slice());
    for (author, text) in net.p("bob").projected.values() {
        assert_eq!(author, &alice_hex, "{text} attributed to alice");
    }
    for (author, _) in net.p("alice").projected.values() {
        assert_eq!(author, &bob_hex);
    }
    let mut bob_has: Vec<_> = net.p("bob").contents();
    bob_has.sort();
    assert_eq!(bob_has, ["a0", "a1", "a2"]);
    let mut alice_has: Vec<_> = net.p("alice").contents();
    alice_has.sort();
    assert_eq!(alice_has, ["b0", "b1", "b2"]);
    for p in ["alice", "bob"] {
        assert!(
            net.p(p).sink_calls.values().all(|n| *n == 1),
            "{p}: each message projected once"
        );
    }
    assert_eq!(net.epoch("alice", &gid), net.epoch("bob", &gid));
    assert_eq!(net.exporter("alice", &gid), net.exporter("bob", &gid));

    // Engine databases are SQLCipher files bound to the profile root key.
    for p in ["alice", "bob"] {
        let db = net.p(p).db.clone();
        let head = std::fs::read(&db).expect("db file");
        assert_ne!(
            &head[..16],
            b"SQLite format 3\0",
            "{p}: engine DB is not plaintext"
        );
        assert!(
            inim_mls::open_engine_storage(&db, &support::key_of("another root")).is_err(),
            "{p}: engine DB opens only with its own key"
        );
    }

    let present = assert_no_nostr_routing(&mut net, "alice", &gid);
    assert_no_nostr_routing(&mut net, "bob", &gid);
    assert_no_urls(&bus_blobs(&net));
    support::report(&format!(
        "E0-2a components present: {present:?}; epoch {}",
        net.epoch("alice", &gid)
    ));
}

#[test]
fn e0_2b_group_invite_remove() {
    let mut net = Net::new(&["alice", "bob", "carol"]);
    let gid = net.found("alice", &["bob"], &[]);
    let carol_kp = net.p("carol").h().engine.fresh_key_package().expect("kp");
    let commit = net
        .with("alice", |h, now, out| {
            h.commit(
                &gid,
                SendIntent::Invite {
                    group_id: gid.clone(),
                    key_packages: vec![carol_kp],
                    initial_admins: vec![],
                },
                now,
                out,
            )
        })
        .expect("invite");
    assert!(commit.is_some(), "invite produced a commit");
    // H1/H2: before Bob ACKs the commit, no Welcome is on the bus.
    assert!(
        net.queue.iter().all(|f| !matches!(
            f.msg.envelope,
            inim_mls::cgka_traits::transport::TransportEnvelope::Welcome { .. }
        )),
        "Welcome released only after confirmation"
    );
    net.settle(&gid);
    assert!(
        net.p("carol")
            .events
            .iter()
            .any(|e| matches!(e, GroupEvent::GroupJoined { .. })),
        "carol joined"
    );
    let all = {
        let mut v = vec![net.id("alice"), net.id("bob"), net.id("carol")];
        v.sort_by(|a, b| a.as_slice().cmp(b.as_slice()));
        v
    };
    for p in ["alice", "bob", "carol"] {
        assert_eq!(net.members(p, &gid), all, "{p}: roster");
    }
    for (i, p) in ["alice", "bob", "carol"].iter().enumerate() {
        net.say(p, &gid, 300 + i as u64, &format!("hello from {p}"));
    }
    net.settle(&gid);
    for p in ["alice", "bob", "carol"] {
        for q in ["alice", "bob", "carol"] {
            if p != q {
                assert!(
                    net.p(p).has(&format!("hello from {q}")),
                    "{p} got {q}'s message"
                );
            }
        }
    }

    // Remove Carol.
    let carol = net.id("carol");
    net.with("alice", |h, now, out| {
        h.commit(
            &gid,
            SendIntent::RemoveMembers {
                group_id: gid.clone(),
                members: vec![carol.clone()],
            },
            now,
            out,
        )
    })
    .expect("remove");
    // Carol is a recipient of the removal commit (she must learn it).
    net.settle(&gid);
    assert!(
        net.p("carol").events.iter().any(|e| matches!(
            e,
            GroupEvent::LocalGroupCopyTerminated {
                voluntary: false,
                ..
            }
        )),
        "carol learns her removal: {:?}",
        net.p("carol").events
    );
    let mut ab = vec![net.id("alice"), net.id("bob")];
    ab.sort_by(|a, b| a.as_slice().cmp(b.as_slice()));
    assert_eq!(net.members("alice", &gid), ab);
    assert_eq!(net.members("bob", &gid), ab);

    // Alice's next message: Bob reads it; a copy forced to Carol does not.
    net.say("alice", &gid, 400, "after removal");
    let frames = net.take();
    let to_bob = frames
        .iter()
        .find(|f| f.to == net.id("bob"))
        .expect("frame to bob")
        .clone();
    assert!(
        frames.iter().all(|f| f.to != carol),
        "carol is no longer a recipient"
    );
    let mut forced = to_bob.clone();
    forced.to = carol.clone();
    let carol_view = net.deliver(forced);
    net.deliver(to_bob);
    net.settle(&gid);
    assert!(net.p("bob").has("after removal"));
    assert!(
        !net.p("carol").has("after removal"),
        "removed member cannot read the next epoch"
    );
    support::report(&format!(
        "E0-2b carol's outcome for the post-removal message: {carol_view:?}"
    ));
    for p in ["alice", "bob"] {
        assert_no_nostr_routing(&mut net, p, &gid);
    }
    assert_no_urls(&bus_blobs(&net));
}

#[test]
fn e0_2c_identity_binding() {
    let mut net = Net::new(&["alice", "bob"]);
    let gid = net.found("alice", &["bob"], &[]);
    for p in ["alice", "bob"] {
        let members = net.members(p, &gid);
        for q in ["alice", "bob"] {
            let nostr = net.p(q).nostr.clone();
            let signer = inim_mls::NostrProofSigner::new(&nostr).expect("signer");
            assert!(
                members.contains(&signer.member_id()),
                "{p}'s roster binds {q}'s x-only key"
            );
        }
    }
    // npub ↔ member id: the member id is the 32-byte x-only key.
    assert_eq!(net.id("alice").as_slice().len(), 32);

    // A signer refuses a proof request for another account. The request is
    // built from a fresh KeyPackage flow; here: sign with bob's signer what
    // alice's engine asks for alice.
    use inim_mls::cgka_engine::account_identity_proof::AccountIdentityProofSigner;
    let bob_nostr = net.p("bob").nostr.clone();
    let bob_signer = inim_mls::NostrProofSigner::new(&bob_nostr).expect("signer");
    use inim_mls::cgka_engine::account_identity_proof::AccountIdentityProofRequest;
    use openmls_traits::types::{Ciphersuite, SignatureScheme};
    let request = |account: &[u8]| {
        AccountIdentityProofRequest::current(
            account.to_vec(),
            vec![7u8; 32],
            Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519,
            SignatureScheme::ED25519,
            1_765_000_000,
        )
    };
    assert!(
        bob_signer
            .sign_account_identity_proof(&request(net.id("alice").as_slice()))
            .is_err()
    );
    let sig = bob_signer
        .sign_account_identity_proof(&request(net.id("bob").as_slice()))
        .expect("own account");
    assert_eq!(sig.len(), 64);
}
