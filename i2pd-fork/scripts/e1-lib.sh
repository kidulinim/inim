#!/usr/bin/env bash
# e1-lib.sh -- shared E-1 check logic (round 11 item R2).
# Sourced by BOTH e1-run.sh and e1-selftest.sh, so the selftest exercises the
# very same code the runner uses. Never executes anything on source; all
# functions are pure.

# Negative-control reason check (case2/case3). Returns 0 = reason OK,
# 1 = missing expectation. $1=case $2=dir containing cli.stdout
nc_reason_check() {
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

# case 1b window check (round 11 item R2 tests 1-4).
# $1=send_time HH:MM:SS (local) $2=log file to scan
# Emits: VERDICT line + POS/ERR lines; returns 0=OK 1=FAIL.
case1b_window_check() {
  python3 - "$1" "$2" << 'PYEOF'
import sys, re, datetime
ts0, path = sys.argv[1], sys.argv[2]
log = open(path, errors='replace').read().splitlines()
t = datetime.datetime.strptime(ts0, "%H:%M:%S")
ws = t.strftime("%H:%M:%S")   # window starts at t_send (round 10 item 1)
we = (t + datetime.timedelta(seconds=15)).strftime("%H:%M:%S")
pos_line = re.compile(r'(Missing datagram destination|Missing streaming destination|Data: Unexpected protocol|HandleDataMessage|handle message payload)')
neg_line = re.compile(r"(Can't handle ECIES|AEAD verification failed)")
pos = []; neg = []
for line in log:
    m = re.match(r'^(\d\d:\d\d:\d\d)', line)
    if not m: continue
    ts = m.group(1)
    if ws > we:   # midnight wrap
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
}

# V7 identity check (round 12 item D1.3): srv_identity in the case log must
# match the Local address line in the SAME run's srv.log -- proves no foreign
# files. Never skips silently: an empty identifier is a FAIL, not a pass.
# $1=case log file (contains srv_identity=...) $2=srv log (contains 'Local
# address <b32>.b32.i2p'). Returns 0 = match, 1 = mismatch/missing data.
# Emits one verdict line to stdout.
v7_identity_check() {
  local CASE_LOG="$1" SRV_LOG="$2"
  local SRV_IDENT_LOG SRV_IDENT_CASE
  SRV_IDENT_LOG=$(grep -aoE 'Local address [a-z0-9]+\.b32\.i2p' "$SRV_LOG" 2>/dev/null | head -1 | cut -d' ' -f3 | sed 's/\.b32\.i2p//')
  SRV_IDENT_CASE=$(grep -aoE 'srv_identity=[a-z0-9]+' "$CASE_LOG" 2>/dev/null | head -1 | cut -d= -f2)
  if [ -z "$SRV_IDENT_LOG" ] || [ -z "$SRV_IDENT_CASE" ]; then
    echo "  FAIL(V7: not evaluated): missing identifier (srv.log='$SRV_IDENT_LOG' case='$SRV_IDENT_CASE')"
    return 1
  fi
  if [ "$SRV_IDENT_LOG" != "$SRV_IDENT_CASE" ]; then
    echo "  FAIL(V7): srv_identity in case log ($SRV_IDENT_CASE) != Local address in srv.log ($SRV_IDENT_LOG)"
    return 1
  fi
  echo "  OK(V7): srv_identity == Local address in srv.log"
  return 0
}

# Secret scan (round 10 item 5.3 + round 11 item R4).
# Scans all given files for any of: raw base64 secret, I2P base64 alphabet
# variant (-/. <-> +/), with/without '=' padding, hex variant, and every
# base64-ish line of any secret .keys file listed in E1_SECRET_KEYSFILE.
# $@=files to scan. Uses env: E1_SECRET_ITEMS (space-separated list of secret
# strings), E1_SECRET_KEYSFILE (optional path to a raw .keys file, lines
# included as extra secrets).
secret_scan() {
  local leak=0
  python3 - "$@" << 'PYEOF'
import os, sys, base64, binascii
secrets = os.environ.get("E1_SECRET_ITEMS", "").split()
kf = os.environ.get("E1_SECRET_KEYSFILE", "")
if kf and os.path.isfile(kf):
    for line in open(kf, errors="replace"):
        s = line.strip()
        if len(s) > 20: secrets.append(s)
def variants(s):
    out = {s}
    # I2P base64 alphabet: '-'->'+', '~'->'/'; also try inverse mapping
    out.add(s.replace('-', '+').replace('~', '/'))
    out.add(s.replace('+', '-').replace('/', '~'))
    # with and without '=' padding
    for v in list(out):
        out.add(v.rstrip('='))
    # hex variant
    for v in list(out):
        try:
            raw = base64.b64decode(v + '=' * (-len(v) % 4))
            out.add(binascii.hexlify(raw).decode())
            out.add(binascii.hexlify(raw).decode().upper())
        except Exception:
            pass
    return out
allvars = set()
for s in secrets:
    if len(s) > 6:
        allvars |= variants(s)
leak = False
for f in sys.argv[1:]:
    if not os.path.isfile(f): continue
    try: data = open(f, errors="replace").read()
    except Exception: continue
    for v in allvars:
        if v in data:
            print(f"LEAK:{f}:contains-secret-variant")
            leak = True
            break
sys.exit(1 if leak else 0)
PYEOF
  return $?
}
# ---- round 13: floodfill pair visibility (R1 mode 2) ----
# ff_sees_other <floodfill log> <other floodfill 4-char ident abbreviation>
# rc 0: this floodfill published its RouterInfo TO the other floodfill.
#       i2pd prints "Router: Publishing our RouterInfo to <abbr>. reply
#       token=..." only after NetDb::GetClosestFloodfill picked that
#       floodfill, i.e. it is known, eligible and not marked unreachable --
#       the same filter the LeaseSet flood (NetDb::Flood) uses.
# rc 1: it never did (unknown, or marked unreachable -> "blind" floodfill:
#       it would not flood srv's encrypted LeaseSet to the other floodfill).
ff_sees_other() {
  [ -n "$2" ] || return 1
  grep -aqF "Publishing our RouterInfo to $2." "$1" 2>/dev/null
}

# cff_count_after <log> <HH:MM:SS>: number of
# "Can't find floodfill to publish our RouterInfo" lines strictly after the
# given log time (i2pd prints local HH:MM:SS at the start of each line).
cff_count_after() {
  grep -ah "Can't find floodfill to publish our RouterInfo" "$1" 2>/dev/null \
    | awk -v cut="$2" 'match($0,/^[0-9][0-9]:[0-9][0-9]:[0-9][0-9]/){ ts=substr($0,1,8); if (ts > cut) c++ } END{print c+0}'
}
# ---- round 15, cases 4/5 evidence helpers (all pure, selftested) ----
# rx_in_window <log> <HH:MM:SS> <plus-seconds>:
#   count of positive receive lines (same pattern as case1b_window_check) in
#   [t, t+plus]. Emits the count; rc always 0. Used as: case4 arrival proof
#   (>0 in [send1, send1+15]); case4 negative window (==0 in [removal,
#   removal+30]); case4nc positive follow-up receive (>0 in [removal,
#   removal+30]) -- the 2nd half of the check suite.
rx_in_window() {
  python3 - "$1" "$2" "$3" << 'PYEOF'
import sys, re, datetime
path, t0, plus = sys.argv[1], sys.argv[2], int(sys.argv[3])
log = open(path, errors="replace").read().splitlines()
t = datetime.datetime.strptime(t0, "%H:%M:%S")
ws = t.strftime("%H:%M:%S")
we = (t + datetime.timedelta(seconds=plus)).strftime("%H:%M:%S")
pat = re.compile(r'(Missing datagram destination|Missing streaming destination|Data: Unexpected protocol|HandleDataMessage|handle message payload)')
n = 0
for line in log:
    m = re.match(r'^(\d\d:\d\d:\d\d)', line)
    if not m: continue
    ts = m.group(1)
    inwin = (ts >= ws) or (ts <= we) if ws > we else (ws <= ts <= we)
    if inwin and pat.search(line): n += 1
print(n)
PYEOF
}
# ls_cache_evicted <cli.log>: rc 0 if a LeaseSet cache eviction by ident was
# logged (substring match, never the exact parentheses -- the backwards
# compatibility note in round 15 item 2 says do not rely on parentheses).
ls_cache_evicted() {
  grep -aq 'Key ring entry removed' "$1" 2>/dev/null && \
    grep -aq 'LeaseSet cache evicted' "$1" 2>/dev/null
}
# sessions_terminated_logged <cli.log>: rc 0 if ratchet-session termination
# was flushed by RemoveKeyRingKey (only fires with a static key in
# peer_static_keys_b64 -- evidence of trap 1 being wired).
sessions_terminated_logged() {
  grep -aq 'sessions terminated' "$1" 2>/dev/null
}
# no_key_ring_result1 <cli.log>: rc 0 if the post-removal resolve went
# fail-closed (NoKeyRing) -- substring checks only (round 15 section 2).
no_key_ring_result1() {
  grep -aq 'no key ring entry' "$1" 2>/dev/null
}
# dblookup_growth <ff1.log> <ff2.log> <storehash_b32> <t1> <t2>:
#   number of "NetDb: DatabaseLookup for <store hash, base64> received" lines
#   across the two logs during [t1, t2]. Store hashes i2pd prints in base32
#   for Store requests and in base64 for DatabaseLookup -- convert before
#   comparing (round 15, section 2). Emits the count; rc always 0.
dblookup_growth() {
  python3 - "$1" "$2" "$3" "$4" "$5" << 'PYEOF'
import sys, re, datetime, base64
fa, fb, hash_b32, t1, t2 = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5]
raw = base64.b32decode(hash_b32.upper().rstrip('=') + '=' * (-len(hash_b32.rstrip('=')) % 8))
b64 = base64.b64encode(raw).decode().rstrip('=')
b64i = b64.replace('+', '-').replace('/', '~')  # I2P base64 alphabet variant
w1, w2 = t1, t2
pat = re.compile(r'NetDb: DatabaseLookup for (?:' + re.escape(b64) + '|' + re.escape(b64i) + r').* received')
n = 0
for path in (fa, fb):
    try:
        lines = open(path, errors='replace').read().splitlines()
    except OSError:
        continue
    for line in lines:
        m = re.match(r'^(\d\d:\d\d:\d\d)', line)
        if not m: continue
        ts = m.group(1)
        inwin = (ts >= w1) and (ts <= w2) if w1 <= w2 else (ts >= w1) or (ts <= w2)
        if inwin and pat.search(line): n += 1
print(n)
PYEOF
}
# hook_ecies_regressed <cli.log>: rc 0 if the key-removal test-hook line (patch 0003) reports a
# revoked live session: 'INIM test hook: key removal triggered for <8 chars>,
# result=removed, ecies_sessions=N->M' with N >= 1 and M < N (expected 1->0).
# The result word is taken as the token before the first comma, so the new
# ', ecies_sessions=...' tail does not break the parse. Mere presence of
# 'sessions terminated' proves nothing (round 16 item 3): this function is
# the case-4 criterion instead.
hook_ecies_regressed() {
  python3 - "$1" << 'PYEOF'
import sys, re
pat = re.compile(r'INIM test hook: key removal triggered for [^,]+, '
                 r'result=(\w+), ecies_sessions=(\d+)->(\d+)')
ok = False
for line in open(sys.argv[1], errors='replace'):
    m = pat.search(line)
    if m and m.group(1) == 'removed':
        n, m_after = int(m.group(2)), int(m.group(3))
        if n >= 1 and m_after < n:
            ok = True
print('ok' if ok else 'fail')
sys.exit(0 if ok else 1)
PYEOF
}
# srv_no_temp_keys_type4 <srv.log> <srv_b32>: rc 0 if srv never logged
# 'Creating new temporary keys of type 4 for address <srv_b32>.b32.i2p' --
# i.e. it loaded the seeded static LeaseSet key (`srv-ls.4.dat`) instead of
# generating its own (round 16 amendment, case 4 criterion).
srv_no_temp_keys_type4() {
  ! grep -aq "Creating new temporary keys of type 4 for address $2\\.b32\\.i2p" "$1" 2>/dev/null
}
# no_key_hook_line <cli.log>: rc 0 if NO key-removal test-hook line (patch 0003) is present --
# the case4nc negative control must never trigger key removal at all.
no_key_hook_line() {
  ! grep -aq 'INIM test hook: key removal triggered' "$1" 2>/dev/null
}
# ---- round 18, cases 6/7 criteria (all pure, selftested incl. mutations) ----
# no_per_client_auth_log <cli.log>: rc 0 iff the exact F-1 (patch 0001) rejection
# line is present -- 'New remote encrypted LeaseSet2 failed: no per-client
# auth'. Positive marker proving the HasClientAuth gate ran (case 7 item 2);
# only with it are the negative checks of case 7 items admissible.
no_per_client_auth_log() {
  grep -aq 'New remote encrypted LeaseSet2 failed: no per-client auth' "$1" 2>/dev/null
}
# ls_expired_logged <cli.log> <ident_b64>: rc 0 iff the LAS-expiry marker
# 'Destination: Remote LeaseSet <ident b64> expired' is present (case 6 item
# 2). REQUIRED positive proof the test condition was created -- absent line
# means FAIL even if the scenario around it "passes", per the process rule
# (round 18 item 4: negative checks never stand alone).
ls_expired_logged() {
  [ -n "$2" ] || return 1
  grep -aq "Destination: Remote LeaseSet $2 expired" "$1" 2>/dev/null
}
# msg_status_count <case.txt> <status>: number of '<- MessageStatus status=<n>'
# lines seen by the probe in that run (case 6 uses 21=NoLeaseSet twice: send2
# and send3; 4 on send2 means the cache did not expire -- FAIL, not "ok").
msg_status_count() {
  grep -ac "MessageStatus status=$2" "$1" 2>/dev/null || true
}

