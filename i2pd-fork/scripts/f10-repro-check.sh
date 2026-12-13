#!/usr/bin/env bash
# f10-repro-check.sh -- INIM fork F-10: reproducible builds (docs/plans/f10-test-matrix.md
# R1-R3). Run from the root of the patched i2pd tree (the CI f10 job):
#   ANDROID_NDK_HOME=<NDK 29.0.14206865> bash ../i2pd-fork/scripts/f10-repro-check.sh <work dir> [linux|android|all]
#
# Builds everything twice from scratch, from the tracked files of the tree, under different
# conditions, and compares the results byte for byte:
#   A: <work>/a/i2pd, TZ=UTC, LC_ALL=C, umask 022, make -j<nproc>, the NDK at its path
#   B: <work>/b/some/longer/path/i2pd, started after A, TZ=Pacific/Kiritimati,
#      LC_ALL=C.UTF-8, umask 077, make with one job less (Linux), the NDK through a
#      symlink elsewhere
# R1 Linux (the desktop/headless router, regular build with its default flags, debug info
#    included): the i2pd binary and libi2pd.a, libi2pdclient.a, libi2pdlang.a, libi2pdembed.a
# R2 Android: libinim_i2pd.so as shipped (stripped) and before stripping
# R3 the build directory of either build appears in none of them
# Markers (V10):
#   OK: F-10 reproducible: Linux i2pd <sha256>
#   OK: F-10 reproducible: libinim_i2pd.so arm64-v8a <sha256>
set -euo pipefail

WORK_ARG="${1:?usage: f10-repro-check.sh <work dir> [linux|android|all]}"
WHAT="${2:-all}"
SRC="$PWD"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ -f "$SRC/daemon/InimEmbed.h" ] || { echo "FAIL: run in the patched i2pd tree"; exit 1; }
mkdir -p "$WORK_ARG"
WORK="$(cd "$WORK_ARG" && pwd)"
fail=0
bad() { echo "FAIL: $*"; fail=1; }

copy_tree() { # copy_tree <dest>: the tracked files of the tree, nothing built
  rm -rf "$1"; mkdir -p "$1"
  ( cd "$SRC" && git ls-files -z | tar --null -T - -cf - ) | tar -xf - -C "$1"
}

utf8_locale() { locale -a 2>/dev/null | grep -qi '^C\.utf-\?8$' && echo C.UTF-8 || echo C; }

compare() { # compare <label> <file A> <file B>; prints the hash when equal
  local a b
  a=$(sha256sum "$2" | cut -d' ' -f1); b=$(sha256sum "$3" | cut -d' ' -f1)
  if [ "$a" = "$b" ]; then echo "OK: $1 identical ($a)"; else bad "$1 differs: A $a, B $b"; fi
}

no_paths() { # no_paths <file> <path>...
  local f="$1"; shift
  for p in "$@"; do
    if grep -aqF "$p" "$f"; then bad "R3 $p in $(basename "$f")"; fi
  done
}

if [ "$WHAT" = all ] || [ "$WHAT" = linux ]; then
  echo "=== R1 Linux: i2pd built twice ==="
  LIBS="libi2pd.a libi2pdclient.a libi2pdlang.a libi2pdembed.a"
  A="$WORK/a/i2pd"; B="$WORK/b/some/longer/path/i2pd"
  copy_tree "$A"; copy_tree "$B"
  # shellcheck disable=SC2086
  ( cd "$A" && umask 022 && TZ=UTC LC_ALL=C make -j"$(nproc)" i2pd $LIBS > "$WORK/linux-a.log" 2>&1 ) \
    || { tail -20 "$WORK/linux-a.log"; bad "R1 build A failed"; }
  JB=$(( $(nproc) > 1 ? $(nproc) - 1 : 1 ))
  # shellcheck disable=SC2086
  ( cd "$B" && umask 077 && TZ=Pacific/Kiritimati LC_ALL="$(utf8_locale)" make -j"$JB" i2pd $LIBS > "$WORK/linux-b.log" 2>&1 ) \
    || { tail -20 "$WORK/linux-b.log"; bad "R1 build B failed"; }
  if [ "$fail" = 0 ]; then
    compare "R1 Linux i2pd" "$A/i2pd" "$B/i2pd"
    for l in $LIBS; do compare "R1 Linux $l" "$A/$l" "$B/$l"; done
    no_paths "$A/i2pd" "$A" "$B"; no_paths "$B/i2pd" "$A" "$B"
    sections=$(readelf -S "$A/i2pd")
    grep -q '\.debug_info' <<< "$sections" || bad "R1 the Linux i2pd has no debug info (the check would be weaker)"
    if [ "$fail" = 0 ]; then
      echo "OK: R3 Linux: neither build directory in i2pd"
      echo "OK: F-10 reproducible: Linux i2pd $(sha256sum "$A/i2pd" | cut -d' ' -f1)"
    fi
  fi
fi

if [ "$WHAT" = all ] || [ "$WHAT" = android ]; then
  echo "=== R2 Android: libinim_i2pd.so built twice ==="
  [ -n "${ANDROID_NDK_HOME:-}" ] || { echo "FAIL: ANDROID_NDK_HOME is not set"; exit 1; }
  NDK="$(cd "$ANDROID_NDK_HOME" && pwd -P)"
  A="$WORK/android-a"; B="$WORK/android-b/some/longer/path/out"
  mkdir -p "$WORK/android-b/ndk-elsewhere"
  ln -sfn "$NDK" "$WORK/android-b/ndk-elsewhere/ndk"
  ( umask 022; TZ=UTC LC_ALL=C ANDROID_NDK_HOME="$NDK" \
      bash "$HERE/build-android.sh" "$A" > "$WORK/android-a.log" 2>&1 ) \
    || { tail -20 "$WORK/android-a.log"; bad "R2 build A failed"; }
  ( umask 077; TZ=Pacific/Kiritimati LC_ALL="$(utf8_locale)" ANDROID_NDK_HOME="$WORK/android-b/ndk-elsewhere/ndk" \
      bash "$HERE/build-android.sh" "$B" > "$WORK/android-b.log" 2>&1 ) \
    || { tail -20 "$WORK/android-b.log"; bad "R2 build B failed"; }
  grep '^OK:' "$WORK/android-a.log" || true
  if [ "$fail" = 0 ]; then
    compare "R2 libinim_i2pd.so arm64-v8a (stripped)" "$A/arm64-v8a/libinim_i2pd.so" "$B/arm64-v8a/libinim_i2pd.so"
    compare "R2 libinim_i2pd.so arm64-v8a (before strip)" "$A/build/libinim_i2pd.so" "$B/build/libinim_i2pd.so"
    for f in "$A/arm64-v8a/libinim_i2pd.so" "$B/arm64-v8a/libinim_i2pd.so" "$A/build/libinim_i2pd.so"; do
      no_paths "$f" "$A" "$B" "$WORK/android-b/ndk-elsewhere" "$NDK"
    done
    if [ "$fail" = 0 ]; then
      echo "OK: R3 Android: no build directory and no NDK path in the library"
      echo "OK: F-10 reproducible: libinim_i2pd.so arm64-v8a $(sha256sum "$A/arm64-v8a/libinim_i2pd.so" | cut -d' ' -f1)"
    fi
  fi
fi

if [ "$fail" != 0 ]; then echo "FAIL: F-10 reproducibility check"; exit 1; fi
echo "OK: F-10 reproducibility check ($WHAT)"
