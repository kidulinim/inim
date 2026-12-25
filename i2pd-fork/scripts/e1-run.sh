#!/usr/bin/env bash
# e1-run.sh — run E-1 cases on the loopback stand (INIM, test-network ONLY).
# Review round 8 item 7: one script runs the whole stand in one CI step, logs
# under $WDIR/e1-logs/ (workflow copies them to runs/<sha>/e1/).
# Usage: bash i2pd-fork/scripts/e1-run.sh <mode>  (modes: ci-e1-cases.sh CASES)
set +e

HERE=$(cd "$(dirname "$0")" && pwd)
# Shared check logic (round 11 item R2) -- selftest exercises the same code
. "$HERE/e1-lib.sh"
WDIR="${WDIR:-}"   # set below after LOGDIR is known (per-run, round 11 item R1.1)
E1MAT="${E1MAT:-/tmp/e1-mat}"   # materials (keys/tunnels) survive e1-stand's rm -rf
I2PD_SRC="${I2PD_SRC:-/home/i2pd-src}"
I2PD="${I2PD:-$I2PD_SRC/i2pd}"
CASE="${1:-case1}"
HELPER="$E1MAT/e1-keyhelper"
# Per-mode cleanliness (round 18): ci-e1-cases.sh runs every mode with the
# same E1MAT, so stale artifacts of the previous mode must not leak into this
# run's stand. The srv LeaseSet-key seed and the key-removal watcher marker
# are created ONLY by the case4/5 branch below -- for every other mode they
# are removed here (a stale keyremove.enable would silently arm the key-removal test hook (patch 0003)
# watcher in case7, a stale srv-ls.4.dat would key srv unexpectedly).
rm -f "$E1MAT/keyremove.enable" "$E1MAT/keyremove.trigger" \
      "$E1MAT/srv-ls.4.dat" "$E1MAT/srv-ls.4.b32" "$E1MAT/srv-ls.pub_b64" \
      "$E1MAT/p4.json" "$E1MAT/allowlistctl.enable" "$E1MAT/allowlistctl.trigger" \
      "$E1MAT/cli-ls.dat" "$E1MAT/pf4.json" \
      "$E1MAT/srv-i2cp.enable" "$E1MAT/pels.json" "$E1MAT/owner-ls.dat" "$E1MAT/other-ls.dat" \
      "$E1MAT/ctl.enable" "$E1MAT/pctl.json" "$E1MAT/keyring.json" \
      "$E1MAT/srv-ctl.enable" "$E1MAT/ptr.json" "$E1MAT/plsq.json"
# E-2 materials (created only by the e2 block below)
rm -f "$E1MAT/pe2.json" "$E1MAT/e2-ls.dat" "$E1MAT/e2-expected.txt" "$E1MAT/e2-f12scan.txt" "$E1MAT"/e2-peer-*.keys
# E-4 materials (created only by the e4 block below)
rm -f "$E1MAT/pe4.json" "$E1MAT/e4-ls.dat" "$E1MAT"/e4-exp-*.txt "$E1MAT"/e4-scan-*.txt
# E-6 materials (created only by the e6 block below)
rm -f "$E1MAT/pe6.json" "$E1MAT/e6-ls.dat" "$E1MAT/e6-exp.txt" "$E1MAT/e6-scan.txt"
# F-9 materials (created only by the dg1 block below)
rm -f "$E1MAT/pdg.json" "$E1MAT/dg-ls.dat" "$E1MAT/dg-s2.keys" "$E1MAT/dg-t.keys" "$E1MAT"/dg-exp-*.txt "$E1MAT"/dg-scan-*.txt
rm -f "$E1MAT/pe3.json" "$E1MAT/e3-ls.dat" "$E1MAT"/e3-*.keys "$E1MAT"/e3-scan-*.txt "$E1MAT"/e3-exp-*.txt
rm -f "$E1MAT/pe10.json" "$E1MAT/e10-ls.dat" "$E1MAT"/e10-*.keys
rm -f "$E1MAT/papb.json" "$E1MAT/apb-ls.dat" "$E1MAT"/apb-*.keys
rm -f "$E1MAT/pe5.json" "$E1MAT/e5-ls.dat" "$E1MAT"/e5-*.keys
rm -f "$E1MAT/pe7.json" "$E1MAT/e7-ls.dat" "$E1MAT"/e7-*.keys
rm -f "$E1MAT/pe9.json" "$E1MAT/e9-ls.dat" "$E1MAT"/e9-*.keys
rm -f "$E1MAT/pnd.json" "$E1MAT/pnh.json" "$E1MAT/nh-ls.dat"
FF_COUNT="${FF_COUNT:-2}"
RUN_ID="${CASE}-$(date -u +%Y%m%dT%H%M%SZ)"
LOGDIR="$E1MAT/e1-logs/$RUN_ID"
mkdir -p "$E1MAT" "$LOGDIR"
# per-run WDIR, retained after a failed stand start for diagnostics (round 11 item R1.1)
[ -z "$WDIR" ] && WDIR="$LOGDIR/wdir"
export WDIR
echo "[e1-run] run-id=$RUN_ID"
# F-14 stand mode hr1 (docs/plans/f14-hidden-router.md section 8): a network of its
# own, three floodfills and eight relays around a hidden router; nothing of the stand
# below is used. In part 5, whose job builds the two stock i2pd releases for E-9.
if [ "$CASE" = hr1 ]; then
  I2PD="$I2PD" WDIR="$WDIR" python3 -I "$HERE/hr1-stand.py" run "$LOGDIR"
  HR_RC=$?
  {
    echo "type: ${E1_RUN_TYPE:-local run}"
    echo "run_id: $RUN_ID"
    echo "date_utc: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "case: hr1"
    echo "i2pd_tree_head: $(git -C "$I2PD_SRC" log --oneline -1 2>/dev/null || echo '(patched tree, no .git)')"
    echo "inim_repo_head: $(git -C "$HERE/../.." rev-parse HEAD 2>/dev/null || echo '?')"
    echo "hr1-stand.py $(sha256sum "$HERE/hr1-stand.py" | cut -d' ' -f1)"
    echo "i2pd_binary_sha256: $(sha256sum "$I2PD" 2>/dev/null | cut -d' ' -f1)"
    echo "command: bash i2pd-fork/scripts/e1-run.sh hr1"
  } > "$LOGDIR/env.txt"
  echo "[e1-run] case hr1 done rc=$HR_RC"
  echo "E1_CASE_HR1_RC=$HR_RC"
  exit $HR_RC
fi
echo "[e1-run] building e1-keyhelper"
# No -Wl,--unresolved-symbols: helper must link cleanly against libi2pd.a
# (review round 9 item 4.7 -- verified: links without the escape hatch).
g++ -std=c++20 -I"$I2PD_SRC/libi2pd" \
    "$HERE/e1-keyhelper.cpp" "$I2PD_SRC/libi2pd.a" \
    -lssl -lcrypto -lz -lboost_program_options -lpthread -o "$HELPER" || {
  echo "helper build FAILED"; exit 1; }
# Phase 4 WP2 (ADR-018 C-7): with E1_ELS_BUILDER set to INIM's Rust builder
# (crates/inim-els, example stand-build-els: same arguments and output), the
# ADR-018 modes' owner builds its Encrypted LeaseSet2 with it; "build-els" in
# DH mode goes there, every other helper call to e1-keyhelper. Unset (every
# existing CI job): nothing changes.
if [ -n "${E1_ELS_BUILDER:-}" ]; then
  [ -x "$E1_ELS_BUILDER" ] || { echo "[e1-run] FAIL: E1_ELS_BUILDER=$E1_ELS_BUILDER is not executable" >&2; exit 1; }
  mv -f "$HELPER" "$HELPER.real"
  cat > "$HELPER" << EOF
