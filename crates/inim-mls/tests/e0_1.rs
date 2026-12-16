//! E0-1: pins and dependency closure. Criteria: docs/plans/e0-test-matrix.md.

mod support;

use std::path::PathBuf;
use std::process::Command;

/// MDK v0.23.0 (the tag the dependency lines name).
const MDK_V0_23_0: &str = "64d29df981a28d20c9280ecf49edb779ec225d73";
/// INIM's fork: v0.23.0 plus one commit per reviewed patch in
/// docs/patches/mdk/, oldest first (ADR-022).
const FORK_TAG: &str = "v0.23.0-inim.2";
const FORK_COMMIT: &str = "64f6d470c588ad83dfdcf76b6756f1012d3520e8";
const FORK_SOURCE: &str = "git+https://github.com/kidulinim/mdk?tag=v0.23.0-inim.2#64f6d470c588ad83dfdcf76b6756f1012d3520e8";
const FORK_PATCHES: [&str; 2] = [
    "0001-witness-completeness.patch",
    "0002-own-sender-ratchet-after-rebuild.patch",
];
/// Every package of the MDK repository in the build.
const MDK_PACKAGES: [&str; 6] = [
    "cgka-engine",
    "cgka-traits",
    "fs-private",
    "marmot-forensics",
    "media-store",
    "storage-sqlite",
];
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

/// E0-1a's other pins; its MDK clause is E0-1c's since 2026-12-16 (the
/// engine comes from INIM's fork of the same tag).
#[test]
fn e0_1a_pins() {
    let pkgs = lock();
    let mdk: Vec<&Pkg> = pkgs
        .iter()
        .filter(|p| p.source.as_deref() == Some(FORK_SOURCE))
        .collect();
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

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "core.quotepath=off"])
        .args(args)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf-8")
}

/// E0-1c: every MDK package comes from INIM's fork, and the fork is MDK
/// v0.23.0 plus exactly the reviewed patches, one commit each (ADR-022,
/// DEPENDENCIES.md).
#[test]
fn e0_1c_fork_is_the_tag_plus_the_patch() {
    // Cargo.lock: the six packages at the fork's tag commit, none upstream.
    let pkgs = lock();
    let mut fork: Vec<&str> = pkgs
        .iter()
        .filter(|p| {
            p.source
                .as_deref()
                .is_some_and(|s| s.contains("github.com/kidulinim/mdk"))
        })
        .map(|p| {
            assert_eq!(p.source.as_deref(), Some(FORK_SOURCE), "{}", p.name);
            p.name.as_str()
        })
        .collect();
    fork.sort_unstable();
    assert_eq!(fork, MDK_PACKAGES, "every MDK package from the fork");
    assert!(
        pkgs.iter().all(|p| !p
            .source
            .as_deref()
            .is_some_and(|s| s.contains("github.com/marmot-protocol/mdk"))),
        "no package from upstream MDK"
    );
    // Cargo.toml: the dependencies name upstream v0.23.0; the patch maps
    // every MDK package to the fork's tag.
    let toml = std::fs::read_to_string(workspace().join("Cargo.toml")).expect("Cargo.toml");
    for name in ["cgka-engine", "cgka-traits", "storage-sqlite"] {
        assert!(
            toml.contains(&format!(
                "{name} = {{ git = \"https://github.com/marmot-protocol/mdk\", tag = \"v0.23.0\" }}"
            )),
            "{name} names upstream v0.23.0"
        );
    }
    let patch = toml
        .split("[patch.\"https://github.com/marmot-protocol/mdk\"]")
        .nth(1)
        .expect("patch section");
    for name in MDK_PACKAGES {
        assert!(
            patch.contains(&format!(
                "{name} = {{ git = \"https://github.com/kidulinim/mdk\", tag = \"{FORK_TAG}\" }}"
            )),
            "{name} patched to the fork tag"
        );
    }
    // The fork's checkout: HEAD is the pinned commit, a series of one commit
    // per reviewed patch on v0.23.0.
    // Cargo checks a git dependency out under $CARGO_HOME/git/checkouts/
    // <repository>-<hash>/<first 7 hex of the commit>, as a git work tree.
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")))
        .expect("CARGO_HOME or HOME");
    let checkouts: Vec<PathBuf> = std::fs::read_dir(cargo_home.join("git/checkouts"))
        .expect("cargo git checkouts")
        .filter_map(|e| e.ok().map(|e| e.path().join(&FORK_COMMIT[..7])))
        .filter(|d| d.join(".git").exists())
        .filter(|d| git(d, &["rev-parse", "HEAD"]).trim() == FORK_COMMIT)
        .collect();
    let checkout = checkouts.first().expect("the fork checkout").as_path();
    assert_eq!(git(checkout, &["rev-parse", "HEAD"]).trim(), FORK_COMMIT);
    // One commit per reviewed patch on v0.23.0, oldest first: HEAD~n is
    // v0.23.0, every commit has one parent, and each commit's change is its
    // patch byte for byte.
    let n = FORK_PATCHES.len();
    assert_eq!(
        git(checkout, &["rev-parse", &format!("HEAD~{n}")]).trim(),
        MDK_V0_23_0,
        "{n} commits on v0.23.0"
    );
    let mut sizes = Vec::new();
    for (i, file) in FORK_PATCHES.iter().enumerate() {
        let commit = git(checkout, &["rev-parse", &format!("HEAD~{}", n - 1 - i)])
            .trim()
            .to_string();
        let parents = git(checkout, &["rev-list", "--parents", "-n", "1", &commit]);
        assert_eq!(
            parents.split_whitespace().count(),
            2,
            "{file}: one parent ({parents})"
        );
        let diff = git(
            checkout,
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--full-index",
                "--no-renames",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                &format!("{commit}^"),
                &commit,
            ],
        );
        let reviewed = std::fs::read_to_string(
            workspace()
                .parent()
                .expect("repository")
                .join("docs/patches/mdk")
                .join(file),
        )
        .expect("the reviewed patch");
        let reviewed = &reviewed[reviewed.find("diff --git").expect("a diff")..];
        assert!(
            diff == reviewed,
            "commit {} differs from docs/patches/mdk/{file}",
            &commit[..9]
        );
        sizes.push(format!("{file} ({} diff bytes)", diff.len()));
    }
    support::report(&format!(
        "E0-1c MDK packages {fork:?} from the fork {} ({FORK_TAG}); fork = v0.23.0 ({}) + {}",
        &FORK_COMMIT[..9],
        &MDK_V0_23_0[..9],
        sizes.join(" + ")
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
