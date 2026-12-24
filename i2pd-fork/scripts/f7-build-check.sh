#!/usr/bin/env bash
# INIM fork F-7 build check (docs/plans/f7-test-matrix.md, rows N1-N4).
# Run inside the i2pd source tree right after `make` (regular) or
# `make NEEDED_CXXFLAGS="-DINIM_TEST_HOOKS"` (hooks):
#   bash f7-build-check.sh regular|hooks
# A source that is not built leaves no member in libi2pdclient.a and no object
# in obj/daemon. The binary alone cannot show it: static linking drops objects
# nothing references, so the archive and the object dir are checked as well.
# Last line on success (the V6 marker):
#   OK: F-7 surfaces absent in regular build
#   OK: F-7 surfaces absent in INIM_TEST_HOOKS build (server tunnels present)
set -u
build="${1:?usage: f7-build-check.sh regular|hooks}"
fail=0
ok()  { echo "OK: $*"; }
bad() { echo "FAIL: $*"; fail=1; }

[ -f libi2pdclient.a ] && [ -x ./i2pd ] && [ -d obj/daemon ] || { echo "FAIL: run after make, inside the i2pd tree"; exit 1; }
members=$(ar t libi2pdclient.a)
nm -C ./i2pd > f7-nm.txt

# N1: client sources that are never built
for o in HTTPProxy SOCKS SAM BOB UDPTunnel MatchedDestination Torrents TorrentsDHT TorrentsRPC TorrentsTunnel; do
  if echo "$members" | grep -qx "$o.o"; then bad "N1 $o.o in libi2pdclient.a"; else ok "N1 $o.o not in libi2pdclient.a"; fi
done
# tunnels.conf server tunnels: test-hook builds only
for o in I2PTunnel I2PService; do
  if [ "$build" = regular ]; then
    if echo "$members" | grep -qx "$o.o"; then bad "N1 $o.o in libi2pdclient.a (regular build)"; else ok "N1 $o.o not in libi2pdclient.a (regular build)"; fi
  else
    if echo "$members" | grep -qx "$o.o"; then ok "N1 $o.o in libi2pdclient.a (test-hook build, server tunnels)"; else bad "N1 $o.o missing in the test-hook build"; fi
  fi
done
if echo "$members" | grep -qx "InimSurfaces.o"; then ok "N1 InimSurfaces.o in libi2pdclient.a (control)"; else bad "N1 InimSurfaces.o missing"; fi

# N2: daemon sources that are never built
for o in HTTPServer I2PControl I2PControlHandlers UPnP; do
  if [ -e "obj/daemon/$o.o" ]; then bad "N2 obj/daemon/$o.o exists"; else ok "N2 obj/daemon/$o.o not built"; fi
done
if [ -e obj/daemon/Daemon.o ]; then ok "N2 obj/daemon/Daemon.o built (control)"; else bad "N2 obj/daemon/Daemon.o missing"; fi

# N3: symbols in the binary
for s in 'i2p::client::SAMBridge' 'i2p::client::BOBCommandChannel' 'i2p::proxy::' 'i2p::http::HTTPServer' \
         'i2p::client::I2PControlService' 'i2p::client::I2PUDPClientTunnel' 'i2p::client::I2PUDPServerTunnel' \
         'i2p::client::MatchedTunnelDestination' 'ClientContext::CreateNewSharedLocalDestination' \
         'i2p::transport::UPnP::' 'i2p::torrents::'; do
  if grep -qF "$s" f7-nm.txt; then bad "N3 symbol $s in i2pd"; else ok "N3 no symbol $s in i2pd"; fi
done
if [ "$build" = regular ]; then
  for s in 'i2p::client::I2PServerTunnel' 'i2p::client::I2PClientTunnel' 'ClientContext::ReadTunnels'; do
    if grep -qF "$s" f7-nm.txt; then bad "N3 symbol $s in the regular i2pd"; else ok "N3 no symbol $s in the regular i2pd"; fi
  done
else
  if grep -qF 'i2p::client::I2PServerTunnel::' f7-nm.txt; then ok "N3 I2PServerTunnel in the test-hook i2pd (control)"; else bad "N3 I2PServerTunnel missing in the test-hook i2pd"; fi
fi
if grep -qF 'i2p::client::StrippedSurfacesError' f7-nm.txt; then ok "N3 StrippedSurfacesError linked (control)"; else bad "N3 StrippedSurfacesError missing"; fi

# N4: UPnP and the torrents client cannot be built in
out=$(make -n USE_UPNP=yes 2>&1); rc=$?
if [ $rc -ne 0 ] && echo "$out" | grep -q "INIM fork F-7: UPnP is not available"; then ok "N4 make USE_UPNP=yes refused"; else bad "N4 make USE_UPNP=yes not refused (rc=$rc)"; fi
out=$(make -n TORRENTS=yes 2>&1); rc=$?
if [ $rc -ne 0 ] && echo "$out" | grep -q "INIM fork F-7: the torrents client is not available"; then ok "N4 make TORRENTS=yes refused"; else bad "N4 make TORRENTS=yes not refused (rc=$rc)"; fi

rm -f f7-nm.txt
if [ $fail -ne 0 ]; then echo "FAIL: F-7 build check ($build)"; exit 1; fi
if [ "$build" = regular ]; then
  echo "OK: F-7 surfaces absent in regular build"
else
  echo "OK: F-7 surfaces absent in INIM_TEST_HOOKS build (server tunnels present)"
fi
