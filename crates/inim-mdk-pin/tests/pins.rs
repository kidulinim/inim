//! ADR-001 pinning check. Criteria: docs/plans/p0-pins.md (rows P1–P6).

use mdk_core::prelude::*;
use mdk_memory_storage::MdkMemoryStorage;
use nostr::{EventBuilder, EventId, Keys, Kind, RelayUrl};

use inim_mdk_pin::{CIPHERSUITE_TAG, RELAY_PLACEHOLDER};

/// P1: Cargo.lock holds exactly the pinned versions, one of each.
#[test]
fn p1_lockfile_matches_pins() {
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock"))
        .expect("crates/Cargo.lock");
    let versions = |name: &str| -> Vec<String> {
        lock.split("[[package]]")
            .filter(|b| b.contains(&format!("\nname = \"{name}\"\n")))
            .filter_map(|b| {
                b.lines().find_map(|l| {
                    l.strip_prefix("version = \"")
                        .map(|v| v.trim_end_matches('"').to_owned())
                })
            })
            .collect()
    };
    let pins = [
        ("mdk-core", "0.8.0"),
        ("mdk-storage-traits", "0.8.0"),
        ("mdk-memory-storage", "0.8.0"),
        ("mdk-sqlite-storage", "0.8.0"),
        ("openmls", "0.8.3"),
        ("openmls_traits", "0.5.0"),
        ("openmls_rust_crypto", "0.5.1"),
        ("openmls_basic_credential", "0.5.0"),
        ("rusqlite", "0.37.0"),
        ("libsqlite3-sys", "0.35.0"),
    ];
    for (name, want) in pins {
        assert_eq!(versions(name), vec![want.to_owned()], "{name}");
    }
    let nostr = versions("nostr");
    assert_eq!(nostr.len(), 1, "one nostr version: {nostr:?}");
    assert!(nostr[0].starts_with("0.44."), "nostr line 0.44: {nostr:?}");
}

fn kp_event(keys: &Keys, mdk: &MDK<MdkMemoryStorage>, relays: Vec<RelayUrl>) -> nostr::Event {
    let d = mdk
        .create_key_package_for_event(&keys.public_key(), relays)
        .expect("key package");
    EventBuilder::new(Kind::Custom(30443), d.content)
        .tags(d.tags_30443)
        .build(keys.public_key())
        .sign_with_keys(keys)
        .expect("sign")
}

fn placeholder() -> RelayUrl {
    RelayUrl::parse(RELAY_PLACEHOLDER).expect("placeholder parses as a relay URL")
}

fn config(admins: Vec<nostr::PublicKey>, relays: Vec<RelayUrl>) -> NostrGroupConfigData {
    NostrGroupConfigData::new(
        "1:1".into(),
        String::new(),
        None,
        None,
        None,
        relays,
        admins,
    )
}

/// P2: the protocol constants the spec relies on (§4, §6.1).
#[test]
fn p2_marmot_constants() {
    assert_eq!(NostrGroupDataExtension::EXTENSION_TYPE, 0xF2EE);
    // MIP-01 extension v2 = Marmot MIP commit 0a827b7; v3 (387fe67, 2026-04-14,
    // disappearing messages) is not implemented by MDK 0.8.0.
    assert_eq!(NostrGroupDataExtension::CURRENT_VERSION, 2);
    let keys = Keys::generate();
    let mdk = MDK::new(MdkMemoryStorage::default());
    let ev = kp_event(&keys, &mdk, vec![placeholder()]);
    let suite = ev
        .tags
        .iter()
        .find(|t| t.as_slice().first().map(String::as_str) == Some("mls_ciphersuite"))
        .and_then(|t| t.as_slice().get(1).cloned());
    assert_eq!(suite.as_deref(), Some(CIPHERSUITE_TAG));
    // The KeyPackage parses back (kind 30443) and binds the npub (§5.2).
    let kp = mdk.parse_key_package(&ev).expect("parse 30443");
    assert_eq!(
        kp.leaf_node().credential().serialized_content(),
        keys.public_key().as_bytes()
    );
}

