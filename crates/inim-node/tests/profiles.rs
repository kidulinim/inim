//! Profiles (spec §5.4, p3-binding §8; = §15.1 "Profiles"): F1 validation,
//! F2 distribution, F3 display, F4 import. AC-P3-D09.
mod support;

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::profile::{
    self, INIM_APP_KIND, LabelSource, MAX_PROFILE_EVENT, PROFILE_D_TAG, ProfileFields,
    ProfileRefusal, fingerprint,
};
use inim_node::sim::{SimNet, key_of};
use inim_node::{NodeError, Npub};
use k256::schnorr::SigningKey;
use support::*;

fn key(name: &str) -> SigningKey {
    SigningKey::from_slice(key_of(&format!("nostr/{name}")).expose()).expect("key")
}

fn npub_of(k: &SigningKey) -> Npub {
    k.verifying_key().to_bytes().into()
}

fn named(name: &str) -> ProfileFields {
    ProfileFields {
        name: Some(name.into()),
        ..ProfileFields::default()
    }
}

/// A kind-0 event with arbitrary content (for malformed cases).
fn signed_raw(k: &SigningKey, content: &str, created_at: u64) -> String {
    use nostr::prelude::{Kind, PublicKey, Signature, Timestamp, UnsignedEvent};
    let pk = PublicKey::from_slice(&k.verifying_key().to_bytes()).expect("pk");
    let u = UnsignedEvent::new(
        pk,
        Timestamp::from_secs(created_at),
        Kind::Metadata,
        [],
        content,
    );
    let id = u.compute_id();
    let sig = k.sign_raw(id.as_bytes(), &[7u8; 32]).expect("sign");
    u.add_signature(Signature::from_slice(&sig.to_bytes()).expect("sig"))
        .expect("event")
        .try_as_json()
        .expect("json")
}

fn profile_event(author: &Npub, json: &str, created_at: u64) -> MarmotAppEvent {
    MarmotAppEvent::new(
        hex::encode(author),
        created_at,
        INIM_APP_KIND,
        vec![vec!["d".into(), PROFILE_D_TAG.into()]],
        json.to_owned(),
    )
}

