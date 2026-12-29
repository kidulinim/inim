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
#   WP3  crates/inim-transport/tests/stand.rs on a fresh stand of its own
#        after WP2 (rows TS1 … TS10, patch 1b; TS11 … TS17, patch 1c: a
#        revocation; TS18 … TS22, patch 2: lane 2; TS23, patch 3: after a
#        silence): four profiles, each an
#        inim-node with inim-transport; it restarts srv and cli itself
#        (e1-stand.sh halt / relaunch); then, on the same stand,
#        crates/inim-transport/tests/stand_netdb.rs (rows TN1 … TN8, patch 7:
#        the request box's records), which restarts cli once
#   WP4  crates/inim-transport/tests/stand_wp4.rs (WP4 patch D2, the second
#        expert's rows SD1 … SDn) on a fresh stand of its own after WP3's,
#        started as WP3's; skipped while that file is not in the tree
#        ("wp4 skipped: no stand_wp4.rs")
#   BOX  crates/inim-transport/tests/stand_box.rs (WP4 patch D10.2, rows
#        SB1 … SB10: discovery by npub) on a fresh stand of its own after
#        WP4's, started as WP3's; its last row starts cli anew
#   WP5  crates/inimd/tests/router.rs after the WP3 stand stopped (rows
#        RD1 … RD9, patch 5a): no stand; each row's inimd runs its own
#        router as its child, on test network 77 (no peers, no reseed
#        server) or with the I2P network's configuration behind a reseed
#        proxy that refuses; never two at once (--test-threads=1)
#   WP5b crates/inimd/tests/e2e_stand.rs (rows NE1 … NE5, patch 5b) on a
#        fresh stand of its own after WP5a, started as WP3's: two inimd,
#        each running its node attached to the stand's srv and cli routers;
#        then crates/inimd/tests/e2e_hello.rs (rows NE6, NE7, patch 5c) and
#        crates/inimd/tests/e2e_box.rs (rows NE8, NE9, WP3 patch 7: found by
#        npub) on the same stand, each with fresh profiles
#   WP6  crates/inimd/tests/e2e_full.rs (rows WE1 … WE13, WP6 patch 6a) on a
#        fresh stand of its own, started as WP3's: the whole path through
#        six inimd; two run their own routers, under strace from their first
#        to their last system call; then wp6-audit.py reads the traces and
#        the floodfills' logs (rows WA1 … WA5)
#   HIDDEN  crates/inimd/tests/e2e_hidden.rs (rows HD1 … HD5, F-14) on a network of
#        its own (i2pd-fork/scripts/hr1-stand.py: 3 floodfills, 8 relays):
#        two inimd, one of them with a hidden router
#   GATE crates/inimd/tests/transit.rs (rows GT1 … GT7, Phase 5 patch P5.6): no
#        stand, each row's inimd runs a router of its own on test network 77, as
#        WP5; then crates/inimd/tests/e2e_gate.rs (rows GT8, GT9, GF1 … GF3) on a
#        fresh stand of its own, started as WP3's: three inimd, two of them run
#        their own routers (what is left of the MVP gate: transit, and damage that
#        closes and shows)
#   AGENT  crates/inimd/tests/e2e_agent.rs (rows UA1 … UA7, Phase 6 patch P6.6)
#        on a fresh stand of its own, started as WP3's: the programs of
#        docs/agent-guide.md, `inim` and `inim-mcp` by themselves, over two
#        inimd with routers of their own; all of them under strace as WP6;
#        then wp6-audit.py reads the traces (row UA8)
#
# The parts share nothing: each has its own stand (or none), sockets, keys and
# profiles. CI runs them in four jobs side by side (P4_PARTS in
# build-core.yml, docs/plans/ci-p4-parts.md) and puts their output together
# (p4-collect.sh) before p4-evidence.sh reads it.
#
# Env:  I2PD      the fork's router (test-hook build), required
#       I2PD_SRC  its source tree with libi2pd.a (for the keyhelper), required
#       P4_PARTS  the parts to run, of: wp1 els wp3 wp4 box wp5 wp5b (WP5b,
#                 5c and WP3 patch 7 through inimd) wp6 hidden gate agent, in this
#                 order whatever the order given; default all
#       OUT       output directory (default ./p4-out)
#       WDIR, E1MAT  stand directories (default /tmp/p4-stand, /tmp/p4-mat)
# Out:  $OUT/p4-run.txt (start attempts, times, rc of every part), stand-start.log,
#       p4-test.log, p4-wp1.txt (one line per row), keyhelper-build.log,
#       routers.tar.gz (router logs, only when a WP1 test failed),
#       els-check-build.log, p4-els-live.log, els-builder.log (one line per
#       LeaseSet the Rust builder made: public facts only), els/<mode>.txt
#       and els/<mode>.out (e1-run.sh case log and output), els-logs.tar.gz
#       (the modes' router logs, only when a mode failed), wp3-stand-start.log,
#       p4-wp3-test.log, p4-wp3.txt (one line per row), wp3-stand-ctl.log
#       (e1-stand.sh halt / relaunch from the WP3 tests), p4-wp3n-test.log,
#       p4-wp3n.txt (patch 7, one line per row), wp3-routers.tar.gz
#       (router logs, only when a WP3 test failed), wp4-stand-start.log,
#       p4-wp4-test.log, p4-wp4.txt, wp4-stand-ctl.log, wp4-routers.tar.gz
#       (the same for WP4, when it ran), box-stand-start.log,
#       p4-box-test.log, p4-box.txt, box-stand-ctl.log, box-routers.tar.gz
#       (the same for BOX), p4-wp5-test.log,
#       p4-wp5.txt (one line per row), wp5-logs.tar.gz (each row's inimd.log
#       and router.log), wp5b-stand-start.log, p4-wp5b-test.log, p4-wp5b.txt
#       (one line per row), wp5b-logs.tar.gz (the two inimd logs),
#       p4-wp5c-test.log, p4-wp5c.txt, wp5c-logs.tar.gz (patch 5c),
#       p4-wp5d-test.log, p4-wp5d.txt, wp5d-logs.tar.gz (WP3 patch 7),
#       wp5b-routers.tar.gz (router logs, only when one of these tests failed),
#       wp6-stand-start.log, p4-wp6-test.log, p4-wp6.txt (one line per row, the
#       audit's too), p4-wp6-audit.log, wp6-logs.tar.gz (the six inimd logs),
#       wp6-routers.tar.gz (router logs and traces, only when WP6 failed; the
#       stand is loopback, no address of anybody else is in them),
#       hidden-net.log, p4-hidden-test.log, p4-hidden.txt (rows HD1 … HD5),
#       hidden-logs.tar.gz (the three inimd logs), hidden-routers.tar.gz (router
#       logs, only when it failed)
#       gate-build.log, p4-transit-test.log, p4-gate-test.log, p4-gate.txt (rows
#       GT1 … GT9, GF1 … GF3), gate-stand-start.log, gate-logs.tar.gz (every
#       inimd log and the logs of their routers), gate-routers.tar.gz (the stand's
#       router logs, only when it failed),
#       agent-stand-start.log, p4-agent-test.log,
#       p4-agent.txt (rows UA1 … UA8), p4-agent-audit.log, agent-logs.tar.gz
#       (the inimd logs and what the program of the guide said),
#       agent-routers.tar.gz (router logs and traces, only when it failed)
# A part whose stand would run over UTC midnight waits until 00:00:30 UTC
# (midnight_guard; "<part>_midnight_guard wait_s=N" in p4-run.txt).
# Exit: 0 only when every stand started and every test and mode of the parts
#       asked for passed; 2 for an unknown part.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
: "${I2PD:?I2PD (fork router) is required}"
: "${I2PD_SRC:?I2PD_SRC (fork source with libi2pd.a) is required}"
OUT=${OUT:-$PWD/p4-out}
WDIR=${WDIR:-/tmp/p4-stand}
E1MAT=${E1MAT:-/tmp/p4-mat}
export WDIR E1MAT I2PD
ALL_PARTS="wp1 els wp3 wp4 box wp5 wp5b wp6 hidden gate agent"
P4_PARTS=${P4_PARTS:-$ALL_PARTS}
for p in $P4_PARTS; do
  case " $ALL_PARTS " in *" $p "*) ;; *) echo "p4-stand.sh: no part $p" >&2; exit 2 ;; esac
