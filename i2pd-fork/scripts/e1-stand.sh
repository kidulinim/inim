#!/usr/bin/env bash
# e1-stand.sh — E-1 loopback I2P test network for INIM (review round 8,
# items 6-8). Minimal topography per the reviewer's template: 2 floodfill
# routers + 1 server router (Secret Destination holder) + 1 client router
# (i2cp.enabled=true, drives the 7 cases of docs/plans/e1-test-matrix.md).
#
# Single config template for every router -- only role markers differ:
#   netid=77             shared test net
#   reservedrange=false  <-- CRITICAL (review round 8 item 6): with the
#        default true i2pd drops RouterInfo with loopback/private addresses
#        and the stand shows "no peers available" on every tunnel attempt.
#   reseed.zipfile + reseed.verify=false  bootstrap from own router.infos
#   ntcp2.enabled=true, ssu2.enabled=false, nat=false
#   http / proxies / sam / bob / i2pcontrol / upnp disabled
#   floodfill=true for ff1, ff2 only
#   i2cp.enabled=true for cli only (the E-1 probe connects to it);
#   i2cp.tcp=true, or Unix sockets in the F-8 modes (patch 0008)
#
# Configs are generated ONCE and never rewritten across launches (i2pd
# regenerates router.info if the config mutates, breaking the peer list).
# Idle timeout/informative reporting: the wait loop prints progress every
# 10 seconds (repeat identical lines are a report bug, not script behaviour).
#
# Usage:  bash i2pd-fork/scripts/e1-stand.sh [start|status|stop|logs]
#         bash i2pd-fork/scripts/e1-stand.sh halt <router> term|kill
#         bash i2pd-fork/scripts/e1-stand.sh relaunch <router>
#           (E-7: stop one router with SIGTERM or SIGKILL; start it again with
#           the same config and data dir, its log appended to)
# Env:    WDIR (default /tmp/e1-stand), NETID (default 77),
#         I2PD (default /home/i2pd-src/i2pd), WAIT (default 90 seconds),
#         FF_COUNT (default 2; 1 for round-9 bisection),
#         I2PD_<router> (e.g. I2PD_ff1: another binary for that router; E-9
#           runs the floodfills on stock i2pd releases),
#         E1_STRACE_DIR (E-9: every router runs under strace, network system
#           calls only, appended to <dir>/<router>.strace).
set +e

HERE=$(cd "$(dirname "$0")" && pwd)
# round 13: shared, selftested checks (ff_sees_other, cff_count_after)
. "$HERE/e1-lib.sh"

I2PD="${I2PD:-/home/i2pd-src/i2pd}"
WDIR="${WDIR:-/tmp/e1-stand}"
E1MAT="${E1MAT:-/tmp/e1-mat}"
NETID="${NETID:-77}"
WAIT="${WAIT:-90}"
FF_COUNT="${FF_COUNT:-2}"

# name:port:floodfill:i2cp
if [ "$FF_COUNT" = "1" ]; then
  FFS="ff1"
  ROUTERS="ff1:20111:true:false srv:20113:false:false cli:20114:false:true"
else
  FFS="ff1 ff2"
  ROUTERS="ff1:20111:true:false ff2:20112:true:false srv:20113:false:false cli:20114:false:true"
fi
ALL_NAMES=""
for spec in $ROUTERS; do ALL_NAMES="$ALL_NAMES ${spec%%:*}"; done

echo "[e1-stand] WDIR=$WDIR NETID=$NETID I2PD=$I2PD FF_COUNT=$FF_COUNT"
export WDIR NETID

