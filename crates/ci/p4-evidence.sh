#!/bin/sh
# p4-evidence.sh — validate and record a p4-stand run (Phase 4 stand tests,
# docs/plans/p4-test-matrix.md) on the ci-evidence branch under
# runs/<sha>/p4/<run id>-<attempt>/. Runs from the repository root, also on
# red runs. Never touches main or i2pd-fork/.
# In CI the stand runs in jobs side by side; p4-collect.sh has put their output
# together, and every check below is over the whole: a part that did not run, or
# whose output is lost, fails each of its checks.
#
# "success" only when the logs prove it (the job status alone is not trusted):
#   P1  p4-out/p4-wp1.txt: exactly the rows S1 … S11, each PASS
#   P2  p4-out/p4-test.log: keyhelper_live and stand_wp1 "... ok", no FAILED,
#       the stand binary reports "2 passed"
#   P3  p4-out/p4-run.txt: the stand started in 1 or 2 attempts; tests rc=0
#   P4  p4-router.log, or p4-router-part<N>.log of every part that ran
#       (there are as many as p4-run.txt has parts): every patch of
#       i2pd-fork/patches/ applied and the hook symbol present (test-hook
#       router)
#   P5  p4-out/p4-els-live.log: live_against_i2pd "... ok", "1 passed", no
#       FAILED; p4-run.txt "els_live rc=0" (WP2 W6, W7)
#   P6  p4-out/els/<mode>.txt for els1 els2 elsdeny elsrevoke (WP2 W8):
#       p4-run.txt "els_mode <mode> rc=0"; the probe's PASS line; every
#       criterion OK(<mode>) of the mode (els1 7, els2 5, elsdeny 7,
#       elsrevoke 7), no FAIL; at least one F-12 accept line, and each one
#       ("f12: accept <published> <store hash>") is a LeaseSet of
#       els-builder.log (the Rust builder) of 3991 bytes and T = 82
#   P7  WP3 patch 1b: p4-out/p4-wp3.txt exactly the rows TS1 … TS23 in this
#       order (TS11 … TS17 since patch 1c, TS18 … TS22 since patch 2, TS23
#       since patch 3),
#       TS1 … TS10 each
#       PASS; p4-wp3-test.log: stand_wp3 "... ok", "1 passed", no FAILED;
#       p4-run.txt: its stand started in 1 or 2 attempts and "wp3 rc=0"
#   P8  WP3 patch 1c: TS11 … TS17 (Alice revokes Bob) each PASS
#   P9  WP3 patches 2 and 3: TS18 … TS22 (Dave in Alice's lane 2) and TS23
#       (after a silence; fork patch 0024) each PASS
#   P10 WP5 patch 5a: p4-out/p4-wp5.txt exactly the rows RD1 … RD9 in this
#       order, each PASS; p4-wp5-test.log: the nine rd* tests "... ok",
#       "9 passed", no FAILED; p4-run.txt "wp5 rc=0" and
#       "wp5_leftover_routers 0"
#   P11 WP4 patch D2 (the second expert's stand rows), when
#       crates/inim-transport/tests/stand_wp4.rs is in the tree: its one line
#       "//! rows: SD1 SD2 … SDn" lists the rows; p4-out/p4-wp4.txt exactly
#       those rows in that order, each "WP4 SDk PASS"; p4-wp4-test.log:
#       stand_wp4 "... ok", "1 passed", no FAILED; p4-run.txt: its stand
#       started in 1 or 2 attempts and "wp4 rc=0". Without the file:
#       p4-run.txt "wp4 skipped: no stand_wp4.rs" and no p4-wp4.txt (P11 n/a,
#       shown as "wp4: no stand_wp4.rs" in result.txt)
#   P13 WP5 patch 5c: p4-out/p4-wp5c.txt exactly the rows NE6, NE7 in this
#       order, each PASS; p4-wp5c-test.log: stand_wp5c "... ok", "1 passed",
#       no FAILED; p4-run.txt: "wp5c rc=0"
#   P14 WP3 patch 7: p4-out/p4-wp3n.txt exactly the rows TN1 … TN8 in this
#       order, each PASS; p4-wp3n-test.log: stand_wp3n "... ok", "1 passed",
#       no FAILED; p4-run.txt: "wp3n rc=0"
#   P15 WP3 patch 7 through inimd: p4-out/p4-wp5d.txt exactly the rows NE8,
#       NE9 in this order, each PASS; p4-wp5d-test.log: stand_wp5d "... ok",
#       "1 passed", no FAILED; p4-run.txt: "wp5d rc=0"
#   P16 WP4 patch D10.2: p4-out/p4-box.txt exactly the rows SB1 … SB10 in
#       this order, each PASS; p4-box-test.log: stand_box "... ok",
#       "1 passed", no FAILED; p4-run.txt: its stand started in 1 or 2
#       attempts and "box rc=0"
#   P17 WP6 patch 6a: p4-out/p4-wp6.txt exactly the rows WE1 … WE13, then
#       the audit's WA1 … WA5, in this order, each PASS; p4-wp6-test.log:
#       stand_wp6 "... ok", "1 passed", no FAILED; p4-wp6-audit.log: the
#       audit's selftest passed, no violation shown; p4-run.txt: its stand
#       started in 1 or 2 attempts, "wp6 rc=0", "wp6_audit rc=0" and
#       "wp6_leftover_routers 0"
#   P18 F-14: p4-out/p4-hidden.txt exactly the rows HD1 … HD5, PASS;
#       p4-hidden-test.log: stand_hidden "... ok", "1 passed", no FAILED;
#       p4-run.txt: its network started in 1 or 2 attempts and "hidden rc=0"
#   P19 Phase 5 patch P5.6: p4-out/p4-gate.txt exactly the rows GT1 … GT9 and
#       GF1 … GF3, each PASS; p4-transit-test.log: "7 passed", p4-gate-test.log:
#       stand_gate "... ok", "1 passed", neither with FAILED; p4-run.txt:
#       "gate_transit rc=0", its stand started in 1 or 2 attempts, "gate rc=0" and
#       "gate_leftover_routers 0"
#   P20 Phase 6 patch P6.6: p4-out/p4-agent.txt exactly the rows UA1 … UA7 and
#       the audit's UA8, in this order, each PASS; p4-agent-test.log:
#       stand_agent "... ok", "1 passed", no FAILED; p4-agent-audit.log: the
#       audit's selftest passed, no violation shown; p4-run.txt: its stand
#       started in 1 or 2 attempts, "agent rc=0", "agent_audit rc=0" and
#       "agent_leftover_routers 0"
#   P12 WP5 patch 5b: p4-out/p4-wp5b.txt exactly the rows NE1 … NE5 in this
#       order, each PASS; p4-wp5b-test.log: stand_wp5b "... ok", "1 passed",
#       no FAILED; p4-run.txt: its stand started in 1 or 2 attempts and
#       "wp5b rc=0"
#
# Env: SHA RUN_URL OVERALL S_DEPS S_FETCH S_ROUTER S_STAND [CLONE_URL] [PUSH=0]
#      [GITHUB_RUN_ID] [GITHUB_RUN_ATTEMPT]
set -eu