done
STAND="$ROOT/i2pd-fork/scripts/e1-stand.sh"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
run="$OUT/p4-run.txt"
: > "$run"
log() { echo "$*" | tee -a "$run"; }

log "p4_start_utc $(date -u +%Y-%m-%dT%H:%M:%SZ)"
log "p4_parts $P4_PARTS"

# UTC-midnight guard, as the e1 modes have (i2pd-fork/scripts/e1-lib.sh,
# midnight_guard_wait; ADR-018, fact 8): an Encrypted LeaseSet ends with its UTC
# day, floodfills drop it 51 s before, and the owner publishes the next day's a few
# seconds after midnight, up to 20 s later when it has just published. A fresh lookup
# in between finds nothing, and a row that makes one fails for that alone (SD4 in a
# local run of 2026-12-24). So a part does not start when midnight would fall into it. $1 = the part, $2 = the seconds it may take, its stand's start in.
midnight_guard() {
  local left=$((86400 - $(date -u +%s) % 86400))
  [ "$left" -ge "$2" ] && return 0
  log "$1_midnight_guard wait_s=$((left + 30))"
  sleep $((left + 30))
}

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
( cd "$ROOT/crates" && cargo test -p inim-i2cp -p inim-els -p inim-transport -p inimd --tests --no-run --locked \
    && cargo build -p inim-els --example stand-build-els --locked ) > "$OUT/p4-test-build.log" 2>&1 \
  || { log "test_build FAIL"; exit 1; }
# only this part runs them
case " $P4_PARTS " in *" agent "*)
  ( cd "$ROOT/crates" && cargo build -p inim-cli -p inim-mcp --locked ) >> "$OUT/p4-test-build.log" 2>&1 \
    || { log "test_build FAIL"; exit 1; } ;;
esac
# a copy: the modes use exactly this binary, whatever cargo does later
BUILDER="$OUT/stand-build-els"
cp "$ROOT/crates/target/debug/examples/stand-build-els" "$BUILDER" 2>/dev/null \
  || { log "test_build FAIL: no stand-build-els"; exit 1; }
log "test_build ok"

