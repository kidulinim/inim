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
#   i2cp.enabled=true for cli only (the E-1 probe connects to it)
#
# Configs are generated ONCE and never rewritten across launches (i2pd
# regenerates router.info if the config mutates, breaking the peer list).
# Idle timeout/informative reporting: the wait loop prints progress every
# 10 seconds (repeat identical lines are a report bug, not script behaviour).
#
# Usage:  bash i2pd-fork/scripts/e1-stand.sh [start|status|stop|logs]
# Env:    WDIR (default /tmp/e1-stand), NETID (default 77),
#         I2PD (default /home/i2pd-src/i2pd), WAIT (default 90 seconds),
#         FF_COUNT (default 2; 1 for round-9 bisection).
set +e

HERE=$(cd "$(dirname "$0")" && pwd)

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
  mkdir -p "$WDIR/$name/data"
  # tunnel config: use the E-1 server tunnel if prepared (e1-run.sh), else empty
  if [ "$name" = srv ] && [ -f "$E1MAT/srv-tunnels.conf" ]; then
    cp "$E1MAT/srv-tunnels.conf" "$WDIR/$name/tunnels.conf"
    [ -f "$E1MAT/srv.destkeys" ] && cp "$E1MAT/srv.destkeys" "$WDIR/$name/data/srv.destkeys"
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
reseed.zipfile = $WDIR/reseed.zip
ntcp2.enabled = true
ntcp2.published = true
ssu2.enabled = false
httpproxy.enabled = false
socksproxy.enabled = false
sam.enabled = false
bob.enabled = false
i2cp.enabled = $i2cp
i2cp.port = 7654
i2pcontrol.enabled = false
upnp.enabled = false
http.enabled = false
floodfill = $floodfill
CONF
  # E-1 test-only key-ring preload for the client (INIM_TEST_HOOKS builds only)
  if [ "$name" = cli ] && [ -f "$E1MAT/keyring.json" ]; then
    echo "inim.test.keyring = $E1MAT/keyring.json" >> "$WDIR/$name/i2pd.conf"
  fi
}

launch() {
  local name="$1"
  "$I2PD" --conf="$WDIR/$name/i2pd.conf" --tunconf="$WDIR/$name/tunnels.conf" \
         --datadir="$WDIR/$name/data" > "$WDIR/$name.stdout" 2>&1 &
  echo $! > "$WDIR/$name.pid"
  echo "[e1-stand]   launched $name (pid $(cat "$WDIR/$name.pid"))"
}