#!/bin/sh
if [ "\$1" = build-els ] && { [ \$# -eq 5 ] || [ "\$6" = dh ]; }; then
  exec "$E1_ELS_BUILDER" "\$@"
fi
exec "$HELPER.real" "\$@"
EOF
  chmod 755 "$HELPER"
  echo "[e1-run] ADR-018 C-7: build-els (DH) by $E1_ELS_BUILDER"
fi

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
# round 19 reviewer item 2: derive the srv Destination ident from srv.keys
# (never from mapping.txt, never scraped from logs). The daily store hash is
# NOT derived here: it depends on the UTC date of the lookup being checked,
# so case 6 derives it per lookup from the probe's *_utc_date markers.
SRV_DEST_B32=$("$HELPER" ident "$E1MAT/srv.keys") || {
  echo "[e1-run] FAIL: cannot derive srv Destination ident" >&2; exit 1; }
SRV_DEST_B64=$(b32_to_i2p_b64 "$SRV_DEST_B32") || {
  echo "[e1-run] FAIL: cannot convert srv Destination ident to I2P base64" >&2; exit 1; }
[ -n "$SRV_DEST_B64" ] || {
  echo "[e1-run] FAIL: empty srv Destination ident base64" >&2; exit 1; }
echo "[e1-run] srv dest_ident=$SRV_DEST_B64"

# F-4 stand cases (docs/plans/f4-test-matrix.md): the probe's LeaseSet X25519
# key is generated here, before the stand, so its public half (= the probe's
# ECIES static key) can go into srv's allowlist. f4deny allowlists a different
# random key. The private half goes to the probe via the environment only.
F4_ALLOW_KEY=""; CLI_LS_PUB_B64=""; CLI_LS_PRIV_HEX=""; CLI_LS_PRIV_B64=""
case "$CASE" in
  f4allow|f4deny|f4revoke)
    CLI_LS_PUB_B64=$("$HELPER" gen-lskey "$E1MAT/cli-ls.dat" | sed -n 's/^pub_b64=//p')
    CLI_LS_PRIV_HEX=$(head -c 64 "$E1MAT/cli-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    CLI_LS_PRIV_B64=$(head -c 64 "$E1MAT/cli-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/cli-ls.dat"
    if [ "$CASE" = "f4deny" ]; then
      F4_ALLOW_KEY=$("$HELPER" gen-lskey "$E1MAT/other-ls.dat" | sed -n 's/^pub_b64=//p')
      rm -f "$E1MAT/other-ls.dat"
    else
      F4_ALLOW_KEY="$CLI_LS_PUB_B64"
    fi
    if [ -z "$CLI_LS_PUB_B64" ] || [ "${#CLI_LS_PRIV_HEX}" != 64 ] || [ -z "$F4_ALLOW_KEY" ]; then
      echo "[e1-run] FAIL: cannot generate the F-4 probe LeaseSet key" >&2; exit 1
    fi
    echo "[e1-run] F-4: probe static key=$CLI_LS_PUB_B64 srv allowlist key=$F4_ALLOW_KEY"
    TRIGGER_JSON=""
    if [ "$CASE" = "f4revoke" ]; then
      touch "$E1MAT/allowlistctl.enable"
      TRIGGER_JSON=", \"trigger_path\": \"$E1MAT/allowlistctl.trigger\", \"trigger_body\": \"remove $CLI_LS_PUB_B64\""
    fi
    printf '{ "probe_static_b64": "%s", "srv_log_path": "%s"%s }\n' \
      "$CLI_LS_PUB_B64" "$WDIR/srv.stdout" "$TRIGGER_JSON" > "$E1MAT/pf4.json";;
esac

# ADR-018 stand modes (docs/plans/adr018-test-matrix.md): srv's Destination is
# an I2CP session on srv (the owner) that builds its Encrypted LeaseSet2 itself
# (e1-keyhelper build-els, stand-in for the core). Keys generated here, before
# the stand: the probe's LeaseSet key (its static key, for F-4) and the
# owner's LeaseSet key. Private halves go to the probe via the environment
# only. els2 lists a random key instead of the client credential; elsdeny
# allowlists a random key instead of the probe's static key.
OWNER_LS_PRIV_HEX=""; OWNER_LS_PRIV_B64=""
case "$CASE" in
  els1|els2|elsdeny|elsrevoke)
    CLI_LS_PUB_B64=$("$HELPER" gen-lskey "$E1MAT/cli-ls.dat" | sed -n 's/^pub_b64=//p')
    CLI_LS_PRIV_HEX=$(head -c 64 "$E1MAT/cli-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    CLI_LS_PRIV_B64=$(head -c 64 "$E1MAT/cli-ls.dat" | tail -c 32 | base64 -w0)
    "$HELPER" gen-lskey "$E1MAT/owner-ls.dat" > /dev/null
    OWNER_LS_PRIV_HEX=$(head -c 64 "$E1MAT/owner-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    OWNER_LS_PRIV_B64=$(head -c 64 "$E1MAT/owner-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/cli-ls.dat" "$E1MAT/owner-ls.dat"
    RANDOM_PUB_1=$("$HELPER" gen-lskey "$E1MAT/other-ls.dat" | sed -n 's/^pub_b64=//p')
    RANDOM_PUB_2=$("$HELPER" gen-lskey "$E1MAT/other-ls.dat" | sed -n 's/^pub_b64=//p')
    rm -f "$E1MAT/other-ls.dat"
    ELS_AUTH="$SRV_AUTH_PUB"; [ "$CASE" = "els2" ] && ELS_AUTH="$RANDOM_PUB_1"
    ELS_ALLOW="$CLI_LS_PUB_B64"; [ "$CASE" = "elsdeny" ] && ELS_ALLOW="$RANDOM_PUB_1"
    if [ -z "$CLI_LS_PUB_B64" ] || [ "${#CLI_LS_PRIV_HEX}" != 64 ] || [ "${#OWNER_LS_PRIV_HEX}" != 64 ] \
       || [ -z "$RANDOM_PUB_1" ] || [ -z "$RANDOM_PUB_2" ] || [ -z "$SRV_AUTH_PUB" ]; then
      echo "[e1-run] FAIL: cannot generate the ADR-018 keys" >&2; exit 1
    fi
    touch "$E1MAT/srv-i2cp.enable"
    FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
    cat > "$E1MAT/pels.json" <<EOF
{
  "owner_port": 7655,
  "owner_opts": "inim.requireClientAuthLeaseSet=true;inim.allowlist=true;inim.allowlist.key.000=$ELS_ALLOW",
  "auth_pubs": ["$ELS_AUTH"],
  "revoke_auth_pubs": ["$RANDOM_PUB_2"],
  "cli_pub_b64": "$CLI_PUB",
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
    echo "[e1-run] ADR-018: owner auth list=[$ELS_AUTH + self], allowlist=$ELS_ALLOW, probe static key=$CLI_LS_PUB_B64";;
esac

# F-8 stand modes (docs/plans/f8-test-matrix.md): I2CP only on Unix sockets
# (no TCP listener), the INIM control channel next to it; the key ring (cli)
# and in ctl2 the allowlist (srv) are set at run time through the control
# channel -- no keyring.json preload, no test trigger files. The sockets live
# in their own directory (mode 0711: other users may traverse it, so the
# probe's S3 checks reach the socket files and test their own layers).
# F-5 modes ev1/ev2 (docs/plans/f5-test-matrix.md) use the same setup as ctl2.
CTL_SOCKDIR=""
case "$CASE" in
  ctl1|ctl2|ev1|ev2)
    CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
    chmod 0711 "$CTL_SOCKDIR"
    trap 'rm -rf "$CTL_SOCKDIR"' EXIT
    echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
    FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
    CTL_EXTRA=""
    if [ "$CASE" != "ctl1" ]; then
      CLI_LS_PUB_B64=$("$HELPER" gen-lskey "$E1MAT/cli-ls.dat" | sed -n 's/^pub_b64=//p')
      CLI_LS_PRIV_HEX=$(head -c 64 "$E1MAT/cli-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
      CLI_LS_PRIV_B64=$(head -c 64 "$E1MAT/cli-ls.dat" | tail -c 32 | base64 -w0)
      OWNER_LS_PUB_B64=$("$HELPER" gen-lskey "$E1MAT/owner-ls.dat" | sed -n 's/^pub_b64=//p')
      OWNER_LS_PRIV_HEX=$(head -c 64 "$E1MAT/owner-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
      OWNER_LS_PRIV_B64=$(head -c 64 "$E1MAT/owner-ls.dat" | tail -c 32 | base64 -w0)
      rm -f "$E1MAT/cli-ls.dat" "$E1MAT/owner-ls.dat"
      if [ -z "$CLI_LS_PUB_B64" ] || [ -z "$OWNER_LS_PUB_B64" ] || [ "${#CLI_LS_PRIV_HEX}" != 64 ] || [ "${#OWNER_LS_PRIV_HEX}" != 64 ] || [ -z "$SRV_AUTH_PUB" ]; then
        echo "[e1-run] FAIL: cannot generate the $CASE keys" >&2; exit 1
      fi
      touch "$E1MAT/srv-i2cp.enable"
      CTL_EXTRA=$(printf ',\n  "srv_i2cp": "%s",\n  "srv_ctl": "%s",\n  "srv_tcp_port": 7655,\n  "owner_opts": "inim.requireClientAuthLeaseSet=true",\n  "auth_pubs": ["%s"],\n  "cli_static_b64": "%s",\n  "cli_pub_b64": "%s",\n  "owner_ls_pub_b64": "%s"' \
        "$CTL_SOCKDIR/srv-i2cp.sock" "$CTL_SOCKDIR/srv-ctl.sock" "$SRV_AUTH_PUB" "$CLI_LS_PUB_B64" "$CLI_PUB" "$OWNER_LS_PUB_B64")
    fi
    cat > "$E1MAT/pctl.json" <<EOF
{
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "cli_tcp_port": 7654,
  "srv_blinded_b64": "$SRV_BLINDED",
  "srv_ls_pub_b64": "@SRV_LS_PUB@",
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]$CTL_EXTRA
}
EOF
    echo "[e1-run] F-8: sockets in $CTL_SOCKDIR (I2CP + control, no TCP)";;
esac

# E-2 stand mode (docs/plans/e2-test-matrix.md): the F-1 key ring of ONE
# client session on cli holds the credentials of 24 Secret Destinations, set
# at run time over cli's control channel (F-8) -- no preload, no test hook,
# I2CP and control on Unix sockets as in ctl*. Each Destination ("peer") is an
# I2CP owner session on srv that builds its own Encrypted LeaseSet2 (ADR-018,
# build-els) listing ONLY its own client credential (+ self entry). Roles:
#   00         srv.keys, keyed (V7: owner 00 is accepted first)
#   01 <-> 02  keyed, then swapped (each entry holds the other's credential)
#   03..22     keyed
#   23         keyed, then removed before the first resolve
#   24         unkeyed; its LeaseSet lists peer 00's credential, which the
#              ring holds under peer 00 (a router that tried other entries
#              after a miss would open it)
# Every key is generated here; private halves go to the probe by environment
# only and are added to the secret scan (E2_SECRETS).
E2_N=24; E2_SECRETS=""; E2_AUTH_PRIVS=""; E2_LS_PRIVS=""; E2_BLINDED=()
e2_keys() { if [ "$1" = 0 ]; then echo "$E1MAT/srv.keys"; else printf '%s/e2-peer-%02d.keys\n' "$E1MAT" "$1"; fi; }
if [ "$CASE" = e2 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  E2_PEERS=""; E2_AUTH_PUB0=""
  for i in $(seq 0 $E2_N); do
    kf=$(e2_keys "$i")
    if [ "$i" = 0 ]; then
      raw="$SRV_RAW"
    else
      "$HELPER" gen "$kf" > /dev/null || { echo "[e1-run] FAIL: e2 peer $i keygen" >&2; exit 1; }
      raw=$("$HELPER" derive "$kf")
    fi
    IFS=';' read -r k64 _ apub apriv b33 blinded <<< "$raw"
    lspub=$("$HELPER" gen-lskey "$E1MAT/e2-ls.dat" | sed -n 's/^pub_b64=//p')
    lshex=$(head -c 64 "$E1MAT/e2-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    lsb64=$(head -c 64 "$E1MAT/e2-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/e2-ls.dat"
    if [ -z "$k64" ] || [ -z "$apub" ] || [ -z "$apriv" ] || [ -z "$b33" ] || [ -z "$blinded" ] \
       || [ -z "$lspub" ] || [ "${#lshex}" != 64 ]; then
      echo "[e1-run] FAIL: cannot generate the E-2 keys of peer $i" >&2; exit 1
    fi
    E2_SECRETS="$E2_SECRETS $k64 $apriv $lsb64"
    E2_BLINDED[$i]="$blinded"
    E2_LS_PRIVS="$E2_LS_PRIVS${E2_LS_PRIVS:+,}$lshex"
    if [ "$i" = 0 ]; then E2_AUTH_PUB0="$apub"; fi
    if [ "$i" = "$E2_N" ]; then
      role=unkeyed; apub="$E2_AUTH_PUB0"
    else
      role=keyed; E2_AUTH_PRIVS="$E2_AUTH_PRIVS${E2_AUTH_PRIVS:+,}$apriv"
    fi
    E2_PEERS="$E2_PEERS${E2_PEERS:+,
}    { \"idx\": $i, \"role\": \"$role\", \"keys\": \"$kf\", \"b33\": \"$b33\", \"blinded_b64\": \"$blinded\", \"auth_pub_b64\": \"$apub\", \"ls_pub_b64\": \"$lspub\" }"
  done
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pe2.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true;inbound.quantity=2;outbound.quantity=2;inbound.length=1;outbound.length=1",
  "swap": [1, 2],
  "removed": 23,
  "unkeyed": $E2_N,
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON],
  "peers": [
$E2_PEERS
  ]
}
EOF
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["peers"]) == 25' "$E1MAT/pe2.json" \
    || { echo "[e1-run] FAIL: pe2.json invalid" >&2; exit 1; }
  echo "[e1-run] E-2: 25 owner Destinations on srv (00 = srv.keys), 24 credentials for cli's key ring; sockets in $CTL_SOCKDIR"
fi

# E-4 stand mode (docs/plans/e4-test-matrix.md): S = srv.keys and C = cli.keys,
# both I2CP owner sessions with Encrypted LeaseSets (ADR-018). S's LeaseSet
# lists SRV_AUTH_PUB (C's key ring gets SRV_AUTH_PRIV over cli's control
# channel); C's lists CLI_A_PUB, whose private half no key ring in the stand
# holds -- S can never decrypt C's LeaseSet. Both owner LeaseSet keys are
# generated here; private halves go to the probe by environment only.
E4_SECRETS=""; E4_LS_PRIVS=""
if [ "$CASE" = e4 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  E4_LSPUB=()
  for r in srv cli; do
    lspub=$("$HELPER" gen-lskey "$E1MAT/e4-ls.dat" | sed -n 's/^pub_b64=//p')
    lshex=$(head -c 64 "$E1MAT/e4-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    lsb64=$(head -c 64 "$E1MAT/e4-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/e4-ls.dat"
    if [ -z "$lspub" ] || [ "${#lshex}" != 64 ]; then
      echo "[e1-run] FAIL: cannot generate the E-4 LeaseSet key of $r" >&2; exit 1
    fi
    E4_LSPUB+=("$lspub")
    E4_LS_PRIVS="$E4_LS_PRIVS${E4_LS_PRIVS:+,}$lshex"
    E4_SECRETS="$E4_SECRETS $lsb64"
  done
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pe4.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "srv": { "keys": "$E1MAT/srv.keys", "b33": "$SRV_B33", "blinded_b64": "$SRV_BLINDED", "auth_pub_b64": "$SRV_AUTH_PUB", "ls_pub_b64": "${E4_LSPUB[0]}", "pub_b64": "$SRV_PUB" },
  "cli": { "keys": "$E1MAT/cli.keys", "b33": "$CLI_B33", "blinded_b64": "$CLI_BLINDED", "auth_pub_b64": "$CLI_A_PUB", "ls_pub_b64": "${E4_LSPUB[1]}", "pub_b64": "$CLI_PUB" },
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
  python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$E1MAT/pe4.json" \
    || { echo "[e1-run] FAIL: pe4.json invalid" >&2; exit 1; }
  echo "[e1-run] E-4: S (srv.keys) and C (cli.keys) as owner sessions; C holds a key for S, S none for C; sockets in $CTL_SOCKDIR"
fi

# F-9 stand mode (docs/plans/f9-test-matrix.md): S = srv.keys with
# inim.requireDatagramSender and S2 = dg-s2.keys without it (control), both
# I2CP owner sessions on srv; C = cli.keys and T = dg-t.keys, owner sessions on
# cli. S's LeaseSet lists SRV_AUTH_PUB, S2's S2_AUTH_PUB; C holds both
# credentials, T the one for S (key ring over cli's control channel). The four
# owner LeaseSet keys are generated here; private halves and credentials go
# to the probe by environment only.
DG_SECRETS=""; DG_LS_PRIVS=""; DG_CREDS=""
if [ "$CASE" = dg1 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  for k in dg-s2 dg-t; do
    "$HELPER" gen "$E1MAT/$k.keys" > /dev/null || { echo "[e1-run] FAIL: $k keygen" >&2; exit 1; }
  done
  IFS=';' read -r S2_K64 S2_PUB S2_AUTH_PUB S2_AUTH_PRIV S2_B33 S2_BLINDED <<< "$("$HELPER" derive "$E1MAT/dg-s2.keys")"
  IFS=';' read -r T_K64 T_PUB T_A_PUB T_A_PRIV T_B33 T_BLINDED <<< "$("$HELPER" derive "$E1MAT/dg-t.keys")"
  DG_LSPUB=()
  for r in srv s2 cli t; do
    lspub=$("$HELPER" gen-lskey "$E1MAT/dg-ls.dat" | sed -n 's/^pub_b64=//p')
    lshex=$(head -c 64 "$E1MAT/dg-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    lsb64=$(head -c 64 "$E1MAT/dg-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/dg-ls.dat"
    if [ -z "$lspub" ] || [ "${#lshex}" != 64 ]; then
      echo "[e1-run] FAIL: cannot generate the F-9 LeaseSet key of $r" >&2; exit 1
    fi
    DG_LSPUB+=("$lspub")
    DG_LS_PRIVS="$DG_LS_PRIVS${DG_LS_PRIVS:+,}$lshex"
    DG_SECRETS="$DG_SECRETS $lsb64"
  done
  DG_CREDS="$SRV_AUTH_PRIV,$S2_AUTH_PRIV"
  DG_SECRETS="$DG_SECRETS $S2_K64 $S2_AUTH_PRIV $T_K64 $T_A_PRIV"
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pdg.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "srv": { "keys": "$E1MAT/srv.keys", "b33": "$SRV_B33", "blinded_b64": "$SRV_BLINDED", "auth_pub_b64": "$SRV_AUTH_PUB", "ls_pub_b64": "${DG_LSPUB[0]}", "pub_b64": "$SRV_PUB" },
  "s2": { "keys": "$E1MAT/dg-s2.keys", "b33": "$S2_B33", "blinded_b64": "$S2_BLINDED", "auth_pub_b64": "$S2_AUTH_PUB", "ls_pub_b64": "${DG_LSPUB[1]}", "pub_b64": "$S2_PUB" },
  "cli": { "keys": "$E1MAT/cli.keys", "b33": "$CLI_B33", "blinded_b64": "$CLI_BLINDED", "auth_pub_b64": "$CLI_A_PUB", "ls_pub_b64": "${DG_LSPUB[2]}", "pub_b64": "$CLI_PUB" },
  "t": { "keys": "$E1MAT/dg-t.keys", "b33": "$T_B33", "blinded_b64": "$T_BLINDED", "auth_pub_b64": "$T_A_PUB", "ls_pub_b64": "${DG_LSPUB[3]}", "pub_b64": "$T_PUB" },
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
  python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$E1MAT/pdg.json" \
    || { echo "[e1-run] FAIL: pdg.json invalid" >&2; exit 1; }
  echo "[e1-run] F-9: S (srv.keys, check on) and S2 (dg-s2.keys, check off) on srv; C (cli.keys) and T (dg-t.keys) on cli; sockets in $CTL_SOCKDIR"
fi

# E-6 stand mode (docs/plans/e6-test-matrix.md): S = srv.keys as an I2CP owner
# session republishes once per point with T = client entries + 2 leases; the
# client session on cli resolves each version with a credential k_T listed
# only in it. Points: E6_POINTS (CI default "4 16 32 64 82"; the over-limit
# research points 83/84 are local only, see the matrix). k_T and S's
# LeaseSet key go to the probe by environment only.
E6_SECRETS=""; E6_CREDS=""; E6_LS_PRIV=""
E6_POINTS="${E6_POINTS:-4 16 32 64 82}"
if [ "$CASE" = e6 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  E6_LSPUB=$("$HELPER" gen-lskey "$E1MAT/e6-ls.dat" | sed -n 's/^pub_b64=//p')
  E6_LS_PRIV=$(head -c 64 "$E1MAT/e6-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
  E6_SECRETS="$(head -c 64 "$E1MAT/e6-ls.dat" | tail -c 32 | base64 -w0)"
  rm -f "$E1MAT/e6-ls.dat"
  [ -n "$E6_LSPUB" ] && [ "${#E6_LS_PRIV}" = 64 ] || { echo "[e1-run] FAIL: E-6 LeaseSet key" >&2; exit 1; }
  E6_PUBS=""; E6_PTS=""
  for T in $E6_POINTS; do
    case "$T" in ''|*[!0-9]*) echo "[e1-run] FAIL: E6_POINTS must be numbers" >&2; exit 1;; esac
    [ "$T" -ge 4 ] || { echo "[e1-run] FAIL: E6_POINTS: T >= 4 (self, one credential, 2 leases)" >&2; exit 1; }
    IFS=';' read -r _ _ kpub kpriv _ _ <<< "$("$HELPER" derive "$E1MAT/srv.keys")"
    [ -n "$kpub" ] && [ -n "$kpriv" ] || { echo "[e1-run] FAIL: E-6 credential for T=$T" >&2; exit 1; }
    E6_CREDS="$E6_CREDS${E6_CREDS:+,}$kpriv"; E6_SECRETS="$E6_SECRETS $kpriv"
    E6_PUBS="$E6_PUBS${E6_PUBS:+, }\"$kpub\""; E6_PTS="$E6_PTS${E6_PTS:+, }$T"
  done
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pe6.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "points": [$E6_PTS],
  "cred_pubs": [$E6_PUBS],
  "srv_b33": "$SRV_B33",
  "srv_blinded_b64": "$SRV_BLINDED",
  "srv_ls_pub_b64": "$E6_LSPUB",
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["points"]) == len(d["cred_pubs"]) > 0' "$E1MAT/pe6.json" \
    || { echo "[e1-run] FAIL: pe6.json invalid" >&2; exit 1; }
  echo "[e1-run] E-6: S (srv.keys) republishes at T = $E6_POINTS; sockets in $CTL_SOCKDIR"
fi

# F-6 stand mode tr1 (docs/plans/f6-test-matrix.md): srv keeps its server
# tunnel and gets the INIM control channel only (marker srv-ctl.enable); cli
# runs I2CP on its Unix socket. The probe changes srv's transit policy and
# opens sessions on cli whose tunnels go through srv (explicitPeers); srv's
# router.info shows the congestion cap, srv.pid takes the SIGINT of row 9.
if [ "$CASE" = tr1 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-ctl.enable"
  cat > "$E1MAT/ptr.json" <<EOF
{
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "srv_ctl": "$CTL_SOCKDIR/srv-ctl.sock",
  "srv_router_info": "$WDIR/srv/data/router.info",
  "srv_pid_file": "$WDIR/srv.pid",
  "srv_log_path": "$WDIR/srv.stdout"
}
EOF
  echo "[e1-run] F-6: srv control channel and cli I2CP in $CTL_SOCKDIR"
fi

# F-13 stand mode nd1 (docs/plans/f13-netdb.md): srv keeps its server tunnel
# and gets the control channel, cli I2CP and the control channel. The probe
# makes the LeaseSets it stores of throwaway identities and halts ff2 at the end.
if [ "$CASE" = nd1 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-ctl.enable"
  cat > "$E1MAT/pnd.json" <<EOF
{
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "srv_ctl": "$CTL_SOCKDIR/srv-ctl.sock",
  "cli_log_path": "$WDIR/cli.stdout",
  "srv_log_path": "$WDIR/srv.stdout",
  "ff_log_paths": ["$WDIR/ff1.stdout", "$WDIR/ff2.stdout"],
  "stand_script": "$HERE/e1-stand.sh",
  "wdir": "$WDIR"
}
EOF
  echo "[e1-run] F-13: control channels of cli and srv in $CTL_SOCKDIR"
fi

# Patch 0026 stand mode nh1 (docs/plans/f13-netdb.md): S = srv.keys is an
# owner session on srv whose LeaseSets live 45 seconds, C = cli.keys one on
# cli that has S's credential. The LeaseSet keys and the credential go to the
# probe by environment only.
NH_SECRETS=""; NH_LS_PRIVS=""
if [ "$CASE" = nh1 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  NH_LSPUB=()
  for r in srv cli; do
    lspub=$("$HELPER" gen-lskey "$E1MAT/nh-ls.dat" | sed -n 's/^pub_b64=//p')
    lshex=$(head -c 64 "$E1MAT/nh-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    lsb64=$(head -c 64 "$E1MAT/nh-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/nh-ls.dat"
    if [ -z "$lspub" ] || [ "${#lshex}" != 64 ]; then
      echo "[e1-run] FAIL: cannot generate the nh1 LeaseSet key of $r" >&2; exit 1
    fi
    NH_LSPUB+=("$lspub")
    NH_LS_PRIVS="$NH_LS_PRIVS${NH_LS_PRIVS:+,}$lshex"
    NH_SECRETS="$NH_SECRETS $lsb64"
  done
  cat > "$E1MAT/pnh.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "srv": { "keys": "$E1MAT/srv.keys", "b33": "$SRV_B33", "blinded_b64": "$SRV_BLINDED", "auth_pub_b64": "$SRV_AUTH_PUB", "ls_pub_b64": "${NH_LSPUB[0]}", "pub_b64": "$SRV_PUB" },
  "cli": { "keys": "$E1MAT/cli.keys", "b33": "$CLI_B33", "blinded_b64": "$CLI_BLINDED", "auth_pub_b64": "$CLI_A_PUB", "ls_pub_b64": "${NH_LSPUB[1]}", "pub_b64": "$CLI_PUB" },
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": ["$WDIR/ff1.stdout", "$WDIR/ff2.stdout"]
}
EOF
  echo "[e1-run] patch 0026: S (srv.keys) on srv with short-lived LeaseSets, C (cli.keys) on cli; sockets in $CTL_SOCKDIR"
fi
if [ "$CASE" = nd1 ] || [ "$CASE" = nh1 ]; then
  [ "$FF_COUNT" = 2 ] || { echo "[e1-run] FAIL: $CASE needs both floodfills" >&2; exit 1; }
  python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$E1MAT/p${CASE%1}.json" \
    || { echo "[e1-run] FAIL: p${CASE%1}.json invalid" >&2; exit 1; }
fi

# Patch 0017 stand mode lsq1 (docs/plans/i2cp-ls-update.md): cli runs I2CP on
# its Unix socket; the probe holds its answer to the first
# RequestVariableLeaseSet and reads cli's log for the queued update.
if [ "$CASE" = lsq1 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  cat > "$E1MAT/plsq.json" <<EOF
{
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_log_path": "$WDIR/cli.stdout"
}
EOF
  echo "[e1-run] lsq1: cli I2CP in $CTL_SOCKDIR"
fi

# E-3 stand mode (docs/plans/e3-test-matrix.md): datagrams against streaming.
# S (e3-s.keys) is an I2CP owner session on srv for datagrams (F-9 check on);
# E (srv.keys) keeps srv's server tunnel: i2pd's streaming in front of the
# probe's TCP application on E3_APP_PORT. C (cli.keys) and twelve fresh
# senders are owner sessions on cli. The owner LeaseSet keys and the two
# credentials go to the probe by environment only.
E3_SECRETS=""; E3_LS_PRIVS=""; E3_CRED=""; E3_APP_PORT=20191
E3_SENDERS="k21 k22 k23 k31 k32 k33 ks1 ks2 ks3 b2 b3 bs"
if [ "$CASE" = e3 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  "$HELPER" gen "$E1MAT/e3-s.keys" > /dev/null || { echo "[e1-run] FAIL: e3-s keygen" >&2; exit 1; }
  IFS=';' read -r E3S_K64 E3S_PUB E3S_AUTH_PUB E3S_AUTH_PRIV E3S_B33 E3S_BLINDED <<< "$("$HELPER" derive "$E1MAT/e3-s.keys")"
  E3_CRED="$E3S_AUTH_PRIV"
  E3_SECRETS="$E3S_K64 $E3S_AUTH_PRIV"
  e3_lskey() {   # prints "<pub_b64> <priv_hex> <priv_b64>" of a fresh LeaseSet X25519 key
    local pub hex b64
    pub=$("$HELPER" gen-lskey "$E1MAT/e3-ls.dat" | sed -n 's/^pub_b64=//p')
    hex=$(head -c 64 "$E1MAT/e3-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    b64=$(head -c 64 "$E1MAT/e3-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/e3-ls.dat"
    [ -n "$pub" ] && [ "${#hex}" = 64 ] || return 1
    echo "$pub $hex $b64"
  }
  read -r E3S_LSPUB h b <<< "$(e3_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: S LeaseSet key" >&2; exit 1; }
  E3_LS_PRIVS="$h"; E3_SECRETS="$E3_SECRETS $b"
  read -r E3C_LSPUB h b <<< "$(e3_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: C LeaseSet key" >&2; exit 1; }
  E3_LS_PRIVS="$E3_LS_PRIVS,$h"; E3_SECRETS="$E3_SECRETS $b"
  E3_JSON_SENDERS=""; E3_JSON_LIST=""
  for t in $E3_SENDERS; do
    "$HELPER" gen "$E1MAT/e3-$t.keys" > /dev/null || { echo "[e1-run] FAIL: e3-$t keygen" >&2; exit 1; }
    IFS=';' read -r k64 pub _ _ _ _ <<< "$("$HELPER" derive "$E1MAT/e3-$t.keys")"
    read -r lspub h b <<< "$(e3_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: $t LeaseSet key" >&2; exit 1; }
    E3_LS_PRIVS="$E3_LS_PRIVS,$h"; E3_SECRETS="$E3_SECRETS $b $k64"
    E3_JSON_SENDERS="$E3_JSON_SENDERS  \"sender_$t\": { \"keys\": \"$E1MAT/e3-$t.keys\", \"pub_b64\": \"$pub\", \"ls_pub_b64\": \"$lspub\" },
"
    E3_JSON_LIST="$E3_JSON_LIST${E3_JSON_LIST:+, }\"$t\""
  done
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pe3.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "srv_ctl": "$CTL_SOCKDIR/srv-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "app_port": $E3_APP_PORT,
  "s_auth_pub_b64": "$E3S_AUTH_PUB",
  "s": { "keys": "$E1MAT/e3-s.keys", "b33": "$E3S_B33", "blinded_b64": "$E3S_BLINDED", "ls_pub_b64": "$E3S_LSPUB", "pub_b64": "$E3S_PUB" },
  "e": { "keys": "$E1MAT/srv.keys", "b33": "$SRV_B33", "blinded_b64": "$SRV_BLINDED", "pub_b64": "$SRV_PUB" },
  "c": { "keys": "$E1MAT/cli.keys", "ls_pub_b64": "$E3C_LSPUB", "pub_b64": "$CLI_PUB" },
$E3_JSON_SENDERS  "senders": [$E3_JSON_LIST],
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["senders"]) == 12' "$E1MAT/pe3.json" \
    || { echo "[e1-run] FAIL: pe3.json invalid" >&2; exit 1; }
  echo "[e1-run] E-3: S (e3-s.keys, I2CP owner) and E (srv.keys, server tunnel -> 127.0.0.1:$E3_APP_PORT) on srv; C and 12 fresh senders on cli; sockets in $CTL_SOCKDIR"
fi

# E-10 stand mode (docs/plans/e10-test-matrix.md): datagram size. S
# (e10-s.keys) is an I2CP owner session on srv (F-9 check on), C (cli.keys)
# sends; no server tunnel. The two owner LeaseSet keys and S's credential go
# to the probe by environment only.
E10_SECRETS=""; E10_LS_PRIVS=""; E10_CRED=""
if [ "$CASE" = e10 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  "$HELPER" gen "$E1MAT/e10-s.keys" > /dev/null || { echo "[e1-run] FAIL: e10-s keygen" >&2; exit 1; }
  IFS=';' read -r E10S_K64 E10S_PUB E10S_AUTH_PUB E10S_AUTH_PRIV E10S_B33 E10S_BLINDED <<< "$("$HELPER" derive "$E1MAT/e10-s.keys")"
  E10_CRED="$E10S_AUTH_PRIV"
  E10_SECRETS="$E10S_K64 $E10S_AUTH_PRIV"
  e10_lskey() {   # prints "<pub_b64> <priv_hex> <priv_b64>" of a fresh LeaseSet X25519 key
    local pub hex b64
    pub=$("$HELPER" gen-lskey "$E1MAT/e10-ls.dat" | sed -n 's/^pub_b64=//p')
    hex=$(head -c 64 "$E1MAT/e10-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    b64=$(head -c 64 "$E1MAT/e10-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/e10-ls.dat"
    [ -n "$pub" ] && [ "${#hex}" = 64 ] || return 1
    echo "$pub $hex $b64"
  }
  read -r E10S_LSPUB h b <<< "$(e10_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: S LeaseSet key" >&2; exit 1; }
  E10_LS_PRIVS="$h"; E10_SECRETS="$E10_SECRETS $b"
  read -r E10C_LSPUB h b <<< "$(e10_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: C LeaseSet key" >&2; exit 1; }
  E10_LS_PRIVS="$E10_LS_PRIVS,$h"; E10_SECRETS="$E10_SECRETS $b"
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pe10.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "s_auth_pub_b64": "$E10S_AUTH_PUB",
  "s": { "keys": "$E1MAT/e10-s.keys", "b33": "$E10S_B33", "blinded_b64": "$E10S_BLINDED", "ls_pub_b64": "$E10S_LSPUB", "pub_b64": "$E10S_PUB" },
  "c": { "keys": "$E1MAT/cli.keys", "ls_pub_b64": "$E10C_LSPUB", "pub_b64": "$CLI_PUB" },
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
  python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$E1MAT/pe10.json" \
    || { echo "[e1-run] FAIL: pe10.json invalid" >&2; exit 1; }
  echo "[e1-run] E-10: S (e10-s.keys, I2CP owner) on srv, C on cli; sockets in $CTL_SOCKDIR"
fi

# Appendix B stand mode (docs/plans/appendix-b-test-matrix.md): rows B-01 ... B-07
# and fork patch 0020. Thirteen Destinations for sessions on srv (S0 the owner
# of record for V7; X for the sessions refused at creation), C (cli.keys) on
# cli. The keys files stay in E1MAT; the five owner LeaseSet keys and the
# four credentials C holds go to the probe by environment only.
APB_SECRETS=""; APB_LS_PRIVS=""; APB_CREDS=""
if [ "$CASE" = apb ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  apb_lskey() {   # prints "<pub_b64> <priv_hex> <priv_b64>" of a fresh LeaseSet X25519 key
    local pub hex b64
    pub=$("$HELPER" gen-lskey "$E1MAT/apb-ls.dat" | sed -n 's/^pub_b64=//p')
    hex=$(head -c 64 "$E1MAT/apb-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    b64=$(head -c 64 "$E1MAT/apb-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/apb-ls.dat"
    [ -n "$pub" ] && [ "${#hex}" = 64 ] || return 1
    echo "$pub $hex $b64"
  }
  APB_DEST=""
  for n in S0 S4 S5 S7 N R2a R2b R3a R3b R4a R4b R4c X; do
    "$HELPER" gen "$E1MAT/apb-$n.keys" > /dev/null || { echo "[e1-run] FAIL: apb-$n keygen" >&2; exit 1; }
    IFS=';' read -r A_K64 A_PUB A_AUTH_PUB A_AUTH_PRIV A_B33 A_BLINDED <<< "$("$HELPER" derive "$E1MAT/apb-$n.keys")"
    [ -n "$A_PUB" ] && [ -n "$A_AUTH_PRIV" ] || { echo "[e1-run] FAIL: apb-$n derive" >&2; exit 1; }
    APB_SECRETS="$APB_SECRETS $A_K64 $A_AUTH_PRIV"
    A_LSPUB=""
    case "$n" in S0|S4|S5|S7)
      read -r A_LSPUB h b <<< "$(apb_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: $n LeaseSet key" >&2; exit 1; }
      APB_LS_PRIVS="$APB_LS_PRIVS,$n=$h"; APB_CREDS="$APB_CREDS,$n=$A_AUTH_PRIV"; APB_SECRETS="$APB_SECRETS $b";;
    esac
    APB_DEST="$APB_DEST    \"$n\": { \"keys\": \"$E1MAT/apb-$n.keys\", \"b33\": \"$A_B33\", \"blinded_b64\": \"$A_BLINDED\", \"auth_pub_b64\": \"$A_AUTH_PUB\", \"ls_pub_b64\": \"$A_LSPUB\", \"pub_b64\": \"$A_PUB\" },
"
  done
  read -r A_LSPUB h b <<< "$(apb_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: C LeaseSet key" >&2; exit 1; }
  APB_LS_PRIVS="${APB_LS_PRIVS#,},C=$h"; APB_CREDS="${APB_CREDS#,}"; APB_SECRETS="$APB_SECRETS $b"
  APB_DEST="$APB_DEST    \"C\": { \"keys\": \"$E1MAT/cli.keys\", \"b33\": \"$CLI_B33\", \"blinded_b64\": \"$CLI_BLINDED\", \"auth_pub_b64\": \"$CLI_A_PUB\", \"ls_pub_b64\": \"$A_LSPUB\", \"pub_b64\": \"$CLI_PUB\" }"
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/papb.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "dest": {
$APB_DEST
  },
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
  python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$E1MAT/papb.json" \
    || { echo "[e1-run] FAIL: papb.json invalid" >&2; exit 1; }
  echo "[e1-run] Appendix B: 13 Destinations for srv sessions, C on cli; sockets in $CTL_SOCKDIR"
fi

# E-5 stand mode (docs/plans/e5-test-matrix.md): runtime revoke. S = srv.keys,
# owner on srv; C1, C2, C3 owners on cli (two-way contacts of S); R1, R2, R3
# fresh sessions on cli with the credentials K1, K2, K3. Every Destination's
# LeaseSet key (= its static key) is generated here; K1..K3 are the
# credentials 'derive' makes for C1..C3, S's credential for the Ci is
# SRV_AUTH_PRIV. Private halves go to the probe by environment only.
E5_SECRETS=""; E5_LS_PRIVS=""; E5_CREDS=""
if [ "$CASE" = e5 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  e5_lskey() {   # prints "<pub_b64> <priv_hex> <priv_b64>" of a fresh LeaseSet X25519 key
    local pub hex b64
    pub=$("$HELPER" gen-lskey "$E1MAT/e5-ls.dat" | sed -n 's/^pub_b64=//p')
    hex=$(head -c 64 "$E1MAT/e5-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    b64=$(head -c 64 "$E1MAT/e5-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/e5-ls.dat"
    [ -n "$pub" ] && [ "${#hex}" = 64 ] || return 1
    echo "$pub $hex $b64"
  }
  E5_DEST=""
  for n in S C1 C2 C3 R1 R2 R3; do
    if [ "$n" = S ]; then
      A_KEYS="$E1MAT/srv.keys"; A_PUB="$SRV_PUB"; A_AUTH_PUB="$SRV_AUTH_PUB"; A_B33="$SRV_B33"; A_BLINDED="$SRV_BLINDED"
      E5_CREDS="S=$SRV_AUTH_PRIV"
    else
      A_KEYS="$E1MAT/e5-$n.keys"
      "$HELPER" gen "$A_KEYS" > /dev/null || { echo "[e1-run] FAIL: e5-$n keygen" >&2; exit 1; }
      IFS=';' read -r A_K64 A_PUB A_AUTH_PUB A_AUTH_PRIV A_B33 A_BLINDED <<< "$("$HELPER" derive "$A_KEYS")"
      [ -n "$A_PUB" ] && [ -n "$A_AUTH_PRIV" ] || { echo "[e1-run] FAIL: e5-$n derive" >&2; exit 1; }
      E5_SECRETS="$E5_SECRETS $A_K64"
      case "$n" in C*) E5_CREDS="$E5_CREDS,$n=$A_AUTH_PRIV"; E5_SECRETS="$E5_SECRETS $A_AUTH_PRIV";; esac
    fi
    read -r A_LSPUB h b <<< "$(e5_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: $n LeaseSet key" >&2; exit 1; }
    E5_LS_PRIVS="$E5_LS_PRIVS${E5_LS_PRIVS:+,}$n=$h"; E5_SECRETS="$E5_SECRETS $b"
    E5_DEST="$E5_DEST${E5_DEST:+,
}    \"$n\": { \"keys\": \"$A_KEYS\", \"b33\": \"$A_B33\", \"blinded_b64\": \"$A_BLINDED\", \"auth_pub_b64\": \"$A_AUTH_PUB\", \"ls_pub_b64\": \"$A_LSPUB\", \"pub_b64\": \"$A_PUB\" }"
  done
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pe5.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "srv_ctl": "$CTL_SOCKDIR/srv-ctl.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "dest": {
$E5_DEST
  },
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON]
}
EOF
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["dest"]) == 7' "$E1MAT/pe5.json" \
    || { echo "[e1-run] FAIL: pe5.json invalid" >&2; exit 1; }
  echo "[e1-run] E-5: S (srv.keys) on srv; C1, C2, C3, R1, R2, R3 on cli; sockets in $CTL_SOCKDIR"
fi

# E-7 stand mode (docs/plans/e7-test-matrix.md): restart persistence. S =
# srv.keys, owner on srv; C1, C2 owners on cli. As for E-5, every LeaseSet key
# and client-auth key is generated here and goes to the probe (the core) by
# environment only; the probe gives them to the routers again after every
# restart. e1-stand.sh halt / relaunch restart one router.
E7_SECRETS=""; E7_LS_PRIVS=""; E7_CREDS=""
if [ "$CASE" = e7 ]; then
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  e7_lskey() {   # prints "<pub_b64> <priv_hex> <priv_b64>" of a fresh LeaseSet X25519 key
    local pub hex b64
    pub=$("$HELPER" gen-lskey "$E1MAT/e7-ls.dat" | sed -n 's/^pub_b64=//p')
    hex=$(head -c 64 "$E1MAT/e7-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    b64=$(head -c 64 "$E1MAT/e7-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/e7-ls.dat"
    [ -n "$pub" ] && [ "${#hex}" = 64 ] || return 1
    echo "$pub $hex $b64"
  }
  E7_DEST=""
  for n in S C1 C2; do
    if [ "$n" = S ]; then
      A_KEYS="$E1MAT/srv.keys"; A_PUB="$SRV_PUB"; A_AUTH_PUB="$SRV_AUTH_PUB"; A_B33="$SRV_B33"; A_BLINDED="$SRV_BLINDED"
      E7_CREDS="S=$SRV_AUTH_PRIV"
    else
      A_KEYS="$E1MAT/e7-$n.keys"
      "$HELPER" gen "$A_KEYS" > /dev/null || { echo "[e1-run] FAIL: e7-$n keygen" >&2; exit 1; }
      IFS=';' read -r A_K64 A_PUB A_AUTH_PUB A_AUTH_PRIV A_B33 A_BLINDED <<< "$("$HELPER" derive "$A_KEYS")"
      [ -n "$A_PUB" ] && [ -n "$A_AUTH_PRIV" ] || { echo "[e1-run] FAIL: e7-$n derive" >&2; exit 1; }
      E7_SECRETS="$E7_SECRETS $A_K64 $A_AUTH_PRIV"
      E7_CREDS="$E7_CREDS,$n=$A_AUTH_PRIV"
    fi
    read -r A_LSPUB h b <<< "$(e7_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: $n LeaseSet key" >&2; exit 1; }
    E7_LS_PRIVS="$E7_LS_PRIVS${E7_LS_PRIVS:+,}$n=$h"; E7_SECRETS="$E7_SECRETS $b"
    E7_DEST="$E7_DEST${E7_DEST:+,
}    \"$n\": { \"keys\": \"$A_KEYS\", \"b33\": \"$A_B33\", \"blinded_b64\": \"$A_BLINDED\", \"auth_pub_b64\": \"$A_AUTH_PUB\", \"ls_pub_b64\": \"$A_LSPUB\", \"pub_b64\": \"$A_PUB\" }"
  done
  FF_JSON="\"$WDIR/ff1.stdout\""; [ "$FF_COUNT" != "1" ] && FF_JSON="$FF_JSON, \"$WDIR/ff2.stdout\""
  cat > "$E1MAT/pe7.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "srv_ctl": "$CTL_SOCKDIR/srv-ctl.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "dest": {
$E7_DEST
  },
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": [$FF_JSON],
  "stand_script": "$HERE/e1-stand.sh",
  "wdir": "$WDIR",
  "ff_count": $FF_COUNT
}
EOF
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["dest"]) == 3' "$E1MAT/pe7.json" \
    || { echo "[e1-run] FAIL: pe7.json invalid" >&2; exit 1; }
  echo "[e1-run] E-7: S (srv.keys) on srv; C1, C2 on cli; sockets in $CTL_SOCKDIR"