# send_status_list <case.txt> <tag>: prints the bracketed statuses of the
# probe line '<tag>_time_local=HH:MM:SS statuses=[...]' (round 19 item 2.4).
# Only THAT send's statuses are examined -- status 4 (success) is legal on
# send1/send4, so a whole-file search for 4 would lie about send2. Empty
# output if the tag produced no line.
send_status_list() {
  grep -aoE "^${2}_time_local=[0-9:]+ statuses=\[[^]]*\]" "$1" 2>/dev/null \
    | head -1 | sed -n 's/.*statuses=\[\([^]]*\)\].*/\1/p'
}
# send_status_has <case.txt> <tag> <status>: rc 0 iff that exact status was
# reported for that exact send.
send_status_has() {
  send_status_list "$1" "$2" | tr ',' '\n' | grep -qx "[[:space:]]*${3}[[:space:]]*"
}
# send_status_check <case.txt> <tag>: rc 0 iff this send reported 21
# (NoLeaseSet) and did NOT report 4 (success = cache did not expire).
send_status_check() {
  send_status_has "$1" "$2" 21 || return 1
  ! send_status_has "$1" "$2" 4 || return 1
  return 0
}
# b32_to_i2p_b64 <b32>: strict 32-byte IdentHash base32 -> I2P base64.
# One I2P base32 ident hash (52 chars, optional trailing '=' padding);
# decodes exactly 32 bytes; prints standard base64 translated to I2P's
# alphabet ('+' -> '-', '/' -> '~') WITH normal '=' padding. Invalid, empty,
# wrong-length or non-alphabet input -> prints nothing, rc != 0 (round 19
# reviewer item 1). Never base64 -d on base32 data; never strip final '='.
b32_to_i2p_b64() {
  python3 - "$1" << 'PYEOF'
import base64
import binascii
import re
import sys

s = sys.argv[1].strip()
if not s:
    sys.exit(1)

# An IdentHash is 32 bytes = 52 unpadded base32 characters.
s = s.rstrip("=").upper()
if not re.fullmatch(r"[A-Z2-7]{52}", s):
    sys.exit(1)

try:
    raw = base64.b32decode(s + "=" * (-len(s) % 8), casefold=True)
except (binascii.Error, ValueError):
    sys.exit(1)

if len(raw) != 32:
    sys.exit(1)

out = base64.b64encode(raw).decode("ascii")
print(out.replace("+", "-").replace("/", "~"))
PYEOF
}
# case6_send_status_check <case-log>: parses the per-send summary lines
# '<tag>_time_local=HH:MM:SS statuses=[...]' -- NOT the raw global stream.
# Rules (round 19 reviewer item 4):
#   - exactly one usable summary for send2 and one for send3;
#   - send2 must contain 21 and must NOT contain 4;
#   - send3 must contain 21 and must NOT contain 4;
#   - if send2 contains 4: special frozen-criterion diagnosis
#     'send2 got MessageStatus 4 -- cache did not expire; test condition was
#     not created';
#   - 4 on send1/send4 must NOT cause a failure;
#   - missing, malformed, duplicate or empty send2/send3 summaries fail
#     closed (nonzero);
#   - prints a per-send verdict; returns nonzero on any failure.
# No eval: the status list is parsed with regex only.
case6_send_status_check() {
  python3 - "$1" << 'PYEOF'
import re, sys

path = sys.argv[1]
try:
    lines = open(path, errors="replace").read().splitlines()
except OSError:
    print("case6_send_status_check: cannot read case log")
    sys.exit(1)

summary = re.compile(
    r'^(send[1-4])_time_local=\d\d:\d\d:\d\d statuses=\[([^\]]*)\]$')
found = {}
for ln in lines:
    m = summary.match(ln.strip())
    if not m:
        continue
    tag, body = m.group(1), m.group(2).strip()
    if body == '':
        found.setdefault(tag, []).append(None)  # malformed empty list
        continue
    items = [x.strip() for x in body.split(',')]
    codes = []
    ok = True
    for x in items:
        if not re.fullmatch(r'\d+', x):
            ok = False
            break
        codes.append(int(x))
    found.setdefault(tag, []).append(codes if ok else None)

rc = 0
def verdict(tag, expected_ok):
    global rc
    lst = found.get(tag)
    if lst is None or len(lst) != 1:
        print(f"case6[{tag}]: FAIL -- summary count {0 if lst is None else len(lst)} (expected exactly 1), failing closed")
        rc = 1
        return
    codes = lst[0]
    if codes is None:
        print(f"case6[{tag}]: FAIL -- malformed status list, failing closed")
        rc = 1
        return
    if not expected_ok:
        print(f"case6[{tag}]: statuses={codes} (informational)")
        return
    if 4 in codes:
        if tag == 'send2':
            print("case6[send2]: FAIL -- send2 got MessageStatus 4 -- cache did not expire; test condition was not created")
        else:
            print(f"case6[{tag}]: FAIL -- statuses={codes}, must not contain 4")
        rc = 1
    elif 21 not in codes:
        print(f"case6[{tag}]: FAIL -- statuses={codes}, expected 21 (NoLeaseSet)")
        rc = 1
    else:
        print(f"case6[{tag}]: OK -- statuses={codes}, 21 present, no 4")

verdict('send1', False)
verdict('send2', True)
verdict('send3', True)
verdict('send4', False)
sys.exit(rc)
PYEOF
}
# case6_time_marker_check <case-log>: strict temporal-marker audit for
# case 6 (round 19 item 2). Each marker must appear EXACTLY once, be
# well-formed HH:MM:SS, and the send2 no-delivery window end must be >= the
# send2 send anchor. Missing, duplicate or malformed markers all fail
# closed (nonzero). Verifies:
#   send2_time_local, send3_time_local, send4_time_local,
#   resolve2_start_time_local, resolve2_time_local,
#   send2_no_delivery_window_end_local.
# Anchoring: the window end is compared to send2_time_local, NOT scenario
# start. Order: send2 < send3 < window end < resolve2 start < resolve2 reply
# < send4, each step a bounded forward distance mod 24 h (midnight-safe and
# an inversion fails; see MAX_STEP below).
case6_time_marker_check() {
  python3 - "$1" << 'PYEOF'
import re, sys
path = sys.argv[1]
try:
    lines = open(path, errors="replace").read().splitlines()
except OSError:
    print("case6_time_marker_check: cannot read case log")
    sys.exit(1)

names = ["send2_time_local", "send3_time_local", "send4_time_local",
         "resolve2_start_time_local", "resolve2_time_local",
         "send2_no_delivery_window_end_local"]
# probe prints e.g. "send2_time_local=19:36:50 statuses=[1, 21]" -- the value
# may carry a trailing summary; the LEADING time must be well-formed HH:MM:SS.
T = re.compile(r'^(\d\d:\d\d:\d\d)(\s+.*)?$')
found = {n: [] for n in names}
for ln in lines:
    ln = ln.strip()
    for n in names:
        if ln.startswith(n + "="):
            raw = ln[len(n) + 1:]
            m = T.match(raw)
            found[n].append(m.group(1) if m else "!MALFORMED:" + raw)

rc = 0
bad = []
for n in names:
    vals = found[n]
    if len(vals) != 1:
        bad.append(f"{n}: count={len(vals)} (expected exactly 1)")
        rc = 1
        continue
    if vals[0].startswith("!MALFORMED:"):
        bad.append(f"{n}: malformed time {vals[0][11:]!r} (expected HH:MM:SS leading value)")
        rc = 1

def tsec(hhmmss):
    h, m, sec = (int(x) for x in hhmmss.split(":"))
    if h > 23 or m > 59 or sec > 59:
        raise ValueError(hhmmss)
    return h * 3600 + m * 60 + sec

# Bounded forward steps instead of "earlier clock time => add a day".
# A clock time earlier than its predecessor is ambiguous: a midnight
# crossing, or the two events are in the wrong order. The old rule always
# chose "midnight", so any inversion (resolve2 before the window end,
# window end before send2, send4 before resolve2) turned into a ~24 h gap
# and PASSED. The whole case-6 sequence runs well under an hour, so the
# forward distance (b - a) mod 86400 of every step must stay small; an
# inversion yields a distance close to 86400 and fails.
MAX_STEP = 1800   # s; longest legitimate step is send3 -> window end (~6.5 min)
chain = ["send2_time_local", "send3_time_local",
         "send2_no_delivery_window_end_local", "resolve2_start_time_local",
         "resolve2_time_local", "send4_time_local"]

if not rc:
    try:
        t = {n: tsec(found[n][0]) for n in names}
    except ValueError as e:
        bad.append(f"time out of range: {e}")
        rc = 1
if not rc:
    for a, b in zip(chain, chain[1:]):
        d = (t[b] - t[a]) % 86400
        if d > MAX_STEP:
            bad.append(f"order: {b}={found[b][0]} is not within {MAX_STEP} s after "
                       f"{a}={found[a][0]} (forward distance {d} s) -- events out of order")
            rc = 1
    # window duration must be >= 300 s counted from the real t_send2
    s2 = found["send2_time_local"][0]
    w_end = found["send2_no_delivery_window_end_local"][0]
    win = (t["send2_no_delivery_window_end_local"] - t["send2_time_local"]) % 86400
    if win < 300:
        bad.append(f"no-delivery window too short: {w_end} - {s2} = "
                   f"{win} s, expected >= 300 s counted from send2")
        rc = 1

for line in bad:
    print("case6_time_marker_check: FAIL --", line)
if rc == 0:
    print("case6_time_marker_check: OK -- 6 unique well-formed markers in order "
          "send2<send3<window_end<resolve2_start<resolve2<send4 (each step <= "
          f"{MAX_STEP} s), window >= 300 s from send2")
sys.exit(rc)
PYEOF
}
# dblookup_attributed <ff1.log> <ff2.log> <srv.log> <storehash_b32> <t1> <t2>:
#   floodfill "DatabaseLookup for <store hash>" lines in [t1, t2], split into
#   lookups made by srv itself and the rest. srv verifies its own publication
#   with a lookup of the SAME store hash (i2pd LeaseSetDestination::
#   HandlePublishVerificationTimer: 5-8 s after each publish, then 100 s after
#   each verification), and the floodfill line does not say who asked.
#   A lookup at T counts as srv's if ANY of:
#     (a) srv.log has a verification outcome in [T, T+3 s]: 'Published
#         LeaseSet verified' / 'LeaseSet is different than just published' /
#         "Couldn't find published LeaseSet" / "Couldn't find request for
#         encrypted LeaseSet2" (a reply to srv's own lookup arriving after the
#         request was closed; only the requester receives the reply);
#     (b) the latest srv event before T is an outcome O with T-O in [97,104] s
#         (the 100 s re-verification, even if its reply is lost);
#     (c) the latest srv event before T is a publish ('Publishing LeaseSet
#         confirmed') P with T-P in [3,11] s (post-publish verification).
#   One verification can ask more than one floodfill (seen: ff1 and ff2 in
#   the same second, one outcome), so (a) is not one-to-one. A client lookup
#   that coincides with srv's schedule is counted as srv's too: fail closed
#   (repeat the run), never a false PASS.
#   Prints 'total=N srv_verify=M other=K'; the client's lookups are 'other'.
#   rc always 0. Since 2026-12-09 no stand check uses it (case 6 uses
#   dblookup_requesters); kept with its self-tests T93-T100 for the record.
dblookup_attributed() {
  python3 - "$@" << 'PYEOF'
import sys, re, base64
fa, fb, fsrv, hash_b32, t1, t2 = sys.argv[1:7]
h = hash_b32.upper().rstrip('=')
raw = base64.b32decode(h + '=' * (-len(h) % 8))
b64 = base64.b64encode(raw).decode().rstrip('=')
b64i = b64.replace('+', '-').replace('/', '~')
ansi = re.compile(r'\x1b\[[0-9;]*m')
def sec(ts):
    hh, mm, ss = (int(x) for x in ts.split(':'))
    return hh * 3600 + mm * 60 + ss
def inwin(ts):
    return (t1 <= ts <= t2) if t1 <= t2 else (ts >= t1 or ts <= t2)
def lines(p):
    try:
        return [ansi.sub('', l) for l in open(p, errors='replace').read().splitlines()]
    except OSError:
        return []
look = re.compile(r'NetDb: DatabaseLookup for (?:' + re.escape(b64) + '|' + re.escape(b64i) + r').* received')
lookups = []
for p in (fa, fb):
    for l in lines(p):
        m = re.match(r'^(\d\d:\d\d:\d\d)', l)
        if m and inwin(m.group(1)) and look.search(l):
            lookups.append(sec(m.group(1)))
outc = re.compile(r"Destination: (Published LeaseSet verified|LeaseSet is different than just published|Couldn't find published LeaseSet|Couldn't find request for encrypted LeaseSet2)")
pub = re.compile(r'Destination: Publishing LeaseSet confirmed')
events = []   # (sec, 'O'|'P')
for l in lines(fsrv):
    m = re.match(r'^(\d\d:\d\d:\d\d)', l)
    if not m:
        continue
    if outc.search(l):
        events.append((sec(m.group(1)), 'O'))
    elif pub.search(l):
        events.append((sec(m.group(1)), 'P'))
def is_srv(t):
    if any(k == 'O' and 0 <= (e - t) % 86400 <= 3 for e, k in events):
        return True                                           # (a)
    before = [((t - e) % 86400, k) for e, k in events if 0 < (t - e) % 86400 <= 200]
    if not before:
        return False
    d, k = min(before)                                        # latest event before T
    return (k == 'O' and 97 <= d <= 104) or (k == 'P' and 3 <= d <= 11)   # (b) / (c)
mine = sum(1 for t in lookups if is_srv(t))
print(f"total={len(lookups)} srv_verify={mine} other={len(lookups) - mine}")
PYEOF
}
# dblookup_requesters <ff1.log> <ff2.log> <srv.log> <cli.log> <storehash_b32> <t1> <t2>:
#   floodfill "DatabaseLookup for <store hash>" lines in [t1, t2], each
#   attributed EXACTLY to its requester by the reply path it names (patch
#   0010, INIM_TEST_HOOKS builds). The floodfill line reads
#     NetDb: DatabaseLookup for <h> received flags=F reply tunnel T via G
#   and the requester logged, before sending,
#     Destination: DatabaseLookup for <h> sent to <ff> reply tunnel T via G
#   A reply tunnel (id T at gateway G) is built by one router for one of its
#   destinations, so a floodfill line is srv's / cli's iff srv.log / cli.log
#   has a send line with the same h, T, G at most 5 s earlier (same host
#   clock). Each send line explains one floodfill line. Everything else -- no
#   reply fields (not a hooks build), no matching send line, a match in both
#   logs -- is 'unattributed'. Case 5 counts cli + unattributed, so a lookup
#   is excluded only when srv provably made it: never a false PASS.
#   Prints 'total=N srv=M cli=K unattributed=U'. rc always 0.
dblookup_requesters() {
  python3 - "$@" << 'PYEOF'
import sys, re, base64
fa, fb, fsrv, fcli, hash_b32, t1, t2 = sys.argv[1:8]
h = hash_b32.upper().rstrip('=')
raw = base64.b32decode(h + '=' * (-len(h) % 8))
b64 = base64.b64encode(raw).decode().rstrip('=')
b64i = b64.replace('+', '-').replace('/', '~')
key = '(?:' + re.escape(b64) + '|' + re.escape(b64i) + ')=*'
ansi = re.compile(r'\x1b\[[0-9;]*m')
def sec(ts):
    hh, mm, ss = (int(x) for x in ts.split(':'))
    return hh * 3600 + mm * 60 + ss
def inwin(ts):
    return (t1 <= ts <= t2) if t1 <= t2 else (ts >= t1 or ts <= t2)
def lines(p):
    try:
        return [ansi.sub('', l) for l in open(p, errors='replace').read().splitlines()]
    except OSError:
        return []
def norm(g):
    return g.rstrip('=').replace('+', '-').replace('/', '~')
look = re.compile(r'NetDb: DatabaseLookup for ' + key + r' received\b(?:.*? reply tunnel (\d+) via ([A-Za-z0-9+/~=-]+))?')
sent = re.compile(r'Destination: DatabaseLookup for ' + key + r' sent to \S+ reply tunnel (\d+) via ([A-Za-z0-9+/~=-]+)')
recv = []   # (sec, tid|None, gw|None)
for p in (fa, fb):
    for l in lines(p):
        m = re.match(r'^(\d\d:\d\d:\d\d)', l)
        if not m or not inwin(m.group(1)):
            continue
        k = look.search(l)
        if k:
            recv.append((sec(m.group(1)), k.group(1), norm(k.group(2)) if k.group(2) else None))
def sends(p):
    out = []
    for l in lines(p):
        m = re.match(r'^(\d\d:\d\d:\d\d)', l)
        k = sent.search(l) if m else None
        if k:
            out.append([sec(m.group(1)), k.group(1), norm(k.group(2)), False])
    return out
who = {'srv': sends(fsrv), 'cli': sends(fcli)}
def match(t, tid, gw, tab):
    for s in tab:   # earliest unused send line with the same reply path, <= 5 s before
        if not s[3] and s[1] == tid and s[2] == gw and (t - s[0]) % 86400 <= 5:
            return s
    return None
n = {'srv': 0, 'cli': 0, 'unattributed': 0}
for t, tid, gw in sorted(recv):
    if tid is None:
        n['unattributed'] += 1
        continue
    hits = {w: match(t, tid, gw, tab) for w, tab in who.items()}
    found = [w for w, s in hits.items() if s]
    if len(found) == 1:
        hits[found[0]][3] = True
        n[found[0]] += 1
    else:
        n['unattributed'] += 1
print(f"total={len(recv)} srv={n['srv']} cli={n['cli']} unattributed={n['unattributed']}")
PYEOF
}
# hms_add <HH:MM:SS> <seconds>: clock time + seconds, wrapping at midnight
# (window ends such as "resolve reply + 2 s"). Bad input: no output, rc 1.
hms_add() {
  python3 - "$1" "$2" << 'PYEOF'
import re, sys
m = re.fullmatch(r'(\d\d):(\d\d):(\d\d)', sys.argv[1])
if not m or not re.fullmatch(r'-?\d+', sys.argv[2]):
    sys.exit(1)
h, mi, s = (int(x) for x in m.groups())
if h > 23 or mi > 59 or s > 59:
    sys.exit(1)
t = (h * 3600 + mi * 60 + s + int(sys.argv[2])) % 86400
print(f"{t // 3600:02d}:{t % 3600 // 60:02d}:{t % 60:02d}")
PYEOF
}
# seeded_ls_key_used <file srv used> <seed file>: rc 0 if srv's
# destinations/<ident b32>.4.dat exists and is byte-identical to the seed.
# i2pd rewrites that file only when it generates a new key
# (ClientDestination::PersistTemporaryKeys), so identity = the seed was
# loaded. Compares bytes only; prints nothing (key material).
seeded_ls_key_used() {
  [ -s "$1" ] && [ -s "$2" ] && cmp -s "$1" "$2"
}