gen_conf() {
  local name="$1" port="$2" floodfill="$3" i2cp="$4"
  local i2cp_port=7654
  # ADR-018 stand modes (e1-run.sh els*): srv's Destination is an I2CP session
  # on srv itself (the owner builds its Encrypted LeaseSet2), so srv runs I2CP
  # on its own port and no server tunnel.
  if [ "$name" = srv ] && [ -f "$E1MAT/srv-i2cp.enable" ]; then
    i2cp=true; i2cp_port=7655
  fi
  mkdir -p "$WDIR/$name/data"
  # Round 13 (R1 mode 2 root cause): ff1 must NOT know ff2 when it starts, so
  # that it never dials ff2 itself. Only ff2 dials ff1 (ff1 is already
  # listening), and ff1 learns ff2 from that incoming session. A simultaneous
  # ff1<->ff2 dial (crossed NTCP2 sessions, "already exists. Replaced") or a
  # dial to a not-yet-listening ff ("Connection refused") makes i2pd call
  # NetDb::SetUnreachable for the other floodfill (Transports.cpp
  # "No compatible addresses available"); RouterProfile then stays unreachable
  # for PEER_PROFILE_UNREACHABLE_INTERVAL = 480 s, GetClosestFloodfill skips it,
  # and that floodfill neither publishes its RouterInfo to the other one
  # ("Can't find floodfill to publish our RouterInfo") nor floods LeaseSets
  # to it. If srv's encrypted LS lands on the blind floodfill, the second
  # floodfill never receives it (type-5 1/2 for the whole window).
  local reseed_zip="$WDIR/reseed.zip"
  if [ "$name" = ff1 ] && [ "$FF_COUNT" != "1" ]; then
    reseed_zip="$WDIR/reseed-ff1.zip"
  fi
  # tunnel config: use the E-1 server tunnel if prepared (e1-run.sh), else empty
  if [ "$name" = srv ] && [ -f "$E1MAT/srv-tunnels.conf" ]; then
    cp "$E1MAT/srv-tunnels.conf" "$WDIR/$name/tunnels.conf"
    [ -f "$E1MAT/srv.destkeys" ] && cp "$E1MAT/srv.destkeys" "$WDIR/$name/data/srv.destkeys"
    # Round 15 trap 1 (cases 4/5): plant the PRE-GENERATED temporary LeaseSet
    # X25519 key (e1-keyhelper gen-lskey, b32 from srv-ls.4.b32) so srv loads
    # it instead of generating a random one -- RemoveKeyRingKey's ratchet
    # revocation must know this exact static key. Verification: srv.log must
    # NOT contain "Creating new temporary keys of type 4". Never scrape the
    # key from a running router or its logs (round 15 section 3).
    # Round 16: the seed is planted in phase 2 (plant_srv_ls_seed), AFTER
    # phase 1 -- srv already runs its server tunnel in phase 1 and would
    # create its own random key file there.
  else
    touch "$WDIR/$name/tunnels.conf"
  fi
  cat > "$WDIR/$name/i2pd.conf" <<CONF
log = stdout
loglevel = debug
port = $port
host = 127.0.0.1
netid = $NETID
reservedrange = false
bandwidth = X
share = 100
nat = false
exploratory.inbound.length = 1
exploratory.outbound.length = 1
reseed.verify = false
reseed.urls =
reseed.zipfile = $reseed_zip
persist.profiles = false
ntcp2.enabled = true
ntcp2.published = true
ssu2.enabled = false
httpproxy.enabled = false
socksproxy.enabled = false
sam.enabled = false
bob.enabled = false
i2cp.enabled = $i2cp
i2cp.port = $i2cp_port
i2pcontrol.enabled = false
upnp.enabled = false
http.enabled = false
floodfill = $floodfill
CONF
  # F-8 (patch 0008): I2CP has no TCP listener unless i2cp.tcp = true. The
  # F-8 modes (e1-run.sh ctl*, marker ctl.enable = socket directory) run I2CP
  # and the INIM control channel on Unix sockets only; every other mode keeps
  # the TCP port it always used.
  if [ "$i2cp" = true ]; then
    if [ -f "$E1MAT/ctl.enable" ]; then
      local sockdir
      sockdir=$(head -1 "$E1MAT/ctl.enable")
      {
        echo "i2cp.unixsocket = $sockdir/$name-i2cp.sock"
        echo "inim.control.unixsocket = $sockdir/$name-ctl.sock"
      } >> "$WDIR/$name/i2pd.conf"
    else
      echo "i2cp.tcp = true" >> "$WDIR/$name/i2pd.conf"
    fi
  fi
  # F-6 stand mode tr1 (e1-run.sh, marker srv-ctl.enable): srv keeps its
  # server tunnel and gets only the INIM control channel, in the ctl.enable
  # socket directory
  if [ "$name" = srv ] && [ "$i2cp" != true ] && [ -f "$E1MAT/srv-ctl.enable" ] && [ -f "$E1MAT/ctl.enable" ]; then
    echo "inim.control.unixsocket = $(head -1 "$E1MAT/ctl.enable")/srv-ctl.sock" >> "$WDIR/$name/i2pd.conf"
  fi
  # E-1 test-only key-ring preload for the client (INIM_TEST_HOOKS builds only)
  if [ "$name" = cli ] && [ -f "$E1MAT/keyring.json" ]; then
    echo "inim.test.keyring = $E1MAT/keyring.json" >> "$WDIR/$name/i2pd.conf"
  fi
  # Round 15 (cases 4/5 probe): test-only key-removal trigger watcher
  # (patch 0003, INIM_TEST_HOOKS builds only), same principle as the preload
  # line above -- enabled only when e1-run.sh creates the marker file (probe
  # will write the trigger path, negative controls never do). The trigger
  # file itself is per-attempt (probe writes/rename), so the path is fixed
  # but the trigger may never appear -- that is the control regime.
  if [ "$name" = cli ] && [ -f "$E1MAT/keyremove.enable" ]; then
    echo "inim.test.keyremove = $E1MAT/keyremove.trigger" >> "$WDIR/$name/i2pd.conf"
  fi
  # F-4 stand case f4revoke: live allowlist changes on srv (patch 0005,
  # INIM_TEST_HOOKS builds only); the probe writes the trigger file.
  if [ "$name" = srv ] && [ -f "$E1MAT/allowlistctl.enable" ]; then
    echo "inim.test.allowlistctl = $E1MAT/allowlistctl.trigger" >> "$WDIR/$name/i2pd.conf"
  fi
}

