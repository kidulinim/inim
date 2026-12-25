#!/usr/bin/env bash
# real-net.sh — INIM on the real I2P network, measured (Phase 4 WP6 patch 6b,
# docs/plans/p4-end-to-end.md): runs crates/inimd/tests/real_net.rs with the
# regular image of the fork's router and leaves a report without an address.
#
# Env:  I2PD      the fork's router, the regular image (no test hooks), required
#       I2PD_SRC  its source tree (certificates; the words of its messages),
#                 required
#       OUT       output directory (default ./real-out)
#       INIM_REAL_UP_S, INIM_REAL_ROUNDS, INIM_REAL_KEEP_S,
#       INIM_REAL_MIDNIGHT, INIM_REAL_BEFORE, INIM_REAL_HIDDEN: see the test
# Out:  $OUT/real-net.txt (one line per step: "RN<n> ok|no at=<s> …"),
#       counters.txt, records.txt (the test's own records, for a later run),
#       <name>.log (inimd's), <name>.router.txt (the kinds of messages of its
#       router, with counts), test.log, run.txt
# The routers' logs themselves are deleted here, whatever happens.
# Exit: 0 when the run came to its end, and nothing in $OUT names a machine of
#       somebody else. A step that did not work is a result, not a failure.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
: "${I2PD:?I2PD (the regular image) is required}"
: "${I2PD_SRC:?I2PD_SRC (its source) is required}"
OUT=${OUT:-$PWD/real-out}
rm -rf "$OUT"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
LOGS=$(mktemp -d /tmp/inim-real-XXXXXX)
trap 'rm -rf "$LOGS"' EXIT
log() { echo "$*" | tee -a "$OUT/run.txt"; }

log "real_start_utc $(date -u +%Y-%m-%dT%H:%M:%SZ)"
python3 -I "$ROOT/crates/ci/log-words.py" selftest | tee -a "$OUT/run.txt" | grep -q 'all checks passed' || exit 1
hooks=$(nm -C "$I2PD" | grep -c MaybeLoadTestKeyRing)
if [ "$hooks" != 0 ]; then
  log "image test-hooks: refused, the real network gets the regular image"
  exit 1
fi
log "image regular"

( cd "$ROOT/crates" && INIM_TEST_ROUTER="$I2PD" INIM_TEST_ROUTER_CERTS="$I2PD_SRC/contrib/certificates" \
    INIM_REAL_OUT="$OUT" INIM_REAL_LOGS="$LOGS" \
    cargo test -p inimd --test real_net --locked -- --ignored --test-threads=1 --nocapture ) > "$OUT/test.log" 2>&1
rc=$?
log "real_net rc=$rc"
left=$(pgrep -fc -- '--conf=/tmp/rn[^ ]*/router/i2pd\.conf' || true)
log "leftover_routers ${left:-0}"
pkill -f -- '--conf=/tmp/rn[^ ]*/router/i2pd\.conf' 2>/dev/null || true

for f in "$LOGS"/*.router.log; do
  [ -f "$f" ] || continue
  n=$(basename "$f" .router.log)
  python3 -I "$ROOT/crates/ci/log-words.py" --source "$I2PD_SRC" --top 250 "$f" > "$OUT/$n.router.txt"
done
rm -rf "$LOGS"
log "real_end_utc $(date -u +%Y-%m-%dT%H:%M:%SZ)"
python3 -I "$ROOT/crates/ci/log-words.py" --check "$OUT" > "$OUT.check"
chk=$?
cat "$OUT.check"
cat "$OUT.check" >> "$OUT/run.txt"
rm -f "$OUT.check"
if [ "$chk" != 0 ]; then
  # nothing of it is published but which file it was in
  find "$OUT" -type f ! -name run.txt -delete
fi
[ "$rc" = 0 ] && [ "$chk" = 0 ]
