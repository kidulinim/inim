#!/usr/bin/env bash
# ci-e1-cases.sh -- CI wrapper around e1-run.sh for the `e1` workflow job.
#
# Round 12 item 4 (CI job `e1`): runs cases 1, 1b, 2, 3 in sequence under the
# freshly built TEST-HOOK binary (must be the -DINIM_TEST_HOOKS build: the
# cases set inim.test.keyring / inim.test.keyremove config keys, which only
# the hook build understands -- a regular build aborts every router startup
# with "unrecognised option", seen in local runs, hence the explicit nm
# guard here rather than finding out mid-run).
#
# Layout contract with ci-evidence.sh V7 (runs/<sha>/e1/<run-id>/...):
#   e1/<run-id>/<case>.txt      case result incl. N lines 'srv_identity='
#   e1/<run-id>/srv.log        srv router log ('Local address <b64>.b32.i2p')
#   e1/<run-id>/ff{1,2}.log     floodfill logs (diagnostic)
# V7 cross-checks every case's srv_identity against the SAME run's srv.log,
# so exactly one RUN per case is kept (the freshest non-empty one) and
# runs of other dates never mix in.
#
# Exit code: 0 if every mode rc=0 and every <mode>.txt passed its markers;
# 2 if any case failed (the evidence is still laid out for diagnosis).
set +e
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/e1-parts.sh"
I2PD_SRC="${I2PD_SRC:-$PWD/i2pd-src}"
I2PD="${I2PD:-$I2PD_SRC/i2pd}"
E1MAT="${E1MAT:-$PWD/e1-mat}"
# Round 16: cases 4/5 and their negative controls join the CI set. The same
# list is exported for ci-evidence.sh V8 (E1_CASES), so the validator always
# checks exactly the cases that were run.
# Cases 6/7 joined after the local case-6 run (review of 213788e). Keep this
# list identical to the V8 default in ci-evidence.sh (separate step: the
# exported E1_CASES does not reach it). E-2 (e2) joined with its own matrix
# (docs/plans/e2-test-matrix.md), E-4 (e4) with docs/plans/e4-test-matrix.md;
# F-5 added `ev1`/`ev2` (docs/plans/f5-test-matrix.md); E-6 (e6) with
# docs/plans/e6-test-matrix.md; F-6 added `tr1` (docs/plans/f6-test-matrix.md),
# patch 0017 `lsq1` (docs/plans/i2cp-ls-update.md).
# Since the e1 job runs in parts (docs/plans/ci-e1-parts.md) the list lives in
# one file, e1-parts.txt, read here and by ci-evidence.sh V8: E1_PART=<n>
# runs that part's modes; without E1_PART (a local run) every mode runs.
if [ -z "${CASES:-}" ]; then
  CASES=$(e1_part_modes "$HERE/e1-parts.txt" "${E1_PART:-}") || {
    echo "[ci-e1] FAIL: no modes for part '${E1_PART:-}' in $HERE/e1-parts.txt" >&2
    echo "E1_CASES_ALL_RC=2"; exit 2; }
fi
export E1_CASES="$CASES"
echo "[ci-e1] part ${E1_PART:-all}: $CASES"

echo "[ci-e1] using binary: $I2PD"
sha256sum "$I2PD"

# fail fast if not the hook build -- cases depend on test-only config keys.
# Symbol table to a file first: 'nm | grep -q' is unreliable under pipefail.
NMTMP=$(mktemp)
nm -C "$I2PD" > "$NMTMP" 2>/dev/null
if ! grep -q 'MaybeLoadTestKeyRing' "$NMTMP"; then
  echo "[ci-e1] FAIL: $I2PD is NOT a -DINIM_TEST_HOOKS build (MaybeLoadTestKeyRing missing);" \
       "cases set inim.test.* keys and would abort every router" >&2
  echo "E1_CASES_ALL_RC=2"
  exit 2
fi
if ! grep -q 'MaybeStartTestKeyRingRemove' "$NMTMP"; then
  echo "[ci-e1] FAIL: watcher symbol MaybeStartTestKeyRingRemove missing (patch 0003 test hooks not applied?)" >&2
  echo "E1_CASES_ALL_RC=2"
  exit 2
fi
case " $CASES " in *" f4"*)
  if ! grep -q 'MaybeStartTestAllowlistCtl' "$NMTMP"; then
    echo "[ci-e1] FAIL: allowlist hook MaybeStartTestAllowlistCtl missing (patch 0005 not applied?)" >&2
    echo "E1_CASES_ALL_RC=2"
    exit 2
  fi ;;
esac
rm -f "$NMTMP"

# Round 13: env.txt of every case records that it is a CI run (not "local").
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  export E1_RUN_TYPE="ci (workflow job e1, run ${GITHUB_RUN_ID:-?}, attempt ${GITHUB_RUN_ATTEMPT:-?})"
else
  export E1_RUN_TYPE="local run (ci-e1-cases.sh)"
fi