fi

# E-9 stand mode (docs/plans/e9-test-matrix.md, part A): traffic audit. The
# floodfills are stock i2pd releases -- ff1 2.61.0, ff2 3.0.0.1 -- given as E1_STOCK_FF1 / E1_STOCK_FF2 (the CI job
# builds them); srv and cli are the fork. Every router runs under strace
# (E1_STRACE_DIR, e1-stand.sh); e9-audit.py classifies the calls after the
# stand stops. S = srv.keys, owner on srv; C, owner on cli.
E9_SECRETS=""; E9_LS_PRIVS=""; E9_CREDS=""
if [ "$CASE" = e9 ]; then
  for pair in E1_STOCK_FF1:2.61.0 E1_STOCK_FF2:3.0.0; do
    var=${pair%%:*}; want=${pair#*:}; b=${!var:-}
    if [ -z "$b" ] || [ ! -x "$b" ]; then
      echo "[e1-run] FAIL: $var is not set to a stock i2pd binary" >&2; exit 1
    fi
    ver=$("$b" --version 2>/dev/null | head -1)
    case "$ver" in "i2pd version $want "*) ;; *) echo "[e1-run] FAIL: $var is '$ver', not i2pd $want" >&2; exit 1 ;; esac
    if grep -aq "INIM fork" "$b"; then echo "[e1-run] FAIL: $var is a fork build, not stock" >&2; exit 1; fi
    echo "[e1-run] E-9: $var = $b ($ver, stock)"
  done
  export I2PD_ff1="$E1_STOCK_FF1" I2PD_ff2="$E1_STOCK_FF2"
  export E1_STRACE_DIR="$E1MAT/e9-strace"
  rm -rf "$E1_STRACE_DIR"; mkdir -p "$E1_STRACE_DIR"
  command -v strace > /dev/null || { echo "[e1-run] FAIL: strace not installed" >&2; exit 1; }
  CTL_SOCKDIR=$(mktemp -d /tmp/inim-ctl-XXXXXX) || { echo "[e1-run] FAIL: no socket dir" >&2; exit 1; }
  chmod 0711 "$CTL_SOCKDIR"
  trap 'rm -rf "$CTL_SOCKDIR"' EXIT
  echo "$CTL_SOCKDIR" > "$E1MAT/ctl.enable"
  touch "$E1MAT/srv-i2cp.enable"
  e9_lskey() {   # prints "<pub_b64> <priv_hex> <priv_b64>" of a fresh LeaseSet X25519 key
    local pub hex b64
    pub=$("$HELPER" gen-lskey "$E1MAT/e9-ls.dat" | sed -n 's/^pub_b64=//p')
    hex=$(head -c 64 "$E1MAT/e9-ls.dat" | tail -c 32 | od -An -tx1 | tr -d ' \n')
    b64=$(head -c 64 "$E1MAT/e9-ls.dat" | tail -c 32 | base64 -w0)
    rm -f "$E1MAT/e9-ls.dat"
    [ -n "$pub" ] && [ "${#hex}" = 64 ] || return 1
    echo "$pub $hex $b64"
  }
  E9_DEST=""
  for n in S C; do
    if [ "$n" = S ]; then
      A_KEYS="$E1MAT/srv.keys"; A_PUB="$SRV_PUB"; A_AUTH_PUB="$SRV_AUTH_PUB"; A_B33="$SRV_B33"; A_BLINDED="$SRV_BLINDED"
      E9_CREDS="S=$SRV_AUTH_PRIV"
    else
      A_KEYS="$E1MAT/e9-$n.keys"
      "$HELPER" gen "$A_KEYS" > /dev/null || { echo "[e1-run] FAIL: e9-$n keygen" >&2; exit 1; }
      IFS=';' read -r A_K64 A_PUB A_AUTH_PUB A_AUTH_PRIV A_B33 A_BLINDED <<< "$("$HELPER" derive "$A_KEYS")"
      [ -n "$A_PUB" ] && [ -n "$A_AUTH_PRIV" ] || { echo "[e1-run] FAIL: e9-$n derive" >&2; exit 1; }
      E9_SECRETS="$E9_SECRETS $A_K64 $A_AUTH_PRIV"
      E9_CREDS="$E9_CREDS,$n=$A_AUTH_PRIV"
    fi
    read -r A_LSPUB h b <<< "$(e9_lskey)" && [ -n "$h" ] || { echo "[e1-run] FAIL: $n LeaseSet key" >&2; exit 1; }
    E9_LS_PRIVS="$E9_LS_PRIVS${E9_LS_PRIVS:+,}$n=$h"; E9_SECRETS="$E9_SECRETS $b"
    E9_DEST="$E9_DEST${E9_DEST:+,
}    \"$n\": { \"keys\": \"$A_KEYS\", \"b33\": \"$A_B33\", \"blinded_b64\": \"$A_BLINDED\", \"auth_pub_b64\": \"$A_AUTH_PUB\", \"ls_pub_b64\": \"$A_LSPUB\", \"pub_b64\": \"$A_PUB\" }"
  done
  cat > "$E1MAT/pe9.json" <<EOF
{
  "srv_i2cp": "$CTL_SOCKDIR/srv-i2cp.sock",
  "srv_ctl": "$CTL_SOCKDIR/srv-ctl.sock",
  "cli_i2cp": "$CTL_SOCKDIR/cli-i2cp.sock",
  "cli_ctl": "$CTL_SOCKDIR/cli-ctl.sock",
  "owner_opts": "inim.requireClientAuthLeaseSet=true",
  "dest": {
$E9_DEST
  },
  "srv_log_path": "$WDIR/srv.stdout",
  "cli_log_path": "$WDIR/cli.stdout",
  "ff_log_paths": ["$WDIR/ff1.stdout", "$WDIR/ff2.stdout"],
  "ff_router_infos": ["$WDIR/ff1/data/router.info", "$WDIR/ff2/data/router.info"],
  "wdir": "$WDIR"
}
EOF
  python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert len(d["dest"]) == 2' "$E1MAT/pe9.json" \
    || { echo "[e1-run] FAIL: pe9.json invalid" >&2; exit 1; }
  echo "[e1-run] E-9: S (srv.keys) on srv, C on cli; floodfills stock; strace in $E1_STRACE_DIR; sockets in $CTL_SOCKDIR"
fi

# Server tunnel (srv): publishes an ENCRYPTED LeaseSet2 (type 5) with DH
# per-client auth. The client-auth public key (SRV_AUTH_PUB) is encoded as
# "name:base64" per ClientDestination::ReadAuthKey.
cat > "$E1MAT/srv-tunnels.conf" <<TUN
[e1srv]
type = server
host = 127.0.0.1
port = $([ "$CASE" = e3 ] && echo "$E3_APP_PORT" || echo 65535)
keys = srv.destkeys
signaturetype = 7
cryptotype = 4
i2cp.leaseSetType = 5
$(if [ "$CASE" = "case7" ]; then
  # Round 18 item 2: case7 publishes an encrypted LS (type 5) WITHOUT
  # per-client auth -- server emits an encrypted LS2 with layer1Flags=0.
  # The client's rejection comes from F-1, patch 0001 ("no per-client auth").
  echo "# case7: deliberately NO i2cp.leaseSetAuthType / i2cp.leaseSetClient.dh"
else
  printf 'i2cp.leaseSetAuthType = 1\ni2cp.leaseSetClient.dh.000 = 0:%s\n' "$SRV_AUTH_PUB"
fi)
$(if [ -n "$F4_ALLOW_KEY" ]; then
  printf 'inim.allowlist = true\ninim.allowlist.key.000 = %s\n' "$F4_ALLOW_KEY"
fi)
TUN
cp "$E1MAT/srv.keys" "$E1MAT/srv.destkeys"
# ADR-018 modes: no server tunnel on srv (its Destination is the I2CP owner)
# E-3 keeps both: S is an I2CP owner, E (srv.keys) the server tunnel
[ -f "$E1MAT/srv-i2cp.enable" ] && [ "$CASE" != e3 ] && rm -f "$E1MAT/srv-tunnels.conf"
# Round 15 trap 1 (cases 4/5 + negative controls): Ratchet-session revocation
# in RemoveKeyRingKey only fires for peer_static_keys_b64 entries of the srv
# record in keyring.json (m_KeyRingSessionKeys). That static key is NOT the
# key in srv.destkeys -- it is the temporary X25519 LeaseSet key i2pd
# generates on first start and persists as srv/data/destinations/<b32>.4.dat.
# Since the stand is wiped per start, generate it deterministically BEFORE
# the stand via e1-keyhelper gen-lskey, bake the public half into keyring.json
# here, and have e1-stand.sh plant the file so srv loads it instead of
# creating a new one (verify: srv.log must NOT contain
# "Creating new temporary keys of type 4").
SRV_LS_PUB_B64=""
SRV_LS_PRIV_B64=""
case "$CASE" in
  case4|case5|case4nc|case5nc)
    "$HELPER" gen-lskey "$E1MAT/srv-ls.4.dat" | \
      sed -n 's/^pub_b64=//p' > "$E1MAT/srv-ls.pub_b64"
    SRV_LS_PUB_B64=$(cat "$E1MAT/srv-ls.pub_b64")
    SRV_LS_PRIV_B64=$(head -c 64 "$E1MAT/srv-ls.4.dat" | tail -c 32 | base64 -w0)
    # Round 16 fix: i2pd names the file after the destination IDENT hash
    # (ClientDestination::PersistTemporaryKeys: GetIdentHash().ToBase32()),
    # NOT after the blinded b33 address. With the b33 name srv never saw the
    # seeded key and used the random one it created in stand phase 1.
    SRV_IDENT_B32=$("$HELPER" ident "$E1MAT/srv.keys")
    printf '%s\n' "$SRV_IDENT_B32" > "$E1MAT/srv-ls.4.b32"
    # e1-stand.sh gen_conf enables the key-removal test-hook watcher (patch 0003) in cli
    # (inim.test.keyremove) when this marker exists. The trigger file itself
    # must NOT pre-exist: the probe creates it at removal time (tmp+rename).
    touch "$E1MAT/keyremove.enable"
    rm -f "$E1MAT/keyremove.trigger"
    # scenario params the probe consumes (see e1-probe.py run_case45)
    cat > "$E1MAT/p4.json" <<EOF
{
  "trigger_path": "$E1MAT/keyremove.trigger",
  "cli_log_path": "$WDIR/cli.stdout",
  "srv_b33": "$SRV_B33",
  "blinded_for_trigger": "$SRV_BLINDED"
}
EOF
    echo "[e1-run] srv temp LS key generated: pub=$SRV_LS_PUB_B64 (32B priv kept out of logs)";;
esac
# ctl1: the same seeded srv LeaseSet key as case 4 -- its public half is the
# 'static' argument of keyring.set (session revocation on keyring.remove).
# No key-removal hook: the removal goes through the control channel.
if [ "$CASE" = "ctl1" ]; then
  "$HELPER" gen-lskey "$E1MAT/srv-ls.4.dat" | sed -n 's/^pub_b64=//p' > "$E1MAT/srv-ls.pub_b64"
  SRV_LS_PUB_B64=$(cat "$E1MAT/srv-ls.pub_b64")
  SRV_LS_PRIV_B64=$(head -c 64 "$E1MAT/srv-ls.4.dat" | tail -c 32 | base64 -w0)
  "$HELPER" ident "$E1MAT/srv.keys" > "$E1MAT/srv-ls.4.b32"
  [ -n "$SRV_LS_PUB_B64" ] || { echo "[e1-run] FAIL: cannot generate the srv LeaseSet key" >&2; exit 1; }
  sed -i "s|@SRV_LS_PUB@|$SRV_LS_PUB_B64|" "$E1MAT/pctl.json"
  echo "[e1-run] srv temp LS key generated: pub=$SRV_LS_PUB_B64 (32B priv kept out of logs)"
elif [ -f "$E1MAT/pctl.json" ]; then
  sed -i "s|@SRV_LS_PUB@||" "$E1MAT/pctl.json"
fi
# Client (cli): key-ring preload for experiment E-1 (INIM_TEST_HOOKS). Case 1
# key = the exact X25519 private key whose public half the server authorises.
case "$CASE" in
  case1|case1b|case7)
    # case7 (round 18 item 2): the CORRECT key -- the rejection must come
    # from the LS lacking per-client auth (F-1, patch 0001), NOT from a missing key
    KEYRING_BODY="[{ \"blinded_ident_b64\": \"$SRV_BLINDED\", \"key_b64\": \"$SRV_AUTH_PRIV\", \"peer_static_keys_b64\": [] }]";;
  case2)
    # round 9.1 item 2: a RANDOM valid 32-byte X25519 key (not zeros)
    WRONG_KEY_B64=$(head -c 32 /dev/urandom | base64 -w0)
    KEYRING_BODY="[{ \"blinded_ident_b64\": \"$SRV_BLINDED\", \"key_b64\": \"$WRONG_KEY_B64\", \"peer_static_keys_b64\": [] }]";;
  case3) KEYRING_BODY="[]";;
  case4|case5|case4nc|case5nc)
    # round 15 trap 1: same entry as case 1 but ALSO register the srv
    # temporary LeaseSet X25519 static key so RemoveKeyRingKey can
    # revoke the ratchet session (satisfies case 4 criteria).
    KEYRING_BODY="[{ \"blinded_ident_b64\": \"$SRV_BLINDED\", \"key_b64\": \"$SRV_AUTH_PRIV\", \"peer_static_keys_b64\": [\"$SRV_LS_PUB_B64\"] }]";;
  *)     KEYRING_BODY="[{ \"blinded_ident_b64\": \"$SRV_BLINDED\", \"key_b64\": \"$SRV_AUTH_PRIV\", \"peer_static_keys_b64\": [] }]";;
esac
case "$CASE" in
  ctl1|ctl2|ev1|ev2|e2|e4|e6|dg1|e3|e10|apb|e5|e7|e9|tr1|lsq1|nd1|nh1)
    # F-8/F-5 (and E-2, E-4, E-6, F-9): no preload -- the key ring is set through the control channel;
    # F-6 (tr1), patch 0017 (lsq1) and F-13 (nd1) resolve nothing
    rm -f "$E1MAT/keyring.json"
    echo "[e1-run] server tunnel ($CASE) generated; no key-ring preload";;
  *)
    {
      echo "$KEYRING_BODY"
    } > "$E1MAT/keyring.json"
    cat "$E1MAT/keyring.json"
    echo "[e1-run] server tunnel + keyring ($CASE) generated";;
esac

# UTC-midnight guard (e1-lib.sh midnight_guard_wait): no mode publishes and
# resolves an Encrypted LeaseSet across the day change. case6 is exempt: its
# expiry wait is built to handle the day change (store hash per lookup date).
MIDNIGHT_GUARD_WAIT=0
if [ "$CASE" != "case6" ]; then
  MIDNIGHT_GUARD_WAIT=$(midnight_guard_wait "$(( $(date -u +%s) % 86400 ))")
  if [ "$MIDNIGHT_GUARD_WAIT" -gt 0 ]; then
    echo "[e1-run] UTC-midnight guard: waiting ${MIDNIGHT_GUARD_WAIT}s (until 00:00:30 UTC)"
    sleep "$MIDNIGHT_GUARD_WAIT"
  fi
fi
# E-4 (docs/plans/e4-test-matrix.md): about 17 min with owner sessions on both
# routers, and an owner LeaseSet built within 10 min before UTC midnight is
# refused by F-12 -- so the whole run must end before 23:50 UTC.
if [ "$CASE" = e4 ]; then
  E4_GUARD_WAIT=$(e4_guard_wait "$(( $(date -u +%s) % 86400 ))")
  if [ "$E4_GUARD_WAIT" -gt 0 ]; then
    echo "[e1-run] E-4 UTC-midnight guard: waiting ${E4_GUARD_WAIT}s (until 00:00:30 UTC)"
    sleep "$E4_GUARD_WAIT"
    MIDNIGHT_GUARD_WAIT=$((MIDNIGHT_GUARD_WAIT + E4_GUARD_WAIT))
  fi
fi
# F-9 (docs/plans/f9-test-matrix.md): about 10 min with four owner sessions;
# the same rule as E-4 (no owner LeaseSet built in the last 10 min before UTC
# midnight), so the same start window
if [ "$CASE" = dg1 ] || [ "$CASE" = e3 ] || [ "$CASE" = e10 ] || [ "$CASE" = apb ] || [ "$CASE" = e5 ] || [ "$CASE" = e7 ] || [ "$CASE" = e9 ] || [ "$CASE" = nd1 ] || [ "$CASE" = nh1 ]; then
  DG_GUARD_WAIT=$(e4_guard_wait "$(( $(date -u +%s) % 86400 ))")
  if [ "$DG_GUARD_WAIT" -gt 0 ]; then
    echo "[e1-run] F-9 UTC-midnight guard: waiting ${DG_GUARD_WAIT}s (until 00:00:30 UTC)"
    sleep "$DG_GUARD_WAIT"
    MIDNIGHT_GUARD_WAIT=$((MIDNIGHT_GUARD_WAIT + DG_GUARD_WAIT))
  fi
fi
echo "[e1-run] starting stand (e1-stand.sh, FF_COUNT=$FF_COUNT)"
# The stand startup (loopback NTCP2 mesh convergence) is flaky: 'Can't find
# floodfill' transients and type-5 replication races can burn a single start.
# Round 10 item 8: retry the INFRASTRUCTURE start up to 3x (bounded, honest),
# but the case verdict (probe + checks) always runs normally on the started
# stand -- retries never change a case result.