# The binary of one router: I2PD_<name> if set, else I2PD.
router_bin() {
  local v="I2PD_$1"
  echo "${!v:-$I2PD}"
}

# E-9 (docs/plans/e9-traffic-audit.md): the network system calls strace
# records -- every socket, address and send of the process and its threads.
STRACE_CALLS="socket,connect,bind,listen,accept,accept4,sendto,sendmsg,sendmmsg"

# launch <name> [append]: start one router in the background. The pid file
# holds the router's pid (never strace's), so stop and restart signal the
# router itself; under strace, strace's pid goes to <name>.strace.pid and
# strace ends with the router. 'append' keeps the router's earlier log (E-7
# restart); otherwise the log starts empty, as always.
launch() {
  local name="$1" mode="${2:-}" bin spid pid w=0
  bin=$(router_bin "$name")
  [ "$mode" = append ] || : > "$WDIR/$name.stdout"
  if [ -n "${E1_STRACE_DIR:-}" ]; then
    mkdir -p "$E1_STRACE_DIR"
    strace -f -qq -tt -yy -s 0 --seccomp-bpf -e signal=none -e trace="$STRACE_CALLS" \
      -A -o "$E1_STRACE_DIR/$name.strace" -- \
      "$bin" --conf="$WDIR/$name/i2pd.conf" --tunconf="$WDIR/$name/tunnels.conf" \
      --datadir="$WDIR/$name/data" >> "$WDIR/$name.stdout" 2>&1 &
    spid=$!
    echo "$spid" > "$WDIR/$name.strace.pid"
    pid=""
    while [ -z "$pid" ] && [ $w -lt 50 ]; do
      pid=$(pgrep -P "$spid" 2>/dev/null | head -1)
      [ -z "$pid" ] && sleep 0.1
      w=$((w + 1))
    done
    echo "${pid:-$spid}" > "$WDIR/$name.pid"
  else
    "$bin" --conf="$WDIR/$name/i2pd.conf" --tunconf="$WDIR/$name/tunnels.conf" \
           --datadir="$WDIR/$name/data" >> "$WDIR/$name.stdout" 2>&1 &
    echo $! > "$WDIR/$name.pid"
  fi
  echo "[e1-stand]   launched $name (pid $(cat "$WDIR/$name.pid"))"
}

# a process is gone when it no longer exists or is a zombie (an orphaned
# router whose new parent has not reaped it yet)
gone() {
  local st
  st=$(awk '{print $3}' "/proc/$1/stat" 2>/dev/null)
  [ -z "$st" ] || [ "$st" = Z ]
}

# strace of <name> (E-9) ends with its router; wait up to 5 s, then end it
end_strace() {
  local spid w=0
  spid=$(cat "$WDIR/$1.strace.pid" 2>/dev/null)
  [ -n "$spid" ] || return 0
  while ! gone "$spid" && [ $w -lt 50 ]; do sleep 0.1; w=$((w + 1)); done
  gone "$spid" || kill -9 "$spid" 2>/dev/null
  rm -f "$WDIR/$1.strace.pid"
}

