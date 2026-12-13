#!/usr/bin/env bash
# build-android.sh -- INIM fork F-10: the Android library libinim_i2pd.so (the
# embedded router's C API, daemon/InimEmbed.h) from the patched i2pd tree,
# reproducibly (docs/plans/f10-embedded-android.md, criteria A1-A8 in
# docs/plans/f10-test-matrix.md).
#
# Usage, from the root of the patched i2pd tree (like the other fork scripts):
#   ANDROID_NDK_HOME=<NDK 29.0.14206865> bash ../i2pd-fork/scripts/build-android.sh <out dir>
#
# Pinned (a change here is a change of the build, with its own CI run):
#   NDK 29.0.14206865 (refused otherwise), API level 26 (spec 4: minSdk 26), ABI arm64-v8a
#   OpenSSL 3.5.10 (LTS line), Boost 1.89.0 (program_options compiled, the rest header-only)
# Archives are downloaded once into $INIM_DEPS_CACHE (default ~/.cache/inim-android-deps) and
# checked by SHA-256 before use; an archive already there is used offline.
#
# Everything is built from source in <out dir>/build (removed first): OpenSSL, Boost
# program_options, the i2pd libraries (the fork's own Makefile, so the file lists are the
# ones of the Linux build) and the shared library. No absolute path of the build, the
# tree or the NDK ends up in the output (prefix maps; OpenSSL with prefix / and DESTDIR).
#
# Output: <out>/arm64-v8a/libinim_i2pd.so (stripped), <out>/InimEmbed.h, <out>/SHA256SUMS
# Last line on success (the F-10 marker): OK: libinim_i2pd.so arm64-v8a sha256 <hex>
set -euo pipefail

NDK_REVISION=29.0.14206865
API=26
ABI=arm64-v8a
TARGET=aarch64-linux-android
OPENSSL_VERSION=3.5.10
OPENSSL_SHA256=809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03
BOOST_VERSION=1.89.0
BOOST_SHA256=9de758db755e8330a01d995b0a24d09798048400ac25c03fc5ea9be364b13c93
EXPORTS="inim_router_api_version inim_router_version inim_router_start inim_router_i2cp_connect inim_router_control_connect inim_router_set_online inim_router_is_running inim_router_stop"

die() { echo "FAIL: $*" >&2; exit 1; }

OUT_ARG="${1:?usage: build-android.sh <out dir> (run in the patched i2pd tree)}"
SRC="$PWD"
[ -f "$SRC/daemon/InimEmbed.h" ] && [ -f "$SRC/filelist.mk" ] || die "run in the patched i2pd tree (daemon/InimEmbed.h missing)"
[ -n "${ANDROID_NDK_HOME:-}" ] || die "ANDROID_NDK_HOME is not set"
NDK="$(cd "$ANDROID_NDK_HOME" && pwd)"     # as given (may be a symlink)
NDK_REAL="$(cd "$ANDROID_NDK_HOME" && pwd -P)" # clang finds its own headers here
rev=$(sed -n 's/^Pkg.Revision *= *//p' "$NDK/source.properties" 2>/dev/null || true)
[ "$rev" = "$NDK_REVISION" ] || die "NDK $NDK_REVISION required (reproducible builds), found '${rev:-none}' in $NDK"
TC="$NDK/toolchains/llvm/prebuilt/linux-x86_64"
[ -x "$TC/bin/clang++" ] || die "no NDK clang++ in $TC/bin"
echo "OK: NDK $NDK_REVISION"

mkdir -p "$OUT_ARG"
OUT="$(cd "$OUT_ARG" && pwd)"
WORK="$OUT/build"
CACHE="${INIM_DEPS_CACHE:-$HOME/.cache/inim-android-deps}"
rm -rf "${WORK:?}" "${OUT:?}/${ABI:?}" "$OUT/InimEmbed.h" "$OUT/SHA256SUMS"
mkdir -p "$WORK/bin" "$CACHE" "$OUT/$ABI"

export LC_ALL=C TZ=UTC
umask 022

fetch() { # fetch <file> <sha256> <url>...
  local file="$CACHE/$1" sum="$2"; shift 2
  if [ ! -f "$file" ]; then
    for url in "$@"; do
      echo "Downloading $url"
      if curl -fL --retry 3 --connect-timeout 30 -o "$file.part" "$url"; then mv "$file.part" "$file"; break; fi
    done
  fi
  [ -f "$file" ] || die "cannot download $(basename "$file")"
  echo "$sum  $file" | sha256sum -c - >/dev/null || die "SHA-256 mismatch: $file"
  echo "OK: $(basename "$file") sha256 $sum"
}

fetch "openssl-$OPENSSL_VERSION.tar.gz" "$OPENSSL_SHA256" \
  "https://github.com/openssl/openssl/releases/download/openssl-$OPENSSL_VERSION/openssl-$OPENSSL_VERSION.tar.gz" \
  "https://www.openssl.org/source/openssl-$OPENSSL_VERSION.tar.gz"