overall=0
RETRIED=""
# One mode run; returns 0 on success, 1 on failure, 2 on a harness leak.
# Stand routers of the mode must be gone afterwards (their --conf lies under
# $E1MAT/e1-logs/). A leftover is a harness defect: in run 48497115929 the
# routers of case1 outlived it and the 24 later modes could not bind their
# ports. Stop them, so one defect costs one mode, and fail the job: a run
# with a leak is not a run of record. Case verdicts are not changed.
run_mode() {
  date -u +"[ci-e1] $1 start %Y-%m-%dT%H:%M:%SZ"
  E1MAT="$E1MAT" I2PD="$I2PD" I2PD_SRC="$I2PD_SRC" \
    bash "$HERE/e1-run.sh" "$1"
  local mrc=$?
  date -u +"[ci-e1] $1 RC=$mrc %Y-%m-%dT%H:%M:%SZ"
  local left
  left=$(pgrep -f -- "--conf=$E1MAT/e1-logs/")
  if [ -n "$left" ]; then
    echo "[ci-e1] HARNESS LEAK: stand routers still alive after $1:"
    pgrep -af -- "--conf=$E1MAT/e1-logs/" | sed 's/^/  /'
    kill $left 2>/dev/null; sleep 2; kill -9 $left 2>/dev/null
    echo "[ci-e1] HARNESS LEAK: stopped $(echo $left | wc -w) process(es); job fails"
    return 2
  fi
  [ "$mrc" = 0 ] && return 0
  return 1
}
# One retry of a failed mode (owner decision 2026-12-15, docs/plans/ci-e1-parts.md):
# the stand's loopback tunnels lose a message now and then, and a mode whose
# timing it hits fails about once in 20 runs. The failed attempt's log dir is
# renamed failed-<mode>-<UTC> and kept in the evidence; the record names the
# mode as passed on retry. A second failure, or a harness leak, fails the part.
# At most E1_RETRY_MAX (2) retries per part: more failing modes than that is not
# a flake, and the part stays inside its 90-minute job limit (≈ 47 min + 2 modes).
E1_RETRY_MAX="${E1_RETRY_MAX:-2}"
nretry=0
for c in $CASES; do
  run_mode "$c"; mr=$?
  if [ "$mr" = 1 ] && [ "$nretry" -ge "$E1_RETRY_MAX" ]; then
    echo "[ci-e1] $c failed; no retry ($nretry of $E1_RETRY_MAX retries of this part used)"
  elif [ "$mr" = 1 ]; then
    nretry=$((nretry + 1))
    first=$(ls -td "$E1MAT/e1-logs/${c}-"* 2>/dev/null | head -1)
    if [ -n "$first" ] && [ -d "$first" ]; then
      mv "$first" "$E1MAT/e1-logs/failed-$(basename "$first")"
      echo "[ci-e1] $c failed; kept as failed-$(basename "$first"); retrying once"
      run_mode "$c"; mr=$?
      [ "$mr" = 0 ] && { RETRIED="$RETRIED $c"; echo "[ci-e1] $c passed on retry"; }
    fi
  fi
  [ "$mr" = 0 ] || overall=2
done

# ---- lay out evidence in the V7 layout (e1/<run-id>/...) ----
mkdir -p e1
# freshest run dir per case (e1-run names run dirs <case>-<utcstamp>)
for c in ${CASES}; do
  # the freshest run dir, and a failed first attempt kept as failed-<case>-<UTC>
  for run in $(ls -td "$E1MAT/e1-logs/${c}-"* 2>/dev/null | head -1) \
             $(ls -td "$E1MAT/e1-logs/failed-${c}-"* 2>/dev/null); do
    [ -d "$run" ] || continue
    name=$(basename "$run")
    mkdir -p "e1/$name"
    # V7 reads case*.txt + srv.log from the SAME run dir: copy those first,
    # then the rest of the diagnostics (mapping, type5, attempts) alongside.
    for f in "$run"/*; do
      [ -f "$f" ] || continue
      cp "$f" "e1/$name/" 2>/dev/null
    done
    # Round 13 (review item C): logs of FAILED stand attempts are evidence too
    # (they are the only record of an intermittent stand failure). Copy the
    # stand-attemptN-logs/ directories -- router stdout logs only. wdir/
    # (router keys, netDb, destkeys) is never copied; ci-evidence.sh V8 fails
    # the record if any key material shows up under e1/ anyway.
    for d in "$run"/stand-attempt*-logs; do
      [ -d "$d" ] || continue
      mkdir -p "e1/$name/$(basename "$d")"
      for f in "$d"/*.log; do
        [ -f "$f" ] && cp "$f" "e1/$name/$(basename "$d")/"
      done
    done
    echo "[ci-e1] evidence copied: e1/$name"
  done
done

# summary marker for the workflow log + result.txt step-outcome cross-check
{
  echo "=== ci-e1 summary ==="
  for d in e1/*/; do
    [ -d "$d" ] || continue
    own=$(basename "$d"); own="${own#failed-}"; own="${own%%-*}.txt"
    cl=""; [ -f "$d$own" ] && cl="$d$own"
    if [ -n "$cl" ]; then
      v7=$(grep -ac 'OK(V7)' "$cl" || true)
      printf '%s  OK(V7)=%s  srv_identity=%s\n' \
        "$(basename "$d")" "$v7" \
        "$(grep -aoE 'srv_identity=[a-z0-9]+' "$cl" | head -1 | cut -d= -f2)"
    fi
  done
  echo "passed on retry:${RETRIED:- none}"
} | tee e1-summary.txt
echo "E1_CASES_ALL_RC=$overall"
exit $overall