#[test]
fn f1_validation() {
    let alice = key("alice");
    let a = npub_of(&alice);
    let t = 1_800_000_000;
    // Unit level.
    let good = profile::sign(&alice, &named("Alice"), t, &[1; 32]).expect("sign");
    assert!(profile::verify(&good, &a).is_ok());
    let mut bad_sig = good.clone();
    let i = bad_sig.find("\"sig\":\"").expect("sig") + 7;
    let c = if &bad_sig[i..i + 1] == "0" { "1" } else { "0" };
    bad_sig.replace_range(i..i + 1, c);
    assert_eq!(
        profile::verify(&bad_sig, &a),
        Err(ProfileRefusal::BadSignature)
    );
    let bad_content = good.replace("Alice", "Alicf");
    assert_eq!(
        profile::verify(&bad_content, &a),
        Err(ProfileRefusal::BadSignature)
    );
    assert_eq!(
        profile::verify(&good, &npub_of(&key("bob"))),
        Err(ProfileRefusal::WrongAuthor)
    );
    let big = signed_raw(
        &alice,
        &format!("{{\"name\":\"A\",\"x\":\"{}\"}}", "y".repeat(2100)),
        t,
    );
    assert!(big.len() > MAX_PROFILE_EVENT);
    assert_eq!(profile::verify(&big, &a), Err(ProfileRefusal::TooLarge));
    let not_json = signed_raw(&alice, "hello", t);
    assert_eq!(
        profile::verify(&not_json, &a),
        Err(ProfileRefusal::ContentNotJson)
    );
    let extra = signed_raw(
        &alice,
        r#"{"name":"A","website":"x","picture":"y","automated":true}"#,
        t,
    );
    let p = profile::verify(&extra, &a).expect("extra fields dropped");
    assert_eq!(
        p.fields,
        ProfileFields {
            name: Some("A".into()),
            automated: Some(true),
            ..ProfileFields::default()
        }
    );
    let long = signed_raw(&alice, &format!("{{\"name\":\"{}\"}}", "n".repeat(65)), t);
    assert_eq!(
        profile::verify(&long, &a),
        Err(ProfileRefusal::FieldTooLong)
    );
    let long_about = signed_raw(&alice, &format!("{{\"about\":\"{}\"}}", "a".repeat(257)), t);
    assert_eq!(
        profile::verify(&long_about, &a),
        Err(ProfileRefusal::FieldTooLong)
    );
    assert!(profile::sign(&alice, &named(&"n".repeat(65)), t, &[1; 32]).is_err());

    // Through the binding: Bob keeps only the valid, newest one.
    let mut net = SimNet::new(&["alice", "bob"], 41).expect("net");
    let group = found(&mut net, "alice", &["bob"], &[]);
    let base = net.now / 1000;
    let carol = key("carol");
    let cases: Vec<(&str, String)> = vec![
        (
            "valid",
            profile::sign(&alice, &named("Alice"), base + 10, &[2; 32]).expect("s"),
        ),
        ("tampered signature", {
            let mut s = profile::sign(&alice, &named("Mallory"), base + 20, &[2; 32]).expect("s");
            let i = s.find("\"sig\":\"").expect("sig") + 8;
            let c = if &s[i..i + 1] == "0" { "1" } else { "0" };
            s.replace_range(i..i + 1, c);
            s
        }),
        (
            "another author",
            profile::sign(&carol, &named("Carol"), base + 30, &[2; 32]).expect("s"),
        ),
        (
            "too large",
            signed_raw(
                &alice,
                &format!("{{\"name\":\"B\",\"x\":\"{}\"}}", "y".repeat(2100)),
                base + 40,
            ),
        ),
        ("not JSON", signed_raw(&alice, "plain", base + 50)),
        (
            "equal created_at",
            profile::sign(&alice, &named("Same"), base + 10, &[3; 32]).expect("s"),
        ),
        (
            "older",
            profile::sign(&alice, &named("Old"), base + 5, &[3; 32]).expect("s"),
        ),
    ];
    for (i, (_, json)) in cases.iter().enumerate() {
        let ev = profile_event(&a, json, base + 100 + i as u64);
        net.call("alice", |n, now| n.send_app_event(&group, &ev, now))
            .expect("send");
    }
    assert!(net.settle(120_000).expect("settle"));
    let stored = net.n("bob").profile(&a).expect("db").expect("profile");
    assert_eq!(stored.fields.name.as_deref(), Some("Alice"));
    assert_eq!(stored.created_at, base + 10);
    let n = net.n("bob");
    let counts = [
        ("profile_bad_signature", n.stat("profile_bad_signature")),
        ("profile_wrong_author", n.stat("profile_wrong_author")),
        ("profile_too_large", n.stat("profile_too_large")),
        (
            "profile_content_not_json",
            n.stat("profile_content_not_json"),
        ),
        ("profile_not_newer", n.stat("profile_not_newer")),
    ];
    assert_eq!(counts.map(|(_, c)| c), [1, 1, 1, 1, 2], "{counts:?}");
    report(&format!(
        "F1 kind-0 validation: valid kept; tampered signature/content, wrong author, > {MAX_PROFILE_EVENT} B, non-JSON, over-long fields refused; extra fields dropped; at Bob over MLS {counts:?}"
    ));
    g0(&net, "f1");
}

#[test]
fn f2_distribution() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 42).expect("net");
    let (a, b, c) = (net.npub("alice"), net.npub("bob"), net.npub("carol"));
    net.call("alice", |n, now| n.set_profile(&named("Alice"), now))
        .expect("p");
    net.call("bob", |n, now| n.set_profile(&named("Bob"), now))
        .expect("p");
    // A 1:1: each side gets the other's profile once it is established.
    let one = found(&mut net, "alice", &["bob"], &[]);
    assert!(net.settle(120_000).expect("settle"));
    let name = |net: &mut SimNet, at: &str, of: &Npub| {
        net.n(at)
            .profile(of)
            .expect("db")
            .and_then(|p| p.fields.name)
    };
    assert_eq!(name(&mut net, "bob", &a).as_deref(), Some("Alice"));
    assert_eq!(name(&mut net, "alice", &b).as_deref(), Some("Bob"));
    // A change reaches the peer; a group gets it too.
    net.run_for(2_000).expect("run");
    net.call("alice", |n, now| n.set_profile(&named("Alice 2"), now))
        .expect("p");
    assert!(net.settle(120_000).expect("settle"));
    assert_eq!(name(&mut net, "bob", &a).as_deref(), Some("Alice 2"));
    let _g = found(&mut net, "alice", &["bob", "carol"], &[]);
    assert!(net.settle(120_000).expect("settle"));
    assert_eq!(name(&mut net, "carol", &a).as_deref(), Some("Alice 2"));
    assert_eq!(name(&mut net, "carol", &b).as_deref(), Some("Bob"));
    assert_eq!(name(&mut net, "alice", &c), None);
    // It survives a restart.
    let bi = net.idx("bob");
    net.restart(bi).expect("restart");
    assert_eq!(name(&mut net, "bob", &a).as_deref(), Some("Alice 2"));
    let _ = one;
    report(
        "F2 profiles sent after the 1:1 is established and on change, into groups; receivers keep the newest; kept across a restart",
    );
    g0(&net, "f2");
}