# ---------------------------------------------------------------------------
# F-4 stand cases (docs/plans/f4-test-matrix.md)
# ---------------------------------------------------------------------------
# f4_drop_report <srv.log> <t_from HH:MM:SS> [window_s=3600]:
#   F-4 drop-counter lines ("Garlic: F-4 inbound allowlist dropped ...") at or
#   after t_from (forward distance mod 24 h <= window). Prints
#   'lines=<n> not_allowlisted=<max total> anonymous=<max> elgamal=<max> auth_failed=<max>'
#   (totals are cumulative, so the max is the value at the last line). rc 0.
f4_drop_report() {
  python3 - "$1" "$2" "${3:-3600}" << 'PYEOF'
import re, sys
path, t0, win = sys.argv[1], sys.argv[2], int(sys.argv[3])
def sec(t):
    h, m, s = (int(x) for x in t.split(':')); return h * 3600 + m * 60 + s
ansi = re.compile(r'\x1b\[[0-9;]*m')
pat = re.compile(r'F-4 inbound allowlist dropped \d+ new session\(s\) since last report; totals '
                 r'not_allowlisted=(\d+) anonymous=(\d+) elgamal=(\d+) auth_failed=(\d+)')
n = 0; mx = [0, 0, 0, 0]
try:
    lines = open(path, errors='replace').read().splitlines()
except OSError:
    lines = []
for l in lines:
    l = ansi.sub('', l)
    m = re.match(r'^(\d\d:\d\d:\d\d)', l)
    if not m or (sec(m.group(1)) - sec(t0)) % 86400 > win:
        continue
    d = pat.search(l)
    if d:
        n += 1
        mx = [max(a, int(b)) for a, b in zip(mx, d.groups())]
print(f"lines={n} not_allowlisted={mx[0]} anonymous={mx[1]} elgamal={mx[2]} auth_failed={mx[3]}")
PYEOF
}

