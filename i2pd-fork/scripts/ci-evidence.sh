#!/bin/sh
# ci-evidence.sh — collect and commit CI run evidence for a build-i2pd-fork run
# to the ci-evidence branch (never main). Run from the repository root after
# build.log has been accumulated by prior workflow steps.
#
# Round 6 hardening: "success" is declared only after *validating* build.log
# (works even when step outcomes claim success). The checks are:
#   V1  build.log contains "OK: N patch(es) applied" with N == number of
#       files in i2pd-fork/patches
#   V2  build.log contains the "all checks passed" line of every fork unit
#       test (key ring, preload, allowlist, I2CP LeaseSet, F-8 CBOR, control
#       channel, I2CP over a Unix socket; F-5 events; E-6 LeaseSet limits;
#       F-9 datagram sender check; LeaseSet static key), the F-7 surface check
#       in both images and the E-9 cold-start audit of the regular image
#   V3  build.log does NOT contain "No rule to make target"
#   V4  number of "Applying:" lines equals number of patch files (round 7)
#   V5  at least one build-log line per patched source .cpp (round 7)
#   V6  round 8 item 2: INIM_TEST_HOOKS build markers both present --
#       "OK: MaybeLoadTestKeyRing absent in regular build" and
#       "OK: MaybeLoadTestKeyRing present in INIM_TEST_HOOKS build"
#   V7  e1 evidence isolation: srv_identity in each <mode>.txt (case*, f4*, ctl1, e3) == 'Local
#       address' of the SAME run dir's srv.log; for els*, ctl2, ev*, e2, e4, e6, dg1, e10, apb, e5, e7 and e9 (srv's
#       Destination is an I2CP session) srv_store_hash == the first F-12
#       accept line of that srv.log; a missing identifier is FAIL
#   V8  round 13: e1 completeness + no key material -- exactly one run dir
#       per expected case, each case*.txt carries its PASS markers and no
#       FAIL line; at most one failed first attempt per case
#       (failed-<case>-<UTC>, kept by the ci-e1-cases.sh retry, named in the
#       record as passed on retry; not validated by V7); no *.keys / *.destkeys / router.info / keyring*.json /
#       data/ / wdir/ / netDb/ / peerProfiles/ anywhere under e1/. The
#       expected cases are those of the job's part (E1_PART, e1-parts.txt;
#       docs/plans/ci-e1-parts.md), all parts when E1_PART is not set
#   V9  F-10 (f10 job, f10.log): the Android library libinim_i2pd.so built from
#       the pinned, checksummed sources and its checks A2-A8 passed
#   V10 F-10 (f10 job, f10.log): the Linux i2pd and the Android library each
#       built twice under different conditions and identical (R1-R3)
#       V9/V10 run when JOB_NAME=f10 or F10_EXPECTED=1 and fail closed then.
# If any check fails the record is written as overall: invalid regardless of
# what the actions runner reports. Default status is "unconfirmed", not
# "success". This is called *even on red runs* (if: always()).
#
# Usage (from the workflow Record evidence step, or locally for a manual run):
#   SHA=<full sha> OVERALL=<job.status: success|failure> \
#   WF_NAME=... RUN_URL=... \
#   S_DEPS=success S_FETCH=success ... (step outcomes) \
#   [CLONE_URL=<authenticated clone url>] [PUSH=0] \
#   i2pd-fork/scripts/ci-evidence.sh
set -eu

SHA="${SHA:-$(git rev-parse HEAD)}"
JOB_OVERALL="${OVERALL:-unconfirmed}"
WF_NAME="${WF_NAME:-build-i2pd-fork}"
RUN_URL="${RUN_URL:-}"
S_DEPS="${S_DEPS:-not_run}"
S_FETCH="${S_FETCH:-not_run}"
S_PATCHES="${S_PATCHES:-not_run}"
S_BUILD="${S_BUILD:-not_run}"
S_TESTS="${S_TESTS:-not_run}"
S_SELFTEST="${S_SELFTEST:-}"
S_CASES="${S_CASES:-}"
S_F10="${S_F10:-}"
F10_LOG="${F10_LOG:-f10.log}"
JOB_NAME="${JOB_NAME:-build}"
PUSH="${PUSH:-1}"
DATE_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
LOG_FILE="build.log"

# ---------- validation of build.log (the authoritative record) ----------
overall="$JOB_OVERALL"
evidence_notes=""
E1_RETRIED=""
if [ ! -f "$LOG_FILE" ]; then
  overall="invalid"
  evidence_notes="$evidence_notes V1=missing-log V2=missing-log V3=missing-log V4=missing-log V5=missing-log"
