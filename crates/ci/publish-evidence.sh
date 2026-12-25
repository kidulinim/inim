#!/bin/sh
# publish-evidence.sh <kind> <directory> <overall> <note> — records a directory
# on the ci-evidence branch under runs/<sha>/<kind>/<run id>-<attempt>/, with a
# result.txt and a line in STATUS.md. For jobs that are no part of a patch's
# record (real-net); p4-evidence.sh and core-evidence.sh have their own checks.
# Never touches main.
# Env: SHA RUN_URL CLONE_URL GITHUB_RUN_ID GITHUB_RUN_ATTEMPT [PUSH=0]
set -eu
KIND=$1
SRC=$(cd "$2" && pwd)
OVERALL=$3
NOTE=$4
SHA="${SHA:-$(git rev-parse HEAD)}"
PUSH="${PUSH:-1}"
DATE_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
DEST="runs/$SHA/$KIND/${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-1}"
MSG="evidence: $SHA $KIND $OVERALL ($DATE_UTC)"
row="| $SHA | $DATE_UTC | $OVERALL | $KIND:$OVERALL | $NOTE | ${RUN_URL:-} |"
{
  echo "commit: $SHA"
  echo "date_utc: $DATE_UTC"
  echo "run: ${RUN_URL:-}"
  echo "overall: $OVERALL"
  echo "note: $NOTE"
} > "$SRC/result.txt"
cat "$SRC/result.txt"

once() {
  rm -rf .evidence-workdir
  git init -q .evidence-workdir
  cd .evidence-workdir
  git config user.name "inim-ci"
  git config user.email "ci@inim.local"
  git remote add origin "${CLONE_URL:-$(git -C .. remote get-url origin)}"
  git fetch -q origin ci-evidence
  if git log -n 500 --format=%s FETCH_HEAD | grep -Fxq "$MSG"; then
    echo "evidence already on ci-evidence (an earlier push went through)" >&2
    return 0
  fi
  git checkout -q -b ci-evidence FETCH_HEAD
  mkdir -p "$DEST"
  cp -r "$SRC"/. "$DEST/"
  { sed -n '1,7p' STATUS.md; echo "$row"; sed -n '8,$p' STATUS.md | head -19; } > STATUS.md.tmp
  mv STATUS.md.tmp STATUS.md
  git add -A
  git commit -q -m "$MSG"
  [ "$PUSH" = 1 ] || return 0
  git -c http.version=HTTP/1.1 push -q origin HEAD:ci-evidence
}

for try in 1 2 3 4 5 6 7 8; do
  if ( once ); then
    [ "$PUSH" = 1 ] && rm -rf .evidence-workdir
    exit 0
  fi
  echo "evidence push attempt $try failed -- retrying" >&2
  sleep $((try * 5 + $(( $(od -An -N1 -tu1 /dev/urandom | tr -d " ") % 10 ))))
done
rm -rf .evidence-workdir
echo "evidence NOT recorded" >&2
exit 1
