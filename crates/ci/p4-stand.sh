#!/usr/bin/env bash
# p4-stand.sh — Phase 4 stand tests (docs/plans/p4-test-matrix.md): the Rust
# tests of crates/ against the fork stand (four loopback routers). Uses
# i2pd-fork/scripts/ read-only: e1-stand.sh runs the stand, e1-keyhelper.cpp
# builds the owner's Encrypted LeaseSet until inim-els (WP2) replaces it.
# I2CP and the control channel run on Unix sockets (markers ctl.enable and
# srv-i2cp.enable, as the stand modes ctl2/ev*).
#
# Env:  I2PD      the fork's router (test-hook build), required
#       I2PD_SRC  its source tree with libi2pd.a (for the keyhelper), required
#       OUT       output directory (default ./p4-out)
#       WDIR, E1MAT  stand directories (default /tmp/p4-stand, /tmp/p4-mat)
# Out:  $OUT/p4-run.txt (start attempts, times), stand-start.log,
#       p4-test.log, p4-wp1.txt (one line per row), keyhelper-build.log,
#       routers.tar.gz (router logs, only when a test failed)
# Exit: 0 only when the stand started and every test passed.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
: "${I2PD:?I2PD (fork router) is required}"
: "${I2PD_SRC:?I2PD_SRC (fork source with libi2pd.a) is required}"
OUT=${OUT:-$PWD/p4-out}
WDIR=${WDIR:-/tmp/p4-stand}
E1MAT=${E1MAT:-/tmp/p4-mat}
STAND="$ROOT/i2pd-fork/scripts/e1-stand.sh"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
run="$OUT/p4-run.txt"
: > "$run"
log() { echo "$*" | tee -a "$run"; }

log "p4_start_utc $(date -u +%Y-%m-%dT%H:%M:%SZ)"
g++ -std=c++20 -I"$I2PD_SRC/libi2pd" "$ROOT/i2pd-fork/scripts/e1-keyhelper.cpp" "$I2PD_SRC/libi2pd.a" \
  -lssl -lcrypto -lz -lboost_program_options -lpthread -o "$OUT/e1-keyhelper" > "$OUT/keyhelper-build.log" 2>&1 \
  || { log "keyhelper_build FAIL"; exit 1; }
log "keyhelper_build ok"

# build the tests before the stand starts (the stand does not wait for cargo)
( cd "$ROOT/crates" && cargo test -p inim-i2cp --tests --no-run --locked ) > "$OUT/p4-test-build.log" 2>&1 \
  || { log "test_build FAIL"; exit 1; }
log "test_build ok"

SOCK=$(mktemp -d /tmp/inim-p4-XXXXXX)
rm -rf "$E1MAT"
mkdir -p "$E1MAT"
echo "$SOCK" > "$E1MAT/ctl.enable"
touch "$E1MAT/srv-i2cp.enable"
export WDIR E1MAT I2PD

# A stand start that fails is retried once (infrastructure, named in the
# results); the tests themselves are never retried.
started=0
: > "$OUT/stand-start.log"
for attempt in 1 2; do
  log "stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
  bash "$STAND" start 2>&1 | tee -a "$OUT/stand-start.log"
  if grep -q '^E1_STAND_READY' "$OUT/stand-start.log" && [ -S "$SOCK/srv-i2cp.sock" ] && [ -S "$SOCK/cli-ctl.sock" ]; then
    started=$attempt
    break
  fi
  bash "$STAND" stop >> "$OUT/stand-start.log" 2>&1
  sleep 5
done
log "stand_started attempts=$started"
if [ "$started" = 0 ]; then
  rm -rf "$SOCK"
  exit 1
fi

# Without --nocapture each test result is one "test <name> ... ok" line (P2);
# the rows go to p4-wp1.txt, and a failing test's output is printed by cargo.
t0=$(date +%s)
( cd "$ROOT/crates" && INIM_STAND_SOCKDIR="$SOCK" INIM_KEYHELPER="$OUT/e1-keyhelper" INIM_STAND_OUT="$OUT" \
    cargo test -p inim-i2cp --test stand --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-test.log"
rc=${PIPESTATUS[0]}
log "tests rc=$rc seconds=$(( $(date +%s) - t0 ))"

bash "$STAND" stop > "$OUT/stand-stop.log" 2>&1
if [ "$rc" != 0 ]; then
  tar -czf "$OUT/routers.tar.gz" -C "$WDIR" ff1.stdout ff2.stdout srv.stdout cli.stdout 2>/dev/null
fi
rm -rf "$SOCK"
log "p4_end_utc $(date -u +%Y-%m-%dT%H:%M:%SZ)"
exit "$rc"
