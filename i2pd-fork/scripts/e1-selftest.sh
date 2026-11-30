#!/usr/bin/env bash
# e1-selftest.sh -- self-check for negative-control logic in e1-run.sh
# (round 10 item 6). Uses synthetic cli.stdout files: a negative-control
# reason check MUST fail (non-zero) when expected reason lines are missing,
# and pass when they are present. No stand, no network, no keys.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
TMP=$(mktemp -d /tmp/e1-selftest-XXXXXX)
trap 'rm -rf "$TMP"' EXIT
FAIL=0

run_nc_check() {  # $1=case $2=dir with cli.stdout -- mimics e1-run.sh block
  local CASE="$1" WDIR="$2" PROBE_RC=0
  if [ "$CASE" = "case2" ]; then
    R1=$(grep -ac "LeaseSet2: Client cookie DH not found" "$WDIR/cli.stdout")
    R2=$(grep -ac "Destination: New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout")
    R3=$(grep -ac "1 entry(ies) registered" "$WDIR/cli.stdout")
    if [ "$R1" -lt 1 ] || [ "$R2" -lt 1 ] || [ "$R3" -lt 1 ]; then PROBE_RC=1; fi
    if grep -aq "HostReply result=0" "$WDIR/cli.stdout"; then PROBE_RC=1; fi
  else
    R1=$(grep -ac "F-1: no key ring entry" "$WDIR/cli.stdout")
    R2=$(grep -ac "csk_i is not provided" "$WDIR/cli.stdout")
    R3=$(grep -ac "Destination: New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout")
    R4=$(grep -ac "0 entry(ies) registered" "$WDIR/cli.stdout")
    if [ "$R1" -lt 1 ] || [ "$R2" -lt 1 ] || [ "$R3" -lt 1 ] || [ "$R4" -lt 1 ]; then PROBE_RC=1; fi
    if grep -aq "HostReply result=0" "$WDIR/cli.stdout"; then PROBE_RC=1; fi
  fi
  return $PROBE_RC
}

echo "[selftest] T1: case2 with complete reason lines -> expect PASS (rc=0)"
D="$TMP/t1"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: keyring.json: 1 entry(ies) registered, 0 rejected
LeaseSet2: Client cookie DH not found
Destination: New remote encrypted LeaseSet2 failed
EOF
run_nc_check case2 "$D"; [ $? -eq 0 ] && echo "  OK" || { echo "  FAIL: should pass"; FAIL=1; }

echo "[selftest] T2: case2 MISSING reason lines -> expect FAIL (rc!=0)"
D="$TMP/t2"; mkdir -p "$D"
printf 'TestKeyRingPreload: 1 entry(ies) registered, 0 rejected\n' > "$D/cli.stdout"
run_nc_check case2 "$D"; [ $? -ne 0 ] && echo "  OK" || { echo "  FAIL: must fail when lines missing"; FAIL=1; }

echo "[selftest] T3: case3 with complete reason lines -> expect PASS (rc=0)"
D="$TMP/t3"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: keyring.json: 0 entry(ies) registered, 0 rejected
Destination: F-1: no key ring entry for abcdef=, decrypting without a key (spec v0.10: fail closed)
LeaseSet2: Can't calculate authCookie: csk_i is not provided
Destination: New remote encrypted LeaseSet2 failed
EOF
run_nc_check case3 "$D"; [ $? -eq 0 ] && echo "  OK" || { echo "  FAIL: should pass"; FAIL=1; }

echo "[selftest] T4: case3 MISSING csk_i line -> expect FAIL (rc!=0)"
D="$TMP/t4"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: keyring.json: 0 entry(ies) registered, 0 rejected
Destination: F-1: no key ring entry for abcdef=, decrypting without a key (spec v0.10: fail closed)
Destination: New remote encrypted LeaseSet2 failed
EOF
run_nc_check case3 "$D"; [ $? -ne 0 ] && echo "  OK" || { echo "  FAIL: must fail when csk_i missing"; FAIL=1; }

echo "[selftest] T5: case2 with HostReply result=0 (forbidden for NC) -> expect FAIL"
D="$TMP/t5"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: 1 entry(ies) registered, 0 rejected
LeaseSet2: Client cookie DH not found
Destination: New remote encrypted LeaseSet2 failed
HostReply result=0
EOF
run_nc_check case2 "$D"; [ $? -ne 0 ] && echo "  OK" || { echo "  FAIL: result=0 must fail NC"; FAIL=1; }

if [ "$FAIL" = "0" ]; then
  echo "[selftest] ALL PASS"
  exit 0
else
  echo "[selftest] SOME FAILURES"
  exit 1
fi