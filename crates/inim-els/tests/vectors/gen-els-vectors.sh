#!/usr/bin/env bash
# Writes els-i2pd.txt: vectors of i2pd's own Encrypted LeaseSet2 code (the
# fork's libi2pd.a through tests/cxx/els-check.cpp) for inim-els's
# tests/vectors.rs. Usage:
#   gen-els-vectors.sh <els-check binary> <e1-keyhelper binary> > els-i2pd.txt
# Every key is a throw-away test key made by this run; it protects nothing.
set -euo pipefail
CHK=$1
KH=$2
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
rnd() { od -An -v -N"$1" -tx1 /dev/urandom | tr -d ' \n'; }
x25519_priv() { local k; k=$(rnd 32); echo "$k"; }
x25519_pub() { "$CHK" x25519pub - "$1" | sed -n 's/^pub //p'; }
"$KH" gen "$T/k.keys" > /dev/null
echo "keys_file $(od -An -v -tx1 "$T/k.keys" | tr -d ' \n')"
# blinding: an ordinary day, a leap day, a new year
for d in 20261218 20280229 20300101; do
  "$CHK" blind "$T/k.keys" "$d" | sed "s/^/blind_${d}_/"
done
LSPRIV=$(x25519_priv)
LSPUB=$(x25519_pub "$LSPRIV")
echo "ls_priv $LSPRIV"
C1=$(x25519_priv); C2=$(x25519_priv); C3=$(x25519_priv)
echo "client_privs $C1,$C2,$C3"
P1=$(x25519_pub "$C1"); P2=$(x25519_pub "$C2"); P3=$(x25519_pub "$C3")
# entries for two leases: 3 clients + self + 76 dummies = 80 (T = 82), in an
# order with the self entry inside, as the core shuffles them
dummy() { local d; d=$(rnd 32); printf '%s%02x' "${d:0:62}" $(( 0x${d:62:2} & 0x7f )); }
ENTRIES="$P1"
for i in $(seq 1 40); do ENTRIES="$ENTRIES,$(dummy)"; done
ENTRIES="$ENTRIES,$LSPUB,$P2"
for i in $(seq 1 36); do ENTRIES="$ENTRIES,$(dummy)"; done
ENTRIES="$ENTRIES,$P3"
# case A: an ordinary time, expires bounded by the last lease end
PUBA=1893400000
LA=$(printf '%064x%08x%016x%064x%08x%016x' 0x51 11 $(( (PUBA + 540) * 1000 + 777 )) 0x52 12 $(( (PUBA + 610) * 1000 + 5 )))
RA=$(rnd 208)
echo "a_leases $LA"
echo "a_entries $ENTRIES"
echo "a_rand $RA"
"$CHK" build "$T/k.keys" "$LSPRIV" "$PUBA" "$LA" "$ENTRIES" "$RA" | sed 's/^/a_/'
# case B: 23:58:20 UTC, expires bounded by the next midnight; one lease, so
# one more dummy (81 entries)
PUBB=1893455900
LB=$(printf '%064x%08x%016x' 0x53 13 $(( (PUBB + 600) * 1000 )))
EB="$ENTRIES,$(dummy)"
RB=$(rnd 208)
echo "b_leases $LB"
echo "b_entries $EB"
echo "b_rand $RB"
"$CHK" build "$T/k.keys" "$LSPRIV" "$PUBB" "$LB" "$EB" "$RB" | sed 's/^/b_/'