# Every exit after this point must stop the stand. Round 12 fixed this leak
# inside e1-stand.sh; CI run 48497115929 hit it again here: the publish
# fail-hard exit (round 9 item 4.6) left ff1/ff2/srv/cli running, they kept
# ports 20111-20114, and all 24 later modes failed with "NTCP2: Failed to bind
# ... Address already in use" (ff pair gate 0/1, "Can't find floodfill").
# abort_case keeps the router logs as <router>-<tag>.log (like -standfail),
# stops the stand and ends the case with RC=2. It never changes a verdict.
abort_case() {
  local tag="$1" r
  for r in ff1 ff2 srv cli; do
    cp "$WDIR/$r.stdout" "$LOGDIR/$r-$tag.log" 2>/dev/null
  done
  cp "$WDIR/mapping.txt" "$LOGDIR/mapping.txt" 2>/dev/null
  echo "[e1-run] stop stand ($tag)"
  bash "$HERE/e1-stand.sh" stop 2>&1 | tee -a "$LOGDIR/stand.txt"
  echo "E1_CASE_${CASE^^}_RC=2"
  exit 2
}
# Stand ports (e1-stand.sh ROUTERS: NTCP2 20111-20114, I2CP 7654/7655). A port
# that answers before the start means routers of an earlier run are alive:
# fail at once with the reason instead of three starts that cannot bind.
stand_ports_busy() {
  local p busy=""
  for p in 20111 20112 20113 20114 7654 7655; do
    (exec 3<>"/dev/tcp/127.0.0.1/$p") 2>/dev/null && busy="$busy $p"
  done
  echo "${busy# }"
}
BUSY_PORTS=$(stand_ports_busy)
if [ -n "$BUSY_PORTS" ]; then
  {
    echo "[e1-run] E1_STAND_PORTS_BUSY: ports $BUSY_PORTS answer before the stand start"
    echo "[e1-run] i2pd routers on this host (started with --tunconf=):"
    pgrep -af -- "--tunconf=" | cut -c1-240 | sed 's/^/  /'
  } | tee "$LOGDIR/stand.txt"
  echo "stand_attempts=0" > "$LOGDIR/stand_attempts.txt"
  echo "E1_CASE_${CASE^^}_RC=2"
  exit 2
fi

STAND_STARTED=0
STAND_ATTEMPTS=0
FAILED_ATTEMPTS=0
for attempt in 1 2 3; do
  for f in "$WDIR"/*.pid; do kill -9 $(cat $f 2>/dev/null) 2>/dev/null; done
  echo "[e1-run] stand start attempt $attempt/3"
  STAND_ATTEMPTS=$attempt
  FF_COUNT=$FF_COUNT bash "$HERE/e1-stand.sh" start 2>&1 | tee "$LOGDIR/stand-attempt$attempt.txt"
  STAND_RC=${PIPESTATUS[0]}
  if [ "$STAND_RC" = "0" ]; then
    cp "$LOGDIR/stand-attempt$attempt.txt" "$LOGDIR/stand.txt"
    STAND_STARTED=1
    break
  fi
  # round 11 item R1.1: keep FULL logs of the failed attempt before the next
  # start wipes WDIR
  FAILED_ATTEMPTS=$attempt
  mkdir -p "$LOGDIR/stand-attempt$attempt-logs"
  for r in ff1 ff2 srv cli; do
    cp "$WDIR/$r.stdout" "$LOGDIR/stand-attempt$attempt-logs/$r.log" 2>/dev/null
  done
  echo "[e1-run] stand attempt $attempt failed (rc=$STAND_RC), logs kept in stand-attempt$attempt-logs/, retrying"
done
if [ "$STAND_STARTED" != "1" ]; then
  cp "$LOGDIR/stand-attempt3.txt" "$LOGDIR/stand.txt" 2>/dev/null
  echo "[e1-run] E1_STAND_FAILED after $STAND_ATTEMPTS attempts -- aborting $CASE."
  for r in ff1 ff2 srv cli; do
    cp "$WDIR/$r.stdout" "$LOGDIR/$r-standfail.log" 2>/dev/null
  done
  echo "stand_attempts=$STAND_ATTEMPTS" > "$LOGDIR/stand_attempts.txt"
  # e1-stand.sh stops the routers on its own failure paths; stop again in
  # case a future path does not (no pid files = no-op)
  bash "$HERE/e1-stand.sh" stop 2>&1 | tee -a "$LOGDIR/stand.txt"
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
if [ -f "$E1MAT/srv-i2cp.enable" ]; then
  # ADR-018 modes: srv has no LeaseSet before the probe's owner session builds
  # one; the probe waits for the F-12 accept line and the floodfills (C3)
  echo "[e1-run] ADR-018 mode: the owner session publishes inside the probe"
  pub_wait=60
fi
while [ $pub_wait -lt 60 ]; do
  if grep -aq "Published LeaseSet verified" "$WDIR/srv.stdout" 2>/dev/null; then
    echo "[e1-run] LeaseSet2 published and verified (${pub_wait}s)"
    break
  fi
  if grep -aq "Can't publish LeaseSet" "$WDIR/srv.stdout" 2>/dev/null; then
    echo "[e1-run] srv reports publish failure — fail hard (round 9 item 4.6)"
    # the matching lines go to evidence: run 48497115929 kept none of them
    grep -a "Can't publish LeaseSet" "$WDIR/srv.stdout" | head -5 | tee "$LOGDIR/pubfail.txt"
    abort_case pubfail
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
  case7)  PROBE_MODE="fail";;   # round 18 item 2: expect HostReply result=1
esac
# positional #8: wait budget for case1* modes, scenario params file for
# case4/5 modes (e1-probe.py parses its own format per mode)
PROBE_LAST=60
case "$CASE" in
  case4|case5|case4nc|case5nc) PROBE_LAST="$E1MAT/p4.json";;
  case6) PROBE_LAST="$WDIR/cli.stdout";;
  f4allow|f4deny|f4revoke) PROBE_LAST="$E1MAT/pf4.json";;
  els1|els2|elsdeny|elsrevoke) PROBE_LAST="$E1MAT/pels.json";;
  ctl1|ctl2|ev1|ev2) PROBE_LAST="$E1MAT/pctl.json";;
  e2) PROBE_LAST="$E1MAT/pe2.json";;
  e4) PROBE_LAST="$E1MAT/pe4.json";;
  e6) PROBE_LAST="$E1MAT/pe6.json";;
  dg1) PROBE_LAST="$E1MAT/pdg.json";;
  e3) PROBE_LAST="$E1MAT/pe3.json";;
  e10) PROBE_LAST="$E1MAT/pe10.json";;
  apb) PROBE_LAST="$E1MAT/papb.json";;
  e5) PROBE_LAST="$E1MAT/pe5.json";;
  e7) PROBE_LAST="$E1MAT/pe7.json";;
  e9) PROBE_LAST="$E1MAT/pe9.json";;
  tr1) PROBE_LAST="$E1MAT/ptr.json";;
  lsq1) PROBE_LAST="$E1MAT/plsq.json";;
  nd1) PROBE_LAST="$E1MAT/pnd.json";;
  nh1) PROBE_LAST="$E1MAT/pnh.json";;
esac
# F-8 modes: the probe reaches cli/srv through the Unix sockets in pctl.json
# (host/port unused); the client credential goes by environment only.
PROBE_HOST=127.0.0.1; PROBE_PORT=7654; CTL_KEY_ENV=""
case "$CASE" in ctl1|ctl2|ev1|ev2) PROBE_HOST=-; PROBE_PORT=0; CTL_KEY_ENV="$SRV_AUTH_PRIV";; esac
# E-2: sockets from pe2.json; the 24 credentials and 25 owner LeaseSet keys go
# to the probe by environment only, and are unset right after it.
if [ "$CASE" = e2 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E2_AUTH_PRIVS="$E2_AUTH_PRIVS" E1_E2_OWNER_LS_PRIVS="$E2_LS_PRIVS"
fi
# E-4: same; C's credential for S is SRV_AUTH_PRIV
if [ "$CASE" = e4 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E4_LS_PRIVS="$E4_LS_PRIVS" E1_E4_CRED_B64="$SRV_AUTH_PRIV"
fi
# E-6: same; the k_T and S's LeaseSet key
if [ "$CASE" = e6 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E6_CREDS="$E6_CREDS" E1_E6_LS_PRIV="$E6_LS_PRIV"
fi
# F-6: cli's I2CP and srv's control channel from ptr.json
[ "$CASE" = tr1 ] && { PROBE_HOST=-; PROBE_PORT=0; }
# patch 0017: cli's I2CP from plsq.json
[ "$CASE" = lsq1 ] && { PROBE_HOST=-; PROBE_PORT=0; }
# F-9: same; the four owner LeaseSet keys and the credentials for S and S2
if [ "$CASE" = dg1 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_DG_LS_PRIVS="$DG_LS_PRIVS" E1_DG_CREDS="$DG_CREDS"
fi
# E-3: same; the owner LeaseSet keys, the credential for S and the one for E
if [ "$CASE" = e3 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E3_LS_PRIVS="$E3_LS_PRIVS" E1_E3_CRED="$E3_CRED" E1_E3_STREAM_CRED="$SRV_AUTH_PRIV"
fi
# E-10: the two owner LeaseSet keys and S's credential
if [ "$CASE" = e10 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E10_LS_PRIVS="$E10_LS_PRIVS" E1_E10_CRED="$E10_CRED"
fi
# Appendix B: the five owner LeaseSet keys and the four credentials C holds
if [ "$CASE" = apb ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_APB_LS_PRIVS="$APB_LS_PRIVS" E1_APB_CREDS="$APB_CREDS"
fi
# E-5: the seven LeaseSet keys, K1..K3 and S's credential
if [ "$CASE" = e5 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E5_LS_PRIVS="$E5_LS_PRIVS" E1_E5_CREDS="$E5_CREDS"
fi
# E-7: the three LeaseSet keys and client-auth keys (the core's state)
if [ "$CASE" = e7 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E7_LS_PRIVS="$E7_LS_PRIVS" E1_E7_CREDS="$E7_CREDS"
fi
# F-13: the control channels from pnd.json
[ "$CASE" = nd1 ] && { PROBE_HOST=-; PROBE_PORT=0; }
# patch 0026: the LeaseSet keys of S and C and C's credential for S
if [ "$CASE" = nh1 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_NH_LS_PRIVS="$NH_LS_PRIVS" E1_NH_CRED_B64="$SRV_AUTH_PRIV"
fi
# E-9: S's and C's LeaseSet keys and client-auth keys
if [ "$CASE" = e9 ]; then
  PROBE_HOST=-; PROBE_PORT=0
  export E1_E9_LS_PRIVS="$E9_LS_PRIVS" E1_E9_CREDS="$E9_CREDS"
fi
E1_CTL_CLIENT_KEY_B64="$CTL_KEY_ENV" E1_PROBE_LS_PRIV_HEX="$CLI_LS_PRIV_HEX" E1_OWNER_LS_PRIV_HEX="$OWNER_LS_PRIV_HEX" python3 "$HERE/e1-probe.py" $PROBE_MODE "$PROBE_HOST" "$PROBE_PORT" "${SRV_B33}.b32.i2p" "$HELPER" "$E1MAT/cli.keys" "$E1MAT/srv.keys" "$PROBE_LAST" \
  2>&1 | tee "$LOGDIR/$CASE.txt"
PROBE_RC=${PIPESTATUS[0]}
unset E1_E2_AUTH_PRIVS E1_E2_OWNER_LS_PRIVS E1_E4_LS_PRIVS E1_E4_CRED_B64 E1_E6_CREDS E1_E6_LS_PRIV
unset E1_DG_LS_PRIVS E1_DG_CREDS E1_E3_LS_PRIVS E1_E3_CRED E1_E3_STREAM_CRED E1_E10_LS_PRIVS E1_E10_CRED
unset E1_APB_LS_PRIVS E1_APB_CREDS E1_E5_LS_PRIVS E1_E5_CREDS E1_E7_LS_PRIVS E1_E7_CREDS E1_E9_LS_PRIVS E1_E9_CREDS
unset E1_NH_LS_PRIVS E1_NH_CRED_B64

# round 10 item 5.1 / round 11 item R2: negative controls must FAIL if the
# expected reason lines are missing (shared logic in e1-lib.sh, selftested).
if [ "$CASE" = "case2" ] || [ "$CASE" = "case3" ]; then
  {
    echo ""
    echo "---- fail-closed reason extraction (round 10 item 5.1) ----"
  } >> "$LOGDIR/$CASE.txt"
  if [ "$CASE" = "case2" ]; then
    grep -a "LeaseSet2: Client cookie DH not found\|New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout" | head -8 >> "$LOGDIR/$CASE.txt"
  else
    grep -a "F-1: no key ring entry\|csk_i is not provided\|New remote encrypted LeaseSet2 failed" "$WDIR/cli.stdout" | head -12 >> "$LOGDIR/$CASE.txt"
  fi
  if ! nc_reason_check "$CASE" "$WDIR"; then
    echo "  FAIL(NC): expected reason lines missing (see e1-lib.sh nc_reason_check)" >> "$LOGDIR/$CASE.txt"
    PROBE_RC=1
  else
    echo "  OK(NC): fail-closed reason lines present" >> "$LOGDIR/$CASE.txt"
  fi
fi

# round 10 item 2.3 / round 11 item R3: case 1b PASS requires ALL THREE:
#  (a) MessageStatus=4 seen (enforced in e1-probe.py),
#  (b) positive receive line in srv.log within [t_send .. t_send+15s],
#  (c) NO AEAD verification failed / Can't handle ECIES errors in that window.
if [ "$CASE" = "case1b" ] && [ "$PROBE_RC" = "0" ]; then
  SEND_TS=$(grep -aoE 'send_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
  [ -z "$SEND_TS" ] && SEND_TS=$(grep -aoE 'send_time_utc=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
  {
    echo "---- case 1b srv-side checks (round 10 item 2.3) ----"
    echo "  send_time_local=$SEND_TS window=[t_send .. t_send+15s] (same scale as i2pd log timestamps)"
  } >> "$LOGDIR/$CASE.txt"
  if ! case1b_window_check "$SEND_TS" "$WDIR/srv.stdout" >> "$LOGDIR/$CASE.txt"; then
    PROBE_RC=1
  fi
fi

# round 15 cases 4/5 + negative controls: log criteria (frozen matrix,
# case-4 criterion amended BEFORE first run -- round 16 item 3, trap 3).
# All windows use the probe's own printed timestamps (same HH:MM:SS scale as
# i2pd logs), never hard-coded clock values.
case "$CASE" in
  case4|case5|case4nc|case5nc)
    {
      echo ""
      echo "---- case 4/5 log criteria (round 15 section 2, round 16 trap 3) ----"
    } >> "$LOGDIR/$CASE.txt"
    CCLI="$WDIR/cli.stdout"
    CSRV="$WDIR/srv.stdout"
    SEND1_TS=$(grep -aoE 'send1_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    SEND2_TS=$(grep -aoE 'send2_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    RES1_TS=$(grep -aoE 'resolve1_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    RES2_TS=$(grep -aoE 'resolve2_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    RES2S_TS=$(grep -aoE 'resolve2_send_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    RES1S_TS=$(grep -aoE 'resolve1_send_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    REML_TS=$(grep -aoE 'removal_time_local=[0-9:]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    STORE_HASH=$(grep -ahoE 'Store request: LeaseSet2 of type 5 for [a-z2-7]+' "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" 2>/dev/null | head -1 | awk '{print $NF}')
    echo "  store_hash=$STORE_HASH send1=$SEND1_TS send2=$SEND2_TS resolve1=$RES1_TS resolve2=$RES2_TS removal=$REML_TS" >> "$LOGDIR/$CASE.txt"
    c45_fail() { echo "  FAIL($1): $2" >> "$LOGDIR/$CASE.txt"; PROBE_RC=1; }
    c45_ok()   { echo "  OK($1): $2" >> "$LOGDIR/$CASE.txt"; }
    if [ "$CASE" = "case4" ]; then
      n=$(rx_in_window "$CSRV" "$SEND1_TS" 15)
      echo "  rx_in_window[send1..+15s]=$n (expect >=1)" >> "$LOGDIR/$CASE.txt"
      [ "$n" -ge 1 ] || c45_fail case4 "no srv receipt in [send1 .. +15s]"
      n=$(rx_in_window "$CSRV" "$REML_TS" 30)
      echo "  rx_in_window[removal..+30s]=$n (expect 0)" >> "$LOGDIR/$CASE.txt"
      [ "$n" -eq 0 ] || c45_fail case4 "new srv receipt in [removal .. +30s]"
      if hook_ecies_regressed "$CCLI" >> "$LOGDIR/$CASE.txt"; then
        c45_ok case4 "hook line result=removed, ecies_sessions regressed (live session revoked)"
      else
        c45_fail case4 "no hook line with result=removed and ecies_sessions=N->M (N>=1, M<N)"
      fi
      if grep -aq '^session_established_time_local=' "$LOGDIR/$CASE.txt"; then
        c45_ok case4 "ratchet session established before removal (srv answered the streaming SYN)"
      else
        c45_fail case4 "no established session before removal (no srv answer to the SYN)"
      fi
      # Round 16 fix: positive proof that srv used the SEEDED LeaseSet key.
      # i2pd only writes this file when it creates a new key; byte-identical
      # to the seed => loaded, not regenerated. (The old absence check used
      # the b33 address, which never appears in that log line: vacuous.)
      # The file name is taken from what srv ITSELF reports ("Destination:
      # Local address <b32> created"), never from our own seed bookkeeping --
      # otherwise a wrong seed name would compare the seed with itself.
      SRV_LOCAL_B32=$(grep -aoE 'Destination: Local address [a-z2-7]{52} created' "$CSRV" | head -1 | awk '{print $4}')
      if [ -n "$SRV_LOCAL_B32" ] \
         && seeded_ls_key_used "$WDIR/srv/data/destinations/$SRV_LOCAL_B32.4.dat" "$E1MAT/srv-ls.4.dat" \
         && srv_no_temp_keys_type4 "$CSRV" "$SRV_LOCAL_B32"; then
        c45_ok case4 "srv used the seeded LeaseSet key (file byte-identical, no 'Creating new temporary keys')"
      else
        c45_fail case4 "srv did NOT use the seeded LeaseSet key"
      fi
      if ls_cache_evicted "$CCLI"; then
        c45_ok case4 "LeaseSet cache evicted"
      else
        c45_fail case4 "no LeaseSet cache evicted line in cli.log"
      fi
      if no_key_ring_result1 "$CCLI"; then
        c45_ok case4 "post-removal resolve fail-closed (no key ring entry)"
      else
        c45_fail case4 "post-removal resolve did not go fail-closed (missing 'no key ring entry')"
      fi
    fi
    if [ "$CASE" = "case5" ]; then
      # Round 16 fix: the window starts at the SECOND resolve's send time
      # (the probe waits 3 s after resolve1's reply), so resolve1's own lookup
      # (same second as its reply) is never counted; it ends 2 s after the
      # second reply (log write lag). Unset marks are a FAIL, never a pass.
      # 2026-12-09, measurement correction (criterion unchanged): srv
      # verifies its own publication with a lookup of the SAME store hash
      # (5 s after each publish, then every 100 s), and run 48097667452
      # counted one (16:18:33, srv's 'Published LeaseSet verified' in the
      # same second, 2 s after resolve2's cache-hit reply) as the second
      # resolve's. Each floodfill lookup is now attributed by the reply path
      # it names (dblookup_requesters, patch 0010); only lookups srv provably
      # made are excluded -- the client's and unattributed ones count.
      RES2E_TS=$(date -d "$RES2_TS 2 seconds" +%H:%M:%S 2>/dev/null)
      attr=""
      if [ -z "$RES2S_TS" ] || [ -z "$RES2E_TS" ] || [ -z "$STORE_HASH" ]; then
        growth="not-evaluated"
      elif [ -n "$REML_TS" ] && [ ! "$REML_TS" \> "$RES2E_TS" ]; then
        # the window must end BEFORE the removal point (the post-removal
        # resolve's own lookup would otherwise be counted); the probe sleeps
        # 3 s to guarantee this -- an overlap is a FAIL, never a pass
        growth="not-evaluated(window overlaps removal at $REML_TS)"
      else
        attr=$(dblookup_requesters "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" "$CSRV" "$CCLI" "$STORE_HASH" "$RES2S_TS" "$RES2E_TS")
        growth=$(echo "$attr" | sed -n 's/.*cli=\([0-9]*\) unattributed=\([0-9]*\).*/\1 \2/p' | awk 'NF==2{print $1+$2}')
        [ -n "$growth" ] || growth="not-evaluated(attribution output '$attr')"
      fi
      echo "  dblookup_not_srv[resolve2_send..resolve2+2s]=$growth ($attr) store_hash=$STORE_HASH (expect 0)" >> "$LOGDIR/$CASE.txt"
      if [ "$growth" = "0" ]; then
        c45_ok case5 "cache hit: no DatabaseLookup for the store hash during the second resolve (srv's own verification lookups excluded by reply path)"
      else
        c45_fail case5 "cache-hit proof failed: $growth DatabaseLookup(s) not made by srv during the second resolve"
      fi
      # positive control (process rule of round 18: a zero must not be an
      # artefact): resolve1's own lookup -- nothing cached yet -- must be
      # attributed to cli, so the floodfill lines carry the reply path and the
      # client's send lines match them.
      RES1E_TS=$(date -d "$RES1_TS 2 seconds" +%H:%M:%S 2>/dev/null)
      if [ -n "$RES1S_TS" ] && [ -n "$RES1E_TS" ] && [ -n "$STORE_HASH" ]; then
        attr1=$(dblookup_requesters "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" "$CSRV" "$CCLI" "$STORE_HASH" "$RES1S_TS" "$RES1E_TS")
        n1=$(echo "$attr1" | sed -n 's/.* cli=\([0-9]*\) .*/\1/p')
        echo "  dblookup[resolve1_send..resolve1+2s] $attr1 (expect cli>=1)" >> "$LOGDIR/$CASE.txt"
        if [ -n "$n1" ] && [ "$n1" -ge 1 ]; then
          c45_ok case5 "lookup attribution positive control: resolve1's lookup attributed to cli ($n1)"
        else
          c45_fail case5 "lookup attribution positive control failed: no lookup of resolve1 attributed to cli -- cache-hit measurement not shown valid"
        fi
      else
        c45_fail case5 "lookup attribution positive control not evaluable (resolve1 send/reply marks or store hash missing)"
      fi
      if ls_cache_evicted "$CCLI"; then
        c45_ok case5 "LeaseSet cache evicted"
      else
        c45_fail case5 "no LeaseSet cache evicted line in cli.log"
      fi
      if no_key_ring_result1 "$CCLI"; then
        c45_ok case5 "post-removal resolve fail-closed (no key ring entry)"
      else
        c45_fail case5 "post-removal resolve did not go fail-closed (missing 'no key ring entry')"
      fi
      if hook_ecies_regressed "$CCLI" >> "$LOGDIR/$CASE.txt"; then
        c45_ok case5 "hook line present (ecies_sessions recorded as-is, NOT a criterion here)"
      else
        echo "  NOTE(case5): hook line not matched -- ecies_sessions recorded as-is (not a criterion)" >> "$LOGDIR/$CASE.txt"
      fi
    fi
    if [ "$CASE" = "case4nc" ]; then
      if no_key_hook_line "$CCLI"; then
        c45_ok case4nc "no hook line (key never removed)"
      else
        c45_fail case4nc "hook line present although no trigger file was ever written"
      fi
      if ls_cache_evicted "$CCLI"; then
        c45_fail case4nc "cache evicted despite no key removal"
      else
        c45_ok case4nc "no LeaseSet cache evicted (nothing was removed)"
      fi
      n=$(rx_in_window "$CSRV" "$REML_TS" 30)
      echo "  rx_in_window[removal..+30s]=$n (expect >=1: delivery still works)" >> "$LOGDIR/$CASE.txt"
      if [ "$n" -ge 1 ]; then
        c45_ok case4nc "delivery after the removal point (key never removed)"
      else
        c45_fail case4nc "no srv receipt in [removal .. +30s] -- delivery must still work"
      fi
    fi
    if [ "$CASE" = "case5nc" ]; then
      if no_key_hook_line "$CCLI"; then
        c45_ok case5nc "no hook line (key never removed)"
      else
        c45_fail case5nc "hook line present although no trigger file was ever written"
      fi
      if ls_cache_evicted "$CCLI"; then
        c45_fail case5nc "cache evicted despite no key removal"
      else
        c45_ok case5nc "no LeaseSet cache evicted (nothing was removed)"
      fi
    fi
    ;;
esac