# f4_hook_check <srv.log> <first8 of the removed key>:
#   the test hook's line 'INIM test hook: allowlist remove of K key(s) for
#   <first8>, allowed=A->B, ecies_sessions=N->M'. rc 0 only if exactly one
#   such line exists, B < A, N >= 1 and M < N (a live session was revoked).
f4_hook_check() {
  python3 - "$1" "$2" << 'PYEOF'
import re, sys
path, first8 = sys.argv[1], sys.argv[2]
ansi = re.compile(r'\x1b\[[0-9;]*m')
pat = re.compile(r'INIM test hook: allowlist remove of (\d+) key\(s\) for (\S+), '
                 r'allowed=(\d+)->(\d+), ecies_sessions=(\d+)->(\d+)')
try:
    hits = [pat.search(ansi.sub('', l)) for l in open(path, errors='replace')]
except OSError:
    hits = []
hits = [h for h in hits if h]
if len(hits) != 1:
    print(f"f4_hook_check: FAIL -- {len(hits)} hook line(s), expected exactly 1"); sys.exit(1)
k, f8, a, b, n, m = hits[0].groups()
a, b, n, m = int(a), int(b), int(n), int(m)
print(f"f4_hook_check: keys={k} for={f8} allowed={a}->{b} ecies_sessions={n}->{m}")
if f8 != first8:
    print(f"f4_hook_check: FAIL -- hook removed key {f8}, expected {first8}"); sys.exit(1)
if not (b < a and n >= 1 and m < n):
    print("f4_hook_check: FAIL -- no allowlist entry removed or no live session revoked"); sys.exit(1)
print("f4_hook_check: OK")
PYEOF
}

