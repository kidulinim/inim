//! The stand job's check of `inim-els` against i2pd's own code with fresh
//! keys and fresh randomness (Phase 4 WP2, rows W6 and W7 of
//! docs/plans/p4-test-matrix.md). Ignored unless run by `p4-stand.sh`:
//!   ELS_CHECK=<els-check binary> E1_KEYHELPER=<e1-keyhelper binary> \
//!   cargo test -p inim-els --test live -- --ignored --nocapture
//! 1. `gen-els-vectors.sh` makes a new vector set; every check of the
//!    committed vectors runs on it (byte equality with i2pd included).
//! 2. A LeaseSet built by `inim_els::build` with the OS's randomness, the
//!    current time and 3 leases is opened by i2pd's client path with every
//!    client key and refused for a stranger, and passes the fork's F-12 check
//!    with the session key (store hash equal).

mod common;

use std::process::Command;

use inim_els::{Input, LEASESET_LEN, OsRandom, T_BUCKET, build};
use inim_i2cp::LocalKeys;
use inim_i2cp::keys::{x25519_generate, x25519_public};
use inim_i2cp::msg::Lease;

fn tool(var: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| panic!("{var} is not set (run by crates/ci/p4-stand.sh)"))
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().expect("run");
    assert!(
        out.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8")
}

#[test]
#[ignore = "needs the fork's libi2pd tools; run by p4-stand.sh"]
fn live_against_i2pd() {
    let chk = tool("ELS_CHECK");
    let kh = tool("E1_KEYHELPER");
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/vectors/gen-els-vectors.sh"
    );
    let text = run(Command::new("bash").args([script, &chk, &kh]));
    common::check(&text);
    println!("W6 fresh vectors: blinding 3 days, 2 LeaseSets byte-equal with i2pd");

    let dir = std::env::temp_dir().join(format!("inim-els-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let kf = dir.join("k.keys");
    run(Command::new(&kh).arg("gen").arg(&kf));
    let keys = LocalKeys::from_i2pd_keys(&std::fs::read(&kf).expect("keys")).expect("keys file");
    let ls_priv = x25519_generate().expect("rng");
    let privs: Vec<_> = (0..5).map(|_| x25519_generate().expect("rng")).collect();
    let clients: Vec<[u8; 32]> = privs.iter().map(|p| x25519_public(p)).collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let leases: Vec<Lease> = (0..5u32)
        .map(|i| Lease {
            gateway: [i as u8 + 1; 32],
            tunnel_id: 100 + i,
            end_ms: (now + 540 + u64::from(i) * 7) * 1000,
        })
        .collect();
    let published = u32::try_from(now).expect("2106");
    let b = build(
        &Input {
            keys: &keys,
            ls_private: &ls_priv,
            leases: &leases,
            clients: &clients,
            published,
            last_published: None,
        },
        &mut OsRandom,
    )
    .expect("build");
    assert_eq!(b.leaseset.len(), LEASESET_LEN + 1);
    assert_eq!((b.leases, b.dummies), (3, T_BUCKET - 3 - 5 - 1));
    let els = hex::encode(&b.leaseset);
    let kfs = kf.to_str().expect("path");
    let mut opened = 0;
    for p in privs.iter().map(|p| &**p).chain(std::iter::once(&*ls_priv)) {
        let o = common::vectors(&run(Command::new(&chk).args([
            "open",
            kfs,
            &els,
            &hex::encode(p),
        ])));
        assert_eq!(o["valid"], "1", "i2pd opens it with an authorised key");
        let ours = inim_els::layers::open(&b.leaseset, &keys.destination().signing_key(), p)
            .expect("open");
        assert_eq!(
            o["inner"],
            hex::encode(&ours.inner),
            "i2pd reads the same inner LeaseSet2"
        );
        opened += 1;
    }
    let stranger = x25519_generate().expect("rng");
    let o = common::vectors(&run(Command::new(&chk).args([
        "open",
        kfs,
        &els,
        &hex::encode(*stranger),
    ])));
    assert_eq!(o["valid"], "0", "i2pd refuses a stranger");
    let f = common::vectors(&run(Command::new(&chk).args([
        "f12",
        kfs,
        &els,
        &hex::encode(*ls_priv),
    ])));
    assert_eq!(
        (f["accepted"].as_str(), f["error"].as_str()),
        ("1", "-"),
        "the fork's F-12 check"
    );
    assert_eq!(f["store_hash"], hex::encode(b.store_hash));
    let _ = std::fs::remove_dir_all(&dir);
    println!(
        "W7 Rust-built LeaseSet ({} bytes, T={T_BUCKET}): i2pd opened it with {opened} keys, refused a stranger, F-12 accepted",
        b.leaseset.len() - 1
    );
}