# round 18 item 2: case7 log criteria (frozen matrix, round 18 section).
# Positive/negative ordering per the process rule: the "no per-client auth"
# line is the POSITIVE proof the LS went through the HasClientAuth check;
# only then are the negative checks ("no key ring entry" / "Can't calculate
# authCookie" absent) allowed as evidence of the correct rejection reason.
if [ "$CASE" = "case7" ]; then
  {
    echo ""
    echo "---- case 7 log criteria (round 18 item 2) ----"
  } >> "$LOGDIR/$CASE.txt"
  c7_fail() { echo "  FAIL(case7): $1" >> "$LOGDIR/$CASE.txt"; PROBE_RC=1; }
  c7_ok()   { echo "  OK(case7): $1" >> "$LOGDIR/$CASE.txt"; }
  if grep -aq 'type-5=2/2' "$LOGDIR/stand.txt" 2>/dev/null; then
    c7_ok "gate: type-5=2/2 (encrypted LS published by srv)"
  else
    c7_fail "gate: srv did not publish the encrypted LS (no 'type-5=2/2' in stand.txt)"
  fi
  if no_per_client_auth_log "$WDIR/cli.stdout"; then
    c7_ok "rejection with 'no per-client auth' suffix (F-1 path, patch 0001)"
  else
    if grep -aq 'New remote encrypted LeaseSet2 failed' "$WDIR/cli.stdout" 2>/dev/null; then
      c7_fail "generic 'New remote encrypted LeaseSet2 failed' WITHOUT 'no per-client auth' suffix -- rejected for a different reason"
    else
      c7_fail "no 'New remote encrypted LeaseSet2 failed: no per-client auth' line in cli.log"
    fi
  fi
  # negative checks -- valid ONLY alongside the positive marker above
  # (round 18, process rule; both are checked after the positive one)
  grep -aq 'no key ring entry' "$WDIR/cli.stdout" 2>/dev/null && \
    c7_fail "'no key ring entry' present -- rejection was a missing-key failure, not the LS format"
  grep -aq "Can't calculate authCookie" "$WDIR/cli.stdout" 2>/dev/null && \
    c7_fail "authCookie calculation attempted -- the LS must be rejected on format first"
  grep -aq 'no key ring entry\|Can.t calculate authCookie' "$WDIR/cli.stdout" 2>/dev/null || \
    c7_ok "no 'no key ring entry' and no 'Can't calculate authCookie' (rejection reason is LS format)"
fi

# Case 6 log criteria (e1-test-matrix.md, second edition of 2026-12-24: with
# patch 0026 the router looks a LeaseSet that has expired up again itself, by
# the hash of the day). The expiry lines are the POSITIVE proof that the test
# condition was created; without them nothing after them counts.
if [ "$CASE" = "case6" ]; then
  {
    echo ""
    echo "---- case 6 log criteria ----"
  } >> "$LOGDIR/$CASE.txt"
  c6_fail() { echo "  FAIL(case6): $1" >> "$LOGDIR/$CASE.txt"; PROBE_RC=1; }
  c6_ok()   { echo "  OK(case6): $1" >> "$LOGDIR/$CASE.txt"; }
  # the marker names the DESTINATION ident of srv (IdentHash of its identity),
  # derived fail-fast at the top of e1-run.sh; mapping.txt is NOT used here
  echo "  srv_dest_b64=$SRV_DEST_B64" >> "$LOGDIR/$CASE.txt"
  if [ -z "$SRV_DEST_B64" ]; then
    c6_fail "srv_dest_b64 is empty (ident derivation failed) -- criteria not evaluated"
  elif ls_expired_logged "$WDIR/cli.stdout" "$SRV_DEST_B64" 4; then
    c6_ok "LAS expiry marker in cli.log, for each of the two sessions -- test condition created"
  else
    c6_fail "not four 'Remote LeaseSet $SRV_DEST_B64 expired' lines -- test condition was NOT created"
  fi
  if c6_time_out=$(case6_time_marker_check "$LOGDIR/$CASE.txt"); then
    {
      echo "  OK(case6): temporal markers -- all 6 unique and in order"
      echo "$c6_time_out"
    } >> "$LOGDIR/$CASE.txt"
  else
    {
      echo "  FAIL(case6): temporal marker audit failed (see verdicts below)"
      echo "$c6_time_out"
    } >> "$LOGDIR/$CASE.txt"
    PROBE_RC=1
  fi
  if c6_status_out=$(case6_send_status_check "$LOGDIR/$CASE.txt"); then
    {
      echo "  OK(case6): per-send status attribution -- send2 and send3 both 4, no 21"
      echo "$c6_status_out"
    } >> "$LOGDIR/$CASE.txt"
  else
    {
      echo "  FAIL(case6): per-send status attribution failed (see verdicts below)"
      echo "$c6_status_out"
    } >> "$LOGDIR/$CASE.txt"
    PROBE_RC=1
  fi
  # srv's receipts: before the expiry, after it without and with a new resolve
  for tag in send1 send2 send3; do
    ts=$(grep -aoE "^${tag}_time_local=[0-9:]+" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    if [ -z "$ts" ]; then
      c6_fail "${tag}_time_local missing -- its delivery not evaluated"
      continue
    fi
    n=$(rx_in_window "$WDIR/srv.stdout" "$ts" 15)
    if [ "$n" -ge 1 ]; then
      c6_ok "delivery of $tag: rx_in_window[$tag..+15s]=$n"
    else
      c6_fail "no srv receipt in [$tag .. +15s]"
    fi
  done

  # send2's own lookup and resolve2 must reach the network. The store hash is
  # re-derived for the UTC date of each lookup (blinded key rotates at 00:00
  # UTC) with e1-keyhelper storehash, i.e. BlindedPublicKey::GetStoreHash of
  # the pinned i2pd -- never copied from an earlier resolution or a log.
  # Positive controls, so a zero count cannot be an artefact of a wrong hash
  # or of a log that never shows lookups (process rule, round 18):
  #   (a) the derived hash equals the hash srv itself published
  #       ('Store request: LeaseSet2 of type 5 for <hash>' on a floodfill);
  #   (b) resolve1 (nothing cached yet) shows DatabaseLookup for it.
  # Window per lookup: [resolve start .. resolve reply + 2 s] (case-5 rule).
  # srv looks up its OWN store hash to verify each publication (every 100 s,
  # and 5-8 s after a publish). 2026-12-09: a lookup counts as the client's
  # only if cli.log has the matching send line (same reply tunnel id and
  # gateway, patch 0010; dblookup_requesters). The earlier schedule rule
  # (dblookup_attributed) also gave srv a client lookup that fell next to
  # srv's verification -- fail closed, but it failed a correct local run.
  c6_lookup() {  # c6_lookup <tag>: prints the CLIENT lookup count, rc 1 if not evaluable
    local tag=$1 ts te d1 d2 h1 h2 n1 n2 a1 a2
    ts=$(grep -aoE "^${tag}_start_time_local=[0-9:]+" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    te=$(grep -aoE "^${tag}_time_local=[0-9:]+" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    d1=$(grep -aoE "^${tag}_start_utc_date=[0-9]{8}" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    d2=$(grep -aoE "^${tag}_reply_utc_date=[0-9]{8}" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    [ -n "$ts" ] && [ -n "$te" ] && [ -n "$d1" ] && [ -n "$d2" ] || {
      echo "  ${tag}: markers missing (start=$ts reply=$te dates=$d1/$d2)" >> "$LOGDIR/$CASE.txt"; return 1; }
    te=$(hms_add "$te" 2) || return 1
    h1=$("$HELPER" storehash "$E1MAT/srv.keys" "$d1") && [ -n "$h1" ] || return 1
    a1=$(dblookup_requesters "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" "$WDIR/srv.stdout" "$WDIR/cli.stdout" "$h1" "$ts" "$te")
    n1=$(echo "$a1" | sed -n 's/.* cli=\([0-9]*\) .*/\1/p')
    echo "  ${tag}: utc_date=$d1 store_hash=$h1 window=[$ts..$te] dblookup $a1" >> "$LOGDIR/$CASE.txt"
    if [ "$d2" != "$d1" ]; then   # lookup straddled 00:00 UTC: count both hashes
      h2=$("$HELPER" storehash "$E1MAT/srv.keys" "$d2") && [ -n "$h2" ] || return 1
      a2=$(dblookup_requesters "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" "$WDIR/srv.stdout" "$WDIR/cli.stdout" "$h2" "$ts" "$te")
      n2=$(echo "$a2" | sed -n 's/.* cli=\([0-9]*\) .*/\1/p')
      echo "  ${tag}: utc_date=$d2 store_hash=$h2 window=[$ts..$te] dblookup $a2" >> "$LOGDIR/$CASE.txt"
      n1=$((n1 + n2))
    fi
    echo "$n1"
  }
  if r1n=$(c6_lookup resolve1) && [ -n "$r1n" ]; then
    R1_HASH=$(grep -aoE '^  resolve1: utc_date=[0-9]{8} store_hash=[a-z2-7]+' "$LOGDIR/$CASE.txt" | head -1 | sed 's/.*store_hash=//')
    if grep -aqE "NetDb: Store request: LeaseSet2 of type 5 for ${R1_HASH}\$" "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" 2>/dev/null; then
      c6_ok "derived store hash $R1_HASH == hash srv published (floodfill Store request) -- derivation verified"
    else
      c6_fail "derived store hash $R1_HASH not seen in any floodfill 'Store request: LeaseSet2 of type 5' -- derivation unverified, DatabaseLookup criterion not evaluated"
    fi
    if [ "$r1n" -ge 1 ]; then
      c6_ok "resolve1: $r1n client DatabaseLookup (attributed to cli by reply path) for the store hash -- lookups are visible in floodfill logs (positive control)"
    else
      c6_fail "resolve1: no client DatabaseLookup for the store hash (none attributed to cli by reply path) -- positive control failed, DatabaseLookup criterion not evaluated"
    fi
  else
    c6_fail "resolve1 lookup window/hash not evaluable -- DatabaseLookup criterion not evaluated"
  fi
  if r2n=$(c6_lookup resolve2) && [ -n "$r2n" ]; then
    if [ "$r2n" -ge 1 ]; then
      c6_ok "resolve2: $r2n client DatabaseLookup (attributed to cli by reply path) for the re-derived store hash in [resolve2 start .. reply+2s] -- resolve went to the network"
    else
      c6_fail "resolve2: no client DatabaseLookup for the store hash in its window (none attributed to cli by reply path) -- not shown that resolve2 reached the network"
    fi
  else
    c6_fail "resolve2 lookup window/hash not evaluable -- DatabaseLookup criterion not evaluated (fail closed)"
  fi
  if r3n=$(c6_lookup refresh) && [ -n "$r3n" ] && [ "$r3n" -ge 1 ]; then
    c6_ok "refresh: $r3n client DatabaseLookup for the re-derived store hash after send2, which nobody resolved"
  else
    c6_fail "refresh: no client DatabaseLookup for the store hash after send2 (${r3n:-not evaluable})"
  fi
  # the constant hash that the daily one hides (E-7, finding 3)
  n=$(grep -ahF "DatabaseLookup for $SRV_DEST_B64 " "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" 2>/dev/null | wc -l)
  if [ -n "$SRV_DEST_B64" ] && [ "$n" -eq 0 ]; then
    c6_ok "identity hash: 0 DatabaseLookup for srv's at both floodfills in the whole run"
  else
    c6_fail "identity hash: $n DatabaseLookup for srv's at the floodfills"
  fi
fi

# round 9 item 8: identity mapping + type-5 replication evidence
cp "$WDIR/mapping.txt" "$LOGDIR/mapping.txt" 2>/dev/null
{
  echo "probe_ident=$CLI_B33"
  echo "srv_b33=$SRV_B33"
} >> "$LOGDIR/mapping.txt"
# round 12 item D1.1: ONE type5 extraction here (before stop), while $WDIR
# still exists. The former post-stop re-extraction was removed: with per-run
# WDIR it re-read already deleted files and re-wrote type5-*.txt EMPTY.
for n in ff1 ff2; do
  grep -ah "Store request: LeaseSet2 of type 5" "$WDIR/$n.stdout" > "$LOGDIR/type5-$n.txt" 2>/dev/null
done

echo "[e1-run] stop stand"
bash "$HERE/e1-stand.sh" stop 2>&1 | tee -a "$LOGDIR/stand.txt"
# E-9 (docs/plans/e9-test-matrix.md): the system calls of every router over
# the whole run, classified after all stopped (e9-audit.py). The classes, up
# to 10 samples and the line accounting per router go to e9.txt; the traces
# themselves (-s 0: no payload bytes) are copied to the run directory, so the
# evidence holds what was audited (e9-results.md, finding 3).
if [ "$CASE" = e9 ]; then
  CTL_DIR=$(head -1 "$E1MAT/ctl.enable" 2>/dev/null)
  {
    echo ""
    echo "---- E-9 system calls (e9-audit.py over each router's strace, whole run) ----"
    for spec in ff1:20111:20112,20113,20114 ff2:20112:20111,20113,20114 srv:20113:20111,20112,20114 cli:20114:20111,20112,20113; do
      r=${spec%%:*}; rest=${spec#*:}; own=${rest%%:*}; peers=${rest#*:}
      bin_var="I2PD_$r"; bin=${!bin_var:-$I2PD}
      echo "e9_router $r version=$("$bin" --version 2>/dev/null | head -1 | awk '{print $3}') stock=$(grep -aq "INIM fork" "$bin" && echo False || echo True) sha256=$(sha256sum "$bin" | cut -c1-16) trace_lines=$(wc -l < "$E1_STRACE_DIR/$r.strace" 2>/dev/null || echo 0)"
      python3 -I "$HERE/e9-audit.py" stand "$E1_STRACE_DIR/$r.strace" "$own" "$peers" "$CTL_DIR/$r-i2cp.sock,$CTL_DIR/$r-ctl.sock" \
        | sed -e "s/^e9_net /e9_net $r /" -e "s/^e9_net_violation /e9_net_violation $r /" -e "s/^e9_lines /e9_lines $r /"
      [ -f "$E1_STRACE_DIR/$r.strace" ] && cp "$E1_STRACE_DIR/$r.strace" "$LOGDIR/$r.strace"
    done
  } >> "$LOGDIR/$CASE.txt"
fi

echo "[e1-run] collect logs (run-isolated, this run only)"
# F-4 stand cases: srv-side criteria (docs/plans/f4-test-matrix.md).
case "$CASE" in
  f4allow|f4deny|f4revoke)
    { echo ""; echo "---- F-4 srv-side criteria (f4-test-matrix.md) ----"; } >> "$LOGDIR/$CASE.txt"
    CSRV="$WDIR/srv.stdout"
    f4_fail() { echo "  FAIL($CASE): $1" >> "$LOGDIR/$CASE.txt"; PROBE_RC=1; }
    f4_ok()   { echo "  OK($CASE): $1" >> "$LOGDIR/$CASE.txt"; }
    mark() { grep -aoE "^$1=[0-9:]+" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2; }
    SYN_TS=$(mark syn_send_time_local); SEND1_TS=$(mark send1_time_local)
    REM_TS=$(mark removal_time_local); SEND3_TS=$(mark send3_time_local)
    echo "  syn=$SYN_TS send1=$SEND1_TS removal=$REM_TS send3=$SEND3_TS" >> "$LOGDIR/$CASE.txt"
    if [ -z "$SYN_TS" ] || [ -z "$SEND1_TS" ]; then
      f4_fail "probe markers missing -- criteria not evaluated"
    else
      # positive marker: F-4 is active on srv with exactly the one configured key
      if grep -aq "Destination: F-4 inbound allowlist enabled, 1 key(s)" "$CSRV"; then
        f4_ok "srv allowlist enabled with 1 key"
      else
        f4_fail "srv.log has no 'F-4 inbound allowlist enabled, 1 key(s)'"
      fi
      n=$(rx_in_window "$CSRV" "$SEND1_TS" 15)
      echo "  rx_in_window[send1..+15s]=$n" >> "$LOGDIR/$CASE.txt"
      case "$CASE" in
        f4allow)
          [ "$n" -ge 1 ] && f4_ok "srv received send1" || f4_fail "no srv receipt of send1 in [send1..+15s]"
          r=$(f4_drop_report "$CSRV" "$SYN_TS"); echo "  drop_report[syn..]: $r" >> "$LOGDIR/$CASE.txt"
          case "$r" in lines=0\ *) f4_ok "no F-4 drop for the allowlisted sender";;
                       *) f4_fail "F-4 drop line present although the sender is allowlisted";; esac
          ;;
        f4deny)
          r=$(f4_drop_report "$CSRV" "$SYN_TS"); echo "  drop_report[syn..]: $r" >> "$LOGDIR/$CASE.txt"
          na=$(echo "$r" | sed -n 's/.*not_allowlisted=\([0-9]*\).*/\1/p')
          ln=$(echo "$r" | sed -n 's/^lines=\([0-9]*\).*/\1/p')
          if [ "${na:-0}" -ge 1 ]; then
            f4_ok "F-4 dropped the probe's New Session(s): not_allowlisted=$na"
            [ "$n" -eq 0 ] && f4_ok "no srv receipt of send1 (drop shown by the counter line)" \
                           || f4_fail "srv received send1 from a non-allowlisted sender"
          else
            f4_fail "no F-4 drop line with not_allowlisted>=1 after the SYN -- drop not shown, absence of receipt not evaluated"
          fi
          [ "${ln:-0}" -le 3 ] && f4_ok "drop counter lines=$ln (rate-limited)" || f4_fail "drop counter lines=$ln -- not rate-limited"
          noise=$(f4_noise_count "$CSRV" "$SYN_TS")
          echo "  per-packet NS failure lines[syn..]=$noise (expect 0)" >> "$LOGDIR/$CASE.txt"
          [ "$noise" -eq 0 ] && f4_ok "no per-packet failure lines for the dropped sessions" \
                             || f4_fail "per-packet failure lines present ($noise)"
          ;;
        f4revoke)
          [ "$n" -ge 1 ] && f4_ok "srv received send1 before the removal" || f4_fail "no srv receipt of send1 in [send1..+15s]"
          if f4_hook_check "$CSRV" "${CLI_LS_PUB_B64:0:8}" >> "$LOGDIR/$CASE.txt"; then
            f4_ok "hook: key removed and the live session revoked"
          else
            f4_fail "hook line missing or no live session revoked"
          fi
          if [ -n "$REM_TS" ]; then
            n2=$(rx_in_window "$CSRV" "$REM_TS" 30)
            echo "  rx_in_window[removal..+30s]=$n2 (expect 0)" >> "$LOGDIR/$CASE.txt"
            [ "$n2" -eq 0 ] && f4_ok "no srv receipt in [removal..+30s]" || f4_fail "srv received a message after the removal"
            r=$(f4_drop_report "$CSRV" "$REM_TS"); echo "  drop_report[removal..]: $r" >> "$LOGDIR/$CASE.txt"
            na=$(echo "$r" | sed -n 's/.*not_allowlisted=\([0-9]*\).*/\1/p')
            [ "${na:-0}" -ge 1 ] && f4_ok "new session from the removed key dropped: not_allowlisted=$na" \
                                 || f4_fail "no F-4 drop after the removal -- session B's New Session not shown dropped"
          else
            f4_fail "removal_time_local missing"
          fi
          if [ -n "$SEND3_TS" ]; then
            n3=$(rx_in_window "$CSRV" "$SEND3_TS" 15)
            echo "  rx_in_window[send3..+15s]=$n3 (expect 0)" >> "$LOGDIR/$CASE.txt"
            [ "$n3" -eq 0 ] && f4_ok "no srv receipt of send3 (session B)" || f4_fail "srv received send3 from the removed key"
          else
            f4_fail "send3_time_local missing -- session B not evaluated"
          fi
          ;;
      esac
    fi
    ;;
esac

# ADR-018 stand modes (docs/plans/adr018-test-matrix.md): srv-side criteria
case "$CASE" in
  els1|els2|elsdeny|elsrevoke)
    { echo ""; echo "---- ADR-018 srv-side criteria (adr018-test-matrix.md) ----"; } >> "$LOGDIR/$CASE.txt"
    CSRV="$WDIR/srv.stdout"; CCLI="$WDIR/cli.stdout"
    e_fail() { echo "  FAIL($CASE): $1" >> "$LOGDIR/$CASE.txt"; PROBE_RC=1; }
    e_ok()   { echo "  OK($CASE): $1" >> "$LOGDIR/$CASE.txt"; }
    mark() { grep -aoE "^$1=[0-9:]+" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2; }
    probe_line() { grep -a "^$1=" "$LOGDIR/$CASE.txt" | head -1; }
    # C1: every accepted LeaseSet sits under srv.keys' store hash of its day
    SCAN=$(els_f12_scan "$CSRV")
    echo "$SCAN" | sed 's/^/  f12: /' >> "$LOGDIR/$CASE.txt"
    NACC=$(echo "$SCAN" | grep -c '^accept ')
    NREF=$(echo "$SCAN" | sed -n 's/^refused //p'); NNOI=$(echo "$SCAN" | sed -n 's/^noinner //p')
    c1_bad=0; FIRST_SH=""
    while read -r _ pub sh; do
      [ -n "$pub" ] || continue
      d=$(date -u -d "@$pub" +%Y%m%d)
      exp=$("$HELPER" storehash "$E1MAT/srv.keys" "$d")
      [ -z "$FIRST_SH" ] && FIRST_SH="$exp"
      if [ "$sh" != "$exp" ]; then
        c1_bad=1; echo "  store hash mismatch: published=$pub ($d) srv.log=$sh srv.keys=$exp" >> "$LOGDIR/$CASE.txt"
      fi
    done <<< "$(echo "$SCAN" | grep '^accept ')"
    echo "srv_store_hash=$FIRST_SH" >> "$LOGDIR/$CASE.txt"
    if [ "$NACC" -ge 1 ] && [ "$c1_bad" = 0 ] && [ "${NREF:-1}" = 0 ] && [ "${NNOI:-1}" = 0 ]; then
      e_ok "C1: $NACC accepted LeaseSet(s), each under srv.keys' store hash of its day; no refusal, no unreadable inner layer"
    else
      e_fail "C1: accepted=$NACC mismatch=$c1_bad refused=$NREF noinner=$NNOI"
    fi
    # C2: the I2CP session read the F-4 options (patch 0006)
    if grep -aq "Destination: F-4 inbound allowlist enabled, 1 key(s)" "$CSRV"; then
      e_ok "C2: I2CP session allowlist enabled with 1 key"
    else
      e_fail "C2: srv.log has no 'F-4 inbound allowlist enabled, 1 key(s)'"
    fi
    # C3: the floodfill gate after the owner's publish (probe line)
    FFL=$(grep -aoE '^type5_on_floodfills=[0-9]+/[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    if [ -n "$FFL" ] && [ "${FFL%/*}" = "${FFL#*/}" ]; then
      e_ok "C3: type-5 LeaseSet on every floodfill ($FFL)"
    else
      e_fail "C3: type-5 LeaseSet not on every floodfill (${FFL:-no probe line})"
    fi
    RES_TS=$(mark resolve1_time_local); PING_TS=$(mark ping_send_time_local)
    case "$CASE" in
      els1)
        case "$(probe_line resolve1_time_local)" in *" result=0") e_ok "1: client resolved srv's b33";;
          *) e_fail "1: resolve1 not result=0";; esac
        grep -aq '^owner_received_ping=True' "$LOGDIR/$CASE.txt" \
          && e_ok "2: owner received els1-ping" || e_fail "2: owner did not receive els1-ping"
        grep -aq '^client_received_pong=True' "$LOGDIR/$CASE.txt" \
          && e_ok "3: client received the owner's els1-pong" || e_fail "3: client did not receive els1-pong"
        if [ -n "$PING_TS" ]; then
          r=$(f4_drop_report "$CSRV" "$PING_TS"); echo "  drop_report[ping..]: $r" >> "$LOGDIR/$CASE.txt"
          case "$r" in lines=0\ *) e_ok "4: no F-4 drop for the authorised, allowlisted client";;
                       *) e_fail "4: F-4 drop line present";; esac
        else
          e_fail "4: ping_send_time_local missing"
        fi
        ;;
      els2)
        case "$(probe_line resolve1_time_local)" in *" result=1") e_ok "1: resolve fail-closed (HostReply result=1)";;
          *) e_fail "1: resolve1 not result=1";; esac
        if [ -n "$RES_TS" ] && [ "$(needle_after "$CCLI" "$RES_TS" 'LeaseSet2: Client cookie DH not found' 60)" -ge 1 ]; then
          e_ok "2: cli.log 'Client cookie DH not found' after the resolve (LeaseSet fetched, client excluded)"
        else
          e_fail "2: no 'Client cookie DH not found' in cli.log after the resolve"
        fi
        ;;
      elsdeny)
        case "$(probe_line resolve1_time_local)" in *" result=0") e_ok "1: client resolved srv's b33";;
          *) e_fail "1: resolve1 not result=0";; esac
        grep -aq '^owner_received_ping=False' "$LOGDIR/$CASE.txt" \
          && e_ok "2: owner received nothing in 30 s" || e_fail "2: owner received the ping from a non-allowlisted sender"
        if [ -n "$PING_TS" ]; then
          r=$(f4_drop_report "$CSRV" "$PING_TS"); echo "  drop_report[ping..]: $r" >> "$LOGDIR/$CASE.txt"
          na=$(echo "$r" | sed -n 's/.*not_allowlisted=\([0-9]*\).*/\1/p'); ln=$(echo "$r" | sed -n 's/^lines=\([0-9]*\).*/\1/p')
          if [ "${na:-0}" -ge 1 ] && [ "${ln:-9}" -le 3 ]; then
            e_ok "3: F-4 drop on the I2CP session: not_allowlisted=$na, lines=$ln"
          else
            e_fail "3: no rate-limited F-4 drop line with not_allowlisted>=1 ($r)"
          fi
          noise=$(f4_noise_count "$CSRV" "$PING_TS")
          echo "  per-packet NS failure lines[ping..]=$noise (expect 0)" >> "$LOGDIR/$CASE.txt"
          [ "$noise" -eq 0 ] && e_ok "4: no per-packet failure lines" || e_fail "4: per-packet failure lines present ($noise)"
        else
          e_fail "3/4: ping_send_time_local missing"
        fi
        ;;
      elsrevoke)
        grep -aq '^owner_received_ping=True' "$LOGDIR/$CASE.txt" \
          && e_ok "1: session A resolved and the ping reached the owner" || e_fail "1: ping before the republish not received"
        T2=$(grep -aoE '^republish_published=[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
        T1=$(grep -aoE '^owner_published=[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
        n2=$(echo "$SCAN" | grep -c "^accept ${T2:-x} ")
        if [ -n "$T2" ] && [ -n "$T1" ] && [ "$T2" -gt "$T1" ] && [ "$n2" = 1 ]; then
          e_ok "2: unsolicited republish accepted once (published $T2 > $T1)"
        else
          e_fail "2: republish T2=${T2:-?} T1=${T1:-?} accept lines=$n2"
        fi
        grep -aq '^republish_confirmed=True' "$LOGDIR/$CASE.txt" \
          && e_ok "3: publish confirmation after the republish" || e_fail "3: no publish confirmation after the republish"
        RB_TS=$(mark resolve_b_time_local)
        case "$(probe_line resolve_b_time_local)" in *" result=1") rb1=1;; *) rb1=0;; esac
        if [ "$rb1" = 1 ] && [ -n "$RB_TS" ] \
           && [ "$(needle_after "$CCLI" "$RB_TS" 'LeaseSet2: Client cookie DH not found' 60)" -ge 1 ]; then
          e_ok "4: fresh session B fail-closed after the republish (result=1, client excluded)"
        else
          e_fail "4: session B not fail-closed with 'Client cookie DH not found' after the republish"
        fi
        ;;
    esac
    ;;