# Round 13: floodfill pair visibility. Each floodfill must publish its
# RouterInfo TO THE OTHER floodfill ("Router: Publishing our RouterInfo to
# <4-char ident>"). That line is printed only after GetClosestFloodfill picked
# the other floodfill, i.e. it is known, eligible and NOT marked unreachable --
# exactly the condition the LeaseSet flood needs. Fail fast (60 s) instead of
# discovering it as "type-5 1/2" later.
# e1-parse-ri.py's output for router <name>. i2pd rewrites router.info in place
# (it empties the file, then writes it), six times in its first 20 ms, so one
# read can find it empty: every failed stand start in ci-evidence up to run
# 51090900172 was that. The identity never changes: read until it is there,
# 10 s at most.
ri_info() {
  local out w=0
  while [ $w -lt 50 ]; do
    out=$(python3 "$HERE/e1-parse-ri.py" "$WDIR/$1/data/router.info" 2>/dev/null)
    case "$out" in *ident_b64_full=*) printf '%s\n' "$out"; return 0 ;; esac
    sleep 0.2; w=$((w + 1))
  done
  return 1
}
ff_abbr() {
  ri_info "$1" | sed -n 's/^ident_b64_full=//p' | cut -c1-4
}
ff_pair_gate() {
  local a1 a2 w=0 v12=0 v21=0
  a1=$(ff_abbr ff1); a2=$(ff_abbr ff2)
  if [ -z "$a1" ] || [ -z "$a2" ]; then
    echo "[e1-stand] ff pair gate: cannot read floodfill identities"; return 1
  fi
  while [ $w -lt 60 ]; do
    sleep 5; w=$((w + 5))
    v12=0; v21=0
    ff_sees_other "$WDIR/ff1.stdout" "$a2" && v12=1
    ff_sees_other "$WDIR/ff2.stdout" "$a1" && v21=1
    echo "[e1-stand] ff pair visibility: ff1->ff2=$v12 ff2->ff1=$v21 (${w}s)"
    [ $v12 = 1 ] && [ $v21 = 1 ] && return 0
  done
  echo "[e1-stand] ff pair gate FAILED: a floodfill does not see the other one as usable"
  for n in ff1 ff2; do
    echo "--- $n: connection events ---"
    grep -aE "Connect error|No compatible addresses|already exists|Can't find floodfill to publish" \
      "$WDIR/$n.stdout" 2>/dev/null | head -8
  done
  return 1
}

