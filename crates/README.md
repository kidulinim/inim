# INIM Rust core (`crates/`, lane L3)

Phase 2 of spec v0.11 §13: the owner daemon, the CLI, identity, SQLCipher
storage, key protection, migrations, lock/unlock. Design:
[docs/plans/p2-core-skeleton.md](../docs/plans/p2-core-skeleton.md) · criteria:
[docs/plans/p2-test-matrix.md](../docs/plans/p2-test-matrix.md) · pins:
[docs/plans/p0-pins.md](../docs/plans/p0-pins.md).

| Crate | What |
|---|---|
| `inim-cbor` | ADR-003 deterministic CBOR, strict decoder |
| `inim-core` | profile, keystore (passphrase / keyfile / fd / platform), SQLCipher storage, migrations, identity, audit, `Core` state machine, `info` |
| `inim-ipc` | JSON-RPC 2.0 over JSON-Lines on the Unix socket; owner token; client |
| `inimd` | owner daemon (one per profile) |
| `inim-cli` | `inim` command-line client |
| `inim-mdk-pin` | ADR-001 pin check: MDK 0.8.0 + OpenMLS 0.8.3, Marmot facts the spec relies on |

## Build and test

Needs Rust ≥ 1.90, a C compiler and OpenSSL headers (`libssl-dev`; SQLCipher's
crypto). For Android cross-builds: `--features inim-core/vendored-openssl`.

```bash
cd crates
cargo build --workspace --locked
cargo test --workspace --locked          # 69 tests incl. daemon + CLI end to end
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all --check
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

`--format json` on any command gives machine output; errors then carry
`error.data.code` (stable codes, `inim describe`). Exit status: 0 ok,
1 daemon error, 2 usage, 3 daemon not running, 4 export not confirmed.

## Rules for this tree

- Nothing here touches `i2pd-fork/`; the fork is reached later only through
  I2CP and the control channel (Phase 4).
- `Cargo.lock` is committed. Changing a pinned version changes
  `inim-mdk-pin/tests/pins.rs` (P1) and `DEPENDENCIES.md` in the same commit.
- Never log secrets: passphrases, keys, nsec, tokens live in `Key32` /
  `SecretString` / zeroize-on-drop parameter structs; the daemon logs method
  names and outcome codes only.
- A released migration is never edited (its SHA-256 is stored); add a new one.
- New criteria go into the test matrix before the first CI run; the
  validator list in `ci/core-evidence.sh` is generated from the matrix tables.
- `unsafe` is forbidden workspace-wide.