esac

# F-8 stand modes (docs/plans/f8-test-matrix.md): router-side criteria
case "$CASE" in
  ctl1|ctl2)
    { echo ""; echo "---- F-8 criteria (f8-test-matrix.md) ----"; } >> "$LOGDIR/$CASE.txt"
    CSRV="$WDIR/srv.stdout"; CCLI="$WDIR/cli.stdout"
    k_fail() { echo "  FAIL($CASE): $1" >> "$LOGDIR/$CASE.txt"; PROBE_RC=1; }
    k_ok()   { echo "  OK($CASE): $1" >> "$LOGDIR/$CASE.txt"; }
    mark() { grep -aoE "^$1=[0-9:]+" "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2; }
    pline() { grep -a "^$1" "$LOGDIR/$CASE.txt" | head -1; }
    OUID=$(grep -aoE '^nobody_uid=[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
    CTL_ROUTERS="cli"; [ "$CASE" = "ctl2" ] && CTL_ROUTERS="srv cli"
    # no test hooks in this mode: nothing of inim.test.* configured
    nh=0
    for r in $CTL_ROUTERS; do grep -aq 'inim\.test\.' "$WDIR/$r/i2pd.conf" 2>/dev/null && nh=1; done
    [ "$nh" = 0 ] && k_ok "0: no test hooks configured (no inim.test.* in $CTL_ROUTERS i2pd.conf)" \
                  || k_fail "0: inim.test.* option present in a router config"
    for r in $CTL_ROUTERS; do
      RLOG="$WDIR/$r.stdout"; port=7654; [ "$r" = srv ] && port=7655
      # S1
      if [ "$(pline "S1_tcp_${r}_$port=")" = "S1_tcp_${r}_$port=refused" ]; then
        k_ok "S1: $r TCP $port refused"
      else
        k_fail "S1: $r TCP $port not refused ($(pline "S1_tcp_${r}_"))"
      fi
      out=$(ctl_log_check "$RLOG" "$OUID"); rcl=$?
      [ -n "$out" ] && echo "$out" >> "$LOGDIR/$CASE.txt"
      [ "$rcl" = 0 ] && k_ok "S1/S3: $r.log: unix listeners, no TCP I2CP line, uid $OUID refused on both sockets" \
                     || k_fail "S1/S3: $r.log router-side checks"
      for kind in i2cp ctl; do
        case "$(pline "S2_mode_${r}_$kind=")" in
          "S2_mode_${r}_$kind=0600 socket=True") k_ok "S2: $r $kind socket mode 0600";;
          *) k_fail "S2: $r $kind socket ($(pline "S2_mode_${r}_$kind="))";; esac
        [ "$(pline "S3a_${r}_$kind=")" = "S3a_${r}_$kind=connect_err=EACCES" ] \
          && k_ok "S3: $r $kind: other user refused by the file mode (EACCES)" \
          || k_fail "S3: $r $kind file layer ($(pline "S3a_${r}_$kind="))"
        [ "$(pline "S3b_${r}_$kind=")" = "S3b_${r}_$kind=closed_no_reply restored_mode=0600" ] \
          && k_ok "S3: $r $kind: other user closed by the router's peer-uid check, no reply" \
          || k_fail "S3: $r $kind peer-uid layer ($(pline "S3b_${r}_$kind="))"
      done
      case "$(pline "S4_${r}_hello=")" in "S4_${r}_hello=v=1 impl=i2pd-inim f8ops=6/6 "*) true;; *) false;; esac \
        && k_ok "S4: $r control hello v=1" || k_fail "S4: $r control hello ($(pline "S4_${r}_hello="))"
    done
    CLI_B32=$("$HELPER" ident "$E1MAT/cli.keys"); SRV_B32=$("$HELPER" ident "$E1MAT/srv.keys")
    if [ "$CASE" = "ctl1" ]; then
      R0_TS=$(mark resolve0_time_local)
      case "$(pline resolve0_time_local=)" in
        *" result=1")
          if [ -n "$R0_TS" ] && [ "$(needle_after "$CCLI" "$R0_TS" 'no key ring entry' 60)" -ge 1 ]; then
            k_ok "1: resolve before any key fail-closed (result=1, 'no key ring entry')"
          else
            k_fail "1: result=1 but no 'no key ring entry' in cli.log after the resolve"
          fi;;
        *) k_fail "1: resolve before any key not result=1";; esac
      case "$(pline ctl_keyring_set=)" in ctl_keyring_set=ok*)
          grep -aq "InimControl: keyring.set for $CLI_B32.b32.i2p -> ok" "$CCLI" \
            && k_ok "2: keyring.set ok (cli.log InimControl line for the probe's session)" \
            || k_fail "2: keyring.set ok but no InimControl line in cli.log";;
        *) k_fail "2: keyring.set not ok";; esac
      case "$(pline resolve1_time_local=)" in *" result=0 identity_match=True") k_ok "3: resolve after keyring.set -> srv.keys identity";;
        *) k_fail "3: resolve after keyring.set ($(pline resolve1_time_local=))";; esac
      grep -aq '^session_established_time_local=' "$LOGDIR/$CASE.txt" \
        && k_ok "4: srv answered the streaming SYN (two-way ECIES session)" || k_fail "4: no answer to the SYN"
      ES=$(grep -aoE '^keyring_remove_ecies_sessions=[0-9]+->[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
      if [ "$(pline ctl_keyring_remove= | cut -c1-21)" = "ctl_keyring_remove=ok" ] && [ "${ES%->*}" -ge 1 ] 2>/dev/null && [ "${ES#*->}" = 0 ]; then
        k_ok "5: keyring.remove ok, ecies_sessions=$ES"
      else
        k_fail "5: keyring.remove ($(pline ctl_keyring_remove=)) ecies_sessions=${ES:-?}"
      fi
      case "$(pline resolve_final_time_local=)" in *" result=1") k_ok "6: resolve after keyring.remove fail-closed";;
        *) k_fail "6: resolve after keyring.remove not result=1";; esac
      case "$(pline ctl_status=)" in "ctl_status=ok "*"'ready': True"*) k_ok "7: status ok, ready=true";;
        *) k_fail "7: status ($(pline ctl_status=))";; esac
    else
      # C1 of ADR-018 for the store hash (V7) and the accept line
      SCAN=$(els_f12_scan "$CSRV")
      echo "$SCAN" | sed 's/^/  f12: /' >> "$LOGDIR/$CASE.txt"
      PUB1=$(echo "$SCAN" | awk '/^accept /{print $2; exit}')
      if [ -n "$PUB1" ]; then
        echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$LOGDIR/$CASE.txt"
      fi
      if grep -aq "F-4 inbound allowlist enabled" "$CSRV"; then
        k_fail "0: srv.log has an option-driven 'F-4 inbound allowlist enabled' line"
      else
        k_ok "0: no allowlist option on the owner session (the allowlist comes from the control channel only)"
      fi
      case "$(pline ctl_allowlist_set=)" in "ctl_allowlist_set=ok {'enabled': True}") a1=1;; *) a1=0;; esac
      case "$(pline ctl_allowlist_add=)" in "ctl_allowlist_add=ok {'allowed': 1}") a2=1;; *) a2=0;; esac
      if [ "$a1" = 1 ] && [ "$a2" = 1 ] && grep -aq "InimControl: allowlist.add for $SRV_B32.b32.i2p -> ok" "$CSRV"; then
        k_ok "1: allowlist.set true -> enabled, allowlist.add -> allowed=1 (srv.log InimControl line for the owner session)"
      else
        k_fail "1: allowlist.set/add ($(pline ctl_allowlist_set=) / $(pline ctl_allowlist_add=))"
      fi
      if grep -aq '^owner_received_ping=True' "$LOGDIR/$CASE.txt" && grep -aq '^client_received_pong=True' "$LOGDIR/$CASE.txt"; then
        k_ok "2: ctl2-ping reached the owner and ctl2-pong reached the client"
      else
        k_fail "2: two-way exchange incomplete"
      fi
      ES=$(grep -aoE '^allowlist_remove_ecies_sessions=[0-9]+->[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
      RV=$(grep -aoE '^allowlist_remove_ecies_sessions=[0-9]+->[0-9]+ revoked=[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | sed 's/.*revoked=//')
      if pline ctl_allowlist_remove= | grep -q "^ctl_allowlist_remove=ok .*'allowed': 0" \
         && [ "${RV:-0}" -ge 1 ] && [ "${ES%->*}" -ge 1 ] 2>/dev/null && [ "${ES#*->}" = 0 ]; then
        k_ok "3: allowlist.remove -> allowed=0, revoked=$RV, ecies_sessions=$ES"
      else
        k_fail "3: allowlist.remove ($(pline ctl_allowlist_remove=)) ecies_sessions=${ES:-?}"
      fi
      NA=$(grep -aoE '^status_not_allowlisted=[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
      if grep -aq '^owner_received_ping2=False' "$LOGDIR/$CASE.txt" && [ "${NA:-0}" -ge 1 ]; then
        k_ok "4: ctl2-ping2 from session B not received; status drops.not_allowlisted=$NA"
      else
        k_fail "4: ping2 received or not_allowlisted=${NA:-?}"
      fi
      P2_TS=$(mark ping2_send_time_local)
      if [ -n "$P2_TS" ]; then
        r=$(f4_drop_report "$CSRV" "$P2_TS"); echo "  drop_report[ping2..]: $r" >> "$LOGDIR/$CASE.txt"
        na=$(echo "$r" | sed -n 's/.*not_allowlisted=\([0-9]*\).*/\1/p'); ln=$(echo "$r" | sed -n 's/^lines=\([0-9]*\).*/\1/p')
        noise=$(f4_noise_count "$CSRV" "$P2_TS")
        echo "  per-packet NS failure lines[ping2..]=$noise (expect 0)" >> "$LOGDIR/$CASE.txt"
        if [ "${na:-0}" -ge 1 ] && [ "${ln:-9}" -le 3 ] && [ "$noise" -eq 0 ]; then
          k_ok "5: F-4 drop line not_allowlisted=$na, lines=$ln, no per-packet failure lines"
        else
          k_fail "5: drop report ($r), per-packet failure lines=$noise"
        fi
      else
        k_fail "5: ping2_send_time_local missing"
      fi
    fi
    ;;
esac

# E-2 stand mode (docs/plans/e2-test-matrix.md): criteria from the probe's
# markers and the router logs
if [ "$CASE" = e2 ]; then
  CL="$LOGDIR/$CASE.txt"; CSRV="$WDIR/srv.stdout"; CCLI="$WDIR/cli.stdout"
  { echo ""; echo "---- E-2 criteria (e2-test-matrix.md) ----"; } >> "$CL"
  x_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  x_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  pl() { grep -a "^$1" "$CL" | head -1; }
  # pv <marker> <key>: value of key=value on the probe's marker line
  pv() { pl "$1" | grep -oE "(^| )$2=[^ ]*" | head -1 | sed 's/^ //; s/^[^=]*=//'; }
  # 0
  nh=0
  for r in srv cli; do grep -aq 'inim\.test\.' "$WDIR/$r/i2pd.conf" 2>/dev/null && nh=1; done
  [ "$nh" = 0 ] && x_ok "0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" \
                || x_fail "0: inim.test.* option present in a router config"
  # C0: every F-12 accept belongs to one of the 25 keys files, all 25 covered
  els_f12_scan "$CSRV" > "$E1MAT/e2-f12scan.txt"
  sed 's/^/  f12: /' "$E1MAT/e2-f12scan.txt" >> "$CL"
  : > "$E1MAT/e2-expected.txt"
  for d in $(awk '/^accept /{print $2}' "$E1MAT/e2-f12scan.txt" | while read -r pub; do date -u -d "@$pub" +%Y%m%d; done | sort -u); do
    for i in $(seq 0 $E2_N); do
      echo "$i $d $("$HELPER" storehash "$(e2_keys "$i")" "$d")" >> "$E1MAT/e2-expected.txt"
    done
  done
  cov=$(e2_f12_coverage "$E1MAT/e2-f12scan.txt" "$E1MAT/e2-expected.txt"); rcov=$?
  ofl=$(pl e2_owners_on_floodfills=)
  if [ "$rcov" = 0 ] && [ "$ofl" = "e2_owners_on_floodfills=25/25" ]; then
    x_ok "C0: 25 owner LeaseSets, each under its own keys file's store hash ($cov); $ofl"
  else
    x_fail "C0: $cov; ${ofl:-no probe line}"
  fi
  PUB1=$(awk '/^accept /{print $2; exit}' "$E1MAT/e2-f12scan.txt")
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  # 1
  if [ "$(pv e2_r0_00 result)" = 1 ] && [ "$(pv e2_r0_00 no_key_ring_entry_self)" -ge 1 ] 2>/dev/null; then
    x_ok "1: empty ring: peer 00 result=1, 'no key ring entry' for its blinded identity"
  else
    x_fail "1: empty ring: $(pl e2_r0_00)"
  fi
  # 2
  nmiss=0
  for i in $(seq 0 $((E2_N - 1))); do
    grep -aqF "Key ring entry set for ${E2_BLINDED[$i]}" "$CCLI" || nmiss=$((nmiss + 1))
  done
  CLI_B32=$("$HELPER" ident "$E1MAT/cli.keys")
  nlines=$(grep -acF "InimControl: keyring.set for $CLI_B32.b32.i2p -> ok" "$CCLI")
  calls_ok=$(pv e2_keyring_set_calls ok)
  if [ "$(pl e2_keyring_set_initial=)" = "e2_keyring_set_initial=24/24" ] && [ "$nmiss" = 0 ] \
     && [ "$calls_ok" = 29 ] && [ "$nlines" = "$calls_ok" ]; then
    x_ok "2: 24 keyring.set ok; 'Key ring entry set' for each of the 24 blinded identities; InimControl ok lines=$nlines = ok answers=$calls_ok"
  else
    x_fail "2: $(pl e2_keyring_set_initial=) missing_set_lines=$nmiss InimControl_ok_lines=$nlines ok_answers=${calls_ok:-?}"
  fi
  # 3
  [ "$(pl e2_round1_own_identity=)" = "e2_round1_own_identity=21/21" ] \
    && x_ok "3: round 1: 21/21 peers with their own credential resolved to their own identity" \
    || x_fail "3: $(pl e2_round1_own_identity=)"
  # 4
  s4=1
  for t in e2_r1_01 e2_r1_02; do
    [ "$(pv $t result)" = 1 ] && [ "$(pv $t cookie_dh_not_found)" -ge 1 ] 2>/dev/null \
      && [ "$(pv $t no_key_ring_entry_self)" = 0 ] || s4=0
  done
  [ "$s4" = 1 ] && x_ok "4: swapped 01/02: result=1, 'Client cookie DH not found', no 'no key ring entry' for self" \
                || x_fail "4: $(pl e2_r1_01) | $(pl e2_r1_02)"
  # 5
  if [ "$(pl e2_removed_23_removed=)" = "e2_removed_23_removed=True" ] \
     && grep -aqF "Key ring entry removed for ${E2_BLINDED[23]}" "$CCLI" \
     && [ "$(pv e2_r1_23 result)" = 1 ] && [ "$(pv e2_r1_23 no_key_ring_entry_self)" -ge 1 ] 2>/dev/null; then
    x_ok "5: removed 23: removed=true, 'Key ring entry removed', resolve result=1 with 'no key ring entry'"
  else
    x_fail "5: $(pl e2_removed_23_removed=) | $(pl e2_r1_23)"
  fi
  # 6
  if [ "$(pv e2_r1_24 result)" = 1 ] && [ "$(pv e2_r1_24 no_key_ring_entry_self)" -ge 1 ] 2>/dev/null; then
    x_ok "6: unkeyed 24 (lists peer 00's credential): result=1, 'no key ring entry' -- no fallback to another entry"
  else
    x_fail "6: $(pl e2_r1_24)"
  fi
  # 7
  if [ "$(pl e2_restore_own_identity=)" = "e2_restore_own_identity=3/3" ] \
     && [ "$(pl e2_keyed_resolved=)" = "e2_keyed_resolved=24/24 distinct_identities=24" ]; then
    x_ok "7: restored 01/02/23 resolved to their own identities; 24 keyed peers, 24 distinct identities"
  else
    x_fail "7: $(pl e2_restore_own_identity=) | $(pl e2_keyed_resolved=)"
  fi
  # 8
  got8=$(e2_nokey_idents "$CCLI" | tr '\n' ' ')
  exp8=$(printf '%s\n' "${E2_BLINDED[0]}" "${E2_BLINDED[23]}" "${E2_BLINDED[24]}" | LC_ALL=C sort -u | tr '\n' ' ')
  if [ -n "$got8" ] && [ "$got8" = "$exp8" ]; then
    x_ok "8: 'no key ring entry' only for peers 00 (empty ring), 23 (removed), 24 (unkeyed)"
  else
    echo "  no-key idents: got=[$got8] expected=[$exp8]" >> "$CL"
    x_fail "8: 'no key ring entry' lines name other blinded identities than 00/23/24"
  fi
  # 9
  [ "$(pl e2_delivery=)" = "e2_delivery=24/24 foreign=0 to_unpinged_owners=0" ] \
    && x_ok "9: each of the 24 owners received its own e2-ping, no foreign label" \
    || x_fail "9: $(pl e2_delivery=)"
  # 10
  case "$(pl ctl_status=)" in "ctl_status=ok "*"'ready': True"*) x_ok "10: status ok, ready=true";;
    *) x_fail "10: status ($(pl ctl_status=))";; esac
fi
# F-5 stand modes (docs/plans/f5-test-matrix.md): the probe's ev_cN lines plus
# the router-side checks
case "$CASE" in
  ev1|ev2)
    { echo ""; echo "---- F-5 criteria (f5-test-matrix.md) ----"; } >> "$LOGDIR/$CASE.txt"
    CSRV="$WDIR/srv.stdout"
    e_fail() { echo "  FAIL($CASE): $1" >> "$LOGDIR/$CASE.txt"; PROBE_RC=1; }
    e_ok()   { echo "  OK($CASE): $1" >> "$LOGDIR/$CASE.txt"; }
    # store hash of the first F-12 accept line (V7, as els*/ctl2)
    SCAN=$(els_f12_scan "$CSRV")
    echo "$SCAN" | sed 's/^/  f12: /' >> "$LOGDIR/$CASE.txt"
    PUB1=$(echo "$SCAN" | awk '/^accept /{print $2; exit}')
    [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$LOGDIR/$CASE.txt"
    NCRIT=7; [ "$CASE" = "ev1" ] && NCRIT=9
    for n in $(seq 1 $NCRIT); do
      [ "$CASE" = "ev1" ] && [ "$n" = 8 ] && continue   # router-side, below
      line=$(grep -a "^ev_c$n=" "$LOGDIR/$CASE.txt" | head -1)
      case "$line" in
        "ev_c$n=ok "*) e_ok "$n: ${line#ev_c$n=ok }";;
        *) e_fail "$n: ${line:-no result line}";;
      esac
    done
    if [ "$CASE" = "ev1" ]; then
      V2P=$(grep -aoE '^ev1_confirmed_published=[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
      V2=$(grep -aoE '^ev1_v2=[0-9]+' "$LOGDIR/$CASE.txt" | head -1 | cut -d= -f2)
      ACK=$(grep -aoE "F-5: LeaseSet store acknowledged, store hash [a-z2-7]+, published [0-9]+" "$CSRV" \
            | awk -v v="${V2:-0}" '$NF >= v+0 {n++} END {print n+0}')
      if [ -n "$V2P" ] && [ -n "$V2" ] && [ "$ACK" -ge 1 ] \
         && grep -aqE "F-5: published LeaseSet verified, store hash [a-z2-7]+, published $V2P\b" "$CSRV"; then
        e_ok "8: srv.log F-5 lines: $ACK store acknowledgement(s) with published >= $V2, verified $V2P"
      else
        e_fail "8: srv.log: acknowledgements with published >= ${V2:-?}: $ACK; verified line for ${V2P:-?} missing or no v2"
      fi
    fi
    ;;
esac

# F-6 stand mode (docs/plans/f6-test-matrix.md): the probe's tr_cN lines plus
# srv.log: the policy changes applied in the router thread, and the graceful
# shutdown the SIGINT of row 9 started
if [ "$CASE" = tr1 ]; then
  CL="$LOGDIR/$CASE.txt"; CSRV="$WDIR/srv.stdout"
  { echo ""; echo "---- F-6 criteria (f6-test-matrix.md) ----"; } >> "$CL"
  t_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  t_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  for n in $(seq 0 10); do
    line=$(grep -a "^tr_c$n=" "$CL" | head -1)
    case "$line" in
      "tr_c$n=ok "*) t_ok "$n: ${line#tr_c$n=ok }";;
      *) t_fail "$n: ${line:-no result line}";;
    esac
  done
  np=$(grep -ac "Router: Transit policy: " "$CSRV")
  nc=$(grep -ac "InimControl: transit policy changed (control)" "$CSRV")
  nr=$(grep -ac "InimControl: transit policy changed (router)" "$CSRV")
  ng=$(grep -ac "Graceful shutdown after" "$CSRV")
  if [ "$np" = 3 ] && [ "$nc" = 3 ] && [ "$nr" = 1 ] && [ "$ng" = 1 ]; then
    t_ok "srv.log: 3 policy changes applied in the router thread, 3 reported (control), 1 (router) after the graceful shutdown began"
  else
    t_fail "srv.log: applied=$np control=$nc router=$nr graceful=$ng (expected 3 3 1 1)"
  fi