# f4_noise_count <srv.log> <t_from> [window_s=3600]: per-packet failure lines
#   of the New Session path ("Can't handle ECIES-X25519-AEAD-Ratchet message",
#   "Payload section AEAD verification failed") in the window. F-4 drops must
#   not produce them. Prints the count.
f4_noise_count() {
  python3 - "$1" "$2" "${3:-3600}" << 'PYEOF'
import re, sys
path, t0, win = sys.argv[1], sys.argv[2], int(sys.argv[3])
def sec(t):
    h, m, s = (int(x) for x in t.split(':')); return h * 3600 + m * 60 + s
ansi = re.compile(r'\x1b\[[0-9;]*m')
n = 0
try:
    lines = open(path, errors='replace').read().splitlines()
except OSError:
    lines = []
for l in lines:
    l = ansi.sub('', l)
    m = re.match(r'^(\d\d:\d\d:\d\d)', l)
    if m and (sec(m.group(1)) - sec(t0)) % 86400 <= win and \
       ("Can't handle ECIES-X25519-AEAD-Ratchet message" in l or "Payload section AEAD verification failed" in l):
        n += 1
print(n)
PYEOF
}

# ADR-018 (docs/plans/adr018-test-matrix.md, C1): the F-12 lines of srv.log.
# Prints "accept <published> <store_hash_b32>" for every accepted Encrypted
# LeaseSet2, then "refused <n>" (F-12 refusals) and "noinner <n>" (stock
# "Couldn't extract inner layer"). $1 = srv log.
els_f12_scan() {
  local LOG="$1"
  grep -aoE 'I2CP: F-12: Encrypted LeaseSet2 accepted: store hash [a-z2-7]+, published [0-9]+' "$LOG" 2>/dev/null \
    | sed -E 's/.*store hash ([a-z2-7]+), published ([0-9]+).*/accept \2 \1/'
  echo "refused $(grep -ac 'I2CP: F-12: .*refused' "$LOG" 2>/dev/null)"
  echo "noinner $(grep -ac "Couldn't extract inner layer" "$LOG" 2>/dev/null)"
}

