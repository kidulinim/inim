#!/usr/bin/env bash
# p4-stand.sh — Phase 4 stand tests (docs/plans/p4-test-matrix.md): the Rust
# tests of crates/ against the fork stand (four loopback routers). Uses
# i2pd-fork/scripts/ read-only: e1-stand.sh runs the stand, e1-keyhelper.cpp
# makes keys, e1-run.sh runs the ADR-018 stand modes.
# I2CP and the control channel run on Unix sockets (markers ctl.enable and
# srv-i2cp.enable, as the stand modes ctl2/ev*).
#   WP1  crates/inim-i2cp/tests/stand.rs on one stand (rows S1 … S11)
#   WP2  crates/inim-els: tests/live.rs against i2pd's own code (the fork's
#        libi2pd.a through tests/cxx/els-check.cpp), then the stand modes
#        els1 els2 elsdeny elsrevoke with the owner's Encrypted LeaseSet2
#        built by the Rust builder (E1_ELS_BUILDER, ADR-018 C-7), each mode
#        on its own stand after the WP1 stand has stopped
#
# Env:  I2PD      the fork's router (test-hook build), required
#       I2PD_SRC  its source tree with libi2pd.a (for the keyhelper), required
#       OUT       output directory (default ./p4-out)
#       WDIR, E1MAT  stand directories (default /tmp/p4-stand, /tmp/p4-mat)
# Out:  $OUT/p4-run.txt (start attempts, times, rc of every part), stand-start.log,
#       p4-test.log, p4-wp1.txt (one line per row), keyhelper-build.log,
#       routers.tar.gz (router logs, only when a WP1 test failed),
#       els-check-build.log, p4-els-live.log, els-builder.log (one line per
#       LeaseSet the Rust builder made: public facts only), els/<mode>.txt
#       and els/<mode>.out (e1-run.sh case log and output), els-logs.tar.gz
#       (the modes' router logs, only when a mode failed)
# Exit: 0 only when the stand started and every test and mode passed.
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
g++ -std=c++20 -I"$I2PD_SRC/libi2pd" "$ROOT/crates/inim-els/tests/cxx/els-check.cpp" "$I2PD_SRC/libi2pd.a" \
  -lssl -lcrypto -lz -lboost_program_options -lpthread -o "$OUT/els-check" > "$OUT/els-check-build.log" 2>&1 \
  || { log "els_check_build FAIL"; exit 1; }
log "els_check_build ok"

# build the tests and the stand builder before the stand starts (the stand
# does not wait for cargo)
( cd "$ROOT/crates" && cargo test -p inim-i2cp -p inim-els --tests --no-run --locked \
    && cargo build -p inim-els --example stand-build-els --locked ) > "$OUT/p4-test-build.log" 2>&1 \
  || { log "test_build FAIL"; exit 1; }
# a copy: the modes use exactly this binary, whatever cargo does later
BUILDER="$OUT/stand-build-els"
cp "$ROOT/crates/target/debug/examples/stand-build-els" "$BUILDER" 2>/dev/null \
  || { log "test_build FAIL: no stand-build-els"; exit 1; }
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

# WP2 W6/W7: inim-els against i2pd's own code, fresh keys (no stand needed)
t0=$(date +%s)
( cd "$ROOT/crates" && ELS_CHECK="$OUT/els-check" E1_KEYHELPER="$OUT/e1-keyhelper" \
    cargo test -p inim-els --test live --locked -- --ignored ) > "$OUT/p4-els-live.log" 2>&1
rc_live=$?
log "els_live rc=$rc_live seconds=$(( $(date +%s) - t0 ))"

# WP2 W8: the ADR-018 stand modes with the Rust builder, one stand per mode,
# never two at once; separate materials, e1-run.sh makes its own stand dir
EMAT="$E1MAT-els"
rm -rf "$EMAT"
mkdir -p "$EMAT" "$OUT/els"
: > "$OUT/els-builder.log"
rc_els=0
for m in els1 els2 elsdeny elsrevoke; do
  t0=$(date +%s)
  env -u WDIR E1MAT="$EMAT" I2PD="$I2PD" I2PD_SRC="$I2PD_SRC" \
      E1_ELS_BUILDER="$BUILDER" INIM_ELS_LOG="$OUT/els-builder.log" \
      bash "$ROOT/i2pd-fork/scripts/e1-run.sh" "$m" > "$OUT/els/$m.out" 2>&1
  r=$?
  cl=$(ls -1t "$EMAT"/e1-logs/"$m"-*/"$m".txt 2>/dev/null | head -1)
  [ -n "$cl" ] && cp "$cl" "$OUT/els/$m.txt"
  log "els_mode $m rc=$r seconds=$(( $(date +%s) - t0 ))"
  [ "$r" = 0 ] || rc_els=1
done
if [ "$rc_els" != 0 ]; then
  tar -czf "$OUT/els-logs.tar.gz" -C "$EMAT" e1-logs 2>/dev/null
fi
rm -rf "$EMAT"

log "p4_end_utc $(date -u +%Y-%m-%dT%H:%M:%SZ)"
[ "$rc" = 0 ] && [ "$rc_live" = 0 ] && [ "$rc_els" = 0 ]