else
  expected=$(ls i2pd-fork/patches/*.patch 2>/dev/null | wc -l)
  ok_line=$(grep -c '^OK: [0-9]* patch(es) applied' "$LOG_FILE" || true)
  ok_n=$(grep -o 'OK: [0-9]* patch(es) applied' "$LOG_FILE" | head -1 | cut -d' ' -f2 || true)
  if [ "$ok_line" -ge 1 ] && [ "$ok_n" = "$expected" ]; then
    v1=ok
    echo "V1 patches applied: $ok_n/$expected -- ok"
  else
    v1=FAIL
    echo "V1 patches applied: saw '${ok_n:-none}', expected $expected -- FAIL" >&2
  fi

  if grep -q 'test-keyring-revocation: all checks passed' "$LOG_FILE" &&      grep -q 'test-keyring-preload: all checks passed' "$LOG_FILE" &&      grep -q 'test-allowlist: all checks passed' "$LOG_FILE" &&      grep -q 'test-i2cp-els: all checks passed' "$LOG_FILE" &&      [ "$(grep -c 'test-i2cp-session-options: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-allowlist-outbound: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-outbound-pinned: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-new-session-replay: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-ratchet-sync: all checks passed' "$LOG_FILE")" -ge 2 ] &&      grep -q 'test-cbor: all checks passed' "$LOG_FILE" &&      grep -q 'test-control: all checks passed' "$LOG_FILE" &&      grep -q 'test-i2cp-unix: all checks passed' "$LOG_FILE" &&      grep -q 'test-events: all checks passed' "$LOG_FILE" &&      grep -q 'test-leaseset-limits: all checks passed' "$LOG_FILE" &&      grep -q 'test-datagram-sender: all checks passed' "$LOG_FILE" &&      grep -q 'test-ratchet-static-key: all checks passed' "$LOG_FILE" &&      grep -q 'test-stripped-surfaces: all checks passed' "$LOG_FILE" &&      [ "$(grep -c 'test-transit: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-log-stop: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-leaseset-verify: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-embed: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-open-hash: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-tunnel-build-path: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-queue-wait: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-netdb: all checks passed' "$LOG_FILE")" -ge 2 ] &&      [ "$(grep -c 'test-hidden-router: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-leaseset-publish: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-first-routers: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-i2cp-session-id: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-network-changed: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-silent-path: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-ratchet-reply-keys: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-ratchet-order: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-ratchet-talk: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-i2cp-stop: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-path: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-ntcp2-pending: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-leaseset-request: all checks passed' "$LOG_FILE")" -ge 2 ] && [ "$(grep -c 'test-router-info-age: all checks passed' "$LOG_FILE")" -ge 2 ] &&      grep -q 'f7-surface-check (regular): all checks passed' "$LOG_FILE" &&      grep -q 'f7-surface-check (hooks): all checks passed' "$LOG_FILE" &&      grep -q 'e9-coldstart (regular): all checks passed' "$LOG_FILE"; then
    v2=ok
    echo "V2 unit-test markers (revocation + preload + allowlist + i2cp-els + i2cp-session-options in both images + allowlist-outbound in both images + outbound-pinned in both images + new-session-replay and ratchet-sync in both images + cbor + control + i2cp-unix + events + leaseset-limits + datagram-sender + ratchet-static-key + stripped-surfaces + transit + log-stop + leaseset-verify + embed + open-hash + tunnel-build-path + queue-wait + netdb + hidden-router + leaseset-publish + first-routers + network-changed + silent-path + ratchet-reply-keys + ratchet-order + ratchet-talk + i2cp-stop + path + ntcp2-pending in both images + F-7 surface check regular/hooks + E-9 cold start regular): ok" >&2
  else
    v2=FAIL
    echo "V2 unit-test markers (revocation + preload + allowlist + i2cp-els + i2cp-session-options in both images + allowlist-outbound in both images + outbound-pinned in both images + new-session-replay and ratchet-sync in both images + cbor + control + i2cp-unix + events + leaseset-limits + datagram-sender + ratchet-static-key + stripped-surfaces + transit + log-stop + leaseset-verify + embed + open-hash + tunnel-build-path + queue-wait + netdb + hidden-router + leaseset-publish + first-routers + network-changed + silent-path + ratchet-reply-keys + ratchet-order + ratchet-talk + i2cp-stop + path + ntcp2-pending in both images + F-7 surface check regular/hooks + E-9 cold start regular): NOT FOUND -- FAIL" >&2
  fi

  if grep -q 'No rule to make target' "$LOG_FILE"; then
    v3=FAIL
    echo "V3 'No rule to make target' present (patch 2..n NOT applied) -- FAIL" >&2
  else
    v3=ok
    echo "V3 'No rule to make target' absent -- ok" >&2
  fi

  # V4 (round 7 item 3): every patch must have been really applied --
  # count "Applying:" lines == number of patch files.
  applying_n=$(grep -c '^Applying:' "$LOG_FILE" || true)
  if [ "$applying_n" = "$expected" ]; then
    v4=ok
    echo "V4 Applying: lines $applying_n/$expected -- ok"
  else
    v4=FAIL
    echo "V4 Applying: lines $applying_n/$expected -- FAIL" >&2
  fi

  # V5 (round 7 item 3): at least one compiler line per source file changed by
  # the patch series (Destination|Blinding|LeaseSet|I2CP|Garlic cpp files;
  # F-8: InimCbor|InimControl|InimLocalSocket|ClientContext; F-5: TunnelPool;
  # F-9: InimDatagram; 0013: Datagram, Streaming; F-7: InimSurfaces, Daemon, Log;
  # F-10: InimEmbed, Config; 0027, 0028: Tunnel; F-13: InimNetDb, NetDb, RouterInfo;
  # F-14: RouterContext, Transports, SSU2, NetDbRequests; 0035: FirstRouters, NTCP2, util; 0042: TunnelGateway, TestPath).
  v5=ok
  for src in Destination Blinding LeaseSet I2CP Garlic InimCbor InimControl InimLocalSocket ClientContext TunnelPool InimDatagram Datagram Streaming InimSurfaces Daemon Log InimEmbed Config Tunnel InimNetDb NetDb RouterInfo RouterContext Transports SSU2 NetDbRequests FirstRouters NTCP2 util TunnelGateway TestPath; do
    # the patch hunks modify "$src.cpp" under some directory; we require the
    # build log to contain at least one compile/mention line for that file.
    if ! grep -q "$src\.cpp" "$LOG_FILE"; then
      v5=FAIL
      echo "V5 no compile line for $src.cpp -- FAIL" >&2
    fi
  done
  if [ "$v5" = ok ]; then
    echo "V5 compile lines present for all patched sources -- ok"
  fi

  # V6 (round 8 item 2): INIM_TEST_HOOKS code compiled BOTH ways -- hook
  # symbol absent in the regular build and present in the hook build.
  # Same for the key-removal watcher symbol (test-hook design note, condition 6)
  # MaybeStartTestKeyRingRemove -- the patch is not accepted without it.
  v6=ok
  if ! grep -q 'OK: MaybeLoadTestKeyRing absent in regular build' "$LOG_FILE"; then
    v6=FAIL
    echo "V6 regular-build 'hook absent' marker missing -- FAIL" >&2
  fi
  if ! grep -q 'OK: MaybeLoadTestKeyRing present in INIM_TEST_HOOKS build' "$LOG_FILE"; then
    v6=FAIL
    echo "V6 INIM_TEST_HOOKS 'hook present' marker missing -- FAIL" >&2
  fi
  if ! grep -q 'OK: MaybeStartTestKeyRingRemove absent in regular build' "$LOG_FILE"; then
    v6=FAIL
    echo "V6 regular-build 'watcher absent' marker missing (test hooks, patch 0003) -- FAIL" >&2
  fi
  if ! grep -q 'OK: MaybeStartTestKeyRingRemove present in INIM_TEST_HOOKS build' "$LOG_FILE"; then
    v6=FAIL
    echo "V6 INIM_TEST_HOOKS 'watcher present' marker missing (test hooks, patch 0003) -- FAIL" >&2
  fi
  if ! grep -q 'OK: MaybeStartTestAllowlistCtl absent in regular build' "$LOG_FILE" || \
     ! grep -q 'OK: MaybeStartTestAllowlistCtl present in INIM_TEST_HOOKS build' "$LOG_FILE"; then
    v6=FAIL
    echo "V6 allowlist test-hook markers missing (patch 0005) -- FAIL" >&2
  fi
  if ! grep -q 'OK: TestPaths absent in regular build' "$LOG_FILE" || \
     ! grep -q 'OK: TestPaths present in INIM_TEST_HOOKS build' "$LOG_FILE"; then
    v6=FAIL
    echo "V6 test-path markers missing (patch 0042) -- FAIL" >&2
  fi
  # F-7 (patch 0014): f7-build-check.sh in both images -- stripped sources
  # not in libi2pdclient.a / obj/daemon, no symbols, UPnP refused; server
  # tunnels present only in the test-hook image.
  if ! grep -q 'OK: F-7 surfaces absent in regular build' "$LOG_FILE" || \
     ! grep -q 'OK: F-7 surfaces absent in INIM_TEST_HOOKS build (server tunnels present)' "$LOG_FILE"; then
    v6=FAIL
    echo "V6 F-7 build-check markers missing (patch 0014) -- FAIL" >&2
  fi
  if [ "$v6" = ok ]; then
    echo "V6 INIM_TEST_HOOKS and F-7 build markers all present -- ok"
  fi
  # V7 (round 10 item 4): e1 evidence isolation -- for every copied case*.txt,
  # srv_identity must match 'Local address' in the SAME run dir's srv.log.
  # E1_DIR defaults to './e1'; pass via env if laid out differently.
  v7=ok
  E1_DIR="${E1_DIR:-e1}"
  if [ -d "$E1_DIR" ]; then
    for d in "$E1_DIR"/*/; do
      [ -d "$d" ] || continue
      # a failed first attempt (failed-<mode>-<UTC>, ci-e1-cases.sh retry) is kept
      # for diagnosis, not validated: it may have died before naming srv
      case "$(basename "$d")" in failed-*) continue ;; esac
      for c in "$d"case*.txt "$d"f4*.txt "$d"els*.txt "$d"ctl*.txt "$d"ev*.txt "$d"e2*.txt "$d"e4*.txt "$d"e6*.txt "$d"dg1*.txt "$d"e3*.txt "$d"e10*.txt "$d"apb*.txt "$d"e5*.txt "$d"e7*.txt "$d"e9*.txt "$d"tr1*.txt "$d"lsq1*.txt "$d"nd1*.txt "$d"nh1*.txt; do
        [ -f "$c" ] || continue
        case "$(basename "$c")" in
          els*|ctl2*|ev*|e2*|e4*|e6*|dg1*|e10*|apb*|e5*|e7*|e9*|nh1*)
            # ADR-018 (and F-8 ctl2): srv's Destination is an I2CP session (no 'Local address');
            # the store hash derived from srv.keys binds srv.log to this run
            sid_case=$(grep -aoE 'srv_store_hash=[a-z2-7]+' "$c" | head -1 | cut -d= -f2)
            sid_log=$(grep -aoE 'I2CP: F-12: Encrypted LeaseSet2 accepted: store hash [a-z2-7]+' "$d/srv.log" 2>/dev/null | head -1 | awk '{print $NF}') ;;
          *)
            sid_case=$(grep -aoE 'srv_identity=[a-z0-9]+' "$c" | head -1 | cut -d= -f2)
            sid_log=$(grep -aoE 'Local address [a-z0-9]+\.b32\.i2p' "$d/srv.log" 2>/dev/null | head -1 | awk '{print $3}' | sed 's/\.b32\.i2p//') ;;
        esac
        # round 13: an identifier that cannot be read is FAIL, never a silent
        # pass (same rule as e1-lib.sh v7_identity_check, round 12 D1).
        if [ -z "$sid_case" ] || [ -z "$sid_log" ]; then
          v7=FAIL
          echo "V7 $c identity not evaluated (case='$sid_case' srv.log='$sid_log') -- FAIL" >&2
        elif [ "$sid_case" != "$sid_log" ]; then
          v7=FAIL
          echo "V7 $c srv_identity=$sid_case != srv.log Local address=$sid_log -- FAIL" >&2
        fi
      done
      # foreign case files: none allowed (round 10 item 3). Round 16: generic
      # rule instead of a fixed list -- a run dir "<case>-<UTC>/" may hold
      # only "<case>.txt" (so case4/case5/nc dirs validate, and a case file
      # copied into another case's dir still fails).
      own=$(basename "$d"); own="${own%%-*}.txt"
      if [ ! -f "$d$own" ]; then
        v7=FAIL; echo "V7 $d has no $own -- FAIL" >&2
      fi
      for c in "$d"case*.txt "$d"f4*.txt "$d"els*.txt "$d"ctl*.txt "$d"ev*.txt "$d"e2*.txt "$d"e4*.txt "$d"e6*.txt "$d"dg1*.txt "$d"e3*.txt "$d"e10*.txt "$d"apb*.txt "$d"e5*.txt "$d"e7*.txt "$d"e9*.txt "$d"tr1*.txt "$d"lsq1*.txt "$d"nd1*.txt "$d"nh1*.txt; do
        [ -f "$c" ] || continue
        case "$c" in
          "$d$own") : ;;
          *) v7=FAIL; echo "V7 unexpected file $c -- FAIL" >&2 ;;
        esac
      done
    done
    if [ "$v7" = ok ]; then
      echo "V7 e1 evidence identity/foreign-file check -- ok"
    fi
  else
    # round 11 item R5: if the e1 job actually ran (E1_EXPECTED=1 set by the
    # workflow when e1 steps executed), a missing e1/ dir must FAIL, not skip.
    if [ "${E1_EXPECTED:-0}" = "1" ]; then
      v7=FAIL
      echo "V7 e1 job ran but $E1_DIR missing -- FAIL" >&2
    else
      v7=skipped
    fi
  fi
  # V8 (round 13): completeness of the e1 case set + no key material.
  v8=skipped
  if [ -d "$E1_DIR" ]; then
    v8=ok
    # E1_CASES exported by ci-e1-cases.sh does not reach this separate
    # workflow step: the modes come from the same file, e1-parts.txt, for the
    # same part (E1_PART); an empty list is FAIL, never a pass.
    e1_modes="${E1_CASES:-}"
    if [ -z "$e1_modes" ]; then
      . i2pd-fork/scripts/e1-parts.sh
      e1_modes=$(e1_part_modes i2pd-fork/scripts/e1-parts.txt "${E1_PART:-}" || true)
    fi
    if [ -z "$e1_modes" ]; then
      v8=FAIL; echo "V8 no modes for part '${E1_PART:-}' in i2pd-fork/scripts/e1-parts.txt -- FAIL" >&2
    fi
    # failed first attempts: at most one per mode of this part, each a real run
    # of that mode; the mode itself must still pass below (one retry, not more)
    e1_retried=""
    for d in "$E1_DIR"/failed-*/; do
      [ -d "$d" ] || continue
      fm=$(basename "$d"); fm="${fm#failed-}"; fm="${fm%%-*}"
      case " $e1_modes " in
        *" $fm "*) ;;
        *) v8=FAIL; echo "V8 failed attempt $(basename "$d") is not a mode of this part -- FAIL" >&2; continue ;;
      esac
      [ -f "$d$fm.txt" ] || { v8=FAIL; echo "V8 failed attempt $(basename "$d"): $fm.txt missing -- FAIL" >&2; }
      case " $e1_retried " in
        *" $fm "*) v8=FAIL; echo "V8 $fm: more than one failed attempt -- FAIL" >&2 ;;
        *) e1_retried="$e1_retried $fm" ;;
      esac
    done
    E1_RETRIED="${e1_retried# }"
    for c in $e1_modes; do
      n=0; cdir=""
      for d in "$E1_DIR/$c"-*/; do
        [ -d "$d" ] || continue
        n=$((n + 1)); cdir="$d"
      done
      if [ "$n" -ne 1 ]; then
        v8=FAIL; echo "V8 $c: expected exactly 1 run dir under $E1_DIR, found $n -- FAIL" >&2
        continue
      fi
      f="$cdir$c.txt"
      if [ ! -f "$f" ]; then
        v8=FAIL; echo "V8 $c: $f missing -- FAIL" >&2; continue
      fi
      if grep -aqE '^ *FAIL|E1_SECRET_SCAN_INVALID' "$f"; then
        v8=FAIL; echo "V8 $c: FAIL line in $f -- FAIL" >&2
      fi
      case "$c" in
        case1)  need="OK(V7)|PASS: identity MATCH" ;;
        case1b) need="OK(V7)|PASS: identity MATCH|VERDICT(1b): OK" ;;
        case2|case3) need="OK(V7)|OK(NC)|HostReply result=1" ;;
        # round 16: cases 4/5 + negative controls (markers printed by e1-run.sh)
        case4)  need="OK(V7)|OK(case4): ratchet session established|OK(case4): hook line result=removed|OK(case4): srv used the seeded LeaseSet key|OK(case4): LeaseSet cache evicted|OK(case4): post-removal resolve fail-closed" ;;
        case5)  need="OK(V7)|OK(case5): cache hit|OK(case5): lookup attribution positive control|OK(case5): LeaseSet cache evicted|OK(case5): post-removal resolve fail-closed" ;;
        case4nc) need="OK(V7)|OK(case4nc): no hook line|OK(case4nc): no LeaseSet cache evicted|OK(case4nc): delivery after the removal point" ;;
        case5nc) need="OK(V7)|OK(case5nc): no hook line|OK(case5nc): no LeaseSet cache evicted" ;;
        # cases 6/7 (matrix round 18: "case6, case7 are added to the V8
        # evidence lineage"); markers printed by e1-run.sh
        case6)  need="OK(V7)|OK(case6): LAS expiry marker in cli.log|OK(case6): temporal markers|OK(case6): per-send status attribution|OK(case6): derived store hash|OK(case6): delivery of send1|OK(case6): delivery of send2|OK(case6): delivery of send3|OK(case6): resolve1:|OK(case6): resolve2:|OK(case6): refresh:|OK(case6): identity hash:|PASS (scenario expectations" ;;
        case7)  need="OK(V7)|OK(case7): gate: type-5=2/2|OK(case7): rejection with 'no per-client auth' suffix|OK(case7): no 'no key ring entry'" ;;
        # F-4 stand cases (docs/plans/f4-test-matrix.md)
        f4allow)  need="OK(V7)|OK(f4allow): srv allowlist enabled with 1 key|OK(f4allow): srv received send1|OK(f4allow): no F-4 drop for the allowlisted sender|PASS (scenario expectations" ;;
        f4deny)   need="OK(V7)|OK(f4deny): srv allowlist enabled with 1 key|OK(f4deny): F-4 dropped the probe's New Session(s)|OK(f4deny): no srv receipt of send1|OK(f4deny): drop counter lines=|OK(f4deny): no per-packet failure lines|PASS (scenario expectations" ;;
        f4revoke) need="OK(V7)|OK(f4revoke): srv allowlist enabled with 1 key|OK(f4revoke): srv received send1 before the removal|OK(f4revoke): hook: key removed and the live session revoked|OK(f4revoke): no srv receipt in [removal..+30s]|OK(f4revoke): new session from the removed key dropped|OK(f4revoke): no srv receipt of send3|PASS (scenario expectations" ;;
        # ADR-018 stand modes (docs/plans/adr018-test-matrix.md)
        els1)      need="OK(V7)|OK(els1): C1:|OK(els1): C2:|OK(els1): C3:|OK(els1): 1:|OK(els1): 2:|OK(els1): 3:|OK(els1): 4:|PASS (scenario expectations" ;;
        els2)      need="OK(V7)|OK(els2): C1:|OK(els2): C2:|OK(els2): C3:|OK(els2): 1:|OK(els2): 2:|PASS (scenario expectations" ;;
        elsdeny)   need="OK(V7)|OK(elsdeny): C1:|OK(elsdeny): C2:|OK(elsdeny): C3:|OK(elsdeny): 1:|OK(elsdeny): 2:|OK(elsdeny): 3:|OK(elsdeny): 4:|PASS (scenario expectations" ;;
        elsrevoke) need="OK(V7)|OK(elsrevoke): C1:|OK(elsrevoke): C2:|OK(elsrevoke): C3:|OK(elsrevoke): 1:|OK(elsrevoke): 2:|OK(elsrevoke): 3:|OK(elsrevoke): 4:|PASS (scenario expectations" ;;
        # F-8 stand modes (docs/plans/f8-test-matrix.md)
        ctl1)      need="OK(V7)|OK(ctl1): 0:|OK(ctl1): S1: cli TCP 7654 refused|OK(ctl1): S1/S3: cli.log|OK(ctl1): S2: cli i2cp socket mode 0600|OK(ctl1): S2: cli ctl socket mode 0600|OK(ctl1): S3: cli i2cp: other user refused by the file mode|OK(ctl1): S3: cli ctl: other user refused by the file mode|OK(ctl1): S3: cli i2cp: other user closed by the router|OK(ctl1): S3: cli ctl: other user closed by the router|OK(ctl1): S4: cli control hello v=1|OK(ctl1): 1:|OK(ctl1): 2:|OK(ctl1): 3:|OK(ctl1): 4:|OK(ctl1): 5:|OK(ctl1): 6:|OK(ctl1): 7:|PASS (scenario expectations" ;;
        ctl2)      need="OK(V7)|OK(ctl2): 0:|OK(ctl2): S1: srv TCP 7655 refused|OK(ctl2): S1/S3: srv.log|OK(ctl2): S2: srv i2cp socket mode 0600|OK(ctl2): S2: srv ctl socket mode 0600|OK(ctl2): S3: srv i2cp: other user refused by the file mode|OK(ctl2): S3: srv ctl: other user refused by the file mode|OK(ctl2): S3: srv i2cp: other user closed by the router|OK(ctl2): S3: srv ctl: other user closed by the router|OK(ctl2): S4: srv control hello v=1|OK(ctl2): S1: cli TCP 7654 refused|OK(ctl2): S1/S3: cli.log|OK(ctl2): S2: cli i2cp socket mode 0600|OK(ctl2): S2: cli ctl socket mode 0600|OK(ctl2): S3: cli i2cp: other user refused by the file mode|OK(ctl2): S3: cli ctl: other user refused by the file mode|OK(ctl2): S3: cli i2cp: other user closed by the router|OK(ctl2): S3: cli ctl: other user closed by the router|OK(ctl2): S4: cli control hello v=1|OK(ctl2): 1:|OK(ctl2): 2:|OK(ctl2): 3:|OK(ctl2): 4:|OK(ctl2): 5:|PASS (scenario expectations" ;;
        # F-5 stand modes (docs/plans/f5-test-matrix.md)
        ev1)       need="OK(V7)|OK(ev1): 1:|OK(ev1): 2:|OK(ev1): 3:|OK(ev1): 4:|OK(ev1): 5:|OK(ev1): 6:|OK(ev1): 7:|OK(ev1): 8:|OK(ev1): 9:|PASS (scenario expectations" ;;
        ev2)       need="OK(V7)|OK(ev2): 1:|OK(ev2): 2:|OK(ev2): 3:|OK(ev2): 4:|OK(ev2): 5:|OK(ev2): 6:|OK(ev2): 7:|PASS (scenario expectations" ;;
        # E-2 stand mode (docs/plans/e2-test-matrix.md)
        e2)        need="OK(V7)|OK(e2): 0:|OK(e2): C0:|OK(e2): 1:|OK(e2): 2:|OK(e2): 3:|OK(e2): 4:|OK(e2): 5:|OK(e2): 6:|OK(e2): 7:|OK(e2): 8:|OK(e2): 9:|OK(e2): 10:|PASS (scenario expectations" ;;
        # E-4 stand mode (docs/plans/e4-test-matrix.md)
        e4)        need="OK(V7)|OK(e4): 0:|OK(e4): C0:|OK(e4): 1:|OK(e4): 2:|OK(e4): 3:|OK(e4): 4:|OK(e4): 5:|OK(e4): 6:|OK(e4): 7:|OK(e4): 8:|PASS (scenario expectations" ;;
        # E-6 stand mode (docs/plans/e6-test-matrix.md)
        e6)        need="OK(V7)|OK(e6): 0:|OK(e6): C0:|OK(e6): 1:|OK(e6): 2:|OK(e6): 3:|OK(e6): 4:|OK(e6): 5:|PASS (scenario expectations" ;;
        # F-9 stand mode (docs/plans/f9-test-matrix.md)
        dg1)       need="OK(V7)|OK(dg1): 0:|OK(dg1): C0:|OK(dg1): 1:|OK(dg1): 2:|OK(dg1): 3:|OK(dg1): 4:|OK(dg1): 5:|OK(dg1): 6:|OK(dg1): 7:|OK(dg1): 8:|OK(dg1): 9:|PASS (scenario expectations" ;;
        # E-3 stand mode (docs/plans/e3-test-matrix.md)
        e3)        need="OK(V7)|OK(e3): 0:|OK(e3): C0:|OK(e3): 1:|OK(e3): 2:|OK(e3): 3:|OK(e3): 4:|OK(e3): 5:|OK(e3): 6:|OK(e3): 7:|DONE (measurements recorded" ;;
        # E-10 stand mode (docs/plans/e10-test-matrix.md)
        e10)       need="OK(V7)|OK(e10): 0:|OK(e10): C0:|OK(e10): 1:|OK(e10): 2:|OK(e10): 3:|OK(e10): 4:|OK(e10): 5:|OK(e10): 6:|DONE (measurements recorded" ;;
        # F-6 stand mode (docs/plans/f6-test-matrix.md)
        tr1)       need="OK(V7)|OK(tr1): 0:|OK(tr1): 1:|OK(tr1): 2:|OK(tr1): 3:|OK(tr1): 4:|OK(tr1): 5:|OK(tr1): 6:|OK(tr1): 7:|OK(tr1): 8:|OK(tr1): 9:|OK(tr1): 10:|OK(tr1): srv.log:|PASS (scenario expectations" ;;
        # Appendix B stand mode (docs/plans/appendix-b-test-matrix.md)
        apb)       need="OK(V7)|OK(apb): 0:|OK(apb): C0:|OK(apb): 1:|OK(apb): 2:|OK(apb): 3:|OK(apb): 4:|OK(apb): 5:|OK(apb): 6:|OK(apb): 7:|OK(apb): 8:|OK(apb): 9:|OK(apb): 10:|OK(apb): 11:|OK(apb): 12:|DONE (apb: facts recorded" ;;
        # E-5 stand mode (docs/plans/e5-test-matrix.md)
        e5)        need="OK(V7)|OK(e5): 0:|OK(e5): C0:|OK(e5): 1:|OK(e5): 2:|OK(e5): 3:|OK(e5): 4:|OK(e5): 5:|OK(e5): 6:|OK(e5): 7:|OK(e5): 8:|OK(e5): 9:|OK(e5): 10:|OK(e5): 11:|DONE (e5: facts recorded" ;;
        # E-7 stand mode (docs/plans/e7-test-matrix.md)
        e7)        need="OK(V7)|OK(e7): 0:|OK(e7): C0:|OK(e7): 1:|OK(e7): 2:|OK(e7): 3:|OK(e7): 4:|OK(e7): 5:|OK(e7): 6:|OK(e7): 7:|OK(e7): 8:|DONE (e7: facts recorded" ;;
        # E-9 stand mode, part A (docs/plans/e9-test-matrix.md)
        e9)        need="OK(V7)|OK(e9): 0:|OK(e9): A1:|OK(e9): A2:|OK(e9): A3:|OK(e9): A4:|OK(e9): A5:|OK(e9): A6:|DONE (e9: facts recorded" ;;
        # F-13 and patch 0026 stand modes (docs/plans/f13-netdb.md)
        nd1)       need="OK(V7)|OK(nd1): 0:|OK(nd1): 1:|OK(nd1): 2:|OK(nd1): 3:|OK(nd1): 4:|OK(nd1): 5:|OK(nd1): 6:|OK(nd1): 7:|OK(nd1): 8:|OK(nd1): 9:|OK(nd1): 10:|OK(nd1): 11:|OK(nd1): logs:|PASS (scenario expectations" ;;
        nh1)       need="OK(V7)|OK(nh1): 0:|OK(nh1): 1:|OK(nh1): 2:|OK(nh1): 3:|OK(nh1): 4:|OK(nh1): 5:|PASS (scenario expectations" ;;
        # F-14 stand mode (docs/plans/f14-hidden-router.md, network-changed.md)
        hr1)       need="OK(hr1): 0:|OK(hr1): 1:|OK(hr1): 2:|OK(hr1): 3:|OK(hr1): 4:|OK(hr1): 5:|OK(hr1): 6:|OK(hr1): 7:|OK(hr1): 8:|OK(hr1): 9:|hr1: stock i2pd 1: i2pd version 2.61.0|hr1: stock i2pd 2: i2pd version 3.0.0|PASS (scenario expectations" ;;
        # patch 0017 stand mode (docs/plans/i2cp-ls-update.md)
        lsq1)      need="OK(V7)|OK(lsq1): 0:|OK(lsq1): 1:|OK(lsq1): 2:|OK(lsq1): 3:|OK(lsq1): cli.log:|PASS (scenario expectations" ;;
        *)      need="OK(V7)" ;;
      esac
      old_ifs=$IFS; IFS='|'
      for m in $need; do
        grep -aqF "$m" "$f" || { v8=FAIL; echo "V8 $c: marker '$m' missing in $f -- FAIL" >&2; }
      done
      IFS=$old_ifs
    done
    bad=$(find "$E1_DIR" \( -name '*.keys' -o -name '*.destkeys' -o -name 'router.info' \
            -o -name 'keyring*.json' -o -name 'routerInfo-*.dat' \) -print 2>/dev/null | head -5)
    badd=$(find "$E1_DIR" -type d \( -name data -o -name wdir -o -name netDb -o -name peerProfiles \) -print 2>/dev/null | head -5)
    if [ -n "$bad$badd" ]; then
      v8=FAIL; echo "V8 key material / router state under $E1_DIR: $bad $badd -- FAIL" >&2
    fi
    [ "$v8" = ok ] && echo "V8 e1 case set complete, markers present, no key material -- ok"
  elif [ "${E1_EXPECTED:-0}" = "1" ]; then
    v8=FAIL
  fi
  # V9/V10 (F-10): the f10 job's log. Skipped in other jobs, fail closed in f10.
  v9=skipped; v10=skipped
  if [ "$JOB_NAME" = f10 ] || [ "${F10_EXPECTED:-0}" = "1" ]; then
    if [ ! -f "$F10_LOG" ]; then
      v9=FAIL; v10=FAIL; echo "V9/V10 $F10_LOG missing -- FAIL" >&2
    else
      v9=ok
      for m in 'OK: NDK 29.0.14206865' \
               'OK: openssl-3.5.10.tar.gz sha256 809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03' \
               'OK: boost_1_89_0.tar.gz sha256 9de758db755e8330a01d995b0a24d09798048400ac25c03fc5ea9be364b13c93' \
               'OK: i2pd libraries (libi2pdembed.a: InimEmbed.o, Daemon.o; no UnixDaemon.o)' \
               'OK: AArch64 ELF shared library' \
               'OK: SONAME libinim_i2pd.so, NEEDED only system libraries' \
               'OK: no TEXTREL' \
               'OK: exported symbols are the 8 inim_router_* functions only' \
               'OK: LOAD segments aligned to 16 KB' \
               'OK: no build, NDK, tree or home path in the library' \
               'OK: libinim_i2pd.so arm64-v8a sha256 '; do
        grep -qF "$m" "$F10_LOG" || { v9=FAIL; echo "V9 marker '$m' missing in $F10_LOG -- FAIL" >&2; }
      done
      [ "$v9" = ok ] && echo "V9 F-10 Android library markers (A1-A8) -- ok"
      v10=ok
      for m in 'OK: F-10 reproducible: Linux i2pd ' \
               'OK: F-10 reproducible: libinim_i2pd.so arm64-v8a ' \
               'OK: R3 Linux: neither build directory in i2pd' \
               'OK: R3 Android: no build directory and no NDK path in the library' \
               'OK: F-10 reproducibility check (all)'; do
        grep -qF "$m" "$F10_LOG" || { v10=FAIL; echo "V10 marker '$m' missing in $F10_LOG -- FAIL" >&2; }
      done
      if grep -q '^FAIL' "$F10_LOG"; then v10=FAIL; echo "V10 FAIL line in $F10_LOG -- FAIL" >&2; fi
      [ "$v10" = ok ] && echo "V10 F-10 reproducible builds (R1-R3) -- ok"
    fi
  fi
  if [ "$v1" = "FAIL" ] || [ "$v2" = "FAIL" ] || [ "$v3" = "FAIL" ] || [ "$v4" = "FAIL" ] || [ "$v5" = "FAIL" ] || [ "$v6" = "FAIL" ] || [ "$v7" = "FAIL" ] || [ "$v8" = "FAIL" ] || [ "$v9" = "FAIL" ] || [ "$v10" = "FAIL" ]; then
    overall="invalid"
    evidence_notes="$evidence_notes V1=$v1 V2=$v2 V3=$v3 V4=$v4 V5=$v5 V6=$v6 V7=$v7 V8=$v8 V9=$v9 V10=$v10"
    echo "evidence validation FAILED -- record marked invalid (job status was: $JOB_OVERALL)" >&2
  else
    evidence_notes="$evidence_notes V1=ok V2=ok V3=ok V4=ok V5=ok V6=ok V7=$v7 V8=$v8 V9=$v9 V10=$v10"
    echo "evidence validation PASS"
  fi