# V7 for the ADR-018 modes: srv's Destination is an I2CP session, srv.log has
# no 'Local address' line. The store hash is derived from srv.keys and the
# date, so srv_store_hash= in the case log (computed by e1-run.sh with
# e1-keyhelper) must equal the store hash of the first F-12 accept line of
# the SAME run's srv.log. Never skips silently. $1=case log $2=srv log.
v7_store_hash_check() {
  local CASE_LOG="$1" SRV_LOG="$2" a b
  a=$(grep -aoE 'srv_store_hash=[a-z2-7]+' "$CASE_LOG" 2>/dev/null | head -1 | cut -d= -f2)
  b=$(grep -aoE 'I2CP: F-12: Encrypted LeaseSet2 accepted: store hash [a-z2-7]+' "$SRV_LOG" 2>/dev/null | head -1 | awk '{print $NF}')
  if [ -z "$a" ] || [ -z "$b" ]; then
    echo "  FAIL(V7: not evaluated): missing store hash (case='$a' srv.log='$b')"
    return 1
  fi
  if [ "$a" != "$b" ]; then
    echo "  FAIL(V7): srv_store_hash in case log ($a) != F-12 accept line in srv.log ($b)"
    return 1
  fi
  echo "  OK(V7): srv_store_hash == F-12 accept line in srv.log"
  return 0
}