SHA="${SHA:-$(git rev-parse HEAD)}"
OVERALL="${OVERALL:-unconfirmed}"
RUN_URL="${RUN_URL:-}"
PUSH="${PUSH:-1}"
DATE_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
O=p4-out

overall="$OVERALL"
notes=""
fail() { overall="invalid"; notes="$notes $1"; echo "VALIDATION FAIL: $1" >&2; }

# P1
if [ -f "$O/p4-wp1.txt" ]; then
  rows=$(sed -n -E 's/^WP1 (S[0-9]+) .*/\1/p' "$O/p4-wp1.txt" | tr '\n' ' ')
  [ "$rows" = "S1 S2 S3 S4 S5 S6 S7 S8 S9 S10 S11 " ] || fail "P1:rows=[$rows]"
  grep -q -E '^WP1 S[0-9]+ FAIL' "$O/p4-wp1.txt" && fail "P1:fail-row"
  [ "$(grep -c -E '^WP1 S[0-9]+ PASS' "$O/p4-wp1.txt")" = 11 ] || fail "P1:pass-count"
else
  fail "P1:no-p4-wp1.txt"
fi
# P2
if [ -f "$O/p4-test.log" ]; then
  for t in keyhelper_live stand_wp1; do
    grep -q -E "^test $t \.\.\. ok$" "$O/p4-test.log" || fail "P2:$t"
  done
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-test.log" && fail "P2:failed"
  grep -q -E '^test result: ok\. 2 passed' "$O/p4-test.log" || fail "P2:count"
else
  fail "P2:no-p4-test.log"
