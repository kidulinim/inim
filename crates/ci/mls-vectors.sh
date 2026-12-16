#!/bin/sh
# mls-vectors.sh — matrix row X6 (AC-T-22): the RFC 9420 interop test
# vectors (github.com/mlswg/mls-implementations) that the OpenMLS revision
# locked in crates/Cargo.lock carries, read by that revision's own vector
# tests, for MLS's mandatory suite 0x0001 — the suite every INIM group uses
# (the default OpenMLS test build: RustCrypto, MTI suite only). These are
# the byte vectors of the engine's MLS layer: KeyPackages, Welcomes and
# group messages (serialization, Welcome processing, message protection,
# passive clients), key schedule, secret tree, tree operations.
#
# Run from crates/. Copies the checkout cargo fetched (never builds inside
# CARGO_HOME) and prints, at the end, one line per vector test and the line
# "X6 ALL OK n=<count>" only when every expected test passed.
set -eu

lock_revs=$(sed -n 's|^source = "git+https://github.com/openmls/openmls.git?rev=[0-9a-f]*#\([0-9a-f]*\)"$|\1|p' Cargo.lock | sort -u)
[ "$(printf '%s\n' "$lock_revs" | grep -c .)" = 1 ] || { echo "X6: not one OpenMLS revision in Cargo.lock: $lock_revs" >&2; exit 1; }
manifest=$(cargo metadata --locked --format-version 1 \
  | python3 -c 'import json,sys; print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"] if p["name"] == "openmls"))')
src=$(dirname "$(dirname "$manifest")")
case "$src" in
  */"$(printf '%s' "$lock_revs" | cut -c1-7)") ;;
  *) echo "X6: OpenMLS checkout $src is not revision $lock_revs" >&2; exit 1 ;;
esac
work=$(mktemp -d)
cp -R "$src" "$work/openmls"
echo "X6 OpenMLS $lock_revs from $src"
(cd "$work/openmls/openmls/test_vectors" && sha256sum ./*.json)
log="$work/kat.log"
(cd "$work/openmls" && cargo test --locked -p openmls --lib -- read_test_vectors test_read_vectors) >"$log" 2>&1 \
  || { cat "$log"; echo "X6: OpenMLS vector tests failed" >&2; exit 1; }
grep -E '^test .* \.\.\. (ok|FAILED|ignored)$' "$log"
grep -E '^test result:' "$log"
n=0
for t in \
  kat_treemath::read_test_vectors_tm \
  kat_crypto_basics::read_test_vectors \
  kats::messages::read_test_vectors_messages \
  kats::welcome::test_read_vectors \
  kats::passive_client::test_read_vectors \
  kats::transcript_hashes::read_test_vectors_transcript \
  kat_vl::read_test_vectors_deserialize \
  kats::key_schedule::read_test_vectors_key_schedule_rustcrypto_MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519 \
  kats::psk_secret::read_test_vectors_ps_rustcrypto_MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519 \
  kats::kat_encryption::read_test_vectors_encryption \
  kats::kat_message_protection::read_test_vectors_mp_rustcrypto_MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519 \
  kats::secret_tree::read_test_vectors_st_rustcrypto_MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519 \
  kats::kat_tree_operations::read_test_vectors_tree_operations_rustcrypto_MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519 \
  kats::kat_tree_validation::read_test_vectors_tree_validation_rustcrypto_MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519 \
  kats::kat_treekem::read_test_vectors_treekem
do
  grep -q -E "^test (.*::)?$t \.\.\. ok$" "$log" || { echo "X6: $t did not pass" >&2; exit 1; }
  n=$((n + 1))
done
grep -q -E 'FAILED|test result: FAILED' "$log" && { echo "X6: a failure" >&2; exit 1; }
rm -rf "$work"
echo "X6 ALL OK n=$n"
