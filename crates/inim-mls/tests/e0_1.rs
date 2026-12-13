//! E0-1: pins and dependency closure. Criteria: docs/plans/e0-test-matrix.md.

mod support;

use std::path::PathBuf;
use std::process::Command;

const MDK_SOURCE: &str = "git+https://github.com/marmot-protocol/mdk?tag=v0.23.0#64d29df981a28d20c9280ecf49edb779ec225d73";
const OPENMLS_REV: &str = "d8f4c85cd43e8ee62723e4ba1d28ec618dd90562";
const RUSQLITE_REV: &str = "0f1ab7393ae5d62d44a94a5a5107c00b23d4ed58";
const NOSTR_REV: &str = "4904ffb85f60178375a1dda659a61793f36f03b8";

#[derive(Debug)]
struct Pkg {
    name: String,
    version: String,
    source: Option<String>,
}

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace dir")
        .to_path_buf()
}

fn lock() -> Vec<Pkg> {
    let text = std::fs::read_to_string(workspace().join("Cargo.lock")).expect("Cargo.lock");
    let field = |block: &str, key: &str| -> Option<String> {
        block.lines().find_map(|l| {
            l.strip_prefix(&format!("{key} = \""))
                .and_then(|v| v.strip_suffix('"'))
                .map(str::to_owned)
        })
    };
    text.split("[[package]]")
        .skip(1)
        .map(|b| Pkg {
            name: field(b, "name").expect("name"),
            version: field(b, "version").expect("version"),
            source: field(b, "source"),
        })
        .collect()
}

#[test]
fn e0_1a_pins() {
    let pkgs = lock();
    let mdk: Vec<&Pkg> = pkgs
        .iter()
        .filter(|p| {
            p.source
                .as_deref()
                .is_some_and(|s| s.starts_with("git+https://github.com/marmot-protocol/mdk"))
        })
        .collect();
    for name in ["cgka-engine", "cgka-traits", "storage-sqlite"] {
        assert!(mdk.iter().any(|p| p.name == name), "{name} comes from MDK");
    }
    for p in &mdk {
        assert_eq!(
            p.source.as_deref(),
            Some(MDK_SOURCE),
            "{} pinned to the tag commit",
            p.name
        );
    }
    let one = |name: &str| -> &Pkg {
        let v: Vec<&Pkg> = pkgs.iter().filter(|p| p.name == name).collect();
        assert_eq!(v.len(), 1, "exactly one {name}: {v:?}");
        v[0]
    };
    let openmls = one("openmls");
    assert!(
        openmls
            .source
            .as_deref()
            .is_some_and(|s| s.ends_with(&format!("#{OPENMLS_REV}"))),
        "openmls at {OPENMLS_REV}: {openmls:?}"
    );
    let sqlite = one("libsqlite3-sys");
    assert!(
        sqlite
            .source
            .as_deref()
            .is_some_and(|s| s.contains("rusqlite") && s.ends_with(RUSQLITE_REV)),
        "libsqlite3-sys from the rusqlite rev: {sqlite:?}"
    );
    let cipher = one("sqlcipher-src");
    assert!(
        cipher.version.starts_with("420.0.0+sqlcipher-4.20.0"),
        "{cipher:?}"
    );
    let nostr = one("nostr");
    assert!(
        nostr
            .source
            .as_deref()
            .is_some_and(|s| s.ends_with(NOSTR_REV)),
        "one nostr, the MDK revision: {nostr:?}"
    );
    support::report(&format!(
        "E0-1a MDK packages {:?}; openmls {}; sqlcipher-src {}; nostr {}",
        mdk.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        openmls.version,
        cipher.version,
        nostr.version
    ));
}

#[test]
fn e0_1b_no_transport_crates() {
    const FORBIDDEN_EXACT: &[&str] = &[
        "nostr-sdk",
        "nostr-relay-pool",
        "nostr-gossip",
        "nostr-directory",
        "nostr-relay-builder",
        "marmot-session",
        "marmot-app",
        "marmot-observability",
        "tungstenite",
        "tokio-tungstenite",
        "async-wsocket",
        "reqwest",
        "hyper",
    ];
    for p in lock() {
        assert!(
            !p.name.starts_with("transport-"),
            "transport crate {} in Cargo.lock",
            p.name
        );
        assert!(
            !FORBIDDEN_EXACT.contains(&p.name.as_str()),
            "{} in Cargo.lock",
            p.name
        );
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(workspace())
        .args([
            "tree",
            "-p",
            "inim-mls",
            "-e",
            "normal",
            "--prefix",
            "none",
            "--offline",
            "--locked",
        ])
        .output()
        .expect("cargo tree");
    assert!(
        out.status.success(),
        "cargo tree: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8_lossy(&out.stdout);
    let names: std::collections::BTreeSet<&str> = tree
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert!(
        !names.contains("tokio"),
        "the engine needs no async runtime"
    );
    support::report(&format!(
        "E0-1b inim-mls normal closure: {} crates, no tokio",
        names.len()
    ));
}