# Lines containing a fixed string, timestamped in [t0 .. t0+win] (seconds,
# modulo one day; i2pd timestamps HH:MM:SS local). $1=log $2=t0 $3=needle
# [$4=win, default 3600]. Prints the count.
needle_after() {
  python3 - "$1" "$2" "$3" "${4:-3600}" << 'PYEOF'
import re, sys
path, t0, needle, win = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
def sec(t):
    h, m, s = (int(x) for x in t.split(':')); return h * 3600 + m * 60 + s
ansi = re.compile(r'\x1b\[[0-9;]*m')
n = 0
try:
    lines = open(path, errors='replace').read().splitlines()
except OSError:
    lines = []
for l in lines:
    l = ansi.sub('', l)
    m = re.match(r'^(\d\d:\d\d:\d\d)', l)
    if m and (sec(m.group(1)) - sec(t0)) % 86400 <= win and needle in l:
        n += 1
print(n)
PYEOF
}

# UTC-midnight guard (CI run 47712375941, els1). A floodfill drops a LeaseSet
# with less than 51 s left (LEASE_ENDDATE_THRESHOLD, NetDb::ManageLeaseSets),
# and an Encrypted LeaseSet's expiry is capped at the next UTC midnight (its
# blinding day). Between about 23:59:09 UTC and the first LeaseSet of the new
# day a fresh lookup finds nothing (ADR-018, fact 8). A mode that publishes and
# resolves in that window fails for that reason alone, so a mode does not
# start in [23:45:00, 00:00:30) UTC. $1 = UTC seconds of the day. Prints the
# seconds to wait (0 outside the window).
midnight_guard_wait() {
  local s="$1"
  if [ "$s" -ge 85500 ]; then
    echo $((86400 - s + 30))
  elif [ "$s" -lt 30 ]; then
    echo $((30 - s))
  else
    echo 0
  fi
}