fi

# F-13 stand mode (docs/plans/f13-netdb.md): the probe's nd_cN lines plus the
# routers' own account of every operation
if [ "$CASE" = nd1 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- F-13 criteria (f13-netdb.md, S0-S11) ----"; } >> "$CL"
  n_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  n_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  for n in $(seq 0 11); do
    line=$(grep -a "^nd_c$n=" "$CL" | head -1)
    case "$line" in
      "nd_c$n=ok "*) n_ok "$n: ${line#nd_c$n=ok }";;
      *) n_fail "$n: ${line:-no result line}";;
    esac
  done
  nc=$(grep -ac "InimNetDb: \(put\|get\) (" "$WDIR/cli.stdout"); ns=$(grep -ac "InimNetDb: \(put\|get\) (" "$WDIR/srv.stdout")
  if [ "$nc" = 9 ] && [ "$ns" = 7 ]; then
    n_ok "logs: 16 operations, 9 on cli and 7 on srv"
  else
    n_fail "logs: operations cli=$nc srv=$ns (expected 9 7)"
  fi
fi

# Patch 0026 stand mode (docs/plans/f13-netdb.md): the probe's nh_cN lines
if [ "$CASE" = nh1 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- patch 0026 criteria (f13-netdb.md, H0-H5) ----"; } >> "$CL"
  PUB1=$(grep -aoE "I2CP: F-12: Encrypted LeaseSet2 accepted: store hash [a-z2-7]+, published [0-9]+" "$WDIR/srv.stdout" | head -1 | awk '{print $NF}')
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  for n in $(seq 0 5); do
    line=$(grep -a "^nh_c$n=" "$CL" | head -1)
    case "$line" in
      "nh_c$n=ok "*) echo "  OK($CASE): $n: ${line#nh_c$n=ok }" >> "$CL";;
      *) echo "  FAIL($CASE): $n: ${line:-no result line}" >> "$CL"; PROBE_RC=1;;
    esac
  done
fi

# Patch 0017 stand mode (docs/plans/i2cp-ls-update.md): the probe's lq_cN lines
# plus cli.log: the update queued during the held answer and requested again
if [ "$CASE" = lsq1 ]; then
  CL="$LOGDIR/$CASE.txt"; CCLI="$WDIR/cli.stdout"
  { echo ""; echo "---- patch 0017 criteria (i2cp-ls-update.md) ----"; } >> "$CL"
  q_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  q_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  for n in 0 1 2 3; do
    line=$(grep -a "^lq_c$n=" "$CL" | head -1)
    case "$line" in
      "lq_c$n=ok "*) q_ok "$n: ${line#lq_c$n=ok }";;
      *) q_fail "$n: ${line:-no result line}";;
    esac
  done
  nq=$(grep -ac "I2CP: LeaseSet is being created, update queued" "$CCLI")
  na=$(grep -ac "I2CP: Queued LeaseSet update, requesting a new LeaseSet" "$CCLI")
  nt=$(grep -ac "LeaseSet creation timeout expired" "$CCLI")
  if [ "$nq" -ge 1 ] && [ "$na" -ge 1 ] && [ "$nt" = 0 ]; then
    q_ok "cli.log: update queued x$nq, requested again x$na, no creation timeout"
  else
    q_fail "cli.log: queued=$nq requested=$na timeout=$nt (expected >=1 >=1 0)"
  fi
fi

# E-4 stand mode (docs/plans/e4-test-matrix.md): criteria from the probe's
# markers and the router logs
if [ "$CASE" = e4 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- E-4 criteria (e4-test-matrix.md) ----"; } >> "$CL"
  x_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  x_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  # exact marker name: 'e4_p6' must not read the 'e4_p6_wait' line (e4_marker)
  pl() { e4_marker "$CL" "$1"; }
  # pv <marker> <key>: value of key=value on the probe's marker line
  pv() { pl "$1" | grep -oE "(^| )$2=[^ ]*" | head -1 | sed 's/^ //; s/^[^=]*=//'; }
  ge1() { [ -n "$1" ] && [ "$1" -ge 1 ] 2>/dev/null; }
  # 0
  nh=0
  for r in srv cli; do grep -aq 'inim\.test\.' "$WDIR/$r/i2pd.conf" 2>/dev/null && nh=1; done
  [ "$nh" = 0 ] && x_ok "0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" \
                || x_fail "0: inim.test.* option present in a router config"
  # C0: srv accepted only S's LeaseSets, cli only C's; floodfills; key ring entry for S on C
  c0=1; c0msg=""
  for r in srv cli; do
    els_f12_scan "$WDIR/$r.stdout" > "$E1MAT/e4-scan-$r.txt"
    sed "s/^/  f12 $r: /" "$E1MAT/e4-scan-$r.txt" >> "$CL"
    : > "$E1MAT/e4-exp-$r.txt"
    for d in $(awk '/^accept /{print $2}' "$E1MAT/e4-scan-$r.txt" | while read -r pub; do date -u -d "@$pub" +%Y%m%d; done | sort -u); do
      echo "0 $d $("$HELPER" storehash "$E1MAT/$r.keys" "$d")" >> "$E1MAT/e4-exp-$r.txt"
    done
    cov=$(e2_f12_coverage "$E1MAT/e4-scan-$r.txt" "$E1MAT/e4-exp-$r.txt") || c0=0
    c0msg="$c0msg $r: $cov;"
  done
  for t in S C; do
    ff=$(pv "e4_owner_$t" floodfills)
    case "$ff" in [1-9]/*) [ "${ff%/*}" = "${ff#*/}" ] || c0=0;; *) c0=0;; esac
    c0msg="$c0msg $t floodfills=${ff:-?};"
  done
  E4_CLI_B32=$("$HELPER" ident "$E1MAT/cli.keys")
  case "$(pl ctl_keyring_set_S)" in "ctl_keyring_set_S=ok "*) ;; *) c0=0; c0msg="$c0msg keyring.set not ok;";; esac
  grep -aqF "InimControl: keyring.set for $E4_CLI_B32.b32.i2p -> ok" "$WDIR/cli.stdout" \
    || { c0=0; c0msg="$c0msg no InimControl keyring.set line;"; }
  [ "$c0" = 1 ] && x_ok "C0: each router accepted only its own owner's LeaseSets;$c0msg key ring entry for S set over the control channel" \
                || x_fail "C0:$c0msg"
  PUB1=$(awk '/^accept /{print $2; exit}' "$E1MAT/e4-scan-srv.txt")
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  # 1
  if [ "$(pv e4_p1 result)" = 1 ] && ge1 "$(pv e4_p1 no_key_ring_entry)"; then
    x_ok "1: S's b33 lookup of C: result=1, 'no key ring entry' for C's blinded identity"
  else x_fail "1: $(pl e4_p1)"; fi
  # 2
  if [ "$(pv e4_p2 result)" = 1 ] && [ "$(pv e4_p2 ident_refused)" = True ]; then
    x_ok "2: S's b32 lookup of C: result=1, refused: the netDb is asked by no identity hash"
  else x_fail "2: $(pl e4_p2)"; fi
  # 3
  if [ "$(pv e4_p3 resolve_result)" = 0 ] && [ "$(pv e4_p3 identity_match)" = True ] \
     && [ "$(pv e4_p3 ping_received)" = True ] && ge1 "$(pv e4_p3 srv_new_remote_ls)"; then
    x_ok "3: C resolved S and its ping reached S; S stored C's LeaseSet from that message"
  else x_fail "3: $(pl e4_p3)"; fi
  # 4
  if [ "$(pv e4_p4 status)" = 4 ] && [ "$(pv e4_p4 pong_received)" = True ] && [ "$(pv e4_p4 srv_lookup_of_c)" = 0 ]; then
    x_ok "4: S replied to C's identity: MessageStatus 4, delivered, no netDb request for C"
  else x_fail "4: $(pl e4_p4)"; fi
  # 5
  if [ "$(pv e4_p5a result)" = 1 ] && ge1 "$(pv e4_p5a no_key_ring_entry)" \
     && [ "$(pv e4_p5b result)" = 0 ] && [ "$(pv e4_p5b identity_match)" = True ] && [ "$(pv e4_p5b srv_lookup_of_c)" = 0 ]; then
    x_ok "5: after the exchange S still cannot resolve C's b33; C's b32 resolves from the copy"
  else x_fail "5: $(pl e4_p5a) | $(pl e4_p5b)"; fi
  # 6
  if [ "$(pv e4_p6 expired_line)" = True ] && [ "$(pv e4_p6 in_window)" = True ] \
     && [ "$(pv e4_p6 ls_updates_during_silence)" = 0 ]; then
    x_ok "6: no LeaseSet from C during the silence; S dropped C's copy at $(pv e4_p6 expired_local), within its expiry window"
  else x_fail "6: $(pl e4_p6_wait) | $(pl e4_p6)"; fi
  # 7
  if [ "$(pv e4_p7 status)" = 21 ] && [ "$(pv e4_p7 ident_refused)" = True ] && [ "$(pv e4_p7 late_received)" = False ]; then
    x_ok "7: after that S cannot reach C: MessageStatus 21 (NoLeaseSet), no lookup by C's identity hash, not delivered"
  else x_fail "7: $(pl e4_p7)"; fi
  # 8
  if [ "$(pv e4_p8 resolve_result)" = 0 ] && [ "$(pv e4_p8 identity_match)" = True ] \
     && [ "$(pv e4_p8 ping2_received)" = True ] && ge1 "$(pv e4_p8 srv_new_remote_ls)" \
     && [ "$(pv e4_p8 status)" = 4 ] && [ "$(pv e4_p8 pong2_received)" = True ]; then
    x_ok "8: C's new message restored the reply path: S stored C's LeaseSet again, pong2 status 4, delivered"
  else x_fail "8: $(pl e4_p8)"; fi
fi