fi

# the e1 job runs in parts that share one evidence directory: each part keeps
# its own record, result-part<N>.txt (docs/plans/ci-e1-parts.md)
RESULT_NAME=result.txt
JOB_CELL="$JOB_NAME"
if [ "$JOB_NAME" = e1 ] && [ -n "${E1_PART:-}" ]; then
  RESULT_NAME="result-part$E1_PART.txt"
  JOB_CELL="e1/part$E1_PART"
fi

# ---------- write result.txt ----------
{
  echo "workflow: $WF_NAME"
  echo "job: $JOB_CELL"
  echo "run: $RUN_URL"
  echo "commit: $SHA"
  echo "date_utc: $DATE_UTC"
  echo "steps:"
  echo "  checkout: success"
  echo "  install_deps: $S_DEPS"
  echo "  fetch_upstream: $S_FETCH"
  echo "  apply_patches: $S_PATCHES"
  echo "  build: $S_BUILD"
  echo "  unit_tests: $S_TESTS"
  if [ -n "$S_SELFTEST" ]; then
    echo "  e1_selftest: $S_SELFTEST"
  fi
  if [ -n "$S_CASES" ]; then
    echo "  e1_cases: $S_CASES"
    echo "  e1_passed_on_retry: ${E1_RETRIED:-none}"
  fi
  if [ -n "$S_F10" ]; then
    echo "  f10_android_and_repro: $S_F10"
  fi
  echo "evidence_validation:$evidence_notes"
  echo "overall: $overall"
} > result.txt