fi
# P3
if [ -f "$O/p4-run.txt" ]; then
  grep -q -E '^stand_started attempts=[12]$' "$O/p4-run.txt" || fail "P3:stand"
  grep -q -E '^tests rc=0 ' "$O/p4-run.txt" || fail "P3:rc"
else
  fail "P3:no-p4-run.txt"
fi
# P4
n_patch=$(ls i2pd-fork/patches/*.patch | wc -l)
n_router=0
for f in p4-router.log p4-router-part*.log; do
  [ -f "$f" ] || continue
  n_router=$((n_router + 1))
  n_applied=$(grep -c '^Applying: ' "$f" || true)
  [ "$n_applied" = "$n_patch" ] || fail "P4:$f:applied=$n_applied/$n_patch"
  grep -q '^hook symbol present$' "$f" || fail "P4:$f:hook"
done
n_run=$(grep -c '^p4_start_utc ' "$O/p4-run.txt" 2>/dev/null || true)
[ "$n_router" -ge 1 ] || fail "P4:no-p4-router.log"
[ "$n_router" = "${n_run:-0}" ] || fail "P4:routers=$n_router/parts=${n_run:-0}"

# P5
if [ -f "$O/p4-els-live.log" ]; then
  grep -q -E '^test live_against_i2pd \.\.\. ok$' "$O/p4-els-live.log" || fail "P5:live"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-els-live.log" && fail "P5:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-els-live.log" || fail "P5:count"
else
  fail "P5:no-p4-els-live.log"
fi
grep -q -E '^els_live rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P5:rc"
# P6
for m in els1 els2 elsdeny elsrevoke; do
  f="$O/els/$m.txt"
  case $m in els2) want=5;; *) want=7;; esac
  grep -q -E "^els_mode $m rc=0 " "$O/p4-run.txt" 2>/dev/null || fail "P6:$m:rc"
  if [ ! -f "$f" ]; then fail "P6:$m:no-log"; continue; fi
  grep -q '^  PASS (scenario expectations' "$f" || fail "P6:$m:probe"
  grep -q 'FAIL' "$f" && fail "P6:$m:fail-line"
  n_ok=$(grep -c "^  OK($m): " "$f" || true)
  [ "$n_ok" = "$want" ] || fail "P6:$m:ok=$n_ok/$want"
  n_acc=0
  while read -r _ _ pub sh; do
    n_acc=$((n_acc + 1))
    grep -q -E "^published $pub store_hash $sh bytes 3991 leases [0-3] clients [0-9]+ dummies [0-9]+$" "$O/els-builder.log" 2>/dev/null \
      || fail "P6:$m:not-rust-built:$pub"
  done <<EOT
$(grep -E '^  f12: accept [0-9]+ [a-z2-7]+$' "$f")
EOT
  [ "$n_acc" -ge 1 ] || fail "P6:$m:no-accept"
done
# P7
if [ -f "$O/p4-wp3.txt" ]; then
  rows=$(sed -n -E 's/^WP3 (TS[0-9]+) .*/\1/p' "$O/p4-wp3.txt" | tr '\n' ' ')
  [ "$rows" = "TS1 TS2 TS3 TS4 TS5 TS6 TS7 TS8 TS9 TS10 TS11 TS12 TS13 TS14 TS15 TS16 TS17 TS18 TS19 TS20 TS21 TS22 TS23 " ] \
    || fail "P7:rows=[$rows]"
  grep -q -E '^WP3 TS([1-9]|10) FAIL' "$O/p4-wp3.txt" && fail "P7:fail-row"
  [ "$(grep -c -E '^WP3 TS([1-9]|10) PASS' "$O/p4-wp3.txt")" = 10 ] || fail "P7:pass-count"
  # P8 (patch 1c): the revocation rows
  grep -q -E '^WP3 TS1[1-7] FAIL' "$O/p4-wp3.txt" && fail "P8:fail-row"
  [ "$(grep -c -E '^WP3 TS1[1-7] PASS' "$O/p4-wp3.txt")" = 7 ] || fail "P8:pass-count"
  # P9 (patches 2 and 3): the lane rows, and after a silence
  grep -q -E '^WP3 TS(1[89]|2[0-3]) FAIL' "$O/p4-wp3.txt" && fail "P9:fail-row"
  [ "$(grep -c -E '^WP3 TS(1[89]|2[0-3]) PASS' "$O/p4-wp3.txt")" = 6 ] || fail "P9:pass-count"
else
  fail "P7:no-p4-wp3.txt"
fi
if [ -f "$O/p4-wp3-test.log" ]; then
  grep -q -E '^test stand_wp3 \.\.\. ok$' "$O/p4-wp3-test.log" || fail "P7:stand_wp3"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp3-test.log" && fail "P7:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-wp3-test.log" || fail "P7:count"
else
  fail "P7:no-p4-wp3-test.log"
fi
grep -q -E '^wp3_stand_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P7:stand"
grep -q -E '^wp3 rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P7:rc"
# P10
if [ -f "$O/p4-wp5.txt" ]; then
  rows=$(sed -n -E 's/^WP5 (RD[0-9]+) .*/\1/p' "$O/p4-wp5.txt" | tr '\n' ' ')
  [ "$rows" = "RD1 RD2 RD3 RD4 RD5 RD6 RD7 RD8 RD9 " ] || fail "P10:rows=[$rows]"
  [ "$(grep -c -E '^WP5 RD[1-9] PASS ' "$O/p4-wp5.txt")" = 9 ] || fail "P10:pass-count"
else
  fail "P10:no-p4-wp5.txt"
fi
if [ -f "$O/p4-wp5-test.log" ]; then
  for t in rd1_start_files_process rd2_waits_for_initialize rd3_listeners rd4_crash_restart \
           rd5_hang_restart rd6_clean_stop rd7_leftover_router rd8_refused_start_backoff \
           rd9_main_network_config; do
    grep -q -E "^test $t \.\.\. ok$" "$O/p4-wp5-test.log" || fail "P10:$t"
  done
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp5-test.log" && fail "P10:failed"
  grep -q -E '^test result: ok\. 9 passed' "$O/p4-wp5-test.log" || fail "P10:count"
else
  fail "P10:no-p4-wp5-test.log"
fi
grep -q -E '^wp5 rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P10:rc"
grep -q -E '^wp5_leftover_routers 0$' "$O/p4-run.txt" 2>/dev/null || fail "P10:leftover"
# P11
WP4_SRC=crates/inim-transport/tests/stand_wp4.rs
if [ -f "$WP4_SRC" ]; then
  wp4="rows from $WP4_SRC"
  [ "$(grep -c -E '^//! rows: ' "$WP4_SRC")" = 1 ] || fail "P11:rows-line"
  want=$(sed -n -E 's#^//! rows: (.*)$#\1#p' "$WP4_SRC" | head -n 1 | tr -s ' ' | sed -e 's/ *$//')
  echo "$want" | grep -q -E '^SD[0-9]+( SD[0-9]+)*$' || fail "P11:rows-line-format"
  if [ -f "$O/p4-wp4.txt" ]; then
    rows=$(sed -n -E 's/^WP4 (SD[0-9]+) .*/\1/p' "$O/p4-wp4.txt" | tr '\n' ' ' | sed -e 's/ *$//')
    [ "$rows" = "$want" ] || fail "P11:rows=[$rows]want=[$want]"
    n_want=$(echo "$want" | wc -w | tr -d ' ')
    [ "$(grep -c -E '^WP4 SD[0-9]+ PASS ' "$O/p4-wp4.txt")" = "$n_want" ] || fail "P11:pass-count"
  else
    fail "P11:no-p4-wp4.txt"
  fi
  if [ -f "$O/p4-wp4-test.log" ]; then
    grep -q -E '^test stand_wp4 \.\.\. ok$' "$O/p4-wp4-test.log" || fail "P11:stand_wp4"
    grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp4-test.log" && fail "P11:failed"
    grep -q -E '^test result: ok\. 1 passed' "$O/p4-wp4-test.log" || fail "P11:count"
  else
    fail "P11:no-p4-wp4-test.log"
  fi
  grep -q -E '^wp4_stand_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P11:stand"
  grep -q -E '^wp4 rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P11:rc"
else
  wp4="no stand_wp4.rs"
  grep -q -E '^wp4 skipped: no stand_wp4\.rs$' "$O/p4-run.txt" 2>/dev/null || fail "P11:not-skipped"
  if [ -f "$O/p4-wp4.txt" ]; then fail "P11:rows-without-test"; fi
fi
# P12
if [ -f "$O/p4-wp5b.txt" ]; then
  rows=$(sed -n -E 's/^WP5b (NE[0-9]+) .*/\1/p' "$O/p4-wp5b.txt" | tr '\n' ' ')
  [ "$rows" = "NE1 NE2 NE3 NE4 NE5 " ] || fail "P12:rows=[$rows]"
  [ "$(grep -c -E '^WP5b NE[1-5] PASS ' "$O/p4-wp5b.txt")" = 5 ] || fail "P12:pass-count"
else
  fail "P12:no-p4-wp5b.txt"
fi
if [ -f "$O/p4-wp5b-test.log" ]; then
  grep -q -E '^test stand_wp5b \.\.\. ok$' "$O/p4-wp5b-test.log" || fail "P12:stand_wp5b"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp5b-test.log" && fail "P12:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-wp5b-test.log" || fail "P12:count"
else
  fail "P12:no-p4-wp5b-test.log"
fi
grep -q -E '^wp5b_stand_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P12:stand"
grep -q -E '^wp5b rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P12:rc"
# P13
if [ -f "$O/p4-wp5c.txt" ]; then
  rows=$(sed -n -E 's/^WP5c (NE[0-9]+) .*/\1/p' "$O/p4-wp5c.txt" | tr '\n' ' ')
  [ "$rows" = "NE6 NE7 " ] || fail "P13:rows=[$rows]"
  [ "$(grep -c -E '^WP5c NE[67] PASS ' "$O/p4-wp5c.txt")" = 2 ] || fail "P13:pass-count"
else
  fail "P13:no-p4-wp5c.txt"
fi
if [ -f "$O/p4-wp5c-test.log" ]; then
  grep -q -E '^test stand_wp5c \.\.\. ok$' "$O/p4-wp5c-test.log" || fail "P13:stand_wp5c"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp5c-test.log" && fail "P13:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-wp5c-test.log" || fail "P13:count"
else
  fail "P13:no-p4-wp5c-test.log"
fi
grep -q -E '^wp5c rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P13:rc"
# P14
if [ -f "$O/p4-wp3n.txt" ]; then
  rows=$(sed -n -E 's/^WP3 (TN[0-9]+) .*/\1/p' "$O/p4-wp3n.txt" | tr '\n' ' ')
  [ "$rows" = "TN1 TN2 TN3 TN4 TN5 TN6 TN7 TN8 " ] || fail "P14:rows=[$rows]"
  [ "$(grep -c -E '^WP3 TN[1-8] PASS ' "$O/p4-wp3n.txt")" = 8 ] || fail "P14:pass-count"
else
  fail "P14:no-p4-wp3n.txt"
fi
if [ -f "$O/p4-wp3n-test.log" ]; then
  grep -q -E '^test stand_wp3n \.\.\. ok$' "$O/p4-wp3n-test.log" || fail "P14:stand_wp3n"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp3n-test.log" && fail "P14:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-wp3n-test.log" || fail "P14:count"
else
  fail "P14:no-p4-wp3n-test.log"
fi
grep -q -E '^wp3n rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P14:rc"
# P15
if [ -f "$O/p4-wp5d.txt" ]; then
  rows=$(sed -n -E 's/^WP5d (NE[0-9]+) .*/\1/p' "$O/p4-wp5d.txt" | tr '\n' ' ')
  [ "$rows" = "NE8 NE9 " ] || fail "P15:rows=[$rows]"
  [ "$(grep -c -E '^WP5d NE[89] PASS ' "$O/p4-wp5d.txt")" = 2 ] || fail "P15:pass-count"
else
  fail "P15:no-p4-wp5d.txt"
fi
if [ -f "$O/p4-wp5d-test.log" ]; then
  grep -q -E '^test stand_wp5d \.\.\. ok$' "$O/p4-wp5d-test.log" || fail "P15:stand_wp5d"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp5d-test.log" && fail "P15:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-wp5d-test.log" || fail "P15:count"
else
  fail "P15:no-p4-wp5d-test.log"
fi
grep -q -E '^wp5d rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P15:rc"
# P16
if [ -f "$O/p4-box.txt" ]; then
  rows=$(sed -n -E 's/^WP4 (SB[0-9]+) .*/\1/p' "$O/p4-box.txt" | tr '\n' ' ')
  [ "$rows" = "SB1 SB2 SB3 SB4 SB5 SB6 SB7 SB8 SB9 SB10 " ] || fail "P16:rows=[$rows]"
  [ "$(grep -c -E '^WP4 SB[0-9]+ PASS ' "$O/p4-box.txt")" = 10 ] || fail "P16:pass-count"
else
  fail "P16:no-p4-box.txt"
fi
if [ -f "$O/p4-box-test.log" ]; then
  grep -q -E '^test stand_box \.\.\. ok$' "$O/p4-box-test.log" || fail "P16:stand_box"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-box-test.log" && fail "P16:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-box-test.log" || fail "P16:count"
else
  fail "P16:no-p4-box-test.log"
fi
grep -q -E '^box_stand_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P16:stand"
grep -q -E '^box rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P16:rc"
# P17
if [ -f "$O/p4-wp6.txt" ]; then
  rows=$(sed -n -E 's/^WP6 (W[EA][0-9]+) .*/\1/p' "$O/p4-wp6.txt" | tr '\n' ' ')
  [ "$rows" = "WE1 WE2 WE3 WE4 WE5 WE6 WE7 WE8 WE9 WE10 WE11 WE12 WE13 WA1 WA2 WA3 WA4 WA5 " ] || fail "P17:rows=[$rows]"
  [ "$(grep -c -E '^WP6 W[EA][0-9]+ PASS ' "$O/p4-wp6.txt")" = 18 ] || fail "P17:pass-count"
else
  fail "P17:no-p4-wp6.txt"
fi
if [ -f "$O/p4-wp6-test.log" ]; then
  grep -q -E '^test stand_wp6 \.\.\. ok$' "$O/p4-wp6-test.log" || fail "P17:stand_wp6"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-wp6-test.log" && fail "P17:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-wp6-test.log" || fail "P17:count"
else
  fail "P17:no-p4-wp6-test.log"
fi
if [ -f "$O/p4-wp6-audit.log" ]; then
  grep -q -E '^wp6-audit selftest: all checks passed ' "$O/p4-wp6-audit.log" || fail "P17:audit-selftest"
  grep -q -E '^wp6_violation ' "$O/p4-wp6-audit.log" && fail "P17:violation"
else
  fail "P17:no-p4-wp6-audit.log"
fi
grep -q -E '^wp6_stand_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P17:stand"
grep -q -E '^wp6 rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P17:rc"
grep -q -E '^wp6_audit rc=0$' "$O/p4-run.txt" 2>/dev/null || fail "P17:audit-rc"
grep -q -E '^wp6_leftover_routers 0$' "$O/p4-run.txt" 2>/dev/null || fail "P17:leftover"

# P18
if [ -f "$O/p4-hidden.txt" ]; then
  [ "$(sed -n -E 's/^F14 (HD[0-9]+) (PASS|FAIL) .*/\1 \2/p' "$O/p4-hidden.txt" | tr '\n' ' ')" = "HD1 PASS HD2 PASS HD3 PASS HD4 PASS HD5 PASS " ] || fail "P18:rows"
else
  fail "P18:no-p4-hidden.txt"
fi
if [ -f "$O/p4-hidden-test.log" ]; then
  grep -q -E '^test stand_hidden \.\.\. ok$' "$O/p4-hidden-test.log" || fail "P18:stand_hidden"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-hidden-test.log" && fail "P18:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-hidden-test.log" || fail "P18:count"
else
  fail "P18:no-p4-hidden-test.log"
fi
grep -q -E '^hidden_net_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P18:net"
grep -q -E '^hidden rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P18:rc"

# P19 (GT9 is looked at after the damage, so it is the last one written)
if [ -f "$O/p4-gate.txt" ]; then
  [ "$(sed -n -E 's/^GATE (G[TF][0-9]+) (PASS|FAIL) .*/\1 \2/p' "$O/p4-gate.txt" | sort | tr '\n' ' ')" = "GF1 PASS GF2 PASS GF3 PASS GT1 PASS GT2 PASS GT3 PASS GT4 PASS GT5 PASS GT6 PASS GT7 PASS GT8 PASS GT9 PASS " ] || fail "P19:rows"
else
  fail "P19:no-p4-gate.txt"
fi
if [ -f "$O/p4-transit-test.log" ] && [ -f "$O/p4-gate-test.log" ]; then
  grep -q -E '^test result: ok\. 7 passed' "$O/p4-transit-test.log" || fail "P19:transit-count"
  grep -q -E '^test stand_gate \.\.\. ok$' "$O/p4-gate-test.log" || fail "P19:stand_gate"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-gate-test.log" || fail "P19:count"
  grep -q -h -E 'FAILED' "$O/p4-transit-test.log" "$O/p4-gate-test.log" && fail "P19:failed"
else
  fail "P19:no-test-log"
fi
grep -q -E '^gate_transit rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P19:transit-rc"
grep -q -E '^gate_stand_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P19:stand"
grep -q -E '^gate rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P19:rc"
grep -q -E '^gate_leftover_routers 0$' "$O/p4-run.txt" 2>/dev/null || fail "P19:leftover"

# P20
if [ -f "$O/p4-agent.txt" ]; then
  [ "$(sed -n -E 's/^AGENT (UA[0-9]+) (PASS|FAIL) .*/\1 \2/p' "$O/p4-agent.txt" | tr '\n' ' ')" = "UA1 PASS UA2 PASS UA3 PASS UA4 PASS UA5 PASS UA6 PASS UA7 PASS UA8 PASS " ] || fail "P20:rows"
else
  fail "P20:no-p4-agent.txt"
fi
if [ -f "$O/p4-agent-test.log" ]; then
  grep -q -E '^test stand_agent \.\.\. ok$' "$O/p4-agent-test.log" || fail "P20:stand_agent"
  grep -q -E 'FAILED|test result: FAILED' "$O/p4-agent-test.log" && fail "P20:failed"
  grep -q -E '^test result: ok\. 1 passed' "$O/p4-agent-test.log" || fail "P20:count"
else
  fail "P20:no-p4-agent-test.log"
fi
if [ -f "$O/p4-agent-audit.log" ]; then
  grep -q -E '^wp6-audit selftest: all checks passed ' "$O/p4-agent-audit.log" || fail "P20:audit-selftest"
  grep -q -E '^wp6_violation ' "$O/p4-agent-audit.log" && fail "P20:violation"
else
  fail "P20:no-p4-agent-audit.log"
fi
grep -q -E '^agent_stand_started attempts=[12]$' "$O/p4-run.txt" 2>/dev/null || fail "P20:stand"
grep -q -E '^agent rc=0 ' "$O/p4-run.txt" 2>/dev/null || fail "P20:rc"
grep -q -E '^agent_audit rc=0$' "$O/p4-run.txt" 2>/dev/null || fail "P20:audit-rc"
grep -q -E '^agent_leftover_routers 0$' "$O/p4-run.txt" 2>/dev/null || fail "P20:leftover"

# P6 (the rest)
if [ -f "$O/els-builder.log" ]; then
  awk '$1 != "published" || $6 != 3991 || $8 + $10 + $12 + 1 != 82 { bad = 1 } END { exit bad }' "$O/els-builder.log" \
    || fail "P6:builder-line"
else
  fail "P6:no-els-builder.log"
fi

if [ "$OVERALL" = success ] && [ "$overall" = success ]; then
  :
elif [ "$overall" != invalid ]; then
  overall="$OVERALL"
fi

attempts=$(sed -n -E 's/^stand_started attempts=([0-9]+)$/\1/p' "$O/p4-run.txt" 2>/dev/null || true)
{
  echo "commit: $SHA"
  echo "date_utc: $DATE_UTC"
  echo "workflow: build-core (job p4-stand)"
  echo "run: $RUN_URL"
  echo "overall: $overall"
  if [ -s p4-steps.txt ]; then
    sed 's/^/steps: /' p4-steps.txt
  else
    echo "steps: deps=${S_DEPS:-not_run} fetch=${S_FETCH:-not_run} router=${S_ROUTER:-not_run} stand=${S_STAND:-not_run}"
  fi
  echo "stand_start_attempts: ${attempts:-none}"
  echo "wp4: ${wp4:-unknown}"
  echo "validation:${notes:- P1-P20 ok}"
} > p4-result.txt
cat p4-result.txt

RUN_ID="${GITHUB_RUN_ID:-${RUN_URL##*/}}"
RUN_ATTEMPT="${GITHUB_RUN_ATTEMPT:-1}"
DEST="runs/$SHA/p4/${RUN_ID:-local}-$RUN_ATTEMPT"
row="| $SHA | $DATE_UTC | $overall | p4:${S_STAND:-not_run} | job=p4-stand$notes | $RUN_URL |"

# the evidence commit's message: one per job run (its DATE_UTC)
EVIDENCE_MSG="evidence: $SHA p4 $overall ($DATE_UTC)"

publish_once() {
  rm -rf .evidence-workdir
  git init -q .evidence-workdir
  cd .evidence-workdir
  git config user.name "inim-ci"
  git config user.email "ci@inim.local"
  git remote add origin "${CLONE_URL:-$(git -C .. remote get-url origin)}"
  if git fetch -q origin ci-evidence; then
    # an earlier attempt whose push reached GitHub although the client saw
    # an error (run 50369181117, e1/part4): its commit is there, done
    if git log -n 500 --format=%s FETCH_HEAD | grep -Fxq "$EVIDENCE_MSG"; then
      echo "evidence already on ci-evidence (an earlier push went through)" >&2
      return 0
    fi
    git checkout -q -b ci-evidence FETCH_HEAD
  else
    git checkout -q --orphan ci-evidence
  fi
  mkdir -p "$DEST"
  cp ../p4-result.txt "$DEST/result.txt"
  for f in ../p4-router.log ../p4-router-part*.log; do
    [ -f "$f" ] && gzip -c "$f" > "$DEST/${f##*/}.gz"
  done
  for f in "../$O"/keyhelper-build*.log "../$O"/els-check-build*.log; do
    [ -f "$f" ] && cp "$f" "$DEST/"
  done
  [ -f ../p4-toolchain.txt ] && cp ../p4-toolchain.txt "$DEST/toolchain.txt"
  for f in p4-run.txt stand-start.log p4-test.log p4-wp1.txt routers.tar.gz \
           p4-els-live.log els-builder.log els-logs.tar.gz \
           wp3-stand-start.log p4-wp3-test.log p4-wp3.txt wp3-stand-ctl.log wp3-routers.tar.gz \
           p4-wp3n-test.log p4-wp3n.txt p4-wp5d-test.log p4-wp5d.txt wp5d-logs.tar.gz \
           hidden-net.log p4-hidden-test.log p4-hidden.txt hidden-logs.tar.gz hidden-routers.tar.gz \
           gate-stand-start.log p4-transit-test.log p4-gate-test.log p4-gate.txt gate-logs.tar.gz gate-routers.tar.gz \
           wp6-stand-start.log p4-wp6-test.log p4-wp6.txt p4-wp6-audit.log wp6-logs.tar.gz wp6-routers.tar.gz \
           agent-stand-start.log p4-agent-test.log p4-agent.txt p4-agent-audit.log agent-logs.tar.gz agent-routers.tar.gz \
           box-stand-start.log p4-box-test.log p4-box.txt box-stand-ctl.log box-routers.tar.gz \
           wp4-stand-start.log p4-wp4-test.log p4-wp4.txt wp4-stand-ctl.log wp4-routers.tar.gz \
           p4-wp5-test.log p4-wp5.txt wp5-logs.tar.gz \
           wp5b-stand-start.log p4-wp5b-test.log p4-wp5b.txt wp5b-logs.tar.gz wp5b-routers.tar.gz \
           p4-wp5c-test.log p4-wp5c.txt wp5c-logs.tar.gz; do
    [ -f "../$O/$f" ] && cp "../$O/$f" "$DEST/"
  done
  if [ -d "../$O/els" ]; then
    mkdir -p "$DEST/els"
    cp ../"$O"/els/* "$DEST/els/" 2>/dev/null || true
  fi
  if ! grep -q '^| commit |' STATUS.md 2>/dev/null; then
    {
      echo '# CI evidence index'
      echo ''
      echo 'Generated by CI (build-i2pd-fork and build-core). To verify any'
      echo 'build/test claim for a commit: read `runs/<sha>/` in this branch.'
      echo ''
      echo '| commit | date_utc | overall | unit_tests | validation | run |'
      echo '|---|---|---|---|---|---|'
    } > STATUS.md
  fi
  { sed -n '1,7p' STATUS.md; echo "$row"; sed -n '8,$p' STATUS.md | head -19; } > STATUS.md.tmp
  mv STATUS.md.tmp STATUS.md
  git add -A
  git commit -q -m "$EVIDENCE_MSG"
  if [ "$PUSH" = 1 ]; then
    # HTTP/1.1: the failed pushes ended in "HTTP/2 stream was not closed cleanly"
    git -c http.version=HTTP/1.1 push -q origin HEAD:ci-evidence
  fi
}

pushed=0
for try in 1 2 3 4 5 6 7 8; do
  if ( publish_once ); then pushed=1; break; fi
  echo "evidence push attempt $try failed -- retrying" >&2
  # jobs of one run push to the same branch: a random part of the wait
  sleep $((try * 5 + $(( $(od -An -N1 -tu1 /dev/urandom | tr -d " ") % 10 ))))
done
rm -rf .evidence-workdir
[ "$pushed" = 1 ] || { echo "evidence NOT recorded" >&2; exit 1; }
[ "$overall" = success ] || exit 1
