#!/usr/bin/env bash
# e1-selftest.sh -- self-check of the SHARED E-1 logic in e1-lib.sh
# (round 11 item R2). Sources e1-lib.sh -- the very code e1-run.sh uses,
# so changing check logic breaks these tests too. No stand, no network.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/e1-lib.sh"
TMP=$(mktemp -d /tmp/e1-selftest-XXXXXX)
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT
FAIL=0
NT=0
t() {  # $1=description $2=expected_rc $3=actual_rc
  NT=$((NT + 1))
  if [ "$2" = "$3" ]; then
    echo "  OK: $1"
  else
    echo "  FAIL: $1 (expected rc=$2, got $3)"
    FAIL=1
  fi
}

echo "[selftest] === nc_reason_check (shared code from e1-lib.sh) ==="
D="$TMP/t1"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: keyring.json: 1 entry(ies) registered, 0 rejected
LeaseSet2: Client cookie DH not found
Destination: New remote encrypted LeaseSet2 failed
EOF
nc_reason_check case2 "$D"; t "T1 case2 complete reason lines -> rc=0" 0 $?

D="$TMP/t2"; mkdir -p "$D"
printf 'TestKeyRingPreload: 1 entry(ies) registered, 0 rejected\n' > "$D/cli.stdout"
nc_reason_check case2 "$D"; t "T2 case2 missing reason lines -> rc!=0" 1 $?

D="$TMP/t3"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: keyring.json: 0 entry(ies) registered, 0 rejected
Destination: F-1: no key ring entry for abcdef=, decrypting without a key (spec v0.10: fail closed)
LeaseSet2: Can't calculate authCookie: csk_i is not provided
Destination: New remote encrypted LeaseSet2 failed
EOF
nc_reason_check case3 "$D"; t "T3 case3 complete reason lines -> rc=0" 0 $?

D="$TMP/t4"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: keyring.json: 0 entry(ies) registered, 0 rejected
Destination: F-1: no key ring entry for abcdef=, decrypting without a key (spec v0.10: fail closed)
Destination: New remote encrypted LeaseSet2 failed
EOF
nc_reason_check case3 "$D"; t "T4 case3 missing csk_i line -> rc!=0" 1 $?

D="$TMP/t5"; mkdir -p "$D"
cat > "$D/cli.stdout" << 'EOF'
TestKeyRingPreload: 1 entry(ies) registered, 0 rejected
LeaseSet2: Client cookie DH not found
Destination: New remote encrypted LeaseSet2 failed
HostReply result=0
EOF
nc_reason_check case2 "$D"; t "T5 case2 with forbidden HostReply result=0 -> rc!=0" 1 $?

echo "[selftest] === case1b_window_check (round 11 R2 tests 1-4) ==="
# T6: positive line inside window -> PASS
D="$TMP/srv6.log"
cat > "$D" << 'EOF'
12:00:00@1 warn noise before window
12:00:35@1 debug - Destination: Missing datagram destination
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T6 positive line in window -> rc=0" 0 $?

# T7: same positive line BEFORE send_time -> must NOT count -> FAIL
D="$TMP/srv7.log"
cat > "$D" << 'EOF'
12:00:10@1 debug - Destination: Missing datagram destination
12:02:00@1 debug - Destination: Missing datagram destination
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T7 positive before send_time ignored -> rc!=0" 1 $?

# T8: AEAD error inside window -> FAIL even with a positive line
D="$TMP/srv8.log"
cat > "$D" << 'EOF'
12:00:35@1 debug - Destination: Missing datagram destination
12:00:36@1 error - Garlic: Flags/static section AEAD verification failed
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T8 AEAD error in window -> rc!=0" 1 $?

# T9: midnight wrap (send 23:59:55, positive at 00:00:02)
D="$TMP/srv9.log"
cat > "$D" << 'EOF'
23:59:58@1 debug - Destination: Missing datagram destination
00:00:02@1 debug - Destination: Data: Unexpected protocol 60
EOF
case1b_window_check "23:59:55" "$D" >/dev/null; t "T9 midnight wrap works -> rc=0" 0 $?

echo "[selftest] === case1b_window_check boundaries (round 12 D2: exact window edges) ==="
# The case-1b window is [t_send .. t_send+15s] INCLUSIVE on both ends
# (round 10 item 1: start moved to t_send). These tests pin the exact
# boundaries so ANY window shift (e.g. starting 5s before t_send) breaks
# selftest -- the mutation that round 12 D2 requires to be caught.
# T16: positive line at t_send-1s -> outside window -> FAIL
D="$TMP/srv16.log"
cat > "$D" << 'EOF'
12:00:29@1 debug - Destination: Missing datagram destination
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T16 positive at t_send-1s ignored -> rc!=0" 1 $?

# T17: positive line at t_send-5s -> outside window -> FAIL
D="$TMP/srv17.log"
cat > "$D" << 'EOF'
12:00:25@1 debug - Destination: Missing datagram destination
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T17 positive at t_send-5s ignored -> rc!=0" 1 $?

# T18: positive line exactly at t_send -> inside window -> PASS
D="$TMP/srv18.log"
cat > "$D" << 'EOF'
12:00:30@1 debug - Destination: Missing datagram destination
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T18 positive at exact t_send counted -> rc=0" 0 $?

# T19: positive line at t_send+15s -> inside window (inclusive end) -> PASS
D="$TMP/srv19.log"
cat > "$D" << 'EOF'
12:00:45@1 debug - Destination: Missing datagram destination
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T19 positive at t_send+15s counted -> rc=0" 0 $?

# T20: positive line at t_send+16s -> outside window -> FAIL
D="$TMP/srv20.log"
cat > "$D" << 'EOF'
12:00:46@1 debug - Destination: Missing datagram destination
EOF
case1b_window_check "12:00:30" "$D" >/dev/null; t "T20 positive at t_send+16s ignored -> rc!=0" 1 $?

echo "[selftest] === v7_identity_check (round 12 D1.3: match/mismatch/missing) ==="
V7L="$TMP/v7srv.log"; cat > "$V7L" << 'EOF'
12:00:01@1 info - NetDb: Local address ab32cdef01234567.b32.i2p published
EOF
# T21: identifiers match -> rc=0
V7C="$TMP/v7case-ok.txt"; echo "srv_identity=ab32cdef01234567" > "$V7C"
v7_identity_check "$V7C" "$V7L" >/dev/null; t "T21 V7 matching identity -> rc=0" 0 $?
# T22: identifiers differ -> rc=1
V7C="$TMP/v7case-bad.txt"; echo "srv_identity=ffff000011112222" > "$V7C"
v7_identity_check "$V7C" "$V7L" >/dev/null; t "T22 V7 mismatching identity -> rc=1" 1 $?
# T23: case log without srv_identity -> not evaluated -> rc=1
V7C="$TMP/v7case-none.txt"; echo "probe_identity=zzz" > "$V7C"
v7_identity_check "$V7C" "$V7L" >/dev/null; t "T23 V7 missing srv_identity -> rc=1" 1 $?
# T24: srv log without Local address -> not evaluated -> rc=1
V7C="$TMP/v7case-ok2.txt"; echo "srv_identity=ab32cdef01234567" > "$V7C"
v7_identity_check "$V7C" "$TMP/v7case-none.txt" >/dev/null; t "T24 V7 missing Local address -> rc=1" 1 $?

echo "[selftest] === secret_scan (round 11 R4: I2P alphabet, hex, .keys lines) ==="
SECRET="sK2hO9m4pQ1rT5uV8wX3yZ6aB7cD0eF+g/A=="
HIDE="$TMP/clean.log"; echo "nothing secret here" > "$HIDE"

# T10: raw base64 -> detected
D="$TMP/plant_b64.log"; echo "log line $SECRET tail" > "$D"
E1_SECRET_ITEMS="$SECRET" secret_scan "$D" >/dev/null; t "T10 raw base64 variant -> rc!=0" 1 $?

# T11: I2P alphabet variant (- ~ instead of + /) -> detected
I2PV=$(printf '%s' "$SECRET" | tr '+/' '-~')
D="$TMP/plant_i2p.log"; echo "log line $I2PV tail" > "$D"
E1_SECRET_ITEMS="$SECRET" secret_scan "$D" >/dev/null; t "T11 I2P base64 variant -> rc!=0" 1 $?

# T12: unpadded variant -> detected
NOPAD=${SECRET%%=*}
D="$TMP/plant_nopad.log"; echo "line $NOPAD end" > "$D"
E1_SECRET_ITEMS="$SECRET" secret_scan "$D" >/dev/null; t "T12 unpadded variant -> rc!=0" 1 $?

