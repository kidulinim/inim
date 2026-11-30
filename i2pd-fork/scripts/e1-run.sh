#!/usr/bin/env bash
# e1-run.sh — run E-1 cases on the loopback stand (INIM, test-network ONLY).
# Review round 8 item 7: one script runs the whole stand in one CI step, logs
# under $WDIR/e1-logs/ (workflow copies them to runs/<sha>/e1/).
# Usage: bash i2pd-fork/scripts/e1-run.sh [case1|case2|case3|case4|case5|case6|case7|all]
set +e

HERE=$(cd "$(dirname "$0")" && pwd)
WDIR="${WDIR:-/tmp/e1-stand}"
E1MAT="${E1MAT:-/tmp/e1-mat}"   # materials (keys/tunnels) survive e1-stand's rm -rf
I2PD_SRC="${I2PD_SRC:-/home/i2pd-src}"
I2PD="${I2PD:-$I2PD_SRC/i2pd}"
CASE="${1:-case1}"
HELPER="$E1MAT/e1-keyhelper"
FF_COUNT="${FF_COUNT:-2}"
RUN_ID="${CASE}-$(date -u +%Y%m%dT%H%M%SZ)"
LOGDIR="$E1MAT/e1-logs/$RUN_ID"
mkdir -p "$E1MAT" "$LOGDIR"
echo "[e1-run] run-id=$RUN_ID"
echo "[e1-run] building e1-keyhelper"
# No -Wl,--unresolved-symbols: helper must link cleanly against libi2pd.a
# (review round 9 item 4.7 -- verified: links without the escape hatch).
g++ -std=c++20 -I"$I2PD_SRC/libi2pd" \
    "$HERE/e1-keyhelper.cpp" "$I2PD_SRC/libi2pd.a" \
    -lssl -lcrypto -lz -lboost_program_options -lpthread -o "$HELPER" || {
  echo "helper build FAILED"; exit 1; }

echo "[e1-run] generating server keys"
"$HELPER" gen "$E1MAT/srv.keys" > /dev/null || { echo "srv keygen FAILED"; exit 1; }
echo "[e1-run] generating probe keys (independent identity)"
"$HELPER" gen "$E1MAT/cli.keys" > /dev/null || { echo "cli keygen FAILED"; exit 1; }
CLI_RAW=$("$HELPER" derive "$E1MAT/cli.keys")
IFS=';' read -r CLI_K64 CLI_PUB CLI_A_PUB CLI_A_PRIV CLI_B33 CLI_BLINDED <<< "$CLI_RAW"
echo "[e1-run] probe ident=${CLI_B33}"
SRV_RAW=$("$HELPER" derive "$E1MAT/srv.keys")
IFS=';' read -r SRV_K64 SRV_PUB SRV_AUTH_PUB SRV_AUTH_PRIV SRV_B33 SRV_BLINDED <<< "$SRV_RAW"
echo "[e1-run] srv b33=$SRV_B33 blinded_ident=$SRV_BLINDED"

# Server tunnel (srv): publishes an ENCRYPTED LeaseSet2 (type 5) with DH
# per-client auth. The client-auth public key (SRV_AUTH_PUB) is encoded as
# "name:base64" per ClientDestination::ReadAuthKey.
cat > "$E1MAT/srv-tunnels.conf" <<TUN
[e1srv]
type = server
host = 127.0.0.1
port = 65535
keys = srv.destkeys
signaturetype = 7
cryptotype = 4
i2cp.leaseSetType = 5
i2cp.leaseSetAuthType = 1
i2cp.leaseSetClient.dh.000 = 0:$SRV_AUTH_PUB
TUN
cp "$E1MAT/srv.keys" "$E1MAT/srv.destkeys"

