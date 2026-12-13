//! E0-5 (no Nostr routing, no URLs; a scenario of its own on top of the
//! checks every other E-0 test runs) and E0-6 (sizes for 2/32/100).
//! Criteria: docs/plans/e0-test-matrix.md.

mod support;

use std::time::Instant;

use inim_mls::cgka_traits::engine::{CgkaEngine, CreateGroupRequest, SendIntent, SendResult};
use support::{Net, Outbox, assert_no_nostr_routing, assert_no_urls, bus_blobs};

/// I2CP payload limit [M: F-9].
const I2CP_MAX: usize = 62_686;

#[test]
fn e0_5_no_nostr_routing_or_urls() {
    let mut net = Net::new(&["alice", "bob", "carol"]);
    let mut blobs = Vec::new();
    for p in ["alice", "bob", "carol"] {
        let kp = net.p(p).h().engine.fresh_key_package().expect("kp");
        blobs.push((format!("{p}'s KeyPackage"), kp.bytes));
    }
    let gid = net.found("alice", &["bob"], &[]);
    let kp = net.p("carol").h().engine.fresh_key_package().expect("kp");
    net.with("alice", |h, now, out| {
        h.commit(
            &gid,
            SendIntent::Invite {
                group_id: gid.clone(),
                key_packages: vec![kp],
                initial_admins: vec![],
            },
            now,
            out,
        )
    })
    .expect("invite");
    net.settle(&gid);
    net.say("carol", &gid, 10, "hi");
    net.with("alice", |h, now, out| {
        h.commit(
            &gid,
            SendIntent::UpdateGroupData {
                group_id: gid.clone(),
                name: Some("renamed".into()),
                description: Some("no urls here".into()),
            },
            now,
            out,
        )
    })
    .expect("rename");
    net.settle(&gid);
    let mut present = Vec::new();
    for p in ["alice", "bob", "carol"] {
        present = assert_no_nostr_routing(&mut net, p, &gid);
    }
    blobs.extend(bus_blobs(&net));
    assert_no_urls(&blobs);
    support::report(&format!(
        "E0-5 components present: {present:?}; scanned {} blobs (KeyPackages, Welcomes, commits, messages)",
        blobs.len()
    ));
}

#[test]
fn e0_6_welcome_sizes() {
    for n in [2usize, 32, 100] {
        // The founder runs as INIM does (encrypted file-backed engine DB);
        // invitees only produce KeyPackages, so they run on in-memory storage.
        let t0 = Instant::now();
        let mut net = Net::new(&["founder"]);
        // Each fresh engine database takes ~1.6 s to create: MDK enables
        // SQLCipher's process-global memory security (mlock and wipe of all
        // SQLite memory, one global mutex), so this stays serial.
        let mut kps = Vec::new();
        for i in 1..n {
            let storage =
                inim_mls::storage_sqlite::SqliteAccountStorage::in_memory().expect("storage");
            let mut engine =
                inim_mls::build_engine(storage, &support::key_of(&format!("nostr/m{i}")), None)
                    .expect("engine");
            kps.push(engine.fresh_key_package().expect("kp"));
        }
        let kp_size = kps.iter().map(|k| k.bytes.len()).max().unwrap_or(0);
        let refs = ["founder"];
        let kp_ms = t0.elapsed().as_millis();
        let t = Instant::now();
        let gid = net
            .with(refs[0], |h, _now, out: &mut Outbox| {
                h.create_group(
                    CreateGroupRequest {
                        name: "size".into(),
                        description: String::new(),
                        members: kps,
                        required_features: vec![],
                        app_components: vec![],
                        initial_admins: vec![],
                    },
                    out,
                )
            })
            .expect("create");
        let create_ms = t.elapsed().as_millis();
        let welcomes: Vec<usize> = net.queue.iter().map(|f| f.msg.payload.len()).collect();
        let welcome_max = welcomes.iter().copied().max().unwrap_or(0);
        let welcome_total: usize = welcomes.iter().sum();
        assert_eq!(welcomes.len(), n - 1, "one Welcome per invitee");
        assert_no_nostr_routing(&mut net, refs[0], &gid);
        net.take();

        // A 10-byte chat message in the founding epoch.
        let now = net.now();
        let mut out = Outbox::default();
        let t_app = Instant::now();
        net.p(refs[0])
            .h()
            .send_app(&gid, 1, "0123456789", now, &mut out)
            .expect("app");
        let app_ms = t_app.elapsed().as_millis();
        let app = out.0.first().map_or(0, |f| f.msg.payload.len());

        // One more member: an invite commit and its Welcome.
        let mut extra = inim_mls::build_engine(
            inim_mls::storage_sqlite::SqliteAccountStorage::in_memory().expect("storage"),
            &support::key_of("nostr/extra"),
            None,
        )
        .expect("engine");
        let kp = extra.fresh_key_package().expect("kp");
        let t = Instant::now();
        let r = net
            .p(refs[0])
            .h()
            .engine
            .send(SendIntent::Invite {
                group_id: gid.clone(),
                key_packages: vec![kp],
                initial_admins: vec![],
            })
            .expect("invite");
        let invite_ms = t.elapsed().as_millis();
        let SendResult::GroupEvolution { msg, welcomes, .. } = r else {
            panic!("invite gave {r:?}")
        };
        let commit = msg.payload.len();
        let welcome_new = welcomes
            .iter()
            .map(|w| w.payload.ciphertext.len())
            .max()
            .unwrap_or(0);

        support::report(&format!(
            "E0-6 n={n}: KeyPackage {kp_size} B; founding Welcome max {welcome_max} B (total {welcome_total} B, {} Welcomes) in {create_ms} ms; \
             10-byte message {app} B; invite-one commit {commit} B, its Welcome {welcome_new} B in {invite_ms} ms; I2CP limit {I2CP_MAX} B: Welcome {}, commit {}; setup {kp_ms} ms, message send {app_ms} ms",
            n - 1,
            if welcome_max.max(welcome_new) <= I2CP_MAX {
                "fits"
            } else {
                "NEEDS FRAGMENTATION"
            },
            if commit <= I2CP_MAX {
                "fits"
            } else {
                "NEEDS FRAGMENTATION"
            },
        ));
    }
}