# receipt of the exact patch contents committed in this repo at $SHA
( cd i2pd-fork/patches && sha256sum ./*.patch ) > patches.sha256

# ---------- publish to the ci-evidence branch ----------
# Round 13 (review item E): the build job keeps runs/<sha>/{result.txt,
# build.log,patches.sha256}. Any other job (e1) writes ONLY into
# runs/<sha>/<job>/<run id>-<attempt>/ -- it never overwrites the build job's
# record, and two workflow runs on the same commit never mix their case dirs.
# The push is retried on a concurrent update of the branch (two dispatches).
RUN_ID="${GITHUB_RUN_ID:-${RUN_URL##*/}}"
RUN_ATTEMPT="${GITHUB_RUN_ATTEMPT:-1}"
if [ "$JOB_NAME" = build ]; then
  DEST="runs/$SHA"
else
  DEST="runs/$SHA/$JOB_NAME/${RUN_ID:-local}-$RUN_ATTEMPT"
fi
if [ "$JOB_NAME" = build ]; then
  tests_cell="$S_TESTS"
elif [ "$JOB_NAME" = f10 ]; then
  tests_cell="f10:${S_F10:-not_run}"
else
  tests_cell="$JOB_NAME:${S_CASES:-not_run}"
fi
retry_note=""
[ -n "$E1_RETRIED" ] && retry_note=" passed_on_retry=$(echo "$E1_RETRIED" | tr ' ' ',')"
row="| $SHA | $DATE_UTC | $overall | $tests_cell | job=$JOB_CELL$evidence_notes$retry_note | $RUN_URL |"