BOOST_NAME="boost_${BOOST_VERSION//./_}"
fetch "$BOOST_NAME.tar.gz" "$BOOST_SHA256" \
  "https://archives.boost.io/release/$BOOST_VERSION/source/$BOOST_NAME.tar.gz"

# Compilers with names the fork's Makefile.linux recognizes ("clang..."), for API 26
cat > "$WORK/bin/clang" <<EOF
#!/bin/sh
exec "$TC/bin/clang" --target=$TARGET$API "\$@"
EOF
cat > "$WORK/bin/clang++" <<EOF
#!/bin/sh
exec "$TC/bin/clang++" --target=$TARGET$API "\$@"
EOF
chmod +x "$WORK/bin/clang" "$WORK/bin/clang++"
HOST_PATH="$PATH"
export PATH="$WORK/bin:$TC/bin:$PATH"
MAPS="-ffile-prefix-map=$WORK=/build -ffile-prefix-map=$NDK=/ndk -ffile-prefix-map=$NDK_REAL=/ndk"

# --- OpenSSL: in-tree build, relative paths; prefix / with DESTDIR keeps the build path
# out of OPENSSLDIR and friends; no-filenames keeps source paths out of error records
echo "=== OpenSSL $OPENSSL_VERSION ==="
mkdir -p "$WORK/openssl-src"
tar -xzf "$CACHE/openssl-$OPENSSL_VERSION.tar.gz" -C "$WORK/openssl-src" --strip-components=1
# a fixed time for what reads it (OpenSSL's "built on"): the release date of this OpenSSL
SOURCE_DATE_EPOCH=$(date -u -d "$(sed -n 's/^RELEASE_DATE="\(.*\)"/\1/p' "$WORK/openssl-src/VERSION.dat")" +%s)
export SOURCE_DATE_EPOCH
(
  cd "$WORK/openssl-src"
  export ANDROID_NDK_ROOT="$NDK"
  export PATH="$TC/bin:$HOST_PATH" # OpenSSL wants the NDK's own clang first (aarch64-linux-android26-clang)
  ./Configure android-arm64 --prefix=/ --libdir=lib no-shared no-tests no-docs no-apps no-filenames \
    -D__ANDROID_API__=$API > "$WORK/openssl-configure.log"
  make -j"$(nproc)" build_libs > "$WORK/openssl-build.log"
  make install_dev DESTDIR="$WORK/openssl" >> "$WORK/openssl-build.log"
)
test -f "$WORK/openssl/lib/libcrypto.a" -a -f "$WORK/openssl/lib/libssl.a" || die "OpenSSL did not build"
if grep -aqF "$WORK" "$WORK/openssl/lib/libcrypto.a"; then die "the build path is in libcrypto.a"; fi
echo "OK: OpenSSL $OPENSSL_VERSION static libraries"

# --- Boost: headers and program_options (the only compiled Boost library i2pd links)
echo "=== Boost $BOOST_VERSION ==="
mkdir -p "$WORK/boost"
tar -xzf "$CACHE/$BOOST_NAME.tar.gz" -C "$WORK/boost" --strip-components=1 \
  "$BOOST_NAME/boost" "$BOOST_NAME/libs/program_options/src" "$BOOST_NAME/LICENSE_1_0.txt"
BOOST_CXXFLAGS="-std=c++20 -O2 -fPIC -fvisibility=hidden -fvisibility-inlines-hidden -ffunction-sections -fdata-sections -DBOOST_ALL_NO_LIB -I$WORK/boost $MAPS"
mkdir -p "$WORK/boost-obj"
for f in $(cd "$WORK/boost/libs/program_options/src" && ls *.cpp | LC_ALL=C sort); do
  clang++ $BOOST_CXXFLAGS -c "$WORK/boost/libs/program_options/src/$f" -o "$WORK/boost-obj/${f%.cpp}.o"