# Client (cli): key-ring preload for experiment E-1 (INIM_TEST_HOOKS). Case 1
# key = the exact X25519 private key whose public half the server authorises.
case "$CASE" in
  case1|case1b)
    KEYRING_BODY="[{ \"blinded_ident_b64\": \"$SRV_BLINDED\", \"key_b64\": \"$SRV_AUTH_PRIV\", \"peer_static_keys_b64\": [] }]";;
  case2)
    # round 9.1 item 2: a RANDOM valid 32-byte X25519 key (not zeros)
    WRONG_KEY_B64=$(head -c 32 /dev/urandom | base64 -w0)
    KEYRING_BODY="[{ \"blinded_ident_b64\": \"$SRV_BLINDED\", \"key_b64\": \"$WRONG_KEY_B64\", \"peer_static_keys_b64\": [] }]";;
  case3) KEYRING_BODY="[]";;
  *)     KEYRING_BODY="[{ \"blinded_ident_b64\": \"$SRV_BLINDED\", \"key_b64\": \"$SRV_AUTH_PRIV\", \"peer_static_keys_b64\": [] }]";;
esac
{
  echo "$KEYRING_BODY"
} > "$E1MAT/keyring.json"
cat "$E1MAT/keyring.json"
echo "[e1-run] server tunnel + keyring ($CASE) generated"