# The command line that runs a program under strace for wp6-audit.py: as root,
# because inimd is not dumpable (ADR-015), its memory and its descriptors are
# closed to other processes of the user; the program itself runs as the user.
# rseq and the five bytes of what is written (-s 5): see there.
tracer() {
  local t="strace -f -qq -tt -yy -s 5 --seccomp-bpf -e signal=none -e trace=socket,connect,bind,listen,accept,accept4,sendto,sendmsg,sendmmsg,io_uring_setup,execve,clone,clone3,fork,vfork,rseq"
  if [ "$(id -u)" = 0 ]; then echo "$t"; else echo "sudo -n $t -u $(id -un)"; fi
}

part_wp1() {
  SOCK=$(mktemp -d /tmp/inim-p4-XXXXXX)
  rm -rf "$E1MAT"
  mkdir -p "$E1MAT"
  echo "$SOCK" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"

  midnight_guard wp1 600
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
    rc=1
    return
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
}

# WP2 W6/W7: inim-els against i2pd's own code, fresh keys (no stand needed)
part_els() {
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
}

# WP3 patches 1b, 1c and 2: the transport with real nodes on a fresh stand of its own
# (it restarts srv and cli; a stand start that fails is retried once)
part_wp3() {
  WDIR3="$WDIR-wp3"
  E1MAT3="$E1MAT-wp3"
  SOCK3=$(mktemp -d /tmp/inim-p4w3-XXXXXX)
  rm -rf "$WDIR3" "$E1MAT3"
  mkdir -p "$E1MAT3"
  echo "$SOCK3" > "$E1MAT3/ctl.enable"
  touch "$E1MAT3/srv-i2cp.enable"
  midnight_guard wp3 2400
  started3=0
  : > "$OUT/wp3-stand-start.log"
  for attempt in 1 2; do
    log "wp3_stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
    WDIR="$WDIR3" E1MAT="$E1MAT3" bash "$STAND" start 2>&1 | tee -a "$OUT/wp3-stand-start.log"
    if grep -q '^E1_STAND_READY' "$OUT/wp3-stand-start.log" && [ -S "$SOCK3/srv-i2cp.sock" ] && [ -S "$SOCK3/cli-ctl.sock" ]; then
      started3=$attempt
      break
    fi
    WDIR="$WDIR3" E1MAT="$E1MAT3" bash "$STAND" stop >> "$OUT/wp3-stand-start.log" 2>&1
    sleep 5
  done
  log "wp3_stand_started attempts=$started3"
  rc_wp3=1
  rc_wp3n=1
  if [ "$started3" != 0 ]; then
    t0=$(date +%s)
    : > "$OUT/wp3-stand-ctl.log"
    ( cd "$ROOT/crates" && WDIR="$WDIR3" E1MAT="$E1MAT3" INIM_STAND_SOCKDIR="$SOCK3" INIM_STAND_WDIR="$WDIR3" \
        INIM_STAND_SCRIPT="$STAND" INIM_STAND_OUT="$OUT" \
        cargo test -p inim-transport --test stand --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-wp3-test.log"
    rc_wp3=${PIPESTATUS[0]}
    log "wp3 rc=$rc_wp3 seconds=$(( $(date +%s) - t0 ))"
    # patch 7: A8, A9 (rows TN1 … TN8), on the same stand
    t0=$(date +%s)
    ( cd "$ROOT/crates" && WDIR="$WDIR3" E1MAT="$E1MAT3" INIM_STAND_SOCKDIR="$SOCK3" INIM_STAND_WDIR="$WDIR3" \
        INIM_STAND_SCRIPT="$STAND" INIM_STAND_OUT="$OUT" \
        cargo test -p inim-transport --test stand_netdb --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-wp3n-test.log"
    rc_wp3n=${PIPESTATUS[0]}
    log "wp3n rc=$rc_wp3n seconds=$(( $(date +%s) - t0 ))"
    WDIR="$WDIR3" E1MAT="$E1MAT3" bash "$STAND" stop > "$OUT/wp3-stand-stop.log" 2>&1
    if [ "$rc_wp3" != 0 ] || [ "$rc_wp3n" != 0 ]; then
      tar -czf "$OUT/wp3-routers.tar.gz" -C "$WDIR3" ff1.stdout ff2.stdout srv.stdout cli.stdout 2>/dev/null
    fi
  fi
  rm -rf "$SOCK3"
}

# WP4 patch D2: the second expert's stand rows on a fresh stand of their own,
# started as WP3's (two attempts); the rows are listed in the test file's
# "//! rows:" line (p4-evidence.sh P11)
part_wp4() {
  WP4_TEST="$ROOT/crates/inim-transport/tests/stand_wp4.rs"
  rc_wp4=0
  if [ -f "$WP4_TEST" ]; then
    WDIR4="$WDIR-wp4"
    E1MAT4="$E1MAT-wp4"
    SOCK4=$(mktemp -d /tmp/inim-p4w4-XXXXXX)
    rm -rf "$WDIR4" "$E1MAT4"
    mkdir -p "$E1MAT4"
    echo "$SOCK4" > "$E1MAT4/ctl.enable"
    touch "$E1MAT4/srv-i2cp.enable"
    midnight_guard wp4 1800
    started4=0
    : > "$OUT/wp4-stand-start.log"
    for attempt in 1 2; do
      log "wp4_stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
      WDIR="$WDIR4" E1MAT="$E1MAT4" bash "$STAND" start 2>&1 | tee -a "$OUT/wp4-stand-start.log"
      if grep -q '^E1_STAND_READY' "$OUT/wp4-stand-start.log" && [ -S "$SOCK4/srv-i2cp.sock" ] && [ -S "$SOCK4/cli-ctl.sock" ]; then
        started4=$attempt
        break
      fi
      WDIR="$WDIR4" E1MAT="$E1MAT4" bash "$STAND" stop >> "$OUT/wp4-stand-start.log" 2>&1
      sleep 5
    done
    log "wp4_stand_started attempts=$started4"
    rc_wp4=1
    if [ "$started4" != 0 ]; then
      t0=$(date +%s)
      : > "$OUT/wp4-stand-ctl.log"
      ( cd "$ROOT/crates" && WDIR="$WDIR4" E1MAT="$E1MAT4" INIM_STAND_SOCKDIR="$SOCK4" INIM_STAND_WDIR="$WDIR4" \
          INIM_STAND_SCRIPT="$STAND" INIM_STAND_OUT="$OUT" \
          cargo test -p inim-transport --test stand_wp4 --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-wp4-test.log"
      rc_wp4=${PIPESTATUS[0]}
      log "wp4 rc=$rc_wp4 seconds=$(( $(date +%s) - t0 ))"
      WDIR="$WDIR4" E1MAT="$E1MAT4" bash "$STAND" stop > "$OUT/wp4-stand-stop.log" 2>&1
      if [ "$rc_wp4" != 0 ]; then
        tar -czf "$OUT/wp4-routers.tar.gz" -C "$WDIR4" ff1.stdout ff2.stdout srv.stdout cli.stdout 2>/dev/null
      fi
    fi
    rm -rf "$SOCK4"
  else
    log "wp4 skipped: no stand_wp4.rs"
  fi
}

# WP4 patch D10.2: discovery by npub (rows SB1 … SB10) on a fresh stand of its
# own, started as WP3's (two attempts)
part_box() {
  WDIRB="$WDIR-box"
  E1MATB="$E1MAT-box"
  SOCKB=$(mktemp -d /tmp/inim-p4bx-XXXXXX)
  rm -rf "$WDIRB" "$E1MATB"
  mkdir -p "$E1MATB"
  echo "$SOCKB" > "$E1MATB/ctl.enable"
  touch "$E1MATB/srv-i2cp.enable"
  midnight_guard box 4200
  startedb=0
  : > "$OUT/box-stand-start.log"
  for attempt in 1 2; do
    log "box_stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
    WDIR="$WDIRB" E1MAT="$E1MATB" bash "$STAND" start 2>&1 | tee -a "$OUT/box-stand-start.log"
    if grep -q '^E1_STAND_READY' "$OUT/box-stand-start.log" && [ -S "$SOCKB/srv-i2cp.sock" ] && [ -S "$SOCKB/cli-ctl.sock" ]; then
      startedb=$attempt
      break
    fi
    WDIR="$WDIRB" E1MAT="$E1MATB" bash "$STAND" stop >> "$OUT/box-stand-start.log" 2>&1
    sleep 5
  done
  log "box_stand_started attempts=$startedb"
  rc_box=1
  if [ "$startedb" != 0 ]; then
    t0=$(date +%s)
    : > "$OUT/box-stand-ctl.log"
    ( cd "$ROOT/crates" && WDIR="$WDIRB" E1MAT="$E1MATB" INIM_STAND_SOCKDIR="$SOCKB" INIM_STAND_WDIR="$WDIRB" \
        INIM_STAND_SCRIPT="$STAND" INIM_STAND_OUT="$OUT" \
        cargo test -p inim-transport --test stand_box --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-box-test.log"
    rc_box=${PIPESTATUS[0]}
    log "box rc=$rc_box seconds=$(( $(date +%s) - t0 ))"
    WDIR="$WDIRB" E1MAT="$E1MATB" bash "$STAND" stop > "$OUT/box-stand-stop.log" 2>&1
    if [ "$rc_box" != 0 ]; then
      tar -czf "$OUT/box-routers.tar.gz" -C "$WDIRB" ff1.stdout ff2.stdout srv.stdout cli.stdout 2>/dev/null
    fi
  fi
  rm -rf "$SOCKB"
}

# WP5 patch 5a: inimd runs the router (no stand)
part_wp5() {
  t0=$(date +%s)
  : > "$OUT/p4-wp5.txt"
  rm -rf "$OUT/wp5"
  ( cd "$ROOT/crates" && INIM_TEST_ROUTER="$I2PD" INIM_TEST_ROUTER_CERTS="$I2PD_SRC/contrib/certificates" \
      INIM_STAND_OUT="$OUT" cargo test -p inimd --test router --locked -- --ignored --test-threads=1 ) 2>&1 \
    | tee "$OUT/p4-wp5-test.log"
  rc_wp5=${PIPESTATUS[0]}
  log "wp5 rc=$rc_wp5 seconds=$(( $(date +%s) - t0 ))"
  # a row that failed after killing its inimd could leave that inimd's router:
  # count (P10 wants 0) and stop only routers of these tests' profiles
  left=$(pgrep -fc -- '--conf=/tmp/rd[^ ]*/p/router/i2pd\.conf' || true)
  log "wp5_leftover_routers ${left:-0}"
  pkill -f -- '--conf=/tmp/rd[^ ]*/p/router/i2pd\.conf' 2>/dev/null || true
  [ -d "$OUT/wp5" ] && tar -czf "$OUT/wp5-logs.tar.gz" -C "$OUT" wp5 && rm -rf "$OUT/wp5"
}

# WP5 patch 5b: two inimd with their nodes on a fresh stand of their own,
# started as WP3's (two attempts); inimd is attached to srv and cli
part_wp5b() {
  WDIR5="$WDIR-wp5b"
  E1MAT5="$E1MAT-wp5b"
  SOCK5=$(mktemp -d /tmp/inim-p4w5-XXXXXX)
  rm -rf "$WDIR5" "$E1MAT5" "$OUT/wp5b" "$OUT/wp5c" "$OUT/wp5d"
  mkdir -p "$E1MAT5"
  echo "$SOCK5" > "$E1MAT5/ctl.enable"
  touch "$E1MAT5/srv-i2cp.enable"
  : > "$OUT/p4-wp5b.txt"
  : > "$OUT/p4-wp5c.txt"
  : > "$OUT/p4-wp5d.txt"
  midnight_guard wp5b 2100
  started5=0
  : > "$OUT/wp5b-stand-start.log"
  for attempt in 1 2; do
    log "wp5b_stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
    WDIR="$WDIR5" E1MAT="$E1MAT5" bash "$STAND" start 2>&1 | tee -a "$OUT/wp5b-stand-start.log"
    if grep -q '^E1_STAND_READY' "$OUT/wp5b-stand-start.log" && [ -S "$SOCK5/srv-i2cp.sock" ] && [ -S "$SOCK5/cli-ctl.sock" ]; then
      started5=$attempt
      break
    fi
    WDIR="$WDIR5" E1MAT="$E1MAT5" bash "$STAND" stop >> "$OUT/wp5b-stand-start.log" 2>&1
    sleep 5
  done
  log "wp5b_stand_started attempts=$started5"
  rc_wp5b=1
  rc_wp5c=1
  rc_wp5d=1
  if [ "$started5" != 0 ]; then
    t0=$(date +%s)
    ( cd "$ROOT/crates" && INIM_STAND_SOCKDIR="$SOCK5" INIM_STAND_WDIR="$WDIR5" INIM_STAND_OUT="$OUT" \
        cargo test -p inimd --test e2e_stand --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-wp5b-test.log"
    rc_wp5b=${PIPESTATUS[0]}
    log "wp5b rc=$rc_wp5b seconds=$(( $(date +%s) - t0 ))"
    # patch 5c: a text after an unlock or a restart, with WP4 D3's HELLO (rows
    # NE6, NE7), on the same stand with fresh profiles
    t0=$(date +%s)
    ( cd "$ROOT/crates" && INIM_STAND_SOCKDIR="$SOCK5" INIM_STAND_WDIR="$WDIR5" INIM_STAND_OUT="$OUT" \
        cargo test -p inimd --test e2e_hello --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-wp5c-test.log"
    rc_wp5c=${PIPESTATUS[0]}
    log "wp5c rc=$rc_wp5c seconds=$(( $(date +%s) - t0 ))"
    # WP3 patch 7: a person found by npub (rows NE8, NE9), fresh profiles again
    t0=$(date +%s)
    ( cd "$ROOT/crates" && INIM_STAND_SOCKDIR="$SOCK5" INIM_STAND_WDIR="$WDIR5" INIM_STAND_OUT="$OUT" \
        cargo test -p inimd --test e2e_box --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-wp5d-test.log"
    rc_wp5d=${PIPESTATUS[0]}
    log "wp5d rc=$rc_wp5d seconds=$(( $(date +%s) - t0 ))"
    WDIR="$WDIR5" E1MAT="$E1MAT5" bash "$STAND" stop > "$OUT/wp5b-stand-stop.log" 2>&1
    if [ "$rc_wp5b" != 0 ] || [ "$rc_wp5c" != 0 ] || [ "$rc_wp5d" != 0 ]; then
      tar -czf "$OUT/wp5b-routers.tar.gz" -C "$WDIR5" ff1.stdout ff2.stdout srv.stdout cli.stdout 2>/dev/null
    fi
  fi
  rm -rf "$SOCK5"
  [ -d "$OUT/wp5b" ] && tar -czf "$OUT/wp5b-logs.tar.gz" -C "$OUT" wp5b && rm -rf "$OUT/wp5b"
  [ -d "$OUT/wp5c" ] && tar -czf "$OUT/wp5c-logs.tar.gz" -C "$OUT" wp5c && rm -rf "$OUT/wp5c"
  [ -d "$OUT/wp5d" ] && tar -czf "$OUT/wp5d-logs.tar.gz" -C "$OUT" wp5d && rm -rf "$OUT/wp5d"
}

# WP6 patch 6a: the whole path through inimd, two of them with routers of
# their own and under strace, on a fresh stand of their own, started as WP3's
# (two attempts); then the audit of the traces
part_wp6() {
  WDIR6="$WDIR-wp6"
  E1MAT6="$E1MAT-wp6"
  SOCK6=$(mktemp -d /tmp/inim-p4w6-XXXXXX)
  TRACES6=$(mktemp -d /tmp/inim-p4t6-XXXXXX)
  rm -rf "$WDIR6" "$E1MAT6" "$OUT/wp6"
  mkdir -p "$E1MAT6"
  echo "$SOCK6" > "$E1MAT6/ctl.enable"
  touch "$E1MAT6/srv-i2cp.enable"
  : > "$OUT/p4-wp6.txt"
  rc_wp6=1
  rc_wp6a=1
  STRACE6=$(tracer)
  python3 -I "$ROOT/crates/ci/wp6-audit.py" selftest | tee "$OUT/p4-wp6-audit.log"
  midnight_guard wp6 2400
  started6=0
  : > "$OUT/wp6-stand-start.log"
  for attempt in 1 2; do
    log "wp6_stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
    WDIR="$WDIR6" E1MAT="$E1MAT6" bash "$STAND" start 2>&1 | tee -a "$OUT/wp6-stand-start.log"
    if grep -q '^E1_STAND_READY' "$OUT/wp6-stand-start.log" && [ -S "$SOCK6/srv-i2cp.sock" ] && [ -S "$SOCK6/cli-ctl.sock" ]; then
      started6=$attempt
      break
    fi
    WDIR="$WDIR6" E1MAT="$E1MAT6" bash "$STAND" stop >> "$OUT/wp6-stand-start.log" 2>&1
    sleep 5
  done
  log "wp6_stand_started attempts=$started6"
  if [ "$started6" != 0 ]; then
    t0=$(date +%s)
    ( cd "$ROOT/crates" && INIM_STAND_SOCKDIR="$SOCK6" INIM_STAND_WDIR="$WDIR6" INIM_STAND_OUT="$OUT" \
        INIM_TEST_ROUTER="$I2PD" INIM_STAND_STRACE="$STRACE6" INIM_STAND_TRACES="$TRACES6" \
        cargo test -p inimd --test e2e_full --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-wp6-test.log"
    rc_wp6=${PIPESTATUS[0]}
    log "wp6 rc=$rc_wp6 seconds=$(( $(date +%s) - t0 ))"
    # routers a failed row left (P17 wants 0); only those of these profiles
    left=$(pgrep -fc -- '--conf=/tmp/w6[^ ]*/router/i2pd\.conf' || true)
    log "wp6_leftover_routers ${left:-0}"
    pkill -f -- '--conf=/tmp/w6[^ ]*/router/i2pd\.conf' 2>/dev/null || true
    WDIR="$WDIR6" E1MAT="$E1MAT6" bash "$STAND" stop > "$OUT/wp6-stand-stop.log" 2>&1
    # Alice: her router is killed (WE7), her inimd (WE8, WE11), both at once (WE9)
    who() { sed -n "s/^$1 //p" "$TRACES6/profiles" 2>/dev/null; }
    python3 -I "$ROOT/crates/ci/wp6-audit.py" stand --router "$I2PD" --inimd "$(who inimd)" \
      --stand-ports 20111,20112,20113,20114 --floodfill "$WDIR6/ff1.stdout" --floodfill "$WDIR6/ff2.stdout" \
      --out "$OUT/p4-wp6.txt" \
      "alice=$(who alice)=$TRACES6/alice.1.strace,$TRACES6/alice.2.strace,$TRACES6/alice.3.strace,$TRACES6/alice.4.strace:4/5" \
      "bob=$(who bob)=$TRACES6/bob.1.strace:1/1" 2>&1 | tee -a "$OUT/p4-wp6-audit.log"
    rc_wp6a=${PIPESTATUS[0]}
    log "wp6_audit rc=$rc_wp6a"
    if [ "$rc_wp6" != 0 ] || [ "$rc_wp6a" != 0 ]; then
      cp -r "$TRACES6" "$WDIR6/traces"
      tar -czf "$OUT/wp6-routers.tar.gz" -C "$WDIR6" ff1.stdout ff2.stdout srv.stdout cli.stdout traces 2>/dev/null
    fi
  fi
  rm -rf "$SOCK6" "$TRACES6"
  [ -d "$OUT/wp6" ] && tar -czf "$OUT/wp6-logs.tar.gz" -C "$OUT" wp6 && rm -rf "$OUT/wp6"
}

part_hidden() {
  NETH="$WDIR-hidden"
  rm -rf "$NETH" "$OUT/hidden"
  : > "$OUT/p4-hidden.txt"
  rc_hidden=1
  midnight_guard hidden 1800
  started_h=0
  for attempt in 1 2; do
    log "hidden_net_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
    touch "$NETH.run"
    python3 -I "$ROOT/i2pd-fork/scripts/hr1-stand.py" net "$NETH" "$NETH.run" >> "$OUT/hidden-net.log" 2>&1 &
    net=$!
    for _ in $(seq 120); do
      [ -e "$NETH/ready" ] && { started_h=$attempt; break; }
      kill -0 "$net" 2>/dev/null || break
      sleep 1
    done
    [ "$started_h" != 0 ] && break
    rm -f "$NETH.run"
    wait "$net"
  done
  log "hidden_net_started attempts=$started_h"
  if [ "$started_h" != 0 ]; then
    t0=$(date +%s)
    ( cd "$ROOT/crates" && INIM_HIDDEN_NET="$NETH" INIM_STAND_OUT="$OUT" INIM_TEST_ROUTER="$I2PD" \
        cargo test -p inimd --test e2e_hidden --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-hidden-test.log"
    rc_hidden=${PIPESTATUS[0]}
    log "hidden rc=$rc_hidden seconds=$(( $(date +%s) - t0 ))"
    rm -f "$NETH.run"
    wait "$net"
    if [ "$rc_hidden" != 0 ]; then
      ( cd "$NETH" && tar -czf "$OUT/hidden-routers.tar.gz" ./*.log )
    fi
  fi
  rm -rf "$NETH"
  [ -d "$OUT/hidden" ] && tar -czf "$OUT/hidden-logs.tar.gz" -C "$OUT" hidden && rm -rf "$OUT/hidden"
}

part_gate() {
  WDIRG="$WDIR-gate"
  E1MATG="$E1MAT-gate"
  SOCKG=$(mktemp -d /tmp/inim-p4ga-XXXXXX)
  rm -rf "$WDIRG" "$E1MATG" "$OUT/gate"
  mkdir -p "$E1MATG" "$OUT/gate"
  echo "$SOCKG" > "$E1MATG/ctl.enable"
  touch "$E1MATG/srv-i2cp.enable"
  : > "$OUT/p4-gate.txt"
  rc_gate=1
  # the program the rows start as a user does
  ( cd "$ROOT/crates" && cargo build -p inim-cli --locked ) > "$OUT/gate-build.log" 2>&1 \
    || { log "gate_build FAIL"; return; }
  CLIG="$ROOT/crates/target/debug/inim"
  t0=$(date +%s)
  ( cd "$ROOT/crates" && INIM_TEST_ROUTER="$I2PD" INIM_CLI="$CLIG" INIM_STAND_OUT="$OUT" \
      cargo test -p inimd --test transit --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-transit-test.log"
  rc_transit=${PIPESTATUS[0]}
  log "gate_transit rc=$rc_transit seconds=$(( $(date +%s) - t0 ))"
  midnight_guard gate 2700
  startedg=0
  : > "$OUT/gate-stand-start.log"
  for attempt in 1 2; do
    log "gate_stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
    WDIR="$WDIRG" E1MAT="$E1MATG" bash "$STAND" start 2>&1 | tee -a "$OUT/gate-stand-start.log"
    if grep -q '^E1_STAND_READY' "$OUT/gate-stand-start.log" && [ -S "$SOCKG/cli-i2cp.sock" ] && [ -S "$SOCKG/cli-ctl.sock" ]; then
      startedg=$attempt
      break
    fi
    WDIR="$WDIRG" E1MAT="$E1MATG" bash "$STAND" stop >> "$OUT/gate-stand-start.log" 2>&1
    sleep 5
  done
  log "gate_stand_started attempts=$startedg"
  if [ "$startedg" != 0 ]; then
    t0=$(date +%s)
    ( cd "$ROOT/crates" && INIM_STAND_SOCKDIR="$SOCKG" INIM_STAND_WDIR="$WDIRG" INIM_STAND_OUT="$OUT" \
        INIM_TEST_ROUTER="$I2PD" INIM_CLI="$CLIG" \
        cargo test -p inimd --test e2e_gate --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-gate-test.log"
    rc_gate=${PIPESTATUS[0]}
    log "gate rc=$rc_gate seconds=$(( $(date +%s) - t0 ))"
    WDIR="$WDIRG" E1MAT="$E1MATG" bash "$STAND" stop > "$OUT/gate-stand-stop.log" 2>&1
    if [ "$rc_gate" != 0 ]; then
      tar -czf "$OUT/gate-routers.tar.gz" -C "$WDIRG" ff1.stdout ff2.stdout srv.stdout cli.stdout 2>/dev/null
    fi
  fi
  [ "$rc_transit" = 0 ] || rc_gate=1
  # routers a failed row left (P19 wants 0); only those of these profiles
  left=$(pgrep -fc -- '--conf=/tmp/(gt|gate)[^ ]*/router/i2pd\.conf' || true)
  log "gate_leftover_routers ${left:-0}"
  pkill -f -- '--conf=/tmp/(gt|gate)[^ ]*/router/i2pd\.conf' 2>/dev/null || true
  rm -rf "$SOCKG"
  tar -czf "$OUT/gate-logs.tar.gz" -C "$OUT" gate && rm -rf "$OUT/gate"
}

# Phase 6 patch P6.6: an agent alone. inimd, the program of the guide, `inim`
# and `inim-mcp`, each under strace, on a fresh stand of their own, started as
# WP3's (two attempts); then the audit of the traces
part_agent() {
  WDIR_AG="$WDIR-agent"
  E1MAT_AG="$E1MAT-agent"
  SOCK_AG=$(mktemp -d /tmp/inim-p4ag-XXXXXX)
  T=$(mktemp -d /tmp/inim-p4at-XXXXXX)
  rm -rf "$WDIR_AG" "$E1MAT_AG" "$OUT/agent"
  mkdir -p "$E1MAT_AG"
  echo "$SOCK_AG" > "$E1MAT_AG/ctl.enable"
  touch "$E1MAT_AG/srv-i2cp.enable"
  : > "$OUT/p4-agent.txt"
  rc_agent=1
  rc_agent_a=1
  python3 -I "$ROOT/crates/ci/wp6-audit.py" selftest | tee "$OUT/p4-agent-audit.log"
  midnight_guard agent 2400
  started_ag=0
  : > "$OUT/agent-stand-start.log"
  for attempt in 1 2; do
    log "agent_stand_start attempt=$attempt utc=$(date -u +%H:%M:%S)"
    WDIR="$WDIR_AG" E1MAT="$E1MAT_AG" bash "$STAND" start 2>&1 | tee -a "$OUT/agent-stand-start.log"
    if grep -q '^E1_STAND_READY' "$OUT/agent-stand-start.log" && [ -S "$SOCK_AG/srv-i2cp.sock" ] && [ -S "$SOCK_AG/cli-ctl.sock" ]; then
      started_ag=$attempt
      break
    fi
    WDIR="$WDIR_AG" E1MAT="$E1MAT_AG" bash "$STAND" stop >> "$OUT/agent-stand-start.log" 2>&1
    sleep 5
  done
  log "agent_stand_started attempts=$started_ag"
  if [ "$started_ag" != 0 ]; then
    t0=$(date +%s)
    ( cd "$ROOT/crates" && INIM_STAND_SOCKDIR="$SOCK_AG" INIM_STAND_WDIR="$WDIR_AG" INIM_STAND_OUT="$OUT" \
        INIM_TEST_ROUTER="$I2PD" INIM_STAND_STRACE="$(tracer)" INIM_STAND_TRACES="$T" \
        cargo test -p inimd --test e2e_agent --locked -- --ignored --test-threads=1 ) 2>&1 | tee "$OUT/p4-agent-test.log"
    rc_agent=${PIPESTATUS[0]}
    log "agent rc=$rc_agent seconds=$(( $(date +%s) - t0 ))"
    # routers a failed row left (P20 wants 0); only those of these profiles
    left=$(pgrep -fc -- '--conf=/tmp/ag[^ ]*/router/i2pd\.conf' || true)
    log "agent_leftover_routers ${left:-0}"
    pkill -f -- '--conf=/tmp/ag[^ ]*/router/i2pd\.conf' 2>/dev/null || true
    WDIR="$WDIR_AG" E1MAT="$E1MAT_AG" bash "$STAND" stop > "$OUT/agent-stand-stop.log" 2>&1
    # what UA5 kills: Alice's inimd three times and her router once by itself,
    # Bob's inimd twice; each inimd starts a router
    who() { sed -n "s/^$1 //p" "$T/profiles" 2>/dev/null; }
    traces() { local l="" i; for i in $(seq "$2"); do l="$l,$T/$1.inimd.$i.strace"; done; echo "${l#,}"; }
    python3 -I "$ROOT/crates/ci/wp6-audit.py" stand --router "$I2PD" --inimd "$(who inimd)" \
      --stand-ports 20111,20112,20113,20114 --floodfill "$WDIR_AG/ff1.stdout" --floodfill "$WDIR_AG/ff2.stdout" \
      --programs "$T" --program "$(who program)" --inim "$(who inim)" --inim-mcp "$(who inim-mcp)" \
      --row "AGENT UA8" --out "$OUT/p4-agent.txt" \
      "alice=$(who alice)=$(traces alice 4):4/5/2" "bob=$(who bob)=$(traces bob 3):3/3/2" "carol=$(who carol)" "dave=$(who dave)" \
      2>&1 | tee -a "$OUT/p4-agent-audit.log"
    rc_agent_a=${PIPESTATUS[0]}
    log "agent_audit rc=$rc_agent_a"
    if [ "$rc_agent" != 0 ] || [ "$rc_agent_a" != 0 ]; then
      cp -r "$T" "$WDIR_AG/traces"
      tar -czf "$OUT/agent-routers.tar.gz" -C "$WDIR_AG" ff1.stdout ff2.stdout srv.stdout cli.stdout traces 2>/dev/null
    fi
  fi
  rm -rf "$SOCK_AG" "$T"
  [ -d "$OUT/agent" ] && tar -czf "$OUT/agent-logs.tar.gz" -C "$OUT" agent && rm -rf "$OUT/agent"
}

# a part that is not asked for does not count; one that is sets its own
rc=0 rc_live=0 rc_els=0 rc_wp3=0 rc_wp3n=0 rc_wp4=0 rc_box=0 rc_wp5=0 rc_wp5b=0 rc_wp5c=0 rc_wp5d=0 rc_wp6=0 rc_wp6a=0 rc_hidden=0 rc_gate=0
rc_agent=0 rc_agent_a=0
for p in $ALL_PARTS; do
  case " $P4_PARTS " in *" $p "*) "part_$p" ;; esac
done

log "p4_end_utc $(date -u +%Y-%m-%dT%H:%M:%SZ)"
[ "$rc" = 0 ] && [ "$rc_live" = 0 ] && [ "$rc_els" = 0 ] && [ "$rc_wp3" = 0 ] && [ "$rc_wp3n" = 0 ] && [ "$rc_wp4" = 0 ] && [ "$rc_wp5" = 0 ] \
  && [ "$rc_box" = 0 ] && [ "$rc_wp5b" = 0 ] && [ "$rc_wp5c" = 0 ] && [ "$rc_wp5d" = 0 ] \
  && [ "$rc_wp6" = 0 ] && [ "$rc_wp6a" = 0 ] && [ "$rc_hidden" = 0 ] && [ "$rc_gate" = 0 ] \
  && [ "$rc_agent" = 0 ] && [ "$rc_agent_a" = 0 ]