# the evidence commit's message: one per job run (its DATE_UTC)
EVIDENCE_MSG="evidence: $SHA $JOB_CELL $overall ($DATE_UTC)"

publish_once() {
  rm -rf .evidence-workdir
  git init -q .evidence-workdir
  cd .evidence-workdir
  git config user.name "inim-ci"
  git config user.email "ci@inim.local"
  if [ -n "${CLONE_URL:-}" ]; then
    git remote add origin "$CLONE_URL"
  else
    git remote add origin "$(git -C .. remote get-url origin)"
  fi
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
    echo "# CI evidence index" > STATUS.md
  fi

  mkdir -p "$DEST"
  if [ "$JOB_NAME" = build ]; then
    cp ../result.txt ../build.log ../patches.sha256 "$DEST/"
  else
    cp ../result.txt "$DEST/$RESULT_NAME"
    cp ../patches.sha256 "$DEST/"
  fi
  # F-10: the f10 job's log and the library's checksums
  if [ "$JOB_NAME" = f10 ] && [ -f "../$F10_LOG" ]; then
    cp "../$F10_LOG" "$DEST/"
    [ -f ../f10-android/SHA256SUMS ] && cp ../f10-android/SHA256SUMS "$DEST/libinim_i2pd.SHA256SUMS"
  fi
  # E-1 case evidence (V7/V8 layout): the run dirs verified above.
  if [ -d "../$E1_DIR" ]; then
    for d in ../"$E1_DIR"/*/; do
      [ -d "$d" ] || continue
      cp -r "$d" "$DEST/"
    done
  fi

  # STATUS.md: newest first, table of the latest 20 runs, filled by CI.
  # Existing rows keep any "REVOKED" annotations verbatim (round 7 item 2).
  if ! grep -q '^| commit |' STATUS.md 2>/dev/null; then
    {
      echo '# CI evidence index'
      echo ''
      echo 'Generated by the `build-i2pd-fork` workflow (Record evidence step). To verify any'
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
  echo "evidence push attempt $try failed (concurrent update?) -- retrying" >&2
  # parallel parts push to the same branch: a random part of the wait
  # keeps them from meeting again
  sleep $((try * 7 + $(( $(od -An -N1 -tu1 /dev/urandom | tr -d " ") % 10 ))))
done
rm -rf .evidence-workdir
if [ "$pushed" != 1 ]; then
  echo "evidence for $SHA NOT published after 8 attempts" >&2
  exit 1
fi
if [ "$PUSH" = 1 ]; then
  echo "evidence for $SHA ($JOB_CELL) pushed to ci-evidence: $DEST (overall: $overall)"
else
  echo "evidence for $SHA ($JOB_CELL) recorded locally (PUSH=0): $DEST (overall: $overall)"
fi