# F-8 stand modes (docs/plans/f8-test-matrix.md, S1 and S3b, router side).
# $1 = router log, $2 = uid of the other user the probe connected as.
# rc 0 only if: I2CP listens on a Unix socket, no TCP I2CP start line, the
# control channel listens on a Unix socket, and the router refused that uid
# on both sockets. Prints one line per missing item.
ctl_log_check() {
  local LOG="$1" OUID="$2" rc=0
  case "$OUID" in ""|*[!0-9]*) echo "  ctl_log: other uid '$OUID' not numeric -- not evaluated"; return 1 ;; esac
  grep -aq 'I2CP: listening on unix socket' "$LOG" 2>/dev/null \
    || { echo "  ctl_log: no 'I2CP: listening on unix socket'"; rc=1; }
  if grep -aq 'Starting I2CP at ' "$LOG" 2>/dev/null; then
    echo "  ctl_log: TCP I2CP start line present"; rc=1
  fi
  grep -aq 'InimControl: listening on unix socket' "$LOG" 2>/dev/null \
    || { echo "  ctl_log: no 'InimControl: listening on unix socket'"; rc=1; }
  grep -aqE "I2CP: unix connection refused, peer uid ${OUID}([^0-9]|\$)" "$LOG" 2>/dev/null \
    || { echo "  ctl_log: no I2CP refusal of uid $OUID"; rc=1; }
  grep -aqE "InimControl: connection refused, peer uid ${OUID}([^0-9]|\$)" "$LOG" 2>/dev/null \
    || { echo "  ctl_log: no control-channel refusal of uid $OUID"; rc=1; }
  return $rc
}

# E-2 (docs/plans/e2-test-matrix.md, C0): F-12 coverage of the 25 owner keys
# files. $1 = els_f12_scan output ("accept <published> <store_hash>",
# "refused <n>", "noinner <n>"); $2 = expected lines "<idx> <YYYYMMDD>
# <store_hash>" (e1-keyhelper storehash of each keys file for each UTC day an
# accept line falls on). Every accept line must name the store hash of some
# keys file for the UTC day of its 'published'; every idx must be covered;
# no refusal, no unreadable inner layer. Prints one summary line; rc 0 = ok.
e2_f12_coverage() {
  python3 - "$1" "$2" << 'PYEOF'
import sys, time
scan, exp = sys.argv[1], sys.argv[2]
want = {}          # (day, store_hash) -> idx
peers = set()
for l in open(exp):
    f = l.split()
    if len(f) == 3:
        want[(f[1], f[2])] = f[0]; peers.add(f[0])
covered, unknown, refused, noinner = set(), 0, None, None
for l in open(scan):
    f = l.split()
    if len(f) == 3 and f[0] == "accept":
        day = time.strftime("%Y%m%d", time.gmtime(int(f[1])))
        idx = want.get((day, f[2]))
        if idx is None:
            unknown += 1
        else:
            covered.add(idx)
    elif len(f) == 2 and f[0] == "refused":
        refused = int(f[1])
    elif len(f) == 2 and f[0] == "noinner":
        noinner = int(f[1])
missing = sorted(peers - covered, key=int)
print("peers=%d covered=%d unknown=%d refused=%s noinner=%s missing=%s" % (
    len(peers), len(covered), unknown, refused, noinner, ",".join(missing) or "-"))
ok = peers and not missing and unknown == 0 and refused == 0 and noinner == 0
sys.exit(0 if ok else 1)
PYEOF
}

# E-2 (criterion 8): the blinded identities (I2P base64, 44 chars) named by
# F-1 "no key ring entry for <ident>" lines of a client log, sorted (C
# locale), unique. $1 = log.
e2_nokey_idents() {
  grep -aoE 'no key ring entry for [A-Za-z0-9~=-]{44}' "$1" 2>/dev/null \
    | awk '{print $NF}' | LC_ALL=C sort -u
}

# E-4 (docs/plans/e4-test-matrix.md): extra UTC-midnight start guard for the
# ~17 min e4 mode. Owner LeaseSets built within 10 min before UTC midnight are
# refused by F-12, so e4 must end before 23:50 UTC: no start from 23:20 UTC
# (84000 s) until 00:00:30. $1 = UTC seconds of the day; prints the wait.
e4_guard_wait() {
  local s="$1"
  if [ "$s" -ge 84000 ]; then
    echo $((86400 - s + 30))
  else
    echo 0
  fi
}

# E-4: the first line of probe output $1 whose marker is exactly $2, i.e. $2
# followed by a space, '=' or the end of the line ('e4_p6' does not match
# 'e4_p6_wait ...'). Marker names are [A-Za-z0-9_].
e4_marker() {
  grep -a -m1 -E "^$2( |=|\$)" "$1" 2>/dev/null
}

# E-6 (docs/plans/e6-test-matrix.md): size in bytes of an INIM Encrypted
# LeaseSet2 (DH client auth, RedDSA blinding, no offline keys, EdDSA identity
# with key certificate = 391 bytes, one ECIES-X25519 key section) with $1 = T
# = client entries (incl. self) + leases, 40 bytes each.
e6_ls_len() {
  case "$1" in ''|*[!0-9]*) return 1 ;; esac
  echo $((711 + 40 * $1))
}