echo "[e1-run] starting stand (e1-stand.sh, FF_COUNT=$FF_COUNT)"
# The stand startup (loopback NTCP2 mesh convergence) is flaky: 'Can't find
# floodfill' transients and type-5 replication races can burn a single start.
# Round 10 item 8: retry the INFRASTRUCTURE start up to 3x (bounded, honest),
# but the case verdict (probe + checks) always runs normally on the started
# stand -- retries never change a case result.
STAND_STARTED=0
STAND_ATTEMPTS=0
for attempt in 1 2 3; do
  for f in /tmp/e1-stand/*.pid; do kill -9 $(cat $f 2>/dev/null) 2>/dev/null; done
  echo "[e1-run] stand start attempt $attempt/3"
  STAND_ATTEMPTS=$attempt
  FF_COUNT=$FF_COUNT bash "$HERE/e1-stand.sh" start 2>&1 | tee "$LOGDIR/stand-attempt$attempt.txt"
  STAND_RC=${PIPESTATUS[0]}
  if [ "$STAND_RC" = "0" ]; then
    cp "$LOGDIR/stand-attempt$attempt.txt" "$LOGDIR/stand.txt"
    STAND_STARTED=1
    break
  fi
  echo "[e1-run] stand attempt $attempt failed (rc=$STAND_RC), retrying"
done
if [ "$STAND_STARTED" != "1" ]; then
  cp "$LOGDIR/stand-attempt3.txt" "$LOGDIR/stand.txt" 2>/dev/null
  echo "[e1-run] E1_STAND_FAILED after $STAND_ATTEMPTS attempts -- aborting $CASE."
  for r in ff1 ff2 srv cli; do
    cp "$WDIR/$r.stdout" "$LOGDIR/$r-standfail.log" 2>/dev/null
  done
  echo "stand_attempts=$STAND_ATTEMPTS" > "$LOGDIR/stand_attempts.txt"
  echo "E1_CASE_${CASE^^}_RC=2"
  exit 2
fi
# round 10 (3): every attempt kept in evidence; count recorded; no retries
# after the probe starts.
echo "stand_attempts=$STAND_ATTEMPTS" | tee -a "$LOGDIR/stand.txt" | tee "$LOGDIR/stand_attempts.txt"

echo "[e1-run] waiting for server destination to publish encrypted LeaseSet2 ..."
# e1-stand already waited for the mesh; here we additionally wait until the
# server destination really publishes its encrypted LeaseSet2 (visible in the
# srv log). Bounded wait with progress, not a blind sleep.
pub_wait=0
while [ $pub_wait -lt 60 ]; do
  if grep -aq "Published LeaseSet verified" "$WDIR/srv.stdout" 2>/dev/null; then
    echo "[e1-run] LeaseSet2 published and verified (${pub_wait}s)"
    break
  fi
  if grep -aq "Can't publish LeaseSet" "$WDIR/srv.stdout" 2>/dev/null; then
    echo "[e1-run] srv reports publish failure — fail hard (round 9 item 4.6)"
    echo "E1_CASE_${CASE^^}_RC=2"
    exit 2
  fi
  sleep 5
  pub_wait=$((pub_wait + 5))
  echo "[e1-run] publish wait: ${pub_wait}s"
done

echo
echo "[e1-run] run probe: $CASE"
# HostLookup name form: <b33>.b32.i2p — AddressBook::GetAddress strips the
# suffix and parses the rest as a blinded address (B33_ADDRESS_THRESHOLD=52
# chars; base32 b33 is 56 chars, so it takes the blinded path).
PROBE_MODE="$CASE"
case "$CASE" in
  case1b) PROBE_MODE="case1b";;
  case1)  PROBE_MODE="case1";;
esac
python3 "$HERE/e1-probe.py" $PROBE_MODE 127.0.0.1 7654 "${SRV_B33}.b32.i2p" "$HELPER" "$E1MAT/cli.keys" "$E1MAT/srv.keys" 60 \
  2>&1 | tee "$LOGDIR/$CASE.txt"
PROBE_RC=${PIPESTATUS[0]}

# round 10 item 5.1: negative controls must FAIL if the expected reason
# lines are missing from cli.log (fail the run loudly, not just report).
if [ "$CASE" = "case2" ] || [ "$CASE" = "case3" ]; then
  {
    echo ""
    echo "---- fail-closed reason extraction (round 10 item 5.1) ----"
  } >> "$LOGDIR/$CASE.txt"
  if [ "$CASE" = "case2" ]; then
    R1=$(grep -ac "LeaseSet2: Client cookie DH not found" "$WDIR/cli.stdout")
    R2=$(grep -ac "Destination: New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout")
    R3=$(grep -ac "1 entry(ies) registered" "$WDIR/cli.stdout")
    grep -a "LeaseSet2: Client cookie DH not found\|New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout" | head -8 >> "$LOGDIR/$CASE.txt"
    if [ "$R1" -lt 1 ] || [ "$R2" -lt 1 ] || [ "$R3" -lt 1 ]; then
      echo "  FAIL(NC): expected reason lines missing (cookie:$R1 newremote:$R2 keyring1:$R3)" >> "$LOGDIR/$CASE.txt"
      PROBE_RC=1
    fi
    if grep -aq "HostReply result=0" "$LOGDIR/$CASE.txt"; then
      echo "  FAIL(NC): HostReply result=0 seen -- negative control must never resolve" >> "$LOGDIR/$CASE.txt"
      PROBE_RC=1
    fi
  else
    R1=$(grep -ac "F-1: no key ring entry" "$WDIR/cli.stdout")
    R2=$(grep -ac "csk_i is not provided" "$WDIR/cli.stdout")
    R3=$(grep -ac "Destination: New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout")
    R4=$(grep -ac "0 entry(ies) registered" "$WDIR/cli.stdout")
    grep -a "F-1: no key ring entry\|csk_i is not provided\|New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout" | head -12 >> "$LOGDIR/$CASE.txt"
    if [ "$R1" -lt 1 ] || [ "$R2" -lt 1 ] || [ "$R3" -lt 1 ] || [ "$R4" -lt 1 ]; then
      echo "  FAIL(NC): expected reason lines missing (noring:$R1 csk:$R2 newremote:$R3 keyring0:$R4)" >> "$LOGDIR/$CASE.txt"
      PROBE_RC=1
    fi
    if grep -aq "HostReply result=0" "$LOGDIR/$CASE.txt"; then
      echo "  FAIL(NC): HostReply result=0 seen -- negative control must never resolve" >> "$LOGDIR/$CASE.txt"
      PROBE_RC=1
    fi
  fi
fi

# round 10 item 2.3: case 1b PASS requires ALL THREE:
#  (a) MessageStatus=4 seen (enforced in e1-probe.py),
#  (b) positive receive line in srv.log within [send_time-5s, send_time+15s],
#  (c) NO AEAD verification failed / Can't handle ECIES errors in that window.
if [ "$CASE" = "case1b" ] && [ "$PROBE_RC" = "0" ]; then
  SEND_TS=$(grep -aoE 'send_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
  [ -z "$SEND_TS" ] && SEND_TS=$(grep -aoE 'send_time_utc=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
  {
    echo "---- case 1b srv-side checks (round 10 item 2.3) ----"
    echo "  send_time_local=$SEND_TS window=[t_send .. t_send+15s] (same scale as i2pd log timestamps)"
  } >> "$LOGDIR/$CASE.txt"
  python3 - "$WDIR/srv.stdout" "$SEND_TS" >> "$LOGDIR/$CASE.txt" << 'PYEOF'
import sys, re, datetime
log, ts0 = open(sys.argv[1], errors='replace').read().splitlines(), sys.argv[2]
t = datetime.datetime.strptime(ts0, "%H:%M:%S")
ws = t.strftime("%H:%M:%S")   # round 10 (1): window starts at t_send, not before
we = (t + datetime.timedelta(seconds=15)).strftime("%H:%M:%S")
pos_line = re.compile(r'(Missing datagram destination|Missing streaming destination|Data: Unexpected protocol|HandleDataMessage|handle message payload)')
neg_line = re.compile(r"(Can't handle ECIES|AEAD verification failed)")
pos = []; neg = []
for line in log:
    m = re.match(r'^(\d\d:\d\d:\d\d)', line)
    if not m: continue
    ts = m.group(1)
    if ws > we:   # midnight wrap: accept either side
        inwin = (ts >= ws) or (ts <= we)
    else:
        inwin = (ws <= ts <= we)
    if not inwin: continue
    if pos_line.search(line): pos.append(line)
    if neg_line.search(line): neg.append(line)
for line in neg: print(f"  ERR: {line}")
for line in pos: print(f"  POS: {line}")
if neg:
    print("  VERDICT(1b): FAIL -- AEAD/ratchet errors in delivery window")
    sys.exit(1)
if not pos:
    print("  VERDICT(1b): FAIL -- no positive receive line in window")
    sys.exit(1)
print("  VERDICT(1b): OK -- positive receive line in window, no errors")
PYEOF
  if [ $? -ne 0 ]; then
    PROBE_RC=1
  fi
fi

# round 9 item 8: identity mapping + type-5 replication evidence
cp "$WDIR/mapping.txt" "$LOGDIR/mapping.txt" 2>/dev/null
{
  echo "probe_ident=$CLI_B33"
  echo "srv_b33=$SRV_B33"
} >> "$LOGDIR/mapping.txt"
for n in ff1 ff2; do
  grep -ah "Store request: LeaseSet2 of type 5" "$WDIR/$n.stdout" > "$LOGDIR/type5-$n.txt" 2>/dev/null
done

echo "[e1-run] stop stand"
bash "$HERE/e1-stand.sh" stop 2>&1 | tee -a "$LOGDIR/stand.txt"

echo "[e1-run] collect logs (run-isolated, this run only)"
for r in ff1 ff2 srv cli; do
  cp "$WDIR/$r.stdout" "$LOGDIR/$r.log" 2>/dev/null
done
cp "$WDIR/mapping.txt" "$LOGDIR/mapping.txt" 2>/dev/null
for n in ff1 ff2; do
  grep -a "Store request: LeaseSet2 of type 5" "$WDIR/$n.stdout" > "$LOGDIR/type5-$n.txt" 2>/dev/null
done

# round 10 item 3.2 (V7): srv_identity in $CASE.txt must match the Local
# address line in the SAME run's srv.log -- proves no foreign files.
SRV_IDENT_LOG=$(grep -aoE 'Local address [a-z0-9]+\.b32\.i2p' "$WDIR/srv.stdout" | head -1 | cut -d' ' -f3 | sed 's/\.b32\.i2p//')
SRV_IDENT_CASE=$(grep -aoE 'srv_identity=[a-z0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
if [ -n "$SRV_IDENT_LOG" ] && [ -n "$SRV_IDENT_CASE" ]; then
  if [ "$SRV_IDENT_LOG" != "$SRV_IDENT_CASE" ]; then
    echo "  FAIL(V7): srv_identity in case log ($SRV_IDENT_CASE) != Local address in srv.log ($SRV_IDENT_LOG)" >> "$LOGDIR/$CASE.txt"
    PROBE_RC=1
  else
    echo "  OK(V7): srv_identity == Local address in srv.log" >> "$LOGDIR/$CASE.txt"
  fi
fi

# round 10 item 5.3: secret scan over the run dir before anything is
# accepted as evidence. Any hit deletes the file and invalidates the run.
echo "[e1-run] secret scan (round 10 item 5.3)"
SECRET_ITEMS=("$SRV_K64" "$SRV_AUTH_PRIV" "$CLI_K64" "$WRONG_KEY_B64")
LEAK_FOUND=0
for f in "$LOGDIR"/*; do
  [ -f "$f" ] || continue
  for s in "${SECRET_ITEMS[@]}"; do
    [ -n "$s" ] && [ "${#s}" -gt 20 ] || continue
    if grep -qF "$s" "$f" 2>/dev/null; then
      echo "  LEAK: $(basename "$f") contains a secret value -- NOT for evidence" >> "$LOGDIR/$CASE.txt" 2>/dev/null
      rm -f "$f"
      LEAK_FOUND=1
    fi
  done
done
if [ "$LEAK_FOUND" != "0" ]; then
  echo "E1_SECRET_SCAN_INVALID"
  PROBE_RC=1
fi

# round 10 item 3: env.txt -- full reproducibility record
{
  echo "type: local run (not CI; CI job e1 to follow per round 10 item 6)"
  echo "run_id: $RUN_ID"
  echo "date_utc: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "case: $CASE (FF_COUNT=$FF_COUNT)"
  echo "kernel: $(uname -srmo 2>/dev/null || uname -a)"
  echo "g++: $(g++ --version 2>/dev/null | head -1)"
  echo "boost_libs: $(ldd "$HELPER" 2>/dev/null | grep -i boost | head -2)"
  echo "python3: $(python3 --version 2>&1)"
  echo "i2pd_base_upstream: 635b013a4cd61e0d35c0a189e3d6f42c9c09f2b4"
  echo "i2pd_tree_head: $(git -C "$I2PD_SRC" log --oneline -1 2>/dev/null || echo '(patched tree, no .git)')"
  echo "inim_repo_head: $(git -C "$HERE/../.." rev-parse HEAD 2>/dev/null || echo '?')"
  echo "inim_tree_status:"
  git -C "$HERE/../.." status --porcelain 2>/dev/null | head -5 | sed 's/^/  /'
  echo "script_sha256:"
  for s in e1-run.sh e1-stand.sh e1-probe.py e1-keyhelper.cpp; do
    echo "  $s $(sha256sum "$HERE/$s" 2>/dev/null | cut -d' ' -f1)"
  done
  echo "i2pd_binary_sha256: $(sha256sum "$I2PD" 2>/dev/null | cut -d' ' -f1)"
  echo "i2pd_binary_version: $("$I2PD" --version 2>/dev/null | head -1 || echo '?')"
  echo "patches:"
  for p in "$HERE"/../../i2pd-fork/patches/*.patch; do
    [ -f "$p" ] && echo "  $(basename "$p") $(sha256sum "$p" | cut -d' ' -f1)"
  done
  echo "command: bash i2pd-fork/scripts/e1-run.sh $CASE (FF_COUNT=$FF_COUNT)"
} > "$LOGDIR/env.txt" 2>/dev/null

echo "[e1-run] case $CASE done rc=$PROBE_RC"
echo "E1_CASE_${CASE^^}_RC=$PROBE_RC"
exit $PROBE_RC