#[test]
fn f3_display() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 43).expect("net");
    let (b, c) = (net.npub("bob"), net.npub("carol"));
    net.call("bob", |n, now| n.set_profile(&named("Sam"), now))
        .expect("p");
    net.call("carol", |n, now| n.set_profile(&named("Sam"), now))
        .expect("p");
    let _g = found(&mut net, "alice", &["bob", "carol"], &[]);
    assert!(net.settle(120_000).expect("settle"));
    let lb = net.n("alice").label(&b).expect("label");
    let lc = net.n("alice").label(&c).expect("label");
    assert_eq!(lb.source, LabelSource::SelfDeclared);
    assert_eq!(
        lb.render(),
        format!("Sam (unverified) [{}]", fingerprint(&b))
    );
    assert_eq!(
        lc.render(),
        format!("Sam (unverified) [{}]", fingerprint(&c))
    );
    assert_ne!(
        lb.render(),
        lc.render(),
        "same name, told apart by fingerprint"
    );
    assert_eq!(fingerprint(&b).len(), 9);
    net.call("alice", |n, now| n.set_petname(&b, "Sam from work", now))
        .expect("petname");
    let lb = net.n("alice").label(&b).expect("label");
    assert_eq!(lb.source, LabelSource::Petname);
    assert_eq!(lb.render(), "Sam from work");
    let stranger: Npub = [9u8; 32];
    assert_eq!(
        net.n("alice").label(&stranger).expect("label").source,
        LabelSource::None
    );
    report(&format!(
        "F3 display: petname wins; self-declared \"Sam\" shown unverified with fingerprints [{}] / [{}]",
        fingerprint(&b),
        fingerprint(&c)
    ));
}

#[test]
fn f4_import() {
    let mut net = SimNet::new(&["alice", "bob"], 44).expect("net");
    let a = net.npub("alice");
    let alice = key("alice");
    let t = net.now / 1000 + 100;
    let pasted = signed_raw(
        &alice,
        r#"{"name":"Imported","about":"from elsewhere","lud16":"x@y"}"#,
        t,
    );
    net.call("alice", |n, now| n.import_profile(&pasted, now))
        .expect("import");
    let p = net.n("alice").profile(&a).expect("db").expect("profile");
    assert_eq!(p.event_json, pasted, "kept with the original signature");
    assert_eq!(p.fields.name.as_deref(), Some("Imported"));
    assert_eq!(p.fields.about.as_deref(), Some("from elsewhere"));
    // Editing re-signs.
    net.run_for(200_000).expect("run");
    let fields = ProfileFields {
        about: Some("edited".into()),
        ..p.fields.clone()
    };
    net.call("alice", |n, now| n.set_profile(&fields, now))
        .expect("edit");
    let e = net.n("alice").profile(&a).expect("db").expect("profile");
    assert_ne!(e.event_json, pasted);
    assert!(e.created_at > p.created_at);
    assert!(profile::verify(&e.event_json, &a).is_ok());
    assert_eq!(e.fields.about.as_deref(), Some("edited"));
    // Someone else's kind 0 is refused.
    let other = profile::sign(&key("bob"), &named("Bob"), t + 500, &[5; 32]).expect("s");
    let r = net.call("alice", |n, now| n.import_profile(&other, now));
    assert!(
        matches!(r, Err(NodeError::Refused("profile_wrong_author"))),
        "{r:?}"
    );
    report(
        "F4 a pasted kind 0 of the own npub verified and kept with its signature; editing re-signs; another npub's refused",
    );
}
