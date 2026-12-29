#!/bin/sh
# test-runner.sh <program> [arguments] — runs one test program with a number
# (docs/plans/ci-seeds.md): cargo calls it for each of them when
# CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER names it (build-core.yml, job
# core), in the directory of the package. Beside it lies seeded.so, built from
# seeded.c. Without INIM_SEED the program runs as it is, with that library all
# the same.
#
# Programs that talk to processes of ours need the clock those have. hunt.py
# has the same list (REAL).
set -eu
case "$(basename "$PWD")/$(basename "$1")" in
  inimd/inimd-*) ;; # its unit tests
  inimd/* | inim-cli/* | inim-mcp/* | inim-transport/*) export INIM_CLOCK=real ;;
esac
LD_PRELOAD="$(cd "$(dirname "$0")" && pwd)/seeded.so" exec "$@"