done
( cd "$WORK/boost-obj" && mapfile -t objs < <(ls ./*.o | LC_ALL=C sort) && llvm-ar rcsD "$WORK/libboost_program_options.a" "${objs[@]}" )
echo "OK: Boost $BOOST_VERSION program_options"

# --- i2pd: the tracked files of the tree in a copy (the Linux build's objects stay where
# they are), built by the fork's Makefile with the NDK compiler
echo "=== i2pd (fork Makefile, NDK clang) ==="
mkdir -p "$WORK/i2pd"
( cd "$SRC" && git ls-files -z | tar --null -T - -cf - ) | tar -xf - -C "$WORK/i2pd"
I2PD_CXXFLAGS="-O2 -DANDROID -D__ANDROID__ -fvisibility=hidden -fvisibility-inlines-hidden -ffunction-sections -fdata-sections -DBOOST_ALL_NO_LIB -Wno-unknown-warning-option -Wno-deprecated-declarations -I$WORK/boost -I$WORK/openssl/include $MAPS"
make -C "$WORK/i2pd" -j"$(nproc)" CXX=clang++ AR=llvm-ar CXXFLAGS="$I2PD_CXXFLAGS" \
  libi2pd.a libi2pdclient.a libi2pdlang.a libi2pdembed.a > "$WORK/i2pd-build.log" 2>&1 \
  || { tail -40 "$WORK/i2pd-build.log"; die "i2pd libraries did not build"; }
members=$(llvm-ar t "$WORK/i2pd/libi2pdembed.a")
if grep -qx UnixDaemon.o <<< "$members"; then die "UnixDaemon.o in the Android libi2pdembed.a"; fi
for m in InimEmbed.o Daemon.o; do grep -qx "$m" <<< "$members" || die "$m not in libi2pdembed.a"; done
echo "OK: i2pd libraries (libi2pdembed.a: InimEmbed.o, Daemon.o; no UnixDaemon.o)"

# --- the shared library: only the C API exported (the version script makes every other
# symbol local; --exclude-libs would hide the API too, it is in an archive), C++ runtime
# static, 16 KB pages
echo "=== libinim_i2pd.so ==="
{ echo "{"; echo "  global:"; for s in $EXPORTS; do echo "    $s;"; done; echo "  local: *;"; echo "};"; } > "$WORK/inim_i2pd.map"
I="$WORK/i2pd"
clang++ -shared -o "$WORK/libinim_i2pd.so" -Wl,-soname,libinim_i2pd.so \
  -Wl,--version-script="$WORK/inim_i2pd.map" -Wl,--gc-sections \
  -Wl,-z,max-page-size=16384 -Wl,-z,noexecstack -Wl,--build-id=sha1 -static-libstdc++ \
  -Wl,--whole-archive "$I/libi2pdembed.a" -Wl,--no-whole-archive \
  -Wl,--start-group "$I/libi2pdclient.a" "$I/libi2pd.a" "$I/libi2pdlang.a" \
  "$WORK/libboost_program_options.a" "$WORK/openssl/lib/libssl.a" "$WORK/openssl/lib/libcrypto.a" \
  -Wl,--end-group -lz -llog -lm -ldl
llvm-strip --strip-unneeded -o "$OUT/$ABI/libinim_i2pd.so" "$WORK/libinim_i2pd.so"
cp "$SRC/daemon/InimEmbed.h" "$OUT/InimEmbed.h"
SO="$OUT/$ABI/libinim_i2pd.so"

# --- checks of the result (A2-A7), each with its OK line (V9)
readelf_h=$(llvm-readelf -h "$SO")
grep -q 'Machine: *AArch64' <<< "$readelf_h" || die "not an AArch64 ELF"
grep -q 'Type: *DYN' <<< "$readelf_h" || die "not a shared object"
echo "OK: AArch64 ELF shared library"
dyn=$(llvm-readelf -d "$SO")
grep -q 'SONAME.*\[libinim_i2pd.so\]' <<< "$dyn" || die "SONAME is not libinim_i2pd.so"
needed=$(sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' <<< "$dyn" | LC_ALL=C sort | tr '\n' ' ')
for n in $needed; do
  case "$n" in libc.so|libm.so|libdl.so|liblog.so|libz.so) ;; *) die "unexpected NEEDED $n";; esac
done
echo "OK: SONAME libinim_i2pd.so, NEEDED only system libraries: $needed"
if grep -q TEXTREL <<< "$dyn"; then die "TEXTREL in $SO"; fi
echo "OK: no TEXTREL"
exported=$(llvm-nm -D --defined-only "$SO" | awk '{print $3}' | LC_ALL=C sort | tr '\n' ' ')
want=$(for s in $EXPORTS; do echo "$s"; done | LC_ALL=C sort | tr '\n' ' ')
[ "$exported" = "$want" ] || die "exported symbols: '$exported', expected '$want'"
echo "OK: exported symbols are the 8 inim_router_* functions only"
aligns=$(llvm-readelf -l "$SO" | awk '$1 == "LOAD" {print $NF}' | sort -u | tr '\n' ' ')
[ "$aligns" = "0x4000 " ] || die "LOAD alignment '$aligns', 16 KB (0x4000) required"
echo "OK: LOAD segments aligned to 16 KB"
for p in "$WORK" "$NDK" "$NDK_REAL" "$SRC" "$HOME/"; do
  if grep -aqF "$p" "$SO"; then die "path $p in $SO"; fi
done
echo "OK: no build, NDK, tree or home path in the library"

( cd "$OUT" && sha256sum "$ABI/libinim_i2pd.so" InimEmbed.h > SHA256SUMS )
cat "$OUT/SHA256SUMS"
echo "OK: libinim_i2pd.so $ABI sha256 $(sha256sum "$SO" | cut -d' ' -f1)"