# T13: hex variant -> detected (python computes hex of decoded bytes)
HEX=$(python3 -c "import base64,binascii;print(binascii.hexlify(base64.b64decode('$SECRET')).decode())")
D="$TMP/plant_hex.log"; echo "hex inside $HEX ok" > "$D"
E1_SECRET_ITEMS="$SECRET" secret_scan "$D" >/dev/null; t "T13 hex variant -> rc!=0" 1 $?

# T14: secret embedded in a .keys file -> detected via E1_SECRET_KEYSFILE
KF="$TMP/plant.keys"; printf 'public-part\n%s\n' "$SECRET" > "$KF"
D="$TMP/plant_keys.log"; echo "some matching $SECRET text" > "$D"
E1_SECRET_ITEMS="" E1_SECRET_KEYSFILE="$KF" secret_scan "$D" >/dev/null; t "T14 .keys file-derived secret -> rc!=0" 1 $?

# T15: clean file -> rc=0
E1_SECRET_ITEMS="$SECRET" secret_scan "$HIDE" >/dev/null; t "T15 clean file -> rc=0" 0 $?

echo "[selftest] === ff_sees_other / cff_count_after (round 13: R1 mode 2, blind floodfill) ==="
# Fixture lines are copied from real stand logs (i2pd prints ANSI colours).
E=$'\033'
D="$TMP/ff_healthy.log"
cat > "$D" << EOF
00:51:47@311/${E}[1;36minfo${E}[0m - Router: Publishing our RouterInfo to 2tWe. reply token=3442492758
00:51:47@311/${E}[1;36minfo${E}[0m - Router: Publishing confirmed. reply token=3442492758
EOF
ff_sees_other "$D" 2tWe; t "T25 floodfill published RI to the other floodfill -> sees it (rc=0)" 0 $?
ff_sees_other "$D" eFdF; t "T26 published to a DIFFERENT ident only -> rc=1" 1 $?
D="$TMP/ff_blind.log"
cat > "$D" << EOF
00:51:39@803/${E}[1;36minfo${E}[0m - Transports: No compatible addresses available
00:51:47@846/${E}[1;36minfo${E}[0m - Router: Can't find floodfill to publish our RouterInfo
00:52:49@846/${E}[1;36minfo${E}[0m - Router: Can't find floodfill to publish our RouterInfo
00:53:01@846/${E}[1;36minfo${E}[0m - Router: Can't find floodfill to publish our RouterInfo
EOF
ff_sees_other "$D" eFdF; t "T27 blind floodfill (only 'Can't find floodfill') -> rc=1" 1 $?
ff_sees_other "$D" ""; t "T28 empty ident abbreviation -> rc=1 (never a silent pass)" 1 $?
n=$(cff_count_after "$D" 00:52:00); [ "$n" = 2 ]; t "T29 cff_count_after counts only lines after the cutoff (2)" 0 $?
n=$(cff_count_after "$TMP/ff_healthy.log" 00:00:00); [ "$n" = 0 ]; t "T30 healthy floodfill -> 0 'Can't find floodfill' lines" 0 $?

echo "[selftest] === rx_in_window / dblookup_growth (round 15 traps 2: cache-hit proof) ==="
D="$TMP/rxwin.log"
cat > "$D" << 'EOF'
12:00:10@1 debug - Destination: Missing datagram destination
12:00:40@1 debug - Destination: HandleDataMessage
12:01:10@1 debug - Destination: Missing datagram destination
EOF
n=$(rx_in_window "$D" 12:00:00 30); [ "$n" = 1 ]; t "T40 rx_in_window [t..+30s] counts only in-window lines (1)" 0 $?
n=$(rx_in_window "$D" 12:00:00 70); [ "$n" = 3 ]; t "T41 rx_in_window wider window sees all 3 lines (incl. 12:00:40)" 0 $?
n=$(rx_in_window "$D" 12:02:00 30); [ "$n" = 0 ]; t "T42 rx_in_window empty window -> 0" 0 $?
# dblookup_growth: store hash is base32 in Store request, base64 in DatabaseLookup.
# Fixture hash_b32 = b32encode(b64decode('AbCdEf12')) (raw byte pattern one
# byte filler is fine, dblookup_growth only re-encodes it).
HASH_B32=$(python3 -c "import base64; raw=base64.b64decode('AbCdEf12' + '='*(-8%4)); print(base64.b32encode(raw).decode().rstrip('=').lower())")
HASH_B64='AbCdEf12'
D1="$TMP/ff1_db.log"; D2="$TMP/ff2_db.log"
echo "12:00:05@1 debug - NetDb: DatabaseLookup for $HASH_B64 received" > "$D1"
: > "$D2"
n=$(dblookup_growth "$D1" "$D2" "$HASH_B32" 12:00:00 12:00:30); [ "$n" = 1 ]; t "T43 dblookup_growth counts lookup in window (1)" 0 $?
# cache-hit window: second resolve must NOT add lookups
n=$(dblookup_growth "$D1" "$D2" "$HASH_B32" 12:01:00 12:01:30); [ "$n" = 0 ]; t "T44 dblookup_growth cache-hit window -> 0 (trap 2 PASS condition)" 0 $?
n=$(dblookup_growth "$D1" "$D2" "$HASH_B32" 12:00:00 12:01:30); [ "$n" = 1 ]; t "T45 dblookup_growth wider window catches the lookup (1)" 0 $?
echo "12:01:15@1 debug - NetDb: DatabaseLookup for $HASH_B64 received" >> "$D2"
n=$(dblookup_growth "$D1" "$D2" "$HASH_B32" 12:01:00 12:01:30); [ "$n" = 1 ]; t "T46 dblookup_growth MUTATION: lookup in second-resolve window -> 1 (case5 cache-hit would FAIL)" 0 $?
D="$TMP/hook_ok.log"
printf '12:00:01@1 info - INIM test hook: key removal triggered for AbCdEf12, result=removed, ecies_sessions=1->0\n' > "$D"
hook_ecies_regressed "$D"; t "T31 hook 1->0 (live session revoked) -> rc=0" 0 $?
# mutation: session count did not regress (key not loaded / wrong key)
D="$TMP/hook_1to1.log"
printf '12:00:01@1 info - INIM test hook: key removal triggered for AbCdEf12, result=removed, ecies_sessions=1->1\n' > "$D"
hook_ecies_regressed "$D"; t "T32 MUTATION 1->1 (no session revoked) -> rc!=0 (false-PASS closed)" 1 $?
D="$TMP/hook_oldfmt.log"
printf '12:00:01@1 info - INIM test hook: key removal triggered for AbCdEf12, result=removed\n12:00:01@1 info - RemoveKeyRingKey: ... + sessions terminated\n' > "$D"
hook_ecies_regressed "$D"; t "T33 MUTATION old hook line without ecies tail (pre-round-16) -> rc!=0" 1 $?
sessions_terminated_logged "$D"; t "T33b 'sessions terminated' IS present (old false PASS) -- not used as criterion any more" 0 $?
D="$TMP/hook_notfound.log"
printf '12:00:01@1 info - INIM test hook: key removal triggered for AbCdEf12, result=not found, ecies_sessions=1->1\n' > "$D"
hook_ecies_regressed "$D"; t "T34 result=not found -> rc!=0" 1 $?
D="$TMP/srv_seed.log"
printf '12:00:01@1 info - Destination: Local address abcdefg32.b32.i2p\n' > "$D"
srv_no_temp_keys_type4 "$D" abcdefg32; t "T35 srv loaded seeded key (no type-4 line) -> rc=0" 0 $?
D="$TMP/srv_own.log"
printf '12:00:01@1 info - ClientDestination: Creating new temporary keys of type 4 for address abcdefg32.b32.i2p\n' > "$D"
srv_no_temp_keys_type4 "$D" abcdefg32; t "T36 srv generated OWN type-4 key -> rc!=0" 1 $?
srv_no_temp_keys_type4 "$D" otherb32xx; t "T37 same line for a DIFFERENT b32 -> rc=0 (per-ident check)" 0 $?
D="$TMP/nckey_clean.log"
printf '12:00:01@1 info - something unrelated\n' > "$D"
no_key_hook_line "$D"; t "T38 nc: no hook line -> rc=0" 0 $?
D="$TMP/nckey_hook.log"
printf '12:00:01@1 info - INIM test hook: key removal triggered for AbCdEf12, result=removed, ecies_sessions=1->0\n' > "$D"
no_key_hook_line "$D"; t "T39 nc MUTATION: hook fired without trigger -> rc!=0" 1 $?
echo "[selftest] === seeded_ls_key_used (round 16: srv must use the seeded LeaseSet key) ==="
head -c 64 /dev/urandom > "$TMP/seed.dat"
cp "$TMP/seed.dat" "$TMP/used_same.dat"
head -c 64 /dev/urandom > "$TMP/used_other.dat"
: > "$TMP/empty.dat"
seeded_ls_key_used "$TMP/used_same.dat" "$TMP/seed.dat"; t "T48 srv file byte-identical to the seed -> rc=0" 0 $?
seeded_ls_key_used "$TMP/used_other.dat" "$TMP/seed.dat"; t "T49 srv generated its own key (different bytes) -> rc=1" 1 $?
seeded_ls_key_used "$TMP/missing.dat" "$TMP/seed.dat"; t "T50 srv key file missing -> rc=1 (never a silent pass)" 1 $?
seeded_ls_key_used "$TMP/empty.dat" "$TMP/empty.dat"; t "T51 both empty -> rc=1" 1 $?

echo "[selftest] === round 18 cases 6/7 criteria fns ==="
D="$TMP/c7pos.log"
printf '12:00:01@1 error - Destination: New remote encrypted LeaseSet2 failed: no per-client auth (spec v0.10: required)\n' > "$D"
no_per_client_auth_log "$D"; t "T52 case7: exact 'no per-client auth' rejection line -> rc=0" 0 $?
D="$TMP/c7generic.log"
printf '12:00:01@1 error - Destination: New remote encrypted LeaseSet2 failed\n' > "$D"
no_per_client_auth_log "$D"; t "T53 MUTATION generic 'failed' without suffix -> rc!=0 (FAIL, rejected for another reason)" 1 $?
D="$TMP/c6exp.log"
printf '12:11:02@1/debug - Destination: Remote LeaseSet aOtH99-U5XUeUjuYlL0PTicMCWOj0MKLHDRh9Oy1jHw= expired\n' > "$D"
ls_expired_logged "$D" "aOtH99-U5XUeUjuYlL0PTicMCWOj0MKLHDRh9Oy1jHw="; t "T54 case6: expiry marker for the right ident -> rc=0" 0 $?
ls_expired_logged "$D" "GIU18nIE~S70~indavcAq2raXx9I0h~FLzaOug79qGk="; t "T55 MUTATION: expiry of another ident -> rc!=0 (per-ident check)" 1 $?
ls_expired_logged "$D" ""; t "T56 empty ident never passes -> rc!=0 (silence is not a pass)" 1 $?
D="$TMP/c6noexp.log"
printf '12:11:02@1/debug - Destination: something else\n' > "$D"
ls_expired_logged "$D" "aOtH99-U5XUeUjuYlL0PTicMCWOj0MKLHDRh9Oy1jHw="; t "T57 MUTATION: no expiry marker at all -> rc!=0 (condition never created)" 1 $?
D="$TMP/c6st.log"
printf '<- MessageStatus status=1 (send1)\n<- MessageStatus status=4 (send1)\n<- MessageStatus status=21 (send2)\n<- MessageStatus status=21 (send3)\n<- MessageStatus status=1 (send4)\n' > "$D"
n=$(msg_status_count "$D" 21); [ "$n" = 2 ]; t "T58 msg_status_count 21 counts send2+send3 (2)" 0 $?
n=$(msg_status_count "$D" 4); [ "$n" = 1 ]; t "T59 msg_status_count 4 counts send1 only (1)" 0 $?
n=$(msg_status_count "$D" 42); [ "$n" = 0 ]; t "T60 MUTATION absent status -> 0 (not a pass, an exact count)" 0 $?
echo "[selftest] === b32_to_i2p_b64 STRICT (round 19 item 1) ==="
out=$(b32_to_i2p_b64 "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
exp="AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
[ "$out" = "$exp" ]; t "T61 52 x 'a' base32 -> 43 x 'A' + '='" 0 $?
out=$(b32_to_i2p_b64 "7p7x4aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
exp="-~9-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
[ "$out" = "$exp" ]; t "T62 alphabet vector 7p7x4... -> exact -~9-...= (checks - and ~)" 0 $?
out=$(b32_to_i2p_b64 "") ; rc=$?
[ "$rc" != 0 ] && [ -z "$out" ]; t "T63 empty input fails, emits nothing" 0 $?
out=$(b32_to_i2p_b64 "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!") ; rc=$?
[ "$rc" != 0 ] && [ -z "$out" ]; t "T64 invalid base32 alphabet fails, emits nothing" 0 $?
out=$(b32_to_i2p_b64 "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa") ; rc=$?
[ "$rc" != 0 ] && [ -z "$out" ]; t "T65 wrong-length (51 chars) fails, emits nothing" 0 $?
echo "[selftest] === case6_send_status_check attribution (round 19 item 4) ==="
D="$TMP/c6stat.txt"
printf 'send1_time_local=13:20:00 statuses=[1, 4]\nsend2_time_local=13:22:17 statuses=[1, 21]\nsend3_time_local=13:23:18 statuses=[1, 21]\nsend4_time_local=13:25:00 statuses=[1, 4]\n' > "$D"
case6_send_status_check "$D" >/dev/null; t "T66 send1=4 send2=21 send3=21 send4=4 -> PASS" 0 $?
printf 'send1_time_local=13:20:00 statuses=[1, 4]\nsend2_time_local=13:22:17 statuses=[1, 4]\nsend3_time_local=13:23:18 statuses=[1, 21]\nsend4_time_local=13:25:00 statuses=[1, 4]\n' > "$D"
out=$(case6_send_status_check "$D"); rc=$?
[ "$rc" != 0 ] && echo "$out" | grep -q 'cache did not expire'; t "T67 send2=4 FAILs with cache-not-expired diagnosis" 0 $?
printf 'send1_time_local=13:20:00 statuses=[1, 4]\nsend2_time_local=13:22:17 statuses=[21]\nsend3_time_local=13:23:18 statuses=[21]\nsend4_time_local=13:25:00 statuses=[1]\n' > "$D"
case6_send_status_check "$D" >/dev/null; t "T68 send1=4 alone does not contaminate send2/send3 -> PASS" 0 $?
printf 'send1_time_local=13:20:00 statuses=[1]\nsend2_time_local=13:22:17 statuses=[21]\nsend3_time_local=13:23:18 statuses=[21]\nsend4_time_local=13:25:00 statuses=[1, 4]\n' > "$D"
case6_send_status_check "$D" >/dev/null; t "T69 send4=4 alone does not contaminate send2/send3 -> PASS" 0 $?
printf 'send1_time_local=13:20:00 statuses=[1, 4]\nsend3_time_local=13:23:18 statuses=[21]\n' > "$D"
rc1=0; case6_send_status_check "$D" >/dev/null || rc1=$?
printf 'send2_time_local=13:22:17 statuses=[21]\nsend1_time_local=13:20:00 statuses=[1, 4]\n' > "$D"
rc2=0; case6_send_status_check "$D" >/dev/null || rc2=$?
[ "$rc1" != 0 ] && [ "$rc2" != 0 ]; t "T70 missing send2 OR missing send3 summary -> FAIL (both fail closed)" 0 $?
printf 'send2_time_local=13:22:17 statuses=[21]\nsend2_time_local=13:22:18 statuses=[21]\nsend3_time_local=13:23:18 statuses=[21]\n' > "$D"
rc1=0; case6_send_status_check "$D" >/dev/null || rc1=$?
printf 'send2_time_local=13:22:17 statuses=[21]\nsend3_time_local=13:23:18 statuses=[bogus]\n' > "$D"
rc2=0; case6_send_status_check "$D" >/dev/null || rc2=$?
[ "$rc1" != 0 ] && [ "$rc2" != 0 ]; t "T71 duplicate OR malformed per-send summary -> FAIL (fails closed)" 0 $?
echo "[selftest] === per-ident marker (round 19 item 5) ==="
D="$TMP/c6ident.log"
printf '12:11:02@1/debug - Destination: Remote LeaseSet oNzWspryb6Ak2-2A5RqGqpSvgRmphavLcOqfj~u4beM= expired\n' > "$D"
ls_expired_logged "$D" "2yz6~gsI3HJOrqmFsZlgZbPKMLKU6if0iUjb95L-hrw="; t "T72 expiry line for router ident does NOT match expected Destination ident -> NOT found" 1 $?
echo "[selftest] === case6_time_marker_check midnight + duration (midnight review item 2) ==="
D="$TMP/c6time.txt"
printf 'send2_time_local=23:58:00\nsend3_time_local=23:58:30\nsend4_time_local=00:03:10\nsend2_no_delivery_window_end_local=00:03:05\nresolve2_start_time_local=00:03:05\nresolve2_time_local=00:03:08\n' > "$D"
case6_time_marker_check "$D" >/dev/null; t "T73 midnight crossover 23:58->00:03, window 305s -> PASS" 0 $?
printf 'send2_time_local=23:58:00\nsend3_time_local=23:58:30\nsend4_time_local=00:00:30\nsend2_no_delivery_window_end_local=00:00:30\nresolve2_start_time_local=00:00:30\nresolve2_time_local=00:00:33\n' > "$D"
case6_time_marker_check "$D" >/dev/null; t "T74 MUTATION midnight window only 150s -> FAIL (must be >= 300s from send2)" 1 $?
printf 'send2_time_local=23:58:00\nsend3_time_local=23:58:30\nsend4_time_local=00:03:10\nsend2_no_delivery_window_end_local=00:03:05\nresolve2_start_time_local=00:01:00\nresolve2_time_local=00:01:03\n' > "$D"
case6_time_marker_check "$D" >/dev/null; t "T75 MUTATION resolve2 before window end across midnight -> FAIL" 1 $?
printf 'send2_time_local=19:36:50 statuses=[1, 21]\nsend3_time_local=19:37:50\nsend4_time_local=19:42:11\nsend2_no_delivery_window_end_local=19:42:10\nresolve2_start_time_local=19:42:10\nresolve2_time_local=19:42:11\n' > "$D"
case6_time_marker_check "$D" >/dev/null; t "T76 same-day window 320s with trailing statuses= -> PASS" 0 $?
printf 'send2_time_local=19:36:50\nsend3_time_local=19:37:50\nsend4_time_local=19:42:11\nsend2_no_delivery_window_end_local=19:39:00\nresolve2_start_time_local=19:42:10\nresolve2_time_local=19:42:11\n' > "$D"
case6_time_marker_check "$D" >/dev/null; t "T77 MUTATION same-day window only 130s -> FAIL (duration check)" 1 $?
printf 'send2_time_local=19:36:50\nsend2_time_local=19:37:00\nsend3_time_local=19:37:50\nsend4_time_local=19:42:11\nsend2_no_delivery_window_end_local=19:42:10\nresolve2_start_time_local=19:42:10\nresolve2_time_local=19:42:11\n' > "$D"
case6_time_marker_check "$D" >/dev/null; t "T78 MUTATION duplicate send2 marker -> FAIL (exactly one per marker)" 1 $?
printf 'send2_time_local=19:36:50\nsend3_time_local=xx:yy:zz\nsend4_time_local=19:42:11\nsend2_no_delivery_window_end_local=19:42:10\nresolve2_start_time_local=19:42:10\nresolve2_time_local=19:42:11\n' > "$D"
case6_time_marker_check "$D" >/dev/null; t "T79 MUTATION malformed time value -> FAIL closed" 1 $?
echo "[selftest] === probe hold deadline on monotonic clock (midnight review items 3/5/6) ==="
# T80: the hold loop must terminate right after its monotonic deadline.
# Same code shape as e1-probe.py run_case6 hold, with a 1.2s interval so the
# selftest stays fast; the real case uses HOLD_INTERVAL_SECS=320.
out=$(python3 - << 'PYEOF'
import time
t0 = time.monotonic()
deadline = t0 + 1.2
iterations = 0
while time.monotonic() < deadline:
    time.sleep(0.05)
    iterations += 1
held = time.monotonic() - t0
print(f"held={held:.2f} iterations={iterations}")
PYEOF
)
held=$(echo "$out" | sed -n 's/.*held=\([0-9.]*\).*/\1/p')
python3 -c "import sys; sys.exit(0 if 1.2 <= float('$held') < 3.0 else 1)"; t "T80 real monotonic hold loop terminates after deadline (1.2s window, measured >= 1.2s)" 0 $?
# T81: the real production constants in e1-probe.py must satisfy
# HOLD_INTERVAL_SECS >= HOLD_MIN_SECS >= 300 (frozen criterion), and the
# hold must be governed by time.monotonic(), never by HH:MM:SS arithmetic.
PROBE_SRC=$(dirname "$0")/e1-probe.py
python3 - "$PROBE_SRC" << 'PYEOF'
import re, sys
src = open(sys.argv[1], errors="replace").read()
mi = re.search(r'HOLD_MIN_SECS\s*=\s*(\d+)', src)
ii = re.search(r'HOLD_INTERVAL_SECS\s*=\s*(\d+)', src)
assert mi and ii, "constants missing"
assert int(mi.group(1)) >= 300, "HOLD_MIN_SECS below frozen 300s"
assert int(ii.group(1)) >= int(mi.group(1)), "hold interval below measured minimum"
assert "time.monotonic()" in src.split("def run_case6", 1)[1].split("def write_trigger_and_wait_hook", 1)[0], "hold not monotonic"
assert "_hold_deadline_mono" in src, "monotonic deadline missing"
PYEOF
t "T81 e1-probe.py: HOLD_INTERVAL_SECS=320 >= HOLD_MIN_SECS=300 >= frozen 300s, hold deadline on time.monotonic()" 0 $?
# T82: midnight-risk -- HH:MM:SS arithmetic cannot order 23:59:30 vs 00:03:50;
# monotonic seconds can. Proves why T73/T76 normalization is required in
# case6_time_marker_check where only wall markers exist.
out=$(python3 - << 'PYEOF'
# naive wall-HH:MM:SS compare at the midnight boundary (what the old hold
# and old marker code did):
#   window_end="00:03:50", send2="23:59:30"  ->  window_end_str < send2_str  ->  True
# i.e. a perfectly valid post-midnight window is MISJUDGED as ending before
# its own send2. Monotonic seconds (or +86400 normalization) fix this.
naive_wall = ("00:03:50" < "23:59:30")    # True -> window_end seen BEFORE send2, false FAIL
mono_ok = (5 * 60 + 10) >= 300             # 310s across midnight: date-free, correct
print("NAIVE_WALL_MISJUDGES", naive_wall)
print("MONO_SAYS_OK", mono_ok)
PYEOF
)
echo "$out" | grep -q 'NAIVE_WALL_MISJUDGES True' && echo "$out" | grep -q 'MONO_SAYS_OK True'; t "T82 wall HH:MM:SS misjudges the midnight boundary while monotonic duration is correct" 0 $?
echo "[selftest] === case6_time_marker_check: same-day inversions must FAIL (round 19 review of 213788e) ==="
# The 213788e normalization ("earlier clock time => +1 day") accepted every
# inversion below as a ~24 h gap. Bounded forward steps must reject them.
D="$TMP/c6inv.txt"
c6t() {  # c6t send2 send3 window_end resolve2_start resolve2 send4
  printf 'send2_time_local=%s statuses=[1, 21]\nsend3_time_local=%s statuses=[1, 21]\nsend2_no_delivery_window_end_local=%s\nresolve2_start_time_local=%s\nresolve2_time_local=%s\nsend4_time_local=%s statuses=[1, 4]\n' "$@" > "$D"
  case6_time_marker_check "$D" >/dev/null
}
c6t 13:20:00 13:21:00 13:27:20 13:27:20 13:27:25 13:27:26; t "T83 control: real same-day order -> PASS" 0 $?
c6t 13:20:00 13:21:00 13:27:20 13:26:20 13:26:25 13:26:26; t "T84 MUTATION resolve2 starts 60s BEFORE window end (same day) -> FAIL" 1 $?
c6t 13:20:00 13:21:00 13:19:00 13:19:00 13:19:05 13:19:06; t "T85 MUTATION window end BEFORE send2 (same day) -> FAIL" 1 $?
c6t 13:20:00 13:21:00 13:27:20 13:27:20 13:27:25 13:27:10; t "T86 MUTATION send4 BEFORE resolve2 reply -> FAIL" 1 $?
c6t 13:20:00 13:19:00 13:27:20 13:27:20 13:27:25 13:27:26; t "T87 MUTATION send3 BEFORE send2 -> FAIL" 1 $?
c6t 23:56:30 23:57:30 00:02:00 00:02:00 00:02:04 00:02:05; t "T88 real order across midnight (window 330s) -> PASS" 0 $?
c6t 13:20:00 13:21:00 13:27:20 13:27:20 25:61:00 13:27:26; t "T89 MUTATION out-of-range clock value -> FAIL closed" 1 $?
echo "[selftest] === hms_add (lookup window end = reply + 2 s) ==="
[ "$(hms_add 13:27:25 2)" = "13:27:27" ]; t "T90 hms_add 13:27:25 +2 -> 13:27:27" 0 $?
[ "$(hms_add 23:59:59 2)" = "00:00:01" ]; t "T91 hms_add wraps midnight 23:59:59 +2 -> 00:00:01" 0 $?
out=$(hms_add 24:00:00 2); rc=$?; [ "$rc" != 0 ] && [ -z "$out" ]; t "T92 hms_add bad input -> rc!=0, no output" 0 $?
echo "[selftest] === dblookup_attributed: srv's own verification lookups are not the client's ==="
# store hash: 32 zero bytes -> b32 'a'*52, floodfill prints base64 'A'*43 (+ '=')
HB32=$(printf 'a%.0s' $(seq 52)); HB64="$(printf 'A%.0s' $(seq 43))="
FA="$TMP/ffA.log"; FB="$TMP/ffB.log"; FS="$TMP/srvA.log"
printf '17:06:24@9/debug - NetDb: DatabaseLookup for %s received flags=0\n' "$HB64" > "$FA"; : > "$FB"
printf '17:06:24@7/debug - Destination: Published LeaseSet verified for xyz\n' > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=1 srv_verify=1 other=0" ]; t "T93 lookup in window explained by srv verification -> other=0 (would FAIL resolve2)" 0 $?
: > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=1 srv_verify=0 other=1" ]; t "T94 lookup in window, no srv verification -> other=1" 0 $?
printf '17:06:24@9/debug - NetDb: DatabaseLookup for %s received flags=0\n' "$HB64" > "$FB"
printf '17:06:25@7/debug - Destination: LeaseSet is different than just published for xyz\n' > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=2 srv_verify=2 other=0" ]; t "T95 one srv verification asking both floodfills (2 lookups, 1 outcome) -> other=0, fail closed" 0 $?
printf '17:06:10@7/debug - Destination: Published LeaseSet verified for xyz\n' > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=2 srv_verify=0 other=2" ]; t "T96 srv outcome BEFORE the lookup is not matched (outcome follows request)" 0 $?
printf '17:06:24@7/warn - Destination: Couldn'"'"'t find request for encrypted LeaseSet2\n' > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=2 srv_verify=2 other=0" ]; t "T97 late reply to srv's own lookup ('Couldn't find request for encrypted LeaseSet2') -> srv's" 0 $?
: > "$FB"
printf '17:04:44@7/debug - Destination: Published LeaseSet verified for xyz\n' > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=1 srv_verify=1 other=0" ]; t "T98 lookup 100s after srv's last verification (reply lost) -> srv's by schedule" 0 $?
printf '17:06:18@7/debug - Destination: Publishing LeaseSet confirmed for xyz\n' > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=1 srv_verify=1 other=0" ]; t "T99 lookup 6s after srv publish (post-publish verification) -> srv's" 0 $?
printf '17:04:44@7/debug - Destination: Published LeaseSet verified for xyz\n17:05:44@7/debug - Destination: Published LeaseSet verified for xyz\n' > "$FS"
[ "$(dblookup_attributed "$FA" "$FB" "$FS" "$HB32" 17:06:23 17:06:26)" = "total=1 srv_verify=0 other=1" ]; t "T100 lookup 40s after srv's LATEST verification (older one 100s back) -> client's" 0 $?
echo "[selftest] === F-4 stand helpers (f4_drop_report, f4_hook_check, f4_noise_count) ==="
FS="$TMP/f4srv.log"
printf '%s\n' \
 '10:00:01@1/info - Destination: F-4 inbound allowlist enabled, 1 key(s)' \
 '10:00:05@1/warn - Garlic: F-4 inbound allowlist dropped 1 new session(s) since last report; totals not_allowlisted=1 anonymous=0 elgamal=0 auth_failed=0' \
 '10:01:06@1/warn - Garlic: F-4 inbound allowlist dropped 4 new session(s) since last report; totals not_allowlisted=5 anonymous=0 elgamal=0 auth_failed=0' > "$FS"
[ "$(f4_drop_report "$FS" 10:00:00)" = "lines=2 not_allowlisted=5 anonymous=0 elgamal=0 auth_failed=0" ]; t "T101 f4_drop_report: totals at the last line in the window" 0 $?
[ "$(f4_drop_report "$FS" 10:00:30)" = "lines=1 not_allowlisted=5 anonymous=0 elgamal=0 auth_failed=0" ]; t "T102 f4_drop_report: lines before t_from excluded" 0 $?
[ "$(f4_drop_report "$FS" 10:02:00)" = "lines=0 not_allowlisted=0 anonymous=0 elgamal=0 auth_failed=0" ]; t "T103 f4_drop_report: nothing after t_from -> zeros" 0 $?
printf '%s\n' '10:00:20@1/info - INIM test hook: allowlist remove of 1 key(s) for AbCdEfGh, allowed=1->0, ecies_sessions=1->0' > "$FS"
f4_hook_check "$FS" AbCdEfGh >/dev/null; t "T104 f4_hook_check: key removed and live session revoked -> OK" 0 $?
printf '%s\n' '10:00:20@1/info - INIM test hook: allowlist remove of 1 key(s) for AbCdEfGh, allowed=1->0, ecies_sessions=0->0' > "$FS"
f4_hook_check "$FS" AbCdEfGh >/dev/null; t "T105 MUTATION f4_hook_check: no live session (0->0) -> FAIL" 1 $?
printf '%s\n' '10:00:20@1/info - INIM test hook: allowlist remove of 1 key(s) for ZZZZZZZZ, allowed=1->0, ecies_sessions=1->0' > "$FS"
f4_hook_check "$FS" AbCdEfGh >/dev/null; t "T106 MUTATION f4_hook_check: other key removed -> FAIL" 1 $?
: > "$FS"; f4_hook_check "$FS" AbCdEfGh >/dev/null; t "T107 MUTATION f4_hook_check: no hook line -> FAIL" 1 $?
printf '%s\n' "10:00:05@1/error - Garlic: Can't handle ECIES-X25519-AEAD-Ratchet message" '09:59:00@1/warn - Garlic: Payload section AEAD verification failed' > "$FS"
[ "$(f4_noise_count "$FS" 10:00:00)" = "1" ]; t "T108 f4_noise_count: counts per-packet failure lines in the window only" 0 $?
# ADR-018 stand rules (adr018-test-matrix.md)
printf '%s\n' '10:00:01@1/info - I2CP: F-12: Encrypted LeaseSet2 accepted: store hash abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst, published 1765000000, expires 1765000600' \
 '10:01:01@1/info - I2CP: F-12: Encrypted LeaseSet2 accepted: store hash bbcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst, published 1765000060, expires 1765000660' > "$FS"
[ "$(els_f12_scan "$FS" | tr '\n' '|')" = "accept 1765000000 abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst|accept 1765000060 bbcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst|refused 0|noinner 0|" ]; t "T109 els_f12_scan: published + store hash per accept line" 0 $?
printf '%s\n' '10:00:01@1/error - I2CP: F-12: Encrypted LeaseSet2 refused, not published: no per-client auth' "10:00:02@1/error - LeaseSet2: Couldn't extract inner layer" > "$FS"
[ "$(els_f12_scan "$FS" | tr '\n' '|')" = "refused 1|noinner 1|" ]; t "T110 els_f12_scan: refusals and stock extraction failures counted" 0 $?
FC="$TMP/els-case.txt"
printf '%s\n' 'srv_store_hash=abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst' > "$FC"
printf '%s\n' '10:00:01@1/info - I2CP: F-12: Encrypted LeaseSet2 accepted: store hash abcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst, published 1765000000, expires 1765000600' > "$FS"
v7_store_hash_check "$FC" "$FS" >/dev/null; t "T111 v7_store_hash_check: equal -> OK" 0 $?
printf '%s\n' '10:00:01@1/info - I2CP: F-12: Encrypted LeaseSet2 accepted: store hash zzcdefghijklmnopqrstuvwxyz234567abcdefghijklmnopqrst, published 1765000000, expires 1765000600' > "$FS"
v7_store_hash_check "$FC" "$FS" >/dev/null; t "T112 MUTATION v7_store_hash_check: other identity's store hash -> FAIL" 1 $?
: > "$FS"; v7_store_hash_check "$FC" "$FS" >/dev/null; t "T113 MUTATION v7_store_hash_check: no accept line -> FAIL (never a silent pass)" 1 $?
printf '%s\n' '09:59:59@1/error - LeaseSet2: Client cookie DH not found' '10:00:05@1/error - LeaseSet2: Client cookie DH not found' > "$FS"
[ "$(needle_after "$FS" 10:00:00 'Client cookie DH not found')" = "1" ]; t "T114 needle_after: only lines at/after t0 count" 0 $?
[ "$(needle_after "$FS" 23:59:58 'Client cookie DH not found' 10)" = "0" ]; t "T115 needle_after: window across midnight, out-of-window lines excluded" 0 $?
# UTC-midnight guard
[ "$(midnight_guard_wait 85499)" = "0" ]; t "T116 midnight_guard_wait: 23:44:59 UTC -> no wait" 0 $?
[ "$(midnight_guard_wait 85500)" = "930" ]; t "T117 midnight_guard_wait: 23:45:00 UTC -> until 00:00:30 (930 s)" 0 $?
[ "$(midnight_guard_wait 86356)" = "74" ]; t "T118 midnight_guard_wait: 23:59:16 UTC (the failed els1) -> 74 s" 0 $?
[ "$(midnight_guard_wait 10)" = "20" ] && [ "$(midnight_guard_wait 30)" = "0" ]; t "T119 midnight_guard_wait: 00:00:10 -> 20 s; 00:00:30 -> no wait" 0 $?
# F-8 stand rules (f8-test-matrix.md, S1/S3b router side) and the control client
FL="$TMP/ctl.log"
printf '%s\n' '10:00:00@1/info - I2CP: listening on unix socket /tmp/x/cli-i2cp.sock' \
 '10:00:00@1/info - InimControl: listening on unix socket /tmp/x/cli-ctl.sock' \
 '10:00:05@1/error - I2CP: unix connection refused, peer uid 65534' \
 '10:00:06@1/error - InimControl: connection refused, peer uid 65534' > "$FL"
ctl_log_check "$FL" 65534 >/dev/null; t "T120 ctl_log_check: unix listeners, no TCP line, both refusals of the uid -> OK" 0 $?
printf '%s\n' '10:00:00@1/info - Clients: Starting I2CP at 127.0.0.1:7654' >> "$FL"
ctl_log_check "$FL" 65534 >/dev/null; t "T121 MUTATION ctl_log_check: TCP I2CP start line present -> FAIL" 1 $?
printf '%s\n' '10:00:00@1/info - I2CP: listening on unix socket /tmp/x/cli-i2cp.sock' \
 '10:00:00@1/info - InimControl: listening on unix socket /tmp/x/cli-ctl.sock' \
 '10:00:05@1/error - I2CP: unix connection refused, peer uid 655340' \
 '10:00:06@1/error - InimControl: connection refused, peer uid 65534' > "$FL"
ctl_log_check "$FL" 65534 >/dev/null; t "T122 MUTATION ctl_log_check: I2CP refusal of another uid only (655340) -> FAIL" 1 $?
ctl_log_check "$FL" "" >/dev/null; t "T123 MUTATION ctl_log_check: uid not known -> FAIL (never a silent pass)" 1 $?
python3 "$HERE/inimctl.py" --selftest >/dev/null; t "T124 inimctl.py: RFC 8949 vectors, canonical order, K4-K9 refusals" 0 $?
# E-2 stand rules (e2-test-matrix.md: C0, criterion 8)
echo "[selftest] === E-2: e2_f12_coverage, e2_nokey_idents ==="
SC="$TMP/e2scan.txt"; EX="$TMP/e2exp.txt"
# published 1765152000 = 2025-12-08 00:00:00 UTC, 1765151999 = 2025-12-07 23:59:59 UTC
printf '%s\n' "0 20251208 $(printf 'a%.0s' $(seq 52))" "1 20251208 $(printf 'b%.0s' $(seq 52))" \
              "0 20251207 $(printf 'c%.0s' $(seq 52))" "1 20251207 $(printf 'd%.0s' $(seq 52))" > "$EX"
printf '%s\n' "accept 1765152000 $(printf 'a%.0s' $(seq 52))" "accept 1765152100 $(printf 'b%.0s' $(seq 52))" \
              "refused 0" "noinner 0" > "$SC"
e2_f12_coverage "$SC" "$EX" >/dev/null; t "T125 e2_f12_coverage: both peers accepted under their own day's store hash -> OK" 0 $?
printf '%s\n' "accept 1765152000 $(printf 'a%.0s' $(seq 52))" "refused 0" "noinner 0" > "$SC"
e2_f12_coverage "$SC" "$EX" >/dev/null; t "T126 MUTATION e2_f12_coverage: peer 1 never accepted -> FAIL" 1 $?
printf '%s\n' "accept 1765151999 $(printf 'a%.0s' $(seq 52))" "accept 1765152100 $(printf 'b%.0s' $(seq 52))" \
              "refused 0" "noinner 0" > "$SC"
e2_f12_coverage "$SC" "$EX" >/dev/null; t "T127 MUTATION e2_f12_coverage: peer 0's hash of 12-08 published on 12-07 (wrong day) -> FAIL" 1 $?
printf '%s\n' "accept 1765152000 $(printf 'a%.0s' $(seq 52))" "accept 1765152100 $(printf 'b%.0s' $(seq 52))" \
              "accept 1765152200 $(printf 'e%.0s' $(seq 52))" "refused 0" "noinner 0" > "$SC"
e2_f12_coverage "$SC" "$EX" >/dev/null; t "T128 MUTATION e2_f12_coverage: an accept line of an unknown keys file -> FAIL" 1 $?
printf '%s\n' "accept 1765152000 $(printf 'a%.0s' $(seq 52))" "accept 1765152100 $(printf 'b%.0s' $(seq 52))" \
              "refused 1" "noinner 0" > "$SC"
e2_f12_coverage "$SC" "$EX" >/dev/null; t "T129 MUTATION e2_f12_coverage: one F-12 refusal -> FAIL" 1 $?
printf '%s\n' "accept 1765152000 $(printf 'a%.0s' $(seq 52))" "accept 1765152100 $(printf 'b%.0s' $(seq 52))" > "$SC"
e2_f12_coverage "$SC" "$EX" >/dev/null; t "T130 MUTATION e2_f12_coverage: no refused/noinner counts in the scan -> FAIL (never a silent pass)" 1 $?
FN="$TMP/e2cli.log"
B1='AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA='; B2='zzzz~~~~----zzzz~~~~----zzzz~~~~----zzzzzzz='
printf '%s\n' "10:00:00@1/warn - Destination: F-1: no key ring entry for $B2, decrypting without a key (spec v0.10: fail closed)" \
  "10:00:01@1/warn - Destination: F-1: no key ring entry for $B1, decrypting without a key (spec v0.10: fail closed)" \
  "10:00:02@1/warn - Destination: F-1: no key ring entry for $B2, decrypting without a key (spec v0.10: fail closed)" \
  "10:00:03@1/info - Destination: Key ring entry set for $B1" > "$FN"
[ "$(e2_nokey_idents "$FN" | tr '\n' ' ')" = "$B1 $B2 " ]; t "T131 e2_nokey_idents: unique, C-sorted, I2P alphabet (- ~) kept whole" 0 $?
: > "$FN"
[ -z "$(e2_nokey_idents "$FN")" ]; t "T132 e2_nokey_idents: no such line -> empty (criterion 8 then fails)" 0 $?
# E-4 start guard (e4-test-matrix.md, run-level)
echo "[selftest] === E-4: e4_guard_wait ==="
[ "$(e4_guard_wait 83999)" = 0 ]; t "T133 e4_guard_wait: 23:19:59 UTC -> start now (ends before 23:50)" 0 $?
[ "$(e4_guard_wait 84000)" = 2430 ]; t "T134 e4_guard_wait: 23:20:00 UTC -> wait until 00:00:30" 0 $?
[ "$(e4_guard_wait 86399)" = 31 ]; t "T135 e4_guard_wait: 23:59:59 UTC -> wait 31 s" 0 $?
[ "$(e4_guard_wait 30)" = 0 ]; t "T136 e4_guard_wait: 00:00:30 UTC (after the shared guard) -> start now" 0 $?
FM="$TMP/e4marker.txt"
printf '%s\n' "e4_p6_wait silence_start_local=20:06:15 expiry_lo_local=20:16:02" \
  "e4_p6 silence_start_local=20:06:15 expired_line=True in_window=True" "ctl_keyring_set_S=ok {}" > "$FM"
[ "$(e4_marker "$FM" e4_p6)" = "e4_p6 silence_start_local=20:06:15 expired_line=True in_window=True" ]
t "T137 e4_marker: 'e4_p6' reads its own line, not the earlier 'e4_p6_wait' line (first local run's checker bug)" 0 $?
[ "$(e4_marker "$FM" ctl_keyring_set_S)" = "ctl_keyring_set_S=ok {}" ]; t "T138 e4_marker: 'name=value' marker" 0 $?
[ -z "$(e4_marker "$FM" e4_p)" ]; t "T139 e4_marker: a prefix of a marker matches nothing" 0 $?
# case 5 measurement correction (2026-12-09): lookups attributed by reply path
echo "[selftest] === dblookup_requesters: exact attribution by reply path (case 5) ==="
# store hash: 32 zero bytes -> b32 'a'*52, base64 'A'*43 '='; gateways in the I2P alphabet
HB32=$(printf 'a%.0s' $(seq 52)); HB64="$(printf 'A%.0s' $(seq 43))="
GS='srvGW~-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA='; GC='cliGW~-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB='
FFA="$TMP/rqA.log"; FFB="$TMP/rqB.log"; FRS="$TMP/rqS.log"; FRC="$TMP/rqC.log"
rq() { dblookup_requesters "$FFA" "$FFB" "$FRS" "$FRC" "$HB32" "$1" "$2"; }
ffl() { printf '%s@9/debug - NetDb: DatabaseLookup for %s received flags=21 reply tunnel %s via %s\n' "$1" "$HB64" "$2" "$3"; }
snd() { printf '%s@7/debug - Destination: DatabaseLookup for %s sent to FFhash= reply tunnel %s via %s\n' "$1" "$HB64" "$2" "$3"; }
# the run 48097667452 shape: srv's own verification lookup 2 s after a cache-hit reply
ffl 16:18:33 111 "$GS" > "$FFA"; : > "$FFB"; snd 16:18:33 111 "$GS" > "$FRS"; : > "$FRC"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=1 cli=0 unattributed=0" ]; t "T140 srv's verification lookup in the cache-hit window -> srv=1, not counted (run 48097667452)" 0 $?
: > "$FRS"; snd 16:18:32 222 "$GC" > "$FRC"; ffl 16:18:33 222 "$GC" > "$FFA"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=0 cli=1 unattributed=0" ]; t "T141 MUTATION client lookup in the window -> cli=1 (case 5 FAIL)" 0 $?
printf '16:18:33@9/debug - NetDb: DatabaseLookup for %s received flags=21\n' "$HB64" > "$FFA"; snd 16:18:33 111 "$GS" > "$FRS"; : > "$FRC"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=0 cli=0 unattributed=1" ]; t "T142 floodfill line without reply path (not a hooks build) -> unattributed (FAIL closed)" 0 $?
ffl 16:18:33 333 "$GS" > "$FFA"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=0 cli=0 unattributed=1" ]; t "T143 reply path matches no send line (tunnel id differs) -> unattributed" 0 $?
ffl 16:18:33 111 "$GS" > "$FFA"; snd 16:18:34 111 "$GS" > "$FRS"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=0 cli=0 unattributed=1" ]; t "T144 send line AFTER the receipt is not a match" 0 $?
snd 16:18:27 111 "$GS" > "$FRS"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=0 cli=0 unattributed=1" ]; t "T145 send line 6 s before the receipt is not a match (limit 5 s)" 0 $?
snd 16:18:28 111 "$GS" > "$FRS"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=1 cli=0 unattributed=0" ]; t "T146 send line 5 s before the receipt matches" 0 $?
snd 16:18:32 111 "$GS" > "$FRS"; ffl 16:18:33 111 "$GS" > "$FFA"; ffl 16:18:33 111 "$GS" > "$FFB"
[ "$(rq 16:18:31 16:18:33)" = "total=2 srv=1 cli=0 unattributed=1" ]; t "T147 one send line explains one floodfill line only" 0 $?
{ snd 16:18:32 111 "$GS"; snd 16:18:33 111 "$GS"; } > "$FRS"
[ "$(rq 16:18:31 16:18:33)" = "total=2 srv=2 cli=0 unattributed=0" ]; t "T148 srv asks both floodfills (two send lines) -> srv=2" 0 $?
ffl 16:18:33 111 "$GS" > "$FFA"; : > "$FFB"; snd 16:18:33 111 "$GS" > "$FRS"; snd 16:18:33 111 "$GS" > "$FRC"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=0 cli=0 unattributed=1" ]; t "T149 same reply path in srv.log and cli.log -> unattributed (FAIL closed)" 0 $?
: > "$FRC"; ffl 00:00:00 111 "$GS" > "$FFA"; snd 23:59:59 111 "$GS" > "$FRS"
[ "$(rq 23:59:58 00:00:02)" = "total=1 srv=1 cli=0 unattributed=0" ]; t "T150 send 23:59:59, receipt 00:00:00 (window across midnight) -> srv=1" 0 $?
printf '16:18:33@9/\033[1;36mdebug\033[0m - NetDb: DatabaseLookup for %s received flags=21 reply tunnel 111 via %s\n' "$HB64" "$(echo "$GS" | tr '~-' '/+')" > "$FFA"; snd 16:18:33 111 "$GS" > "$FRS"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=1 cli=0 unattributed=0" ]; t "T151 ANSI colour codes and standard vs I2P base64 alphabet of the gateway" 0 $?
ffl 16:18:30 111 "$GS" > "$FFA"; ffl 16:18:34 111 "$GS" >> "$FFA"
[ "$(rq 16:18:31 16:18:33)" = "total=0 srv=0 cli=0 unattributed=0" ]; t "T152 receipts outside [t1, t2] are not counted" 0 $?
ffl 16:18:33 111 "$GC" > "$FFA"; snd 16:18:33 111 "$GS" > "$FRS"
[ "$(rq 16:18:31 16:18:33)" = "total=1 srv=0 cli=0 unattributed=1" ]; t "T153 same tunnel id at another gateway is not a match" 0 $?
# E-6 size formula (e6-test-matrix.md; checked against build-els for L = 1, 2, 5, 16)
echo "[selftest] === E-6: e6_ls_len ==="
[ "$(e6_ls_len 4)" = 871 ] && [ "$(e6_ls_len 82)" = 3991 ]; t "T154 e6_ls_len: T=4 -> 871, T=82 -> 3991 bytes" 0 $?
[ "$(e6_ls_len 82)" -le 4005 ] && [ "$(e6_ls_len 83)" -gt 4005 ] && [ "$(e6_ls_len 84)" -gt 4037 ] && [ "$(e6_ls_len 85)" -gt 4096 ]
t "T155 e6_ls_len: 82 within all limits; 83 > 4005 (A, maxLen); 84 > 4037 (A, array); 85 > 4096 (D)" 0 $?
e6_ls_len x >/dev/null; t "T156 e6_ls_len: not a number -> rc 1" 1 $?
# CI parts (docs/plans/ci-e1-parts.md): e1-parts.txt is the one list of modes
echo "[selftest] === e1 parts: e1-parts.txt, e1_part_modes ==="
. "$HERE/e1-parts.sh"
PARTS="$HERE/e1-parts.txt"
ALL=$(e1_part_modes "$PARTS")
NPARTS=$(sed -e 's/#.*//' "$PARTS" | awk 'NF > 1' | wc -l)
[ "$NPARTS" -ge 3 ] && [ -n "$ALL" ]; t "T157 e1-parts.txt has at least 3 parts" 0 $?
dups=$(printf '%s\n' $ALL | sort | uniq -d)
[ -z "$dups" ]; t "T158 every mode in exactly one part (duplicates: ${dups:-none})" 0 $?
joined=""; for p in $(sed -e 's/#.*//' "$PARTS" | awk 'NF > 1 { print $1 }'); do joined="$joined $(e1_part_modes "$PARTS" "$p")"; done
[ "$(echo $joined)" = "$(echo $ALL)" ]; t "T159 the parts together are exactly all modes, in order" 0 $?
nomark=""
for m in $ALL; do
  grep -qE "^ +([a-z0-9|]*\|)?$m(\|[a-z0-9|]*)?\) +need=" "$HERE/ci-evidence.sh" || nomark="$nomark $m"
done
[ -z "$nomark" ]; t "T160 ci-evidence.sh V8 has markers for every mode (missing:${nomark:- none})" 0 $?
e1_part_modes "$PARTS" 99 >/dev/null; t "T161 an unknown part -> rc 1 (no modes, FAIL closed)" 1 $?
e1_part_modes "$TMP/absent.txt" >/dev/null; t "T162 a missing parts file -> rc 1" 1 $?
# One retry of a failed mode (ci-e1-cases.sh, docs/plans/ci-e1-parts.md "Retry"):
# a copy of the runner with a stub e1-run.sh -- rf fails once, rr always, ok never
echo "[selftest] === ci-e1-cases.sh: one retry of a failed mode ==="
RT="$TMP/retry"; mkdir -p "$RT/s" "$RT/w"
cp "$HERE/ci-e1-cases.sh" "$HERE/e1-parts.sh" "$RT/s/"
printf '1 rf ok\n2 rr\n' > "$RT/s/e1-parts.txt"
cat > "$RT/s/e1-run.sh" <<'STUB'
mkdir -p "$E1MAT"; m=$1; st="$E1MAT/n-$m"; n=$(cat "$st" 2>/dev/null || echo 0); n=$((n + 1)); echo "$n" > "$st"
d="$E1MAT/e1-logs/$m-2026121500000${n}Z"; mkdir -p "$d"
case "$m:$n" in rf:1|rr:*) echo "  FAIL(stub) attempt $n" > "$d/$m.txt"; exit 1 ;; esac
echo "  OK(V7): stub attempt $n" > "$d/$m.txt"; exit 0
STUB
printf 'void MaybeLoadTestKeyRing(void){}\nvoid MaybeStartTestKeyRingRemove(void){}\n' > "$RT/hooks.c"
cc -c -o "$RT/i2pd" "$RT/hooks.c" 2>/dev/null
(cd "$RT/w" && E1_PART=1 E1MAT="$RT/m1" I2PD="$RT/i2pd" bash "$RT/s/ci-e1-cases.sh" > "$RT/o1" 2>&1)
t "T163 a mode that fails once and passes on retry -> part rc 0" 0 $?
[ "$(cat "$RT/m1/n-rf")" = 2 ] && [ "$(cat "$RT/m1/n-ok")" = 1 ] \
  && [ -f "$RT/w/e1/rf-20261215000002Z/rf.txt" ] && [ -f "$RT/w/e1/failed-rf-20261215000001Z/rf.txt" ] \
  && [ "$(ls "$RT/w/e1" | wc -l)" = 3 ] && grep -qx 'passed on retry: rf' "$RT/w/e1-summary.txt"
t "T164 retry once only for the failed mode; its failed attempt kept as failed-<mode>-<UTC>; summary names it" 0 $?
(cd "$RT/w" && rm -rf e1 && E1_PART=2 E1MAT="$RT/m2" I2PD="$RT/i2pd" bash "$RT/s/ci-e1-cases.sh" > "$RT/o2" 2>&1)
t "T165 a mode that fails twice -> part rc 2" 2 $?
[ "$(cat "$RT/m2/n-rr")" = 2 ] && [ "$(ls "$RT/w/e1" | wc -l)" = 2 ] \
  && grep -qx 'passed on retry: none' "$RT/w/e1-summary.txt"
t "T166 a second failure: no third run, both attempts kept, nothing passed on retry" 0 $?
printf '1 rf ok\n2 rr\n3 rf rr ok\n' > "$RT/s/e1-parts.txt"
(cd "$RT/w" && rm -rf e1 && E1_PART=3 E1_RETRY_MAX=1 E1MAT="$RT/m3" I2PD="$RT/i2pd" bash "$RT/s/ci-e1-cases.sh" > "$RT/o3" 2>&1)
rc=$?
[ "$rc" = 2 ] && [ "$(cat "$RT/m3/n-rf")" = 2 ] && [ "$(cat "$RT/m3/n-rr")" = 1 ] && [ "$(cat "$RT/m3/n-ok")" = 1 ] \
  && grep -qx 'passed on retry: rf' "$RT/w/e1-summary.txt"
t "T167 retries per part are capped (E1_RETRY_MAX=1): the second failing mode is not retried, part rc 2" 0 $?

# E-9 (docs/plans/e9-test-matrix.md): the classifier of the routers' system
# calls, against built-in lines -- every allowed class and one mutation per rule
echo "[selftest] === E-9: e9-audit.py ==="
python3 -I "$HERE/e9-audit.py" selftest > "$TMP/e9a.out" 2>&1; rc=$?
grep -q 'e9-audit selftest: all checks passed' "$TMP/e9a.out" && [ "$rc" = 0 ]
t "T168 e9-audit.py: stand rules, unfinished/resumed lines, every mutation a violation ($(tail -1 "$TMP/e9a.out"))" 0 $?
printf '1 10:00:00.000001 connect(5<TCP:[1]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("198.18.0.1")}, 16) = -1 ENETUNREACH (x)\n' > "$TMP/e9v.strace"
python3 -I "$HERE/e9-audit.py" stand "$TMP/e9v.strace" 20113 20111,20112,20114 /s/a.sock,/s/b.sock | grep -q '^e9_net calls=1 violations=1$'
t "T169 e9-audit.py stand: a connect to an outside address is counted as a violation" 0 $?
printf '1 10:00:00.000001 connect(5<TCP:[1]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("198.18.0.1")}, 16 <unfinished ...>\n' > "$TMP/e9u.strace"
python3 -I "$HERE/e9-audit.py" stand "$TMP/e9u.strace" 20113 20111,20112,20114 /s/a.sock,/s/b.sock > "$TMP/e9u.out"
grep -q '^e9_net calls=1 violations=1$' "$TMP/e9u.out" && grep -qx 'e9_lines lines=1 calls=1 split=0 unresumed=1 skipped=0' "$TMP/e9u.out"
t "T177 e9-audit.py stand: a call strace never finished is audited by its arguments (violation), line accounting printed" 0 $?
# E-7 / E-9 verdicts: a missing fact is a FAIL, never a pass
: > "$TMP/empty.txt"; : > "$TMP/empty.conf"
python3 -I "$HERE/e7-verdict.py" "$TMP/empty.txt" "$TMP/empty.conf" "$TMP/empty.conf" > "$TMP/e7v.out" 2>&1; rc=$?
[ "$rc" = 1 ] && [ "$(grep -c 'FAIL(e7)' "$TMP/e7v.out")" = 9 ] && [ "$(grep -c 'OK(e7)' "$TMP/e7v.out")" = 1 ]
t "T170 e7-verdict.py without facts: rows C0, 1-8 FAIL (row 0 reads the configs), rc 1" 0 $?
python3 -I "$HERE/e9-verdict.py" "$TMP/empty.txt" "$TMP/empty.conf" "$TMP/empty.conf" "$TMP/empty.txt" "$TMP/empty.txt" "$TMP/empty.txt" "$TMP/empty.txt" > "$TMP/e9v.out" 2>&1; rc=$?
[ "$rc" = 1 ] && [ "$(grep -c 'OK(e9)' "$TMP/e9v.out")" = 0 ]
t "T171 e9-verdict.py without facts: every row FAIL, rc 1" 0 $?
# E-7: e1-stand.sh halt / relaunch refuse what they cannot do (no stand needed)
mkdir -p "$TMP/wd"
WDIR="$TMP/wd" bash "$HERE/e1-stand.sh" halt bogus term > /dev/null 2>&1; t "T172 e1-stand.sh halt: unknown router -> rc 2" 2 $?
WDIR="$TMP/wd" bash "$HERE/e1-stand.sh" halt srv stop > /dev/null 2>&1; t "T173 e1-stand.sh halt: a signal other than term|kill -> rc 2" 2 $?
WDIR="$TMP/wd" bash "$HERE/e1-stand.sh" halt srv term > /dev/null 2>&1; t "T174 e1-stand.sh halt: router not running -> rc 2" 2 $?
sleep 30 & echo $! > "$TMP/wd/srv.pid"; disown $!
WDIR="$TMP/wd" bash "$HERE/e1-stand.sh" relaunch srv > /dev/null 2>&1; t "T175 e1-stand.sh relaunch: router still running -> rc 2" 2 $?
WDIR="$TMP/wd" bash "$HERE/e1-stand.sh" halt srv kill > "$TMP/halt.out" 2>&1
grep -qE '^E1_STAND_HALTED srv signal=kill stop_ms=[0-9]+$' "$TMP/halt.out" && [ ! -f "$TMP/wd/srv.pid" ]
t "T176 e1-stand.sh halt srv kill: process gone, pid file removed, E1_STAND_HALTED line" 0 $?

if [ "$FAIL" = "0" ]; then
  echo "[selftest] ALL PASS ($NT)"
  exit 0
else
  echo "[selftest] SOME FAILURES"
  exit 1
fi