# E-6 stand mode (docs/plans/e6-test-matrix.md): criteria from the probe's
# markers and the router logs
if [ "$CASE" = e6 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- E-6 criteria (e6-test-matrix.md) ----"; } >> "$CL"
  x_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  x_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  pl() { e4_marker "$CL" "$1"; }
  pv() { pl "$1" | grep -oE "(^| )$2=[^ ]*" | head -1 | sed 's/^ //; s/^[^=]*=//'; }
  # 0
  nh=0
  for r in srv cli; do grep -aq 'inim\.test\.' "$WDIR/$r/i2pd.conf" 2>/dev/null && nh=1; done
  [ "$nh" = 0 ] && x_ok "0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" \
                || x_fail "0: inim.test.* option present in a router config"
  # C0
  els_f12_scan "$WDIR/srv.stdout" > "$E1MAT/e6-scan.txt"
  : > "$E1MAT/e6-exp.txt"
  for d in $(awk '/^accept /{print $2}' "$E1MAT/e6-scan.txt" | while read -r pub; do date -u -d "@$pub" +%Y%m%d; done | sort -u); do
    echo "0 $d $("$HELPER" storehash "$E1MAT/srv.keys" "$d")" >> "$E1MAT/e6-exp.txt"
  done
  cov=$(e2_f12_coverage "$E1MAT/e6-scan.txt" "$E1MAT/e6-exp.txt") \
    && x_ok "C0: every F-12 accept line is S's store hash ($cov, $(grep -c '^accept ' "$E1MAT/e6-scan.txt") accepted versions)" \
    || x_fail "C0: $cov"
  PUB1=$(awk '/^accept /{print $2; exit}' "$E1MAT/e6-scan.txt")
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  # 1-3, per point
  NFF=2; [ "$FF_COUNT" = "1" ] && NFF=1
  s1=1; s2=1; s3=1; m1=""; m2=""; m3=""
  for T in $E6_POINTS; do
    mk=$(printf 'e6_T%02d' "$T")
    if [ -z "$(pl "$mk")" ]; then s1=0; s2=0; s3=0; m1="$m1 T=$T:no-marker"; continue; fi
    [ "$(pv "$mk" ls_len)" = "$(e6_ls_len "$T")" ] && [ "$(pv "$mk" leases)" = 2 ] \
      || { s1=0; m1="$m1 T=$T:$(pv "$mk" ls_len)/$(pv "$mk" leases)"; }
    [ "$(pv "$mk" accepted)" = True ] && [ "$(pv "$mk" ff_stores)" = "$NFF/$NFF" ] \
      || { s2=0; m2="$m2 T=$T:accepted=$(pv "$mk" accepted),ff=$(pv "$mk" ff_stores)"; }
    [ "$(pv "$mk" keyring_ok)" = True ] && [ "$(pv "$mk" resolve_result)" = 0 ] && [ "$(pv "$mk" identity_match)" = True ] \
      || { s3=0; m3="$m3 T=$T:keyring=$(pv "$mk" keyring_ok),result=$(pv "$mk" resolve_result),match=$(pv "$mk" identity_match)"; }
  done
  [ "$s1" = 1 ] && x_ok "1: LeaseSet size = 711 + 40*T bytes with 2 leases at every point (T = $E6_POINTS)" || x_fail "1:$m1"
  [ "$s2" = 1 ] && x_ok "2: every version accepted by F-12 and stored on $NFF/$NFF floodfills" || x_fail "2:$m2"
  [ "$s3" = 1 ] && x_ok "3: every version resolved with its own credential only (key ring over the control channel)" || x_fail "3:$m3"
  # 4
  bad=$(cat "$WDIR"/ff1.stdout "$WDIR"/ff2.stdout "$WDIR"/srv.stdout "$WDIR"/cli.stdout 2>/dev/null \
        | grep -acE 'Database store message is too long|Buffer is too long|Too many clients')
  [ "$bad" = 0 ] && x_ok "4: no 'too long' / 'Too many clients' line in any router log" \
                 || x_fail "4: $bad size-limit line(s) in the router logs"
  # 5
  if [ "$(pl e6_largest_verified_T)" = "e6_largest_verified_T=82 ls_len=3991" ]; then
    x_ok "5: largest point verified end to end: T = 82, LS 3991 bytes"
  else x_fail "5: $(pl e6_largest_verified_T)"; fi
fi

# F-9 stand mode (docs/plans/f9-test-matrix.md): criteria from the probe's
# markers and srv's log (test-hook build: one F-9 debug line per checked datagram)
if [ "$CASE" = dg1 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- F-9 criteria (f9-test-matrix.md) ----"; } >> "$CL"
  x_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  x_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  pl() { e4_marker "$CL" "$1"; }
  pv() { pl "$1" | grep -oE "(^| )$2=[^ ]*" | head -1 | sed 's/^ //; s/^[^=]*=//'; }
  SLOG="$WDIR/srv.stdout"
  S_B32=$("$HELPER" ident "$E1MAT/srv.keys"); S2_B32=$("$HELPER" ident "$E1MAT/dg-s2.keys")
  C_B32=$("$HELPER" ident "$E1MAT/cli.keys"); T_B32=$("$HELPER" ident "$E1MAT/dg-t.keys")
  # 0
  nh=0
  for r in srv cli; do grep -aq 'inim\.test\.' "$WDIR/$r/i2pd.conf" 2>/dev/null && nh=1; done
  [ "$nh" = 0 ] && x_ok "0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" \
                || x_fail "0: inim.test.* option present in a router config"
  # C0: each router accepted only its own owners' LeaseSets; S and S2 on every floodfill; key ring; resolution
  c0=1; c0msg=""
  for r in srv cli; do
    els_f12_scan "$WDIR/$r.stdout" > "$E1MAT/dg-scan-$r.txt"
    sed "s/^/  f12 $r: /" "$E1MAT/dg-scan-$r.txt" >> "$CL"
    : > "$E1MAT/dg-exp-$r.txt"
    if [ "$r" = srv ]; then kf="srv.keys dg-s2.keys"; else kf="cli.keys dg-t.keys"; fi
    for d in $(awk '/^accept /{print $2}' "$E1MAT/dg-scan-$r.txt" | while read -r pub; do date -u -d "@$pub" +%Y%m%d; done | sort -u); do
      i=0
      for k in $kf; do echo "$i $d $("$HELPER" storehash "$E1MAT/$k" "$d")" >> "$E1MAT/dg-exp-$r.txt"; i=$((i + 1)); done
    done
    cov=$(e2_f12_coverage "$E1MAT/dg-scan-$r.txt" "$E1MAT/dg-exp-$r.txt") || c0=0
    c0msg="$c0msg $r: $cov;"
  done
  [ "$(pv dg1_ff S_and_S2_on_all_floodfills)" = True ] || { c0=0; c0msg="$c0msg floodfills;"; }
  [ "$(pv dg1_c0 keyring_ok)" = True ] && [ "$(pv dg1_c0 c_resolves_s)" = 0/True ] \
    && [ "$(pv dg1_c0 c_resolves_s2)" = 0/True ] && [ "$(pv dg1_c0 t_resolves_s)" = 0/True ] \
    || { c0=0; c0msg="$c0msg $(pl dg1_c0);"; }
  for w in c_s t_s; do
    [ "$(pv "dg1_w_$w" to_receiver)" = True ] && [ "$(pv "dg1_w_$w" reply)" = True ] \
      || { c0=0; c0msg="$c0msg warm-up $w: $(pl "dg1_w_$w");"; }
  done
  [ "$c0" = 1 ] && x_ok "C0: each router accepted only its own owners' LeaseSets;$c0msg S and S2 on every floodfill; key ring set, C and T resolved S, C resolved S2; two-way warm-up C-S, T-S" \
                || x_fail "C0:$c0msg"
  PUB1=$(awk '/^accept /{print $2; exit}' "$E1MAT/dg-scan-srv.txt")
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  # 1-7, 9: probe markers (received, MessageStatus 4 at the sender, srv log line in the step's window)
  dgs() { [ "$(pv "$1" received)" = "$2" ] && [ "$(pv "$1" status)" = 4 ] && { [ "$3" = 0 ] || [ "$(pv "$1" log_line)" -ge 1 ] 2>/dev/null; }; }
  dgs dg1_p1 True 1 && x_ok "1: C's Datagram3 (fromhash C) reached S's client; srv: datagram3 from C: bound" || x_fail "1: $(pl dg1_p1)"
  dgs dg1_p2 True 1 && x_ok "2: C's Datagram2 (from C, signed for S) reached S's client; srv: datagram2 from C: bound" || x_fail "2: $(pl dg1_p2)"
  dgs dg1_p3 True 0 && x_ok "3: T's raw datagram reached S's client (S holds T's LeaseSet)" || x_fail "3: $(pl dg1_p3)"
  dgs dg1_p4 True 1 && x_ok "4: T's Datagram3 (fromhash T) reached S's client; srv: datagram3 from T: bound" || x_fail "4: $(pl dg1_p4)"
  dgs dg1_n5 False 1 && x_ok "5: C's Datagram3 with fromhash T: not delivered in 30 s, MessageStatus 4 at C; srv: datagram3 from T: key_mismatch" || x_fail "5: $(pl dg1_n5)"
  dgs dg1_n6 False 1 && x_ok "6: C's Datagram2 with from T (signed by C): not delivered in 30 s, MessageStatus 4 at C; srv: datagram2 from T: key_mismatch" || x_fail "6: $(pl dg1_n6)"
  dgs dg1_p7 True 1 && x_ok "7: C's next Datagram3 (fromhash C) reached S's client after the drops" || x_fail "7: $(pl dg1_p7)"
  # 8: srv log over the whole run
  on_s=$(grep -acF "I2CP: F-9: datagram sender check on for $S_B32" "$SLOG")
  on_s2=$(grep -acF "I2CP: F-9: datagram sender check on for $S2_B32" "$SLOG")
  nb=$(grep -acE "I2CP: F-9: datagram[23] from [a-z2-7]+: bound" "$SLOG")
  nk=$(grep -acE "I2CP: F-9: datagram[23] from $T_B32: key_mismatch" "$SLOG")
  nall=$(grep -acE "I2CP: F-9: datagram[23] from " "$SLOG")
  nbc=$(grep -acE "I2CP: F-9: datagram[23] from $C_B32: bound" "$SLOG")
  nbt=$(grep -acE "I2CP: F-9: datagram3 from $T_B32: bound" "$SLOG")
  rep_line=$(grep -a "I2CP: F-9: datagram sender check dropped" "$SLOG" | head -1)
  rk=$(echo "$rep_line" | grep -oE 'key_mismatch=[0-9]+' | cut -d= -f2)
  echo "  srv F-9 lines: on(S)=$on_s on(S2)=$on_s2 bound=$nb (C $nbc, T $nbt) key_mismatch(T)=$nk all=$nall report_key_mismatch=${rk:-none}" >> "$CL"
  if [ "$on_s" = 1 ] && [ "$on_s2" = 0 ] && [ "$nb" = 4 ] && [ "$nbc" = 3 ] && [ "$nbt" = 1 ] && [ "$nk" = 2 ] \
     && [ "$nall" = 6 ] && [ -n "$rk" ] && [ "$rk" -ge 1 ]; then
    x_ok "8: srv.log: check on for S only; 6 checked datagrams (4 bound: 3 from C, 1 from T; 2 key_mismatch claiming T); drop report line with key_mismatch=$rk"
  else x_fail "8: on(S)=$on_s on(S2)=$on_s2 bound=$nb C=$nbc T=$nbt key_mismatch=$nk all=$nall report=${rk:-none}"; fi
  # 9: control
  if dgs dg1_c9 True 0 && [ "$(pv dg1_c9 f9_lines)" = 0 ]; then
    x_ok "9: control: the same claim of T to S2 (no option) reached S2's client, no F-9 line"
  else x_fail "9: $(pl dg1_c9)"; fi
fi

# E-3 stand mode (docs/plans/e3-test-matrix.md): stand rows 0-7 from the
# probe's markers and srv's log (test-hook build: one F-9 debug line per
# checked datagram). The ADR-002 decision rule is applied in e3-results.md.
if [ "$CASE" = e3 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- E-3 stand rows (e3-test-matrix.md) ----"; } >> "$CL"
  x_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  x_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  pl() { e4_marker "$CL" "$1"; }
  pv() { pl "$1" | grep -oE "(^| )$2=[^ ]*" | head -1 | sed 's/^ //; s/^[^=]*=//'; }
  ge() { [ -n "$1" ] && [ "$1" -ge "$2" ] 2>/dev/null; }
  SLOG="$WDIR/srv.stdout"
  N=$(pv e3_warm_d2 n)
  # 0
  nh=0
  for r in srv cli; do grep -aq 'inim\.test\.' "$WDIR/$r/i2pd.conf" 2>/dev/null && nh=1; done
  [ "$nh" = 0 ] && x_ok "0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" \
                || x_fail "0: inim.test.* option present in a router config"
  # C0
  if [ "$(pv e3_owners accepted)" = 14/14 ] && [ "$(pv e3_owners S_and_E_on_all_floodfills)" = True ] \
     && [ "$(pv e3_c0 keyring_ok)" = True ] && [ "$(pv e3_c0 keyring_calls)" = 14 ] \
     && [ "$(pv e3_c0 resolved_ok)" = True ] && [ "$(pv e3_st_open syn_reply)" = True ]; then
    x_ok "C0: 14 owner LeaseSets accepted; S and E on every floodfill; 14 key ring entries; every sender resolved its receiver; C's echo stream open"
  else x_fail "C0: $(pl e3_owners) | $(pl e3_c0) | $(pl e3_st_open)"; fi
  # 1 warm
  w=1
  for k in d2 d3 st; do
    ge "$(pv "e3_warm_$k" delivered)" $((N - 1)) && ge "$(pv "e3_warm_$k" acked)" $((N - 1)) || w=0
  done
  if [ "$N" = 100 ] && [ "$w" = 1 ]; then
    x_ok "1: warm: Datagram2, Datagram3 and streaming each delivered and answered >= 99 of 100 (rtt p95 d2=$(pv e3_warm_d2 rtt_p95_ms) d3=$(pv e3_warm_d3 rtt_p95_ms) st=$(pv e3_warm_st rtt_p95_ms) ms)"
  else x_fail "1: $(pl e3_warm_d2) | $(pl e3_warm_d3) | $(pl e3_warm_st)"; fi
  # 2 cold
  cd_=0; cmsg=""
  for t in k21 k22 k23 k31 k32 k33 ks1 ks2 ks3; do
    if [ "$(pv "e3_cold_$t" delivered)" = True ]; then cd_=$((cd_ + 1)); else cmsg="$cmsg $(pl "e3_cold_$t");"; fi
  done
  [ "$cd_" = 9 ] && x_ok "2: cold: the first unit of each of 9 fresh senders delivered (3 x Datagram2, 3 x Datagram3, 3 x streaming SYN)" \
                 || x_fail "2: $cd_/9 delivered:$cmsg"
  # 3 burst
  if [ "$(pv e3_burst_b2 delivered_after_retry)" = 10 ] && [ "$(pv e3_burst_b3 delivered_after_retry)" = 10 ] \
     && [ "$(pv e3_burst_bs echoed)" = 10 ]; then
    x_ok "3: burst of 10 from a fresh sender: Datagram2 $(pv e3_burst_b2 delivered_first)/10 and Datagram3 $(pv e3_burst_b3 delivered_first)/10 at once (srv: $(pv e3_burst_b2 too_often_lines) and $(pv e3_burst_b3 too_often_lines) 'come too often'), 10/10 each after one retry; streaming 10/10 echoed"
  else x_fail "3: $(pl e3_burst_b2) | $(pl e3_burst_b3) | $(pl e3_burst_bs)"; fi
  # 4 throughput
  if [ "$(pv e3_tput_d3 complete)" = True ] && [ "$(pv e3_tput_d3 intact_chunks)" = 256/256 ] \
     && [ "$(pv e3_tput_st complete)" = True ] && [ "$(pv e3_tput_st intact)" = True ]; then
    x_ok "4: 1 MiB both ways of sending: windowed Datagram3 $(pv e3_tput_d3 kib_s) KiB/s (256/256 chunks intact), streaming $(pv e3_tput_st kib_s) KiB/s (SHA-256 equal)"
  else x_fail "4: $(pl e3_tput_d3) | $(pl e3_tput_st)"; fi
  # 5 revocation
  rvs=$(grep -a '^ctl_allowlist_remove_S=' "$CL" | head -1); rve=$(grep -a '^ctl_allowlist_remove_E=' "$CL" | head -1)
  if [ "$(pv e3_revoke before_d3)" = True ] && [ "$(pv e3_revoke before_st)" = True ] \
     && echo "$rvs" | grep -q "=ok .*'revoked': 1" && echo "$rve" | grep -q "=ok .*'revoked': 1" \
     && [ "$(pv e3_revoke after_d3_delivered)" = False ] && [ "$(pv e3_revoke after_st_delivered)" = False ] \
     && [ "$(pv e3_revoke after_new_syn_answered)" = False ]; then
    x_ok "5: revocation (F-4 on srv): delivered before; after the removal nothing delivered on either path, a new SYN unanswered (sender's MessageStatus $(pv e3_revoke after_d3_status))"
  else x_fail "5: $(pl e3_revoke) | $rvs | $rve"; fi
  # 6 srv.log
  S_B32=$("$HELPER" ident "$E1MAT/e3-s.keys")
  on_s=$(grep -acF "I2CP: F-9: datagram sender check on for $S_B32" "$SLOG")
  on_all=$(grep -acF "I2CP: F-9: datagram sender check on for " "$SLOG")
  nall=$(grep -acE "I2CP: F-9: datagram[23] from " "$SLOG")
  nb=$(grep -acE "I2CP: F-9: datagram[23] from [a-z2-7]+: bound$" "$SLOG")
  echo "  srv F-9 lines: on(S)=$on_s on(all)=$on_all checked=$nall bound=$nb" >> "$CL"
  if [ "$on_s" = 1 ] && [ "$on_all" = 1 ] && ge "$nall" 485 && [ "$nb" = "$nall" ]; then
    x_ok "6: srv.log: sender check on for S only; all $nall checked datagrams bound (>= 485)"
  else x_fail "6: on(S)=$on_s on(all)=$on_all checked=$nall bound=$nb"; fi
  # 7 overhead
  if ge "$(pv e3_overhead d2)" 1 && ge "$(pv e3_overhead d3)" 1 && ge "$(pv e3_overhead st_data)" 1 && ge "$(pv e3_overhead st_syn)" 1; then
    x_ok "7: I2CP payload for a 256-byte unit: Datagram2 $(pv e3_overhead d2), Datagram3 $(pv e3_overhead d3), streaming data $(pv e3_overhead st_data), SYN $(pv e3_overhead st_syn) bytes"
  else x_fail "7: $(pl e3_overhead)"; fi
fi

# E-10 stand mode (docs/plans/e10-test-matrix.md): stand rows 0-6 from the
# probe's markers and srv's log. The frame size (MTU) is chosen by
# e10-decision.py from the same markers.
if [ "$CASE" = e10 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- E-10 stand rows (e10-test-matrix.md) ----"; } >> "$CL"
  x_fail() { echo "  FAIL($CASE): $1" >> "$CL"; PROBE_RC=1; }
  x_ok()   { echo "  OK($CASE): $1" >> "$CL"; }
  pl() { e4_marker "$CL" "$1"; }
  pv() { pl "$1" | grep -oE "(^| )$2=[^ ]*" | head -1 | sed 's/^ //; s/^[^=]*=//'; }
  ge() { [ -n "$1" ] && [ "$1" -ge "$2" ] 2>/dev/null; }
  SLOG="$WDIR/srv.stdout"
  # 0
  nh=0
  for r in srv cli; do grep -aq 'inim\.test\.' "$WDIR/$r/i2pd.conf" 2>/dev/null && nh=1; done
  [ "$nh" = 0 ] && x_ok "0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" \
                || x_fail "0: inim.test.* option present in a router config"
  # C0
  if [ "$(pv e10_c0 accepted)" = 2/2 ] && [ "$(pv e10_c0 S_on_all_floodfills)" = True ] \
     && [ "$(pv e10_c0 keyring_ok)" = True ] && [ "$(pv e10_c0 resolved_ok)" = True ]; then
    x_ok "C0: both owner LeaseSets accepted; S on every floodfill; key ring entry set; C resolved S"
  else x_fail "C0: $(pl e10_c0)"; fi
  # 1 sweep: a size that fails shows 0-5 of 10; one unit late now and then is the stand, not the size
  sw=1; swmsg=""; tot=0; okt=0
  for z in 256 1024 2048 3072 4096 6144 8192 10240 12288 16384 24576 32768 49152 61440; do
    d=$(pv "e10_sweep_d3_$z" delivered); tot=$((tot + 10)); okt=$((okt + ${d:-0}))
    ge "$d" 9 && [ "$(pv "e10_sweep_d3_$z" garlic)" != None ] || { sw=0; swmsg="$swmsg $(pl "e10_sweep_d3_$z");"; }
  done
  for z in 1024 4096 8192 16384 32768 61000; do
    d=$(pv "e10_sweep_d2_$z" delivered); tot=$((tot + 5)); okt=$((okt + ${d:-0}))
    ge "$d" 4 && [ "$(pv "e10_sweep_d2_$z" garlic)" != None ] || { sw=0; swmsg="$swmsg $(pl "e10_sweep_d2_$z");"; }
  done
  [ "$sw" = 1 ] && [ $((okt * 100)) -ge $((tot * 98)) ] \
    && x_ok "1: size sweep: $okt/$tot delivered and answered (Datagram3 >= 9/10 at each of 14 sizes 256 B..60 KiB, Datagram2 >= 4/5 at each of 6 sizes 1 KiB..61000 B); garlic length read for every size" \
    || x_fail "1: $okt/$tot:$swmsg"
  # 2 aligned
  al=1; almsg=""
  for t in d3 d2; do for n in 1 2 3 4 5 6 7 8 9 10; do
    l=$(pl "e10_aligned_${t}_$n")
    [ -z "$l" ] && [ "$t$n" = d21 ] && continue   # a Datagram2 does not fit one tunnel message
    [ "$(pv "e10_aligned_${t}_$n" delivered)" = 3/3 ] && [ "$(pv "e10_aligned_${t}_$n" fits)" = True ] || { al=0; almsg="$almsg ${l:-e10_aligned_${t}_$n missing};"; }
  done; done
  [ "$al" = 1 ] && x_ok "2: tunnel-aligned sizes: for n = 1..10 the largest payload that fits n tunnel messages delivered 3/3 and measured at n (Datagram3 $(pv e10_aligned_d3_4 size) B in 4, Datagram2 $(pv e10_aligned_d2_4 size) B in 4)" \
                || x_fail "2:$almsg"
  # 3 throughput
  tp=1; tpmsg=""; ntp=0
  for l in $(grep -aoE '^e10_tput_[0-9]+' "$CL" | sort -u); do
    ntp=$((ntp + 1))
    [ "$(pv "$l" complete)" = True ] || { tp=0; tpmsg="$tpmsg $(pl "$l");"; }
  done
  [ "$tp" = 1 ] && [ "$ntp" = 7 ] && x_ok "3: 1 MiB with 64 KiB in flight complete at 7 sizes" \
                                || x_fail "3: $ntp sizes:$tpmsg"
  # 4 limit
  if ge "$(pv e10_limit ok_62300 | cut -d/ -f1)" 4 && [ "$(pv e10_limit garlic_limit_62608_delivered)" = 0/3 ] \
     && ge "$(pv e10_limit too_long_lines)" 3 && [ "$(pv e10_limit i2cp_limit_62700_delivered)" = 0/3 ] \
     && [ "$(pv e10_limit failure_reported_62700)" = 3/3 ] && ge "$(pv e10_bundle ls_bytes)" 1; then
    x_ok "4: limits: 62 300 B delivered $(pv e10_limit ok_62300); 62 608 B (I2CP $(pv e10_limit i2cp_62608)) dropped 3/3 by C's router ('Garlic: Payload length ... is too long', MessageStatus $(pv e10_limit status_62608)); 62 700 B (I2CP $(pv e10_limit i2cp_62700)) refused 3/3 with MessageStatus 5; a bundled LeaseSet adds $(pv e10_bundle ls_bytes) B"
  else x_fail "4: $(pl e10_limit) | $(pl e10_bundle)"; fi
  # 5 srv.log
  S_B32=$("$HELPER" ident "$E1MAT/e10-s.keys")
  on_s=$(grep -acF "I2CP: F-9: datagram sender check on for $S_B32" "$SLOG")
  on_all=$(grep -acF "I2CP: F-9: datagram sender check on for " "$SLOG")
  nall=$(grep -acE "I2CP: F-9: datagram[23] from " "$SLOG")
  nb=$(grep -acE "I2CP: F-9: datagram[23] from [a-z2-7]+: bound$" "$SLOG")
  echo "  srv F-9 lines: on(S)=$on_s on(all)=$on_all checked=$nall bound=$nb" >> "$CL"
  if [ "$on_s" = 1 ] && [ "$on_all" = 1 ] && ge "$nall" 200 && [ "$nb" = "$nall" ]; then
    x_ok "5: srv.log: sender check on for S only; all $nall checked datagrams bound"
  else x_fail "5: on(S)=$on_s on(all)=$on_all checked=$nall bound=$nb"; fi
  # 6 overhead
  if ge "$(pv e10_overhead d3)" 1 && ge "$(pv e10_overhead d2)" 1; then
    x_ok "6: garlic bytes over the payload: Datagram3 $(pv e10_overhead d3), Datagram2 $(pv e10_overhead d2)"
  else x_fail "6: $(pl e10_overhead)"; fi
fi

# Appendix B stand mode (docs/plans/appendix-b-test-matrix.md): rows 0-12 from
# the probe's facts and the routers' logs (apb-verdict.py; a missing fact fails).
if [ "$CASE" = apb ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- Appendix B stand rows (appendix-b-test-matrix.md) ----"; } >> "$CL"
  FF_LOGS=("$WDIR/ff1.stdout"); [ "$FF_COUNT" != "1" ] && FF_LOGS+=("$WDIR/ff2.stdout")
  python3 "$HERE/apb-verdict.py" "$CL" "$WDIR/srv.stdout" "$WDIR/cli.stdout" \
    "$WDIR/srv/i2pd.conf" "$WDIR/cli/i2pd.conf" "$I2PD_SRC" "${FF_LOGS[@]}" > "$LOGDIR/apb-rows.tmp" 2>&1
  APB_RC=$?
  cat "$LOGDIR/apb-rows.tmp" >> "$CL"; rm -f "$LOGDIR/apb-rows.tmp"
  [ "$APB_RC" = 0 ] || PROBE_RC=1
fi

# E-5 stand mode (docs/plans/e5-test-matrix.md): rows 0-11 from the probe's
# facts and the routers' configs (e5-verdict.py; a missing fact fails); V7's
# store hash from srv.log's first accept line, as for the other owner modes.
if [ "$CASE" = e5 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- E-5 stand rows (e5-test-matrix.md) ----"; } >> "$CL"
  PUB1=$(grep -aoE "I2CP: F-12: Encrypted LeaseSet2 accepted: store hash [a-z2-7]+, published [0-9]+" "$WDIR/srv.stdout" | head -1 | awk '{print $NF}')
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  python3 "$HERE/e5-verdict.py" "$CL" "$WDIR/srv/i2pd.conf" "$WDIR/cli/i2pd.conf" > "$LOGDIR/e5-rows.tmp" 2>&1
  E5_RC=$?
  cat "$LOGDIR/e5-rows.tmp" >> "$CL"; rm -f "$LOGDIR/e5-rows.tmp"
  [ "$E5_RC" = 0 ] || PROBE_RC=1
fi

# E-9 stand mode (docs/plans/e9-test-matrix.md, part A): rows from the probe's
# facts, the audit's classes and the routers' logs and configs (e9-verdict.py;
# a missing fact fails); V7's store hash as for the other owner modes.
if [ "$CASE" = e9 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- E-9 stand rows (e9-test-matrix.md, part A) ----"; } >> "$CL"
  PUB1=$(grep -aoE "I2CP: F-12: Encrypted LeaseSet2 accepted: store hash [a-z2-7]+, published [0-9]+" "$WDIR/srv.stdout" | head -1 | awk '{print $NF}')
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  python3 "$HERE/e9-verdict.py" "$CL" "$WDIR/srv/i2pd.conf" "$WDIR/cli/i2pd.conf" \
    "$WDIR/srv.stdout" "$WDIR/cli.stdout" "$WDIR/ff1.stdout" "$WDIR/ff2.stdout" > "$LOGDIR/e9-rows.tmp" 2>&1
  E9_RC=$?
  cat "$LOGDIR/e9-rows.tmp" >> "$CL"; rm -f "$LOGDIR/e9-rows.tmp"
  [ "$E9_RC" = 0 ] || PROBE_RC=1
fi

# E-7 stand mode (docs/plans/e7-test-matrix.md): rows from the probe's facts
# and the routers' configs (e7-verdict.py; a missing fact fails); V7's store
# hash from srv.log's first accept line, as for the other owner modes.
if [ "$CASE" = e7 ]; then
  CL="$LOGDIR/$CASE.txt"
  { echo ""; echo "---- E-7 stand rows (e7-test-matrix.md) ----"; } >> "$CL"
  PUB1=$(grep -aoE "I2CP: F-12: Encrypted LeaseSet2 accepted: store hash [a-z2-7]+, published [0-9]+" "$WDIR/srv.stdout" | head -1 | awk '{print $NF}')
  [ -n "$PUB1" ] && echo "srv_store_hash=$("$HELPER" storehash "$E1MAT/srv.keys" "$(date -u -d "@$PUB1" +%Y%m%d)")" >> "$CL"
  python3 "$HERE/e7-verdict.py" "$CL" "$WDIR/srv/i2pd.conf" "$WDIR/cli/i2pd.conf" > "$LOGDIR/e7-rows.tmp" 2>&1
  E7_RC=$?
  cat "$LOGDIR/e7-rows.tmp" >> "$CL"; rm -f "$LOGDIR/e7-rows.tmp"
  [ "$E7_RC" = 0 ] || PROBE_RC=1
fi

for r in ff1 ff2 srv cli; do
  cp "$WDIR/$r.stdout" "$LOGDIR/$r.log" 2>/dev/null
done
cp "$WDIR/mapping.txt" "$LOGDIR/mapping.txt" 2>/dev/null

# round 10 item 3.2 (V7): srv_identity in $CASE.txt must match the Local
# address line in the SAME run's srv.log -- proves no foreign files.
# Round 12 item D1.2/D1.3: shared v7_identity_check (e1-lib.sh, selftested).
# Never skips silently: if an identifier is missing the check is
# FAIL(V7: not evaluated) and PROBE_RC=1.
# ADR-018 modes: srv's Destination is an I2CP session (no 'Local address'
# line); the identity binding is the store hash derived from srv.keys.
case "$CASE" in
  els*|ctl2|ev*|e2|e4|e6|dg1|e10|apb|e5|e7|e9|nh1) V7_CHECK=v7_store_hash_check ;;
  *)    V7_CHECK=v7_identity_check ;;
esac
if ! $V7_CHECK "$LOGDIR/$CASE.txt" "$LOGDIR/srv.log" >> "$LOGDIR/$CASE.txt"; then
  PROBE_RC=1
fi

# round 10 item 5.3 + round 11 item R4: secret scan (I2P base64, hex,
# all .keys file content) over the full run dir before anything is
# accepted as evidence. Any hit deletes the file and invalidates the run.
echo "[e1-run] secret scan (round 10 item 5.3 / round 11 item R4)"
export E1_SECRET_ITEMS="$SRV_K64 $SRV_AUTH_PRIV $CLI_K64 $WRONG_KEY_B64 $CLI_A_PRIV $SRV_LS_PRIV_B64 $CLI_LS_PRIV_B64 $OWNER_LS_PRIV_B64"
export E1_SECRET_KEYSFILE="$E1MAT/srv.keys"
# E-2: the 24 peer keys files, 25 client credentials and 25 owner LeaseSet keys
[ -n "$E2_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E2_SECRETS"
# E-4: both owner LeaseSet keys
[ -n "$E4_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E4_SECRETS"
# E-6: S's LeaseSet key and the k_T
[ -n "$E6_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E6_SECRETS"
# F-9: the four owner LeaseSet keys, S2's and T's keys files and credentials
[ -n "$DG_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $DG_SECRETS"
# E-3: S's keys file and credential, the fresh senders' keys files, every owner LeaseSet key
[ -n "$E3_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E3_SECRETS"
# E-10: S's keys file and credential, both owner LeaseSet keys
[ -n "$E10_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E10_SECRETS"
# Appendix B: the 13 keys files and credentials, the five owner LeaseSet keys
[ -n "$APB_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $APB_SECRETS"
# E-5: the six keys files, K1..K3, the seven LeaseSet keys
[ -n "$E5_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E5_SECRETS"
# E-7: C1's and C2's keys files and client-auth keys, the three LeaseSet keys
[ -n "$E7_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E7_SECRETS"
# E-9: C's keys file and client-auth key, both LeaseSet keys
[ -n "$E9_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $E9_SECRETS"
# patch 0026: both owner LeaseSet keys
[ -n "$NH_SECRETS" ] && export E1_SECRET_ITEMS="$E1_SECRET_ITEMS $NH_SECRETS"
SCANNED_FILES=()
for f in "$LOGDIR"/*; do
  [ -f "$f" ] && SCANNED_FILES+=("$f")
done
for d in "$LOGDIR"/stand-attempt*-logs; do
  [ -d "$d" ] && for f in "$d"/*; do SCANNED_FILES+=("$f"); done
done
if secret_scan "${SCANNED_FILES[@]}"; then
  echo "  OK: no secret variants in run dir" >> "$LOGDIR/$CASE.txt" 2>/dev/null
else
  echo "  E1_SECRET_SCAN_INVALID -- some file contains secret variant" >> "$LOGDIR/$CASE.txt" 2>/dev/null
  for f in "${SCANNED_FILES[@]}"; do
    if ! secret_scan "$f" >/dev/null 2>&1; then rm -f "$f"; fi
  done
  echo "E1_SECRET_SCAN_INVALID"
  PROBE_RC=1
fi

# round 10 item 3: env.txt -- full reproducibility record
{
  # round 13 (review item B): run type is set by the caller (ci-e1-cases.sh
  # exports E1_RUN_TYPE in CI); default is a local run.
  echo "type: ${E1_RUN_TYPE:-local run}"
  echo "run_id: $RUN_ID"
  echo "date_utc: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "case: $CASE (FF_COUNT=$FF_COUNT)"
  echo "stand_attempts: $STAND_ATTEMPTS (failed: $FAILED_ATTEMPTS)"
  echo "midnight_guard_wait_s: $MIDNIGHT_GUARD_WAIT"
  echo "kernel: $(uname -srmo 2>/dev/null || uname -a)"
  echo "g++: $(g++ --version 2>/dev/null | head -1)"
  echo "boost_libs: $(ldd "$HELPER" 2>/dev/null | grep -i boost | head -2)"
  echo "python3: $(python3 --version 2>&1)"
  # round 13 (review item B): MEASURED, not a constant. The pinned base is read
  # from apply-patches.sh (single source of truth) and must be an ancestor of
  # the tree the binary was built from; the patch count on top of it must
  # equal the number of patch files. (Until round 12 this line was a
  # hard-coded, wrong hash: 635b013a4cd6... instead of 635b013a612f....)
  base_pinned=$(sed -n 's/^BASE_COMMIT="${BASE_COMMIT:-\([0-9a-f]\{40\}\)}"$/\1/p' "$HERE/apply-patches.sh")
  patches_expected=$(ls "$HERE"/../patches/*.patch 2>/dev/null | wc -l)
  if [ -n "$base_pinned" ] && git -C "$I2PD_SRC" merge-base --is-ancestor "$base_pinned" HEAD 2>/dev/null; then
    echo "i2pd_base_upstream: $base_pinned (pinned; verified ancestor of the build tree HEAD)"
    echo "i2pd_patches_on_base: $(git -C "$I2PD_SRC" rev-list --count "$base_pinned..HEAD") (expected $patches_expected)"
  else
    echo "i2pd_base_upstream: UNKNOWN (pinned ${base_pinned:-?} is not an ancestor of $I2PD_SRC HEAD)"
  fi
  echo "i2pd_tree_head: $(git -C "$I2PD_SRC" log --oneline -1 2>/dev/null || echo '(patched tree, no .git)')"
  echo "inim_repo_head: $(git -C "$HERE/../.." rev-parse HEAD 2>/dev/null || echo '?')"
  echo "inim_tree_status:"
  git -C "$HERE/../.." status --porcelain --untracked-files=no 2>/dev/null | sed 's/^/  /'
  echo "script_sha256:"
  for s in e1-run.sh e1-stand.sh e1-probe.py e1-keyhelper.cpp inimctl.py; do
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

# round 11 item R1.1 / round 12 item D1.1: wdir contains router keys in
# data/ -- remove it at the very END, after V7 and all log reads. Failed
# stand attempts were already copied to stand-attemptN-logs/.
rm -rf "$LOGDIR/wdir"

echo "[e1-run] case $CASE done rc=$PROBE_RC"
echo "E1_CASE_${CASE^^}_RC=$PROBE_RC"
exit $PROBE_RC