start() {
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
PY

  # round 9 item 5.step3.2: drop stale peer profiles from earlier phases
  for n in $ALL_NAMES; do
    rm -f "$WDIR/$n/data/peerProfiles" 2>/dev/null
  done

  # round 9 item 5.step3.1: progressive start -- floodfills first, wait for
  # their NTCP2 mesh, then srv, then cli. This avoids marking not-yet-listening
  # peers unreachable (the "Can't find floodfill" root cause from the logs).
  echo "[e1-stand] phase 3a: launch floodfills ($FFS), wait for their NTCP2 mesh"
  date +%s > "$WDIR/.t0"  # round 9 item 4.5: reference T0 for the post-T0+60s gate
  for n in $FFS; do
    launch "$n"
  done
  local waited=0
  while [ $waited -lt 60 ]; do
    sleep 5
    waited=$((waited + 5))
    local ff_mesh
    ff_mesh=$(grep -ahc "SessionRequest received\|NTCP2: Connected" "$WDIR"/ff*.stdout 2>/dev/null | awk '{s+=$1} END{print s+0}')
    echo "[e1-stand] floodfill mesh: NTCP2 cross-session lines=$ff_mesh (${waited}s)"
    if [ "$FF_COUNT" = "1" ] || [ "$ff_mesh" -ge 2 ]; then
      break
    fi
  done

  echo "[e1-stand] phase 3b: launch srv"
  launch srv
  sleep 5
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
      meta=$(python3 "$HERE/e1-parse-ri.py" "$mf" 2>/dev/null | grep -aE 'b32|first4|ident' | tr '\n' ' ')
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
      b64=$(python3 "$HERE/e1-parse-ri.py" "$mf" 2>/dev/null | sed -n 's/^ident_b64_full=//p')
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

  # round 9 item 4.5 + acceptance: type-5 LeaseSet must land on every floodfill
  echo "[e1-stand] waiting for type-5 LeaseSet on all floodfills ($FFS)..."
  total_ff=$(echo $FFS | wc -w)
  type5_wait=0; type5_ok=0
  # Round 12 (R1 fix, second failure mode): srv publishes its encrypted LS to
  # ONE GetClosestFloodfill per publish event; flood-out to the second
  # floodfill can exceed the old 90s window (2 of 10 measured starts) and was
  # still failing after 240s in a later e2e run (1/2 the whole window). Per
  # R1.4 variant a ("allow the type-5 gate to observe a re-publish"): after
  # 60s of stall, force ONE re-publish by restarting srv with the SAME
  # destkeys (identical destination, fresh publish event), then keep waiting.
  # Not a verdict hack: the criterion (Store request on every floodfill) is
  # unchanged; we make the system PRODUCE the second event honestly.
  srv_republish=0
  while [ $type5_wait -lt 240 ]; do
    sleep 10
    type5_wait=$((type5_wait + 10))
    type5_ok=0
    for n in $FFS; do
      grep -aq "Store request: LeaseSet2 of type 5" "$WDIR/$n.stdout" 2>/dev/null && type5_ok=$((type5_ok + 1))
    done
    echo "[e1-stand] type-5 floodfills: $type5_ok/$total_ff (${type5_wait}s)"
    [ "$type5_ok" -ge "$total_ff" ] && break
    if [ "$type5_wait" = "60" ] && [ "$srv_republish" = "0" ]; then
      echo "[e1-stand] type-5 stalled at 60s -- forcing srv re-publish (same destkeys)"
      srv_republish=1
      srv_pid=$(cat "$WDIR/srv.pid" 2>/dev/null)
      [ -n "$srv_pid" ] && kill "$srv_pid" 2>/dev/null
      sleep 3
      kill -9 "$srv_pid" 2>/dev/null
      launch srv
    fi
  done
  if [ "$type5_ok" -lt "$total_ff" ]; then
    echo "[e1-stand] type-5 LeaseSet missing on some floodfill(s)"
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
  cutoff_hms=$(date -u -d "@$CUTOFF" +%H:%M:%S 2>/dev/null || echo "00:00:00")
  if [ "$FF_COUNT" = "1" ]; then
    CFF_LOGS="$WDIR/srv.stdout $WDIR/cli.stdout"
  else
    CFF_LOGS="$WDIR"/*.stdout
  fi
  cff=$(grep -ah "Can't find floodfill to publish our RouterInfo" $CFF_LOGS 2>/dev/null | awk -v cut="$cutoff_hms" 'match($0,/^[0-9][0-9]:[0-9][0-9]:[0-9][0-9]/){ ts=substr($0,1,8); if (ts > cut) c++ } END{print c+0}')
  echo "[e1-stand] 'Can't find floodfill' after $cutoff_hms: $cff"
  if [ "$cff" -gt 0 ]; then
    # Round 12 fact correction: a single floodfill CAN print
    # "Can't find floodfill to publish our RouterInfo" repeatedly for its own
    # RouterInfo publication while the stand is HEALTHY overall (observed:
    # ff2 x64 lines, yet nodes_ok=4/4, tunnels_built=71, type-5 2/2). So this
    # gate is a hard fail ONLY if it is corroborated: either the type-5 gate
    # above already failed (we return earlier in that case), OR more than one
    # router logs the error. Otherwise record it as an honest warning line.
    cff_majors=0
    for name in $ALL_NAMES; do
      n=$(grep -ac "Can't find floodfill" "$WDIR/$name.stdout" 2>/dev/null)
      [ "${n:-0}" -gt 0 ] && cff_majors=$((cff_majors + 1))
    done
    if [ "$cff_majors" -gt 1 ]; then
      echo "[e1-stand] 'Can't find floodfill' on $cff_majors/$total_nodes routers after $cutoff_hms -- peers marked unreachable (hard fail)"
      echo "E1_STAND_FAILED"
      stop
      sleep 3
      return 2
    fi
    echo "[e1-stand] 'Can't find floodfill' lines=$cff after $cutoff_hms, but on only 1/$total_nodes router and type-5 gate passed -- recorded as warning, stand stays up"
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
  done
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
  *)      echo "usage: $0 [start|status|stop|logs]"; exit 1 ;;
esac