/// P3: 1:1 flow end to end with the placeholder relay (MLS content path of
/// spec §6.5 steps 5–6, without transport).
#[test]
fn p3_one_to_one_with_placeholder_relay() {
    let (alice, bob) = (Keys::generate(), Keys::generate());
    let (amdk, bmdk) = (
        MDK::new(MdkMemoryStorage::default()),
        MDK::new(MdkMemoryStorage::default()),
    );
    let bob_kp = kp_event(&bob, &bmdk, vec![placeholder()]);
    let created = amdk
        .create_group(
            &alice.public_key(),
            vec![bob_kp],
            config(
                vec![alice.public_key(), bob.public_key()],
                vec![placeholder()],
            ),
        )
        .expect("create group");
    let gid = created.group.mls_group_id.clone();
    let relays = amdk.get_relays(&gid).expect("relays");
    assert_eq!(
        relays
            .into_iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>(),
        vec![RELAY_PLACEHOLDER.to_owned()]
    );
    let welcome = created.welcome_rumors.first().expect("welcome").clone();
    let rumor = EventBuilder::new(Kind::Custom(9), "hello over I2P").build(alice.public_key());
    let msg = amdk.create_message(&gid, rumor, None).expect("message");
    assert_eq!(msg.kind, Kind::Custom(445));

    bmdk.process_welcome(&EventId::all_zeros(), &welcome)
        .expect("process welcome");
    let pending = bmdk.get_pending_welcomes(None).expect("pending");
    bmdk.accept_welcome(pending.first().expect("one welcome"))
        .expect("accept");
    bmdk.process_message(&msg).expect("process 445");
    let bgid = bmdk
        .get_groups()
        .expect("groups")
        .first()
        .expect("group")
        .mls_group_id
        .clone();
    let got = bmdk.get_messages(&bgid, None).expect("messages");
    assert_eq!(got.first().expect("one").content, "hello over I2P");
    assert_eq!(got.first().expect("one").pubkey, alice.public_key());
}

/// P4: spec §6.1 trap confirmed — MDK refuses an empty relay list, both in a
/// KeyPackage event and in a Welcome.
#[test]
fn p4_empty_relay_list_refused() {
    let (alice, bob) = (Keys::generate(), Keys::generate());
    let (amdk, bmdk) = (
        MDK::new(MdkMemoryStorage::default()),
        MDK::new(MdkMemoryStorage::default()),
    );
    let empty_kp = kp_event(&bob, &bmdk, vec![]);
    assert!(
        amdk.parse_key_package(&empty_kp).is_err(),
        "KeyPackage without relays must be refused"
    );
    assert!(
        amdk.create_group(
            &alice.public_key(),
            vec![empty_kp],
            config(vec![alice.public_key()], vec![placeholder()])
        )
        .is_err()
    );

    let bmdk2 = MDK::new(MdkMemoryStorage::default());
    let good_kp = kp_event(&bob, &bmdk2, vec![placeholder()]);
    // MDK 0.8.0 creates a group with an empty relay list; its Welcome is then
    // refused by the receiver (welcomes.rs: relays tag needs one URL).
    let created = amdk
        .create_group(
            &alice.public_key(),
            vec![good_kp],
            config(vec![alice.public_key()], vec![]),
        )
        .expect("MDK 0.8.0 accepts an empty relay list at group creation");
    let w = created.welcome_rumors.first().expect("welcome").clone();
    assert!(
        bmdk2.process_welcome(&EventId::all_zeros(), &w).is_err(),
        "Welcome without relays must be refused by the receiver"
    );
}

/// P5: mdk-sqlite-storage runs on SQLCipher (spec §4 [TV]); the INIM core
/// can open the same file with the same raw key (same SQLCipher build and
/// parameters), and the INIM tables do not collide with MDK's.
#[test]
fn p5_sqlcipher_interop_and_shared_file() {
    use inim_core::storage::{Storage, is_plaintext_sqlite};
    use mdk_sqlite_storage::{EncryptionConfig, MdkSqliteStorage};

    let d = tempfile::tempdir().expect("tmp");
    let path = d.path().join("shared.db");
    let key = inim_core::Key32::random().expect("rng");
    {
        let s = MdkSqliteStorage::new_with_key(&path, EncryptionConfig::new(*key.expose()))
            .expect("mdk sqlcipher");
        let mdk = MDK::new(s);
        let k = Keys::generate();
        // Writes OpenMLS key-package state through the SQLCipher storage.
        mdk.create_key_package_for_event(&k.public_key(), vec![placeholder()])
            .expect("kp in sqlite");
    }
    assert!(
        !is_plaintext_sqlite(&path).expect("header"),
        "MDK database must be encrypted"
    );

    let (s, rep) = Storage::open(&path, &key, false, 1).expect("INIM core opens MDK's file");
    assert_eq!(rep.migration.applied, vec![1]);
    let names: Vec<String> = s
        .conn()
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .expect("prep")
        .query_map([], |r| r.get(0))
        .expect("q")
        .collect::<Result<_, _>>()
        .expect("rows");
    for t in [
        "identity",
        "settings",
        "audit_log",
        "schema_migrations",
        "openmls_key_packages",
        "groups",
        "messages",
    ] {
        assert!(names.iter().any(|n| n == t), "table {t} missing: {names:?}");
    }
    // Positive evidence that MDK really wrote MLS state into this file.
    let kps: i64 = s
        .conn()
        .query_row("SELECT count(*) FROM openmls_key_packages", [], |r| {
            r.get(0)
        })
        .expect("count");
    assert!(kps >= 1, "MDK stored no key package");
    s.close().expect("close");
    MdkSqliteStorage::new_with_key(&path, EncryptionConfig::new(*key.expose()))
        .expect("MDK reopens after INIM migration");
    let wrong = [7u8; 32];
    assert!(MdkSqliteStorage::new_with_key(&path, EncryptionConfig::new(wrong)).is_err());
}