# Round 16 (cases 4/5): replace whatever key file srv created in phase 1 with
# the seeded X25519 LeaseSet key, under the destination IDENT b32 name that
# ClientDestination::PersistTemporaryKeys reads. Mode 0600; never logged.
plant_srv_ls_seed() {
  [ -f "$E1MAT/srv-ls.4.dat" ] && [ -f "$E1MAT/srv-ls.4.b32" ] || return 0
  local b32 d
  b32=$(head -1 "$E1MAT/srv-ls.4.b32")
  d="$WDIR/srv/data/destinations"
  case "$b32" in *[!a-z2-7]*|"") echo "[e1-stand] bad srv ident b32 '$b32'"; return 1 ;; esac
  mkdir -p "$d"
  rm -f "$d"/*.4.dat
  ( umask 077; cp "$E1MAT/srv-ls.4.dat" "$d/$b32.4.dat" )
  echo "[e1-stand] srv LeaseSet key seed planted as destinations/$b32.4.dat"
}

start() {
  # Round 13: every start begins from an EMPTY stand directory. A reused WDIR
  # carried netDb and peerProfiles of the previous attempt, including
  # "last unreachable" marks for the other floodfill (profiles persist that
  # timestamp; the old `rm -f .../peerProfiles` never removed it -- it is a
  # directory). Guard against an empty or root WDIR before deleting.
  case "$WDIR" in
    ""|"/"|"/tmp"|"/tmp/") echo "[e1-stand] refusing to wipe WDIR='$WDIR'"; return 2 ;;
  esac
  for n in ff1 ff2 srv cli; do rm -rf "${WDIR:?}/$n"; rm -f "$WDIR/$n.stdout" "$WDIR/$n.pid" "$WDIR/$n.strace.pid"; done
  rm -f "$WDIR/reseed.zip" "$WDIR/reseed-ff1.zip" "$WDIR/.t0" "$WDIR/mapping.txt"
  # E-9: a retried start traces from its own beginning
  [ -n "${E1_STRACE_DIR:-}" ] && rm -f "$E1_STRACE_DIR"/*.strace
  mkdir -p "$WDIR"

  for spec in $ROUTERS; do
    name=${spec%%:*}; rest=${spec#*:}; port=${rest%%:*}; rest=${rest#*:}
    ff=${rest%%:*}; i2cp=${rest#*:}
    gen_conf "$name" "$port" "$ff" "$i2cp"
  done

  echo "[e1-stand] phase 1: generate identities (config is never rewritten after this)"
  for spec in $ROUTERS; do
    name=${spec%%:*}
    launch "$name"
  done
  # progress line every 10 s -- never repeat the same line silently
  local waited=0
  while [ $waited -lt 25 ]; do
    sleep 10
    waited=$((waited + 10))
    local ready=0
    for spec in $ROUTERS; do
      name=${spec%%:*}
      [ -f "$WDIR/$name/data/router.info" ] && ready=$((ready + 1))
    done
    echo "[e1-stand] identity gen: $ready/4 router.info present (${waited}s)"
  done

  for spec in $ROUTERS; do
    name=${spec%%:*}
    kill "$(cat "$WDIR/$name.pid")" 2>/dev/null
  done
  sleep 3
  for n in $ALL_NAMES; do end_strace "$n"; done

  echo "[e1-stand] phase 2: build reseed.zip from floodfills' router.info ($FFS)"
python3 - "$WDIR" $FFS <<'PY'
import zipfile, os, sys
w = sys.argv[1]
names = sys.argv[2:]
zp = os.path.join(w, 'reseed.zip')
with zipfile.ZipFile(zp, 'w', zipfile.ZIP_DEFLATED) as z:
    for n in names:
        p = os.path.join(w, n, 'data', 'router.info')
        if os.path.exists(p):
            z.write(p, n + '.router.info')
            print('  added', p)
print('reseed.zip size:', os.path.getsize(zp))
# Round 13: ff1's own bootstrap file contains ONLY ff1 (see gen_conf comment).
if len(names) > 1:
    zp1 = os.path.join(w, 'reseed-ff1.zip')
    with zipfile.ZipFile(zp1, 'w', zipfile.ZIP_DEFLATED) as z:
        z.write(os.path.join(w, 'ff1', 'data', 'router.info'), 'ff1.router.info')
    print('reseed-ff1.zip size:', os.path.getsize(zp1), '(ff1 only)')
PY

  # round 9 item 5.step3.2: drop stale peer profiles from earlier phases
  for n in $ALL_NAMES; do
    rm -rf "$WDIR/$n/data/peerProfiles" 2>/dev/null   # a directory (HashedStorage), rm -f never removed it
  done

  # round 9 item 5.step3.1: progressive start -- floodfills first, wait for
  # their NTCP2 mesh, then srv, then cli. This avoids marking not-yet-listening
  # peers unreachable (the "Can't find floodfill" root cause from the logs).
  echo "[e1-stand] phase 3a: launch floodfills one after another ($FFS)"
  date +%s > "$WDIR/.t0"  # round 9 item 4.5: reference T0 for the post-T0+60s gate
  launch ff1
  local waited=0
  until grep -aq "Accepting incoming connections at port 20111" "$WDIR/ff1.stdout" 2>/dev/null; do
    sleep 1; waited=$((waited + 1))
    if [ $waited -ge 30 ]; then
      echo "[e1-stand] ff1 is not listening after 30s"
      echo "E1_STAND_FAILED"; stop; sleep 3; return 2
    fi
  done
  echo "[e1-stand] ff1 listening after ${waited}s"
  if [ "$FF_COUNT" != "1" ]; then
    launch ff2
    if ! ff_pair_gate; then
      echo "E1_STAND_FAILED"; stop; sleep 3; return 2
    fi
  fi

  plant_srv_ls_seed || { echo "E1_STAND_FAILED"; stop; sleep 3; return 2; }
  echo "[e1-stand] phase 3b: launch srv"
  launch srv
  # Not 5 s: a router looks after its tunnels every 5 s, and i2pd takes one new
  # connection from an address at a time. srv and cli, both on 127.0.0.1, then
  # asked ff2 in the same millisecond now and then; cli was refused, did without
  # ff2 for the rest of the run and built no inbound tunnel (2026-12-24, case6).
  sleep 6.5
  echo "[e1-stand] phase 3c: launch cli"
  launch cli

  waited=0
  local old_pat_needed=1 # single session pattern for wait-loop AND gate (round 9 item 4.5)
  while [ $waited -lt "$WAIT" ]; do
    sleep 10
    waited=$((waited + 10))
    local sessions
    sessions=$(grep -ahc "SessionRequest received\|NTCP2: Connected\|NTCP2: Session established\|Connection established" "$WDIR"/*.stdout 2>/dev/null | awk '{s+=$1} END{print s+0}')
    echo "[e1-stand] mesh wait: session lines=$sessions (${waited}/${WAIT}s)"
  done

  echo "[e1-stand] mesh readiness check (fail if not met):"
  for spec in $ROUTERS; do
    name=${spec%%:*}
    echo "--- $name ---"
    grep -aiE "transports|ntcp2|connected|peer" "$WDIR/$name.stdout" | tail -3
  done

  # Hard validation (reviewer 2 round 8 item 2): the stand is only READY when
  # the mesh is really established. Check: (a) ≥2 floodfills seen in NetDb,
  # (b) each router has created ≥1 outbound or inbound tunnel, (c) at least one
  # NTCP2 session line across the logs. Never print E1_STAND_READY unconditionally.
  SESS_PAT='SessionRequest received\|NTCP2: Connected\|NTCP2: Session established\|Connection established' # identical to wait loop (round 9 item 4.5)

  # round 9 item 5.step3.3: map router name -> ident (b32 + 1st4 base64)
  echo "[e1-stand] mapping (router -> ident):"
  : > "$WDIR/mapping.txt"
  for name in $ALL_NAMES; do
    mf="$WDIR/$name/data/router.info"
    if [ -f "$mf" ] && [ -f "$HERE/e1-parse-ri.py" ]; then
      meta=$(ri_info "$name" | grep -aE 'b32|first4|ident' | tr '\n' ' ')
      echo "  $name: $meta" | tee -a "$WDIR/mapping.txt"
    fi
  done

  # round 9 item 4.5: per-router floodfill visibility: ff1>=1, ff2>=1, srv>=2, cli>=2
  # Round 12 (R1 fix): the OLD gate parsed the `routers loaded (N floodfils)`
  # line which i2pd prints exactly ONCE at NetDb::Load(), BEFORE reseed adds
  # RouterInfos -- so in a fresh per-run WDIR it is always "0 routers loaded",
  # which is a lie (Reseed::ProcessFile and NetDb::AddRouterInfo add the
  # floodfills shortly after that line). We now count distinct floodfill
  # identities that the router has actually added to its own NetDb via
  # "RouterInfo added: <b64>" lines (printed by NetDb::AddRouterInfo), i.e.
  # set intersection of FFS minus self against each router's log.
  ff_b64_map=""
  for name in $FFS; do
    mf="$WDIR/$name/data/router.info"
    if [ -f "$mf" ] && [ -f "$HERE/e1-parse-ri.py" ]; then
      b64=$(ri_info "$name" | sed -n 's/^ident_b64_full=//p')
      [ -n "$b64" ] && ff_b64_map="$ff_b64_map $name=$b64"
    fi
  done
  echo "[e1-stand] per-router floodfill visibility (RouterInfo-added identities):"
  ok_nodes=0
  for name in $ALL_NAMES; do
    case "$name" in
      ff*) need=1 ;; srv) need=2 ;; cli) need=2 ;;
    esac
    seen=0
    for pair in $ff_b64_map; do
      pair_name=${pair%%=*}; pair_b64=${pair#*=}
      [ "$pair_name" = "$name" ] && continue
      grep -aq "RouterInfo added: $pair_b64" "$WDIR/$name.stdout" 2>/dev/null && seen=$((seen + 1))
    done
    # Round 12 (R1 fix v2): fall back to late 'routers loaded (M floodfils)' --
    # covers a REUSED WDIR where NetDb::Load loads existing routers and
    # 'RouterInfo added' is not re-printed on every start. Take the MAX
    # floodfill count seen anywhere in the run (not tail -1 of one line).
    if [ "$seen" -lt "$need" ]; then
      seen_log=$(grep -ah "routers loaded" "$WDIR/$name.stdout" 2>/dev/null \
        | grep -oE '\([0-9]+ floodfils?\)' | grep -oE '[0-9]+' \
        | sort -n | tail -1)
      seen_log=${seen_log:-0}
      [ "$seen_log" -gt "$seen" ] && seen=$seen_log
    fi
    echo "  $name floodfills_seen=$seen need=$need"
    [ "$seen" -ge "$need" ] && ok_nodes=$((ok_nodes + 1))
  done
  total_nodes=$(echo $ALL_NAMES | wc -w)
  tunnels=$(grep -ahc "tunnel .* has been created" "$WDIR"/*.stdout 2>/dev/null | awk '{s+=$1} END{print s+0}')
  sessions=$(grep -ah "$SESS_PAT" "$WDIR"/*.stdout 2>/dev/null | wc -l)
  echo "[e1-stand] metrics: nodes_ok=$ok_nodes/$total_nodes tunnels_built=$tunnels sessions=$sessions"
  if [ "$ok_nodes" -lt "$total_nodes" ] || [ "$tunnels" -lt 3 ] || [ "$sessions" -lt 2 ]; then
    echo "[e1-stand] NOT READY: nodes_ok=$ok_nodes/$total_nodes tunnels=$tunnels sessions=$sessions"
    echo "E1_STAND_FAILED"
    # Round 12: on a failed gate the launched routers MUST be stopped --
    # a raw `return 2` left them alive holding ports 20111-20114, so every
    # later start of the same ports died with "Address already in use"
    # (NTCP2 bind critical error -> tunnels_built=0 -> cascading NOT READY).
    stop
    sleep 3
    return 2
  fi

  # round 9 item 4.5 + acceptance: type-5 LeaseSet must land on every floodfill.
  # Round 13: the round-12 "srv re-publish after 60 s" is removed -- in both
  # runs where it fired (local e2e case1b, CI case1b-20261202T192543Z) it did
  # not help: srv re-publishes to the SAME closest floodfill, and that one was
  # blind to the other floodfill (root cause, see gen_conf / ff_pair_gate).
  echo "[e1-stand] waiting for type-5 LeaseSet on all floodfills ($FFS)..."
  total_ff=$(echo $FFS | wc -w)
  type5_wait=0; type5_ok=0
  if [ -f "$E1MAT/srv-i2cp.enable" ]; then
    # ADR-018 modes: no LeaseSet exists before the probe's owner session
    # publishes one; the same gate (type 5 on every floodfill) runs in the
    # probe right after that publish (adr018-test-matrix.md, C3).
    echo "[e1-stand] type-5 gate deferred to the I2CP owner (ADR-018 mode)"
    type5_ok=$total_ff
  fi
  while [ $type5_ok -lt "$total_ff" ] && [ $type5_wait -lt 90 ]; do
    sleep 5
    type5_wait=$((type5_wait + 5))
    type5_ok=0
    for n in $FFS; do
      grep -aq "Store request: LeaseSet2 of type 5" "$WDIR/$n.stdout" 2>/dev/null && type5_ok=$((type5_ok + 1))
    done
    echo "[e1-stand] type-5 floodfills: $type5_ok/$total_ff (${type5_wait}s)"
    [ "$type5_ok" -ge "$total_ff" ] && break
  done
  if [ "$type5_ok" -lt "$total_ff" ]; then
    echo "[e1-stand] type-5 LeaseSet missing on some floodfill(s):"
    for n in $FFS; do
      echo "  $n: type-5 stores=$(grep -ac 'Store request: LeaseSet2 of type 5' "$WDIR/$n.stdout" 2>/dev/null)" \
           "cant_find_floodfill=$(grep -ac "Can't find floodfill to publish our RouterInfo" "$WDIR/$n.stdout" 2>/dev/null)"
    done
    echo "E1_STAND_FAILED"
    stop
    sleep 3
    return 2
  fi

  # round 9 item 4.5 (literal): "Can't find floodfill" is a hard fail ONLY for
  # lines logged strictly AFTER T0+60s (mesh warm-up); earlier lines are
  # transitional during progressive start. With FF_COUNT=1 check only srv/cli.
  T0=$(cat "$WDIR/.t0" 2>/dev/null || echo 0)
  CUTOFF=$((T0 + 60))
  # round 13: i2pd log timestamps are LOCAL time (Log.cpp, localtime_r), so the
  # cutoff must be local too (it was `date -u`: wrong whenever TZ != UTC).
  cutoff_hms=$(date -d "@$CUTOFF" +%H:%M:%S 2>/dev/null || echo "00:00:00")
  if [ "$FF_COUNT" = "1" ]; then
    CFF_LOGS="$WDIR/srv.stdout $WDIR/cli.stdout"
  else
    CFF_LOGS="$WDIR"/*.stdout
  fi
  cff=$(grep -ah "Can't find floodfill to publish our RouterInfo" $CFF_LOGS 2>/dev/null | awk -v cut="$cutoff_hms" 'match($0,/^[0-9][0-9]:[0-9][0-9]:[0-9][0-9]/){ ts=substr($0,1,8); if (ts > cut) c++ } END{print c+0}')
  echo "[e1-stand] 'Can't find floodfill' after $cutoff_hms: $cff"
  if [ "$cff" -gt 0 ]; then
    # Round 13: per router, only lines after the cutoff count. On a FLOODFILL
    # this line means it has no usable floodfill to publish to, i.e. it is
    # blind to the other floodfill (all 7 such cases in the round-12/CI logs
    # were blind floodfills; healthy floodfills never print it after their
    # first publish). That is the R1 mode-2 defect -> hard fail. On srv/cli
    # it is recorded as a warning.
    cff_ff=0
    # FF_COUNT=1: a single floodfill has no other floodfill to publish to and
    # always prints the line -- only srv/cli are checked then (round 9 rule).
    cff_names="$ALL_NAMES"
    [ "$FF_COUNT" = "1" ] && cff_names="srv cli"
    for name in $cff_names; do
      n=$(cff_count_after "$WDIR/$name.stdout" "$cutoff_hms")
      echo "  $name: 'Can't find floodfill' after $cutoff_hms: $n"
      case "$name" in ff*) [ "$n" -gt 0 ] && cff_ff=$((cff_ff + 1)) ;; esac
    done
    if [ "$cff_ff" -gt 0 ]; then
      echo "[e1-stand] a floodfill cannot see the other floodfill after $cutoff_hms (hard fail)"
      echo "E1_STAND_FAILED"
      stop
      sleep 3
      return 2
    fi
    echo "[e1-stand] 'Can't find floodfill' only on non-floodfill routers -- warning, stand stays up"
  fi

  echo "[e1-stand] mesh READY: nodes_ok=$ok_nodes/$total_nodes tunnels=$tunnels sessions=$sessions type-5=$type5_ok/$total_ff"
  echo "E1_STAND_READY"
}

status() {
  for spec in $ROUTERS; do
    name=${spec%%:*}
    local pid
    pid=$(cat "$WDIR/$name.pid" 2>/dev/null)
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
      echo "[e1-stand] $name: running (pid $pid)"
    else
      echo "[e1-stand] $name: stopped"
    fi
  done
}

stop() {
  for spec in $ROUTERS; do
    name=${spec%%:*}
    local pid
    pid=$(cat "$WDIR/$name.pid" 2>/dev/null)
    if [ -n "$pid" ]; then
      kill "$pid" 2>/dev/null
      sleep 1
      kill -9 "$pid" 2>/dev/null && echo "[e1-stand] stopped $name"
      rm -f "$WDIR/$name.pid"
    fi
    end_strace "$name"
  done
}

# E-7 (docs/plans/e7-restart.md): halt <name> term|kill stops one router with
# SIGTERM (a clean stop: the router runs its shutdown and exits) or SIGKILL (a
# crash) and waits until it is gone; relaunch <name> starts it again with the
# same config and data dir, its log appended. Between the two the caller reads
# the data dir. One line each for the caller to parse:
#   E1_STAND_HALTED <name> signal=<term|kill> stop_ms=<ms>
#   E1_STAND_RELAUNCHED <name> pid=<pid>
halt() {
  local name="$1" how="$2" pid t0 t1 w=0
  case "$name:$how" in
    ff1:*|ff2:*|srv:*|cli:*) ;;
    *) echo "[e1-stand] halt: unknown router '$name'"; return 2 ;;
  esac
  case "$how" in term|kill) ;; *) echo "[e1-stand] halt: term or kill, not '$how'"; return 2 ;; esac
  pid=$(cat "$WDIR/$name.pid" 2>/dev/null)
  if [ -z "$pid" ] || gone "$pid"; then
    echo "[e1-stand] halt: $name is not running"; return 2
  fi
  t0=$(date +%s%N)
  if [ "$how" = kill ]; then kill -9 "$pid" 2>/dev/null; else kill -TERM "$pid" 2>/dev/null; fi
  # a clean stop of the stand routers takes a few seconds; 60 s is a hang
  while ! gone "$pid" && [ $w -lt 600 ]; do sleep 0.1; w=$((w + 1)); done
  t1=$(date +%s%N)
  if ! gone "$pid"; then
    kill -9 "$pid" 2>/dev/null
    echo "[e1-stand] halt: $name did not stop within 60 s after SIG${how^^}; killed"
    end_strace "$name"
    return 2
  fi
  end_strace "$name"
  rm -f "$WDIR/$name.pid"
  echo "E1_STAND_HALTED $name signal=$how stop_ms=$(( (t1 - t0) / 1000000 ))"
}

relaunch() {
  local name="$1"
  case "$name" in ff1|ff2|srv|cli) ;; *) echo "[e1-stand] relaunch: unknown router '$name'"; return 2 ;; esac
  if [ -f "$WDIR/$name.pid" ] && ! gone "$(cat "$WDIR/$name.pid")"; then
    echo "[e1-stand] relaunch: $name is still running"; return 2
  fi
  launch "$name" append
  echo "E1_STAND_RELAUNCHED $name pid=$(cat "$WDIR/$name.pid")"
}

logs() {
  for spec in $ROUTERS; do
    name=${spec%%:*}
    echo "=================== $name ==================="
    tail -20 "$WDIR/$name.stdout" 2>/dev/null
  done
}

case "${1:-start}" in
  start)  start ;;
  status) status ;;
  stop)   stop ;;
  logs)   logs ;;
  halt)     halt "$2" "$3" ;;
  relaunch) relaunch "$2" ;;
  *)      echo "usage: $0 [start|status|stop|logs] | halt <router> term|kill | relaunch <router>"; exit 1 ;;
esac