#!/usr/bin/env bash
# Writes keyhelper.txt: byte vectors of the stand's e1-keyhelper (i2pd's own
# encoders at the pinned fork commit) for inim-i2cp's tests/vectors.rs.
# Usage: gen-keyhelper-vectors.sh <e1-keyhelper binary> [inimctl.py] > keyhelper.txt
# The keys are throw-away test keys made by this run; they protect nothing.
set -euo pipefail
KH=$1
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
"$KH" gen "$T/k.keys" > /dev/null
echo "keys_file $(od -An -v -tx1 "$T/k.keys" | tr -d ' \n')"
echo "ident_b32 $("$KH" ident "$T/k.keys")"
IFS=';' read -r _ IDENT DHPUB DHPRIV B33 BLINDED < <("$KH" derive "$T/k.keys")
echo "ident_b64 $IDENT"
echo "x25519_pub_b64 $DHPUB"
echo "x25519_priv_b64 $DHPRIV"
echo "b33 $B33"
echo "keyring_id_b64 $BLINDED"
OPTS="i2cp.dontPublishLeaseSet=true;inim.allowlist=true;inim.requireDatagramSender=true"
echo "session_opts $OPTS"
echo "session_config $("$KH" build-session "$T/k.keys" "$OPTS")"
MSG=00112233445566778899aabbccddeeff
echo "sign_msg $MSG"
echo "sign_sig $("$KH" sign "$T/k.keys" "$MSG")"
LSPRIV=$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')
# two leases: gateway, tunnel id, end in ms (one past 600 s, one short)
L1=$(printf '%064x%08x%016x' 0x1111 0xA1B2C3D4 1893456000123)
L2=$(printf '%064x%08x%016x' 0x2222 0x00000007 1893455000999)
echo "ls_priv $LSPRIV"
echo "ls_leases $L1$L2"
echo "ls2_body $("$KH" build-ls2 "$T/k.keys" "$LSPRIV" "$L1$L2")"
# control-channel frames as the stand's client encodes them (inimctl.py)
CTL=${2:-$(dirname "$0")/../../../../i2pd-fork/scripts/inimctl.py}
python3 -I - "$CTL" <<'PY'
import importlib.util, struct, sys
spec = importlib.util.spec_from_file_location("inimctl", sys.argv[1])
m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
def frame(v):
    b = m.encode(v)
    return (struct.pack(">I", len(b)) + b).hex()
d, k = bytes(range(1, 33)), bytes(range(33, 65))
print("ctl_hello", frame({"t": "hello", "v": 1}))
print("ctl_keyring_set", frame({"t": "req", "id": 1, "op": "keyring.set", "dest": d, "blinded": k, "key": bytes([7]) * 32, "static": [k]}))
print("ctl_allowlist_add", frame({"t": "req", "id": 2, "op": "allowlist.add", "dest": d, "keys": [k, d]}))
print("ctl_subscribe", frame({"t": "req", "id": 3, "op": "subscribe", "dest": d, "events": ["ready", "session_up"]}))
print("ctl_transit_set", frame({"t": "req", "id": 4, "op": "transit.set", "enabled": False, "share": 50, "max_tunnels": 100000}))
PY
