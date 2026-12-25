//! The I2CP session options of a local Destination (ADR-025 "Session
//! options by role"; ADR-025 amendment item 2 for `inim.pinRemoteKeys`).

use std::collections::BTreeMap;

use inim_i2cp::base::b64_encode;
use inim_transport_api::Role;

/// Options INIM sets on every session; a configured extra option never
/// replaces them.
pub const ALWAYS: [(&str, &str); 3] = [
    // F-12 / Appendix B (patch 0020): only an Encrypted LeaseSet2 with
    // per-client DH authorisation, built by the core.
    ("inim.requireClientAuthLeaseSet", "true"),
    // F-9: the router proves the sender of every Datagram2/3.
    ("inim.requireDatagramSender", "true"),
    // Patch 0022: no session to a remote key outside its card's.
    ("inim.pinRemoteKeys", "true"),
];

/// Tunnels of an enrollment or link Destination ("1–2", ADR-025).
pub const LIGHT_TUNNELS: [(&str, &str); 2] =
    [("inbound.quantity", "2"), ("outbound.quantity", "2")];

/// The options of a session of `role`: the role's tunnel defaults, then
/// `extra` (the deployment's: tunnel lengths, explicit peers on the
/// stand), then INIM's own, which nothing replaces: [`ALWAYS`], on a public
/// link `inim.quietMove`, and, on a lane, the F-4 allowlist with `allow` as its first keys (so a session
/// created again after a router restart has its allowlist from its first
/// message, E-7).
pub fn session_options(
    role: &Role,
    extra: &BTreeMap<String, String>,
    allow: &[[u8; 32]],
) -> BTreeMap<String, String> {
    let mut o = BTreeMap::new();
    if role.light_tunnels() {
        for (k, v) in LIGHT_TUNNELS {
            o.insert(k.to_owned(), v.to_owned());
        }
    }
    for (k, v) in extra {
        if !k.starts_with("inim.") {
            o.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in ALWAYS {
        o.insert(k.to_owned(), v.to_owned());
    }
    if matches!(role, Role::Link { .. }) {
        // Patch 0035: anybody who has the link can look for its LeaseSet. When
        // the device comes into another network, the next one is there when it
        // was due anyway, and not earlier.
        o.insert("inim.quietMove".to_owned(), "true".to_owned());
    }
    if role.allowlist() {
        o.insert("inim.allowlist".to_owned(), "true".to_owned());
        for (i, k) in allow.iter().enumerate() {
            o.insert(format!("inim.allowlist.key.{i:03}"), b64_encode(k));
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_by_role() {
        let mut extra = BTreeMap::new();
        extra.insert("inbound.length".to_owned(), "2".to_owned());
        extra.insert("inim.pinRemoteKeys".to_owned(), "false".to_owned());
        extra.insert("inim.allowlist".to_owned(), "false".to_owned());
        let lane = session_options(&Role::Lane { n: 1 }, &extra, &[[1; 32], [2; 32]]);
        assert_eq!(
            lane["inim.pinRemoteKeys"], "true",
            "extra never replaces INIM's"
        );
        assert_eq!(lane["inim.requireClientAuthLeaseSet"], "true");
        assert_eq!(lane["inim.requireDatagramSender"], "true");
        assert_eq!(lane["inim.allowlist"], "true");
        assert_eq!(lane["inim.allowlist.key.000"], b64_encode(&[1; 32]));
        assert_eq!(lane["inim.allowlist.key.001"], b64_encode(&[2; 32]));
        assert_eq!(lane["inbound.length"], "2");
        assert!(!lane.contains_key("inbound.quantity"));
        assert!(!lane.contains_key("inim.quietMove"));
        for role in [Role::Enrollment, Role::Link { link_id: [0; 16] }] {
            let o = session_options(&role, &BTreeMap::new(), &[[1; 32]]);
            assert!(!o.contains_key("inim.allowlist"), "F-4 off");
            assert!(!o.keys().any(|k| k.starts_with("inim.allowlist.key")));
            assert_eq!(o["inbound.quantity"], "2");
            assert_eq!(o["outbound.quantity"], "2");
            assert_eq!(o["inim.pinRemoteKeys"], "true");
            assert_eq!(
                o.get("inim.quietMove").map(String::as_str),
                (role != Role::Enrollment).then_some("true")
            );
        }
    }
}
