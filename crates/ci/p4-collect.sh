#!/bin/sh
# p4-collect.sh — puts the output of the jobs `p4-stand (part N)` together for
# p4-evidence.sh, as if one job had run every part (docs/plans/ci-p4-parts.md).
# Runs from the repository root.
#
# In:   p4-parts/p4-part-<N>/ (the artifact of part N, whatever of it exists):
#       p4-out/, p4-router.log, p4-toolchain.txt, p4-steps.txt
# Out:  p4-out/ — p4-run.txt of the parts one after the other, each under
#       "== part N"; the logs every part writes (LOGS below) as
#       <name>-part<N>.log; everything else under its own name
#       p4-router-part<N>.log, p4-toolchain.txt, p4-steps.txt ("part N: …")
# Exit: 1 when two parts wrote the same file (then a part ran twice, or two
#       wrote one row file: nothing is overwritten in silence). A part that is
#       missing is no error here: its rows are missing, and p4-evidence.sh
#       fails on each of them.
set -eu
IN=${1:-p4-parts}
LOGS=" keyhelper-build.log els-check-build.log p4-test-build.log "
rm -rf p4-out p4-router.log p4-router-part*.log p4-toolchain.txt p4-steps.txt
mkdir p4-out
: > p4-out/p4-run.txt
: > p4-steps.txt
rc=0
for d in "$IN"/p4-part-*/; do
  [ -d "$d" ] || continue
  n=${d%/}
  n=${n##*p4-part-}
  [ -f "$d/p4-steps.txt" ] && cat "$d/p4-steps.txt" >> p4-steps.txt
  [ -f "$d/p4-router.log" ] && cp "$d/p4-router.log" "p4-router-part$n.log"
  if [ -f "$d/p4-toolchain.txt" ]; then
    if [ ! -f p4-toolchain.txt ]; then
      cp "$d/p4-toolchain.txt" p4-toolchain.txt
    elif ! cmp -s "$d/p4-toolchain.txt" p4-toolchain.txt; then
      { echo "== part $n"; cat "$d/p4-toolchain.txt"; } >> p4-toolchain.txt
    fi
  fi
  [ -d "$d/p4-out" ] || continue
  # names as p4-stand.sh writes them: no spaces
  for f in $(cd "$d/p4-out" && find . -type f | sed 's#^\./##' | sort); do
    case "$f" in
      p4-run.txt)
        { echo "== part $n"; cat "$d/p4-out/$f"; } >> p4-out/p4-run.txt
        continue ;;
    esac
    to=$f
    case "$LOGS" in *" $f "*) to="${f%.log}-part$n.log" ;; esac
    if [ -e "p4-out/$to" ]; then
      echo "p4-collect.sh: part $n wrote $to again" >&2
      rc=1
      continue
    fi
    mkdir -p "p4-out/$(dirname "$to")"
    cp "$d/p4-out/$f" "p4-out/$to"
  done
done
exit $rc
