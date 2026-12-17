//! Byte vectors from the stand's `e1-keyhelper` (i2pd's own encoders at the
//! pinned fork commit), made by `tests/vectors/gen-keyhelper-vectors.sh`.
//! The same checks run against a freshly built keyhelper in the stand job
//! (`tests/stand.rs`, `keyhelper_live`).

mod common;

use common::{check, vectors};
use inim_cbor::{Key, Value};
use inim_i2cp::control::Control;

#[test]
fn keyhelper_vectors() {
    check(include_str!("vectors/keyhelper.txt"));
}

/// The control client writes the same frames as the stand's `inimctl.py`.
#[tokio::test]
async fn control_frames_match_inimctl() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let v = vectors(include_str!("vectors/keyhelper.txt"));
    let (a, mut b) = tokio::io::duplex(1 << 16);
    let router = tokio::spawn(async move {
        let mut frames = Vec::new();
        for i in 0..5u64 {
            let mut h = [0u8; 4];
            b.read_exact(&mut h).await.expect("len");
            let mut body = vec![0u8; u32::from_be_bytes(h) as usize];
            b.read_exact(&mut body).await.expect("body");
            frames.push([&h[..], &body[..]].concat());
            let reply = if i == 0 {
                Value::map([
                    ("t", Value::text("hello")),
                    ("v", Value::Uint(1)),
                    ("impl", Value::text("i2pd-inim")),
                    ("ver", Value::text("2.61.0")),
                    ("ops", Value::Array(vec![])),
                ])
            } else {
                Value::map([
                    ("t", Value::text("res")),
                    ("id", Value::Uint(i)),
                    ("ok", Value::Bool(true)),
                    ("allowed", Value::Uint(2)),
                ])
            };
            let r = inim_cbor::encode(&reply).expect("enc");
            b.write_all(&(r.len() as u32).to_be_bytes())
                .await
                .expect("w");
            b.write_all(&r).await.expect("w");
        }
        frames
    });
    let d: [u8; 32] = core::array::from_fn(|i| i as u8 + 1);
    let k: [u8; 32] = core::array::from_fn(|i| i as u8 + 33);
    let mut c = Control::connect(a).await.expect("hello");
    c.keyring_set(&d, &k, &[7; 32], &[k])
        .await
        .expect("keyring.set");
    assert_eq!(c.allowlist_add(&d, &[k, d]).await.expect("add"), 2);
    c.subscribe(&d, &["ready", "session_up"])
        .await
        .expect("subscribe");
    let t = c
        .transit_set(false, 50, 100_000)
        .await
        .expect("transit.set");
    assert_eq!(t.get(&Key::from("allowed")), Some(&Value::Uint(2)));
    let frames = router.await.expect("join");
    for (f, name) in frames.iter().zip([
        "ctl_hello",
        "ctl_keyring_set",
        "ctl_allowlist_add",
        "ctl_subscribe",
        "ctl_transit_set",
    ]) {
        assert_eq!(hex::encode(f), v[name], "{name}");
    }
}
