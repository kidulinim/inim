# INIM Rust core (`crates/`, lane L3)

Phase 2 of spec v0.12 §13 (the owner daemon, the CLI, identity, SQLCipher
storage, key protection, migrations, lock/unlock) and the Marmot layer on the
MDK engine, evaluated by E-0. Design:
[docs/plans/p2-core-skeleton.md](../docs/plans/p2-core-skeleton.md) · criteria:
[p2-test-matrix.md](../docs/plans/p2-test-matrix.md),
[e0-test-matrix.md](../docs/plans/e0-test-matrix.md) · results:
[e0-results.md](../docs/plans/e0-results.md) · pins:
[DEPENDENCIES.md](../DEPENDENCIES.md), ADR-001.

| Crate | What |
|---|---|
| `inim-cbor` | ADR-003 deterministic CBOR, strict decoder |
| `inim-core` | profile, keystore (passphrase / keyfile / fd / platform), SQLCipher storage, migrations, identity, audit, `Core` state machine, `info` |
| `inim-ipc` | JSON-RPC 2.0 over JSON-Lines on the Unix socket; owner token; client |
| `inimd` | owner daemon (one per profile); with `--router` it runs the fork's router as its child ([p4-router.md](../docs/plans/p4-router.md)); with a router it runs the profile's node and transport while unlocked ([p4-node-host.md](../docs/plans/p4-node-host.md)) |
| `inim-cli` | `inim` command-line client |
| `inim-mcp` | the calls of a program with a token as tools of an AI program: an MCP server on standard input and output ([agent guide](../docs/agent-guide.md), ADR-015 §13) |
| `inim-mls` | Marmot layer: MDK `v0.23.0` engine (`cgka-engine`, `storage-sqlite`), built from INIM's fork `v0.23.0-inim.2` (ADR-022), over INIM's transport binding (ADR-021 stand-in), Nostr-key account proofs, the host contract H1–H5 (`host.rs`, ADR-007); tests E0-1…E0-6, V4, V8 |

## Build and test

Toolchain: `rust-toolchain.toml` selects Rust 1.97.1 (the MDK tag's; rustup
installs it). The crates without the engine also build on 1.90. Needs a C
compiler, `perl` and `make` (SQLCipher and a vendored OpenSSL are built from
source, also for Android). Dependencies are optimized in dev builds (the
engine and Argon2id are slow unoptimized); the first build takes a while.

```bash
cd crates
cargo build --workspace --locked
cargo test --workspace --locked          # 78 tests: Phase 2 (daemon, CLI end to end) + E-0
cargo test -p inim-mls -- --nocapture    # E-0 with its measurements
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all --check
sh ci/mls-vectors.sh                     # row X6 (AC-T-22): RFC 9420 vectors of the locked OpenMLS, about 4 min
```

`cargo test --workspace` builds `inimd` next to `inim`; the CLI test needs both.

## Run

```bash
export PATH=$PWD/target/debug:$PATH
inim daemon start                       # profile: ~/.local/share/inim/profiles/default
inim init                               # asks for a passphrase twice
inim identity generate                  # or: inim identity import   (nsec, hidden prompt)
inim info
inim lock ; inim unlock
inim identity export                    # type EXPORT to confirm
inim daemon stop
```

Headless / agent profile without prompts:

```bash
inim --profile /srv/inim/agent daemon start
inim --profile /srv/inim/agent init --unlock keyfile --keyfile /srv/inim/agent.kek
# restarts unlock automatically from the key file (0600, owner only)
```

With the I2P router (the INIM fork's `i2pd`; Phase 4 WP5a): `inimd` runs it
as its child once the profile is initialized and stops it with itself.

```bash
inim daemon start --router /opt/inim/i2pd \
    [--router-certs /opt/inim/certificates] \
    [--reseed-file bundle.su3 | --reseed-proxy socks://127.0.0.1:9050]
inim info                               # transport  ready — router ready (pid …)
```

The node runs while the profile is unlocked and has an identity (Phase 4
WP5b); the CLI drives it:

```bash
inim invite create --ttl 24h            # prints inim://i/… and the id
inim invite accept 'inim://i/…'         # on the other side
inim requests list | accept ID NPUB     # an `ask` invitation or a link queue
inim contacts list | sas NPUB | rename NPUB NAME | revoke NPUB
inim send --to npub1… --text "hello"    # or --stdin; prints the message's id
inim send --to … --text … --idempotency-key K   # the same again sends nothing
inim withdraw npub1… MESSAGE            # it goes to nobody any more
inim resend npub1… MESSAGE              # once more to whom it failed at
inim messages npub1… [--ids] [--before PLACE]   # JSON marks others' texts untrusted
inim read npub1… [MESSAGE]              # I have read it, up to there
inim receipts on | off [--contact NPUB] # contacts are told what I read (off by default)
inim events [--last N] | --follow       # what happened; each as it comes
inim approvals list | accept ID | reject ID     # what waits for a yes
```

For programs ([agent guide](../docs/agent-guide.md), the frozen API:
[docs/api](../docs/api/README.md)):

```bash
inim describe [METHOD…]                 # what it takes, what it answers, its errors
inim agent --token-file FILE            # JSON-RPC over standard input and output
inim-mcp --token-file FILE              # the same as tools of an AI program (MCP)
```

`--format json` on any command gives machine output; errors then carry
`error.data.code` (stable codes, `inim describe`). Exit status: 0 ok,
1 daemon error, 2 usage, 3 daemon not running, 4 export not confirmed.

## Rules for this tree

- Nothing here touches `i2pd-fork/`; the fork is reached later only through
  I2CP and the control channel (Phase 4).
- `Cargo.lock` is committed. Changing a pinned version changes
  `inim-mls/tests/e0_1.rs` (E0-1a) and `DEPENDENCIES.md` in the same commit;
  moving the MDK tag follows ADR-001 "Moving the pin" (E-0 rerun).
- Never log secrets: passphrases, keys, nsec, tokens live in `Key32` /
  `SecretString` / zeroize-on-drop parameter structs; the daemon logs method
  names and outcome codes only.
- A released migration is never edited (its SHA-256 is stored); add a new one.
- New criteria go into the test matrix before the first CI run; the
  validator list in `ci/core-evidence.sh` is generated from the matrix tables.
- `unsafe` is forbidden workspace-wide.
