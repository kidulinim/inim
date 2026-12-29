#!/usr/bin/env python3
"""The E-9 traffic audit over inimd and its router (Phase 4 WP6 patch 6a, rows
WA1 ... WA5 of docs/plans/p4-test-matrix.md): what every process that belongs
to an INIM profile asked of the network, from the first to the last system
call, as strace recorded it.

Reads the strace lines with i2pd-fork/scripts/e9-audit.py (its parser and its
rules for a router on the stand) and adds what that script did not need:

  - which program a line belongs to. One trace holds inimd, all its threads
    and every router it started. Threads and children are followed through
    clone, clone3, fork and vfork, programs through execve;
  - the rules for inimd itself: no socket of any network family, no io_uring;
    Unix sockets only: its own inimd.sock, its own router's i2cp.sock and
    ctl.sock; it starts no program but its router;
  - the order on each I2CP connection of inimd: a contact's address is looked
    up before the first datagram goes out (WA5). For it strace records the
    first five bytes of what is written (-s 5): of an I2CP frame, which inimd
    writes one at a time, its length and its type;
  - for an agent alone (Phase 6 patch P6.6, row UA8 of
    docs/plans/p6-test-matrix.md) the rules for its programs: `inim` and
    `inim-mcp` talk to the inimd.sock of their profile and to nothing else, and
    start no other program; the program of docs/agent-guide.md starts `inim`
    and has no socket at all.

strace is run as crates/ci/p4-stand.sh part wp6 does it: the network calls of
E-9 and io_uring_setup, execve, clone, clone3, fork, vfork, and rseq. rseq is
not looked at: it is the first call of every thread, and strace's seccomp
filter takes hold of a new thread only at its first recorded call. Until then
strace stops it at every call; the node's thread, which never touches the
network, would stay like that for good (its start took 64 s instead of 2 s).

usage:
  wp6-audit.py stand --router BIN --inimd BIN --stand-ports P,P,P,P
               --floodfill LOG [--floodfill LOG] --out FILE
               NAME=PROFILE=TRACE[,TRACE...]:INIMD_RUNS/ROUTER_RUNS[/USED] ...
      appends 'WP6 WAn PASS|FAIL <facts>' to FILE; samples of violations go to
      stdout. Exit 0 when all five pass. USED: on so many I2CP connections at
      least a datagram went out; if it is not given, as many as routers ran
               --programs DIR --program BIN --inim BIN --inim-mcp BIN --row ROW
      also the programs, whose traces are DIR/NAME.<which>.<run>.strace (those
      of inimd in there are left out), and one line in place of five:
      'ROW PASS|FAIL <facts of all>'. NAME=PROFILE alone: only its programs
  wp6-audit.py selftest
stdlib only.
"""
import importlib.util
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location(
    "e9_audit", os.path.join(HERE, "..", "..", "i2pd-fork", "scripts", "e9-audit.py"))
e9 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(e9)

SPAWN = ("clone", "clone3", "fork", "vfork")
OTHER = SPAWN + ("execve", "io_uring_setup")
EXEC_PATH = re.compile(r'^"([^"]*)"')
NUMBER = re.compile(r"^(\d+)")


class Line:
    """One call: the number of the line it began on, thread, call, arguments,
    result, and the E-9 event for a network call (else None)."""
    __slots__ = ("n", "tid", "call", "args", "result", "ev", "raw")

    def __init__(self, n, tid, call, args, result, ev, raw):
        self.n, self.tid, self.call, self.args, self.result, self.ev, self.raw = n, tid, call, args, result, ev, raw


def read(lines, st):
    """The calls of a trace in the order they began. A call cut in two is
    joined; one that never returned keeps '?'. st: lines, calls (network and
    process calls), joined, unresumed, rseq, other (exits; must stay few)."""
    for k in ("lines", "calls", "joined", "unresumed", "rseq", "other"):
        st[k] = 0
    calls, pending = [], {}

    def add(n, tid, t, call, args, result, raw):
        if call == "rseq":
            st["rseq"] += 1
            return
        if call in e9.NETWORK_CALLS:
            ev = e9.Event(tid, t, call, args, result, raw)
        elif call in OTHER:
            ev = None
        else:
            st["other"] += 1
            return
        st["calls"] += 1
        calls.append(Line(n, tid, call, args, result, ev, raw))

    for n, raw in enumerate(lines):
        raw = raw.rstrip("\n")
        st["lines"] += 1
        m = e9.LINE.match(raw)
        if not m:
            st["other"] += 1
            continue
        tid, t, rest = m.group(1), m.group(2), m.group(3)
        u = e9.UNFINISHED.match(rest)
        if u:
            if tid in pending:
                n0, t0, call, args, raw0 = pending.pop(tid)
                st["unresumed"] += 1
                add(n0, tid, t0, call, args, "?", raw0)
            pending[tid] = (n, t, u.group(1), u.group(2), raw)
            continue
        r = e9.RESUMED.match(rest)
        if r:
            if tid in pending and pending[tid][2] == r.group(1):
                n0, t0, call, args, raw0 = pending.pop(tid)
                st["joined"] += 1
                add(n0, tid, t0, call, args + r.group(2), r.group(3), raw0)
            else:
                st["other"] += 1
            continue
        c = e9.CALL.match(rest)
        if c:
            add(n, tid, t, c.group(1), c.group(2), c.group(3), raw)
        else:
            st["other"] += 1
    for tid, (n0, t0, call, args, raw0) in pending.items():
        st["unresumed"] += 1
        add(n0, tid, t0, call, args, "?", raw0)
    calls.sort(key=lambda x: x.n)
    return calls


class Programs:
    """Which program, and which run of it, a thread belongs to at a line."""

    def __init__(self, calls):
        self.execs, self.born = {}, {}   # tid -> [(line, path)], tid -> [(line, parent)]
        self.first = calls[0].tid if calls else None
        for c in calls:
            if c.call == "execve" and c.result.startswith("0"):
                m = EXEC_PATH.match(c.args)
                self.execs.setdefault(c.tid, []).append((c.n, m.group(1) if m else "?"))
            elif c.call in SPAWN:
                m = NUMBER.match(c.result)
                if m:
                    self.born.setdefault(m.group(1), []).append((c.n, c.tid))

    def at(self, tid, n, depth=0):
        """(path, run): run = the thread that called execve and the line."""
        ex = [e for e in self.execs.get(tid, []) if e[0] <= n]
        bo = [b for b in self.born.get(tid, []) if b[0] <= n]
        if ex and (not bo or ex[-1][0] >= bo[-1][0]):
            return ex[-1][1], (tid, ex[-1][0])
        if bo and depth < 64:
            return self.at(bo[-1][1], bo[-1][0], depth + 1)
        return None, None


def classify_inimd(ln, profile, router):
    """The class of a call of inimd itself; 'violation:<why>' for the rest."""
    api = profile + "/inimd.sock"
    own_router = {profile + "/router/i2cp.sock", profile + "/router/ctl.sock"}
    c = ln.call
    if c == "io_uring_setup":
        return "violation:io_uring"
    if c in SPAWN:
        return "spawn"
    if c == "execve":
        m = EXEC_PATH.match(ln.args)
        return "exec_router" if m and m.group(1) == router else f"violation:execve {ln.args[:80]}"
    ev = ln.ev
    if c == "socket":
        m = e9.SOCKET_ARGS.match(ev.args)
        fam = m.group(1) if m else ev.args[:40]
        return "socket_unix" if fam == "AF_UNIX" else f"violation:socket {fam}"
    for fam, host, port in ev.addrs:
        if fam != "AF_UNIX":
            return f"violation:{c} {fam} {host}:{port}"
        if c == "bind" and host == api:
            continue
        if c != "bind" and host in own_router:
            continue
        return f"violation:{c} unix {host}"
    if ev.addrs:
        return "api_listener" if c == "bind" else "router_connect"
    if not ev.fd_kind.startswith("UNIX"):
        return f"violation:{c} fd {ev.fd_kind} {ev.fd_info}"
    if c == "listen":
        return "api_listener" if f'"{api}"' in ev.fd_info else f"violation:listen {ev.fd_info}"
    if c in ("accept", "accept4"):
        return "api_client"
    return "unix_data"


# the peer's number is missing until the router has accepted the connection
WRITTEN = re.compile(r'^\d+<UNIX-STREAM:\[(\d+)(?:->\d+)?[^\]]*\]>, "((?:[^"\\]|\\.)*)"(?:\.\.\.)?, (\d+)')
SOCKET_NO = re.compile(r"\[(\d+)")
I2CP_START = b"\x2a"
HOST_LOOKUP, SENDS = 38, (5, 36)       # SendMessage, SendMessageExpires


def unescape(s):
    return s.encode("latin-1", "replace").decode("unicode_escape").encode("latin-1", "replace")


def i2cp_order(calls, profile):
    """What inimd wrote on each connection to its router's i2cp.sock:
    [(lookups, datagrams, whether the first datagram came after a lookup)],
    and how many writes could not be read as frames."""
    path = profile + "/router/i2cp.sock"
    conns, order, unread = {}, [], 0
    for c in calls:
        ev = c.ev
        if ev is None:
            continue
        if c.call == "connect" and any(a[0] == "AF_UNIX" and a[1] == path for a in ev.addrs):
            m = SOCKET_NO.match(ev.fd_info) or SOCKET_NO.search("[" + ev.fd_info)
            conns[m.group(1)] = {"left": 0, "began": False, "lookups": 0, "sends": 0, "ok": True}
            order.append(conns[m.group(1)])
            continue
        if c.call != "sendto":
            continue
        m = WRITTEN.match(ev.args)
        if not m or m.group(1) not in conns:
            continue
        k, data, wrote = conns[m.group(1)], unescape(m.group(2)), NUMBER.match(c.result)
        if not wrote:
            continue                    # refused or not finished: tried again
        n = int(wrote.group(1))
        if k["left"]:                   # the rest of a frame
            k["left"] -= n
            unread += k["left"] < 0
            k["left"] = max(k["left"], 0)
            continue
        if not k["began"] and data == I2CP_START and n == 1:
            k["began"] = True
            continue
        if not k["began"] or len(data) < 5:
            unread += 1
            continue
        k["left"] = 5 + int.from_bytes(data[:4], "big") - n
        unread += k["left"] < 0
        k["left"] = max(k["left"], 0)
        if data[4] == HOST_LOOKUP:
            k["lookups"] += 1
        elif data[4] in SENDS:
            k["sends"] += 1
            k["ok"] &= k["lookups"] > 0
    return [(k["lookups"], k["sends"], k["ok"]) for k in order], unread


def classify_router(ln, own_port, peers, profile):
    if ln.call == "io_uring_setup":
        return "violation:io_uring"
    if ln.call in SPAWN:
        return "spawn"
    if ln.call == "execve":
        return f"violation:execve {ln.args[:80]}"
    own = {profile + "/router/i2cp.sock", profile + "/router/ctl.sock"}
    return e9.classify_stand(ln.ev, own_port, peers, own)


def classify_program(ln, socket):
    """The class of a call of `inim` or `inim-mcp`: threads, and the socket of
    its inimd."""
    c, ev = ln.call, ln.ev
    if c in SPAWN:
        return "thread" if "CLONE_THREAD" in ln.args else f"violation:{c} {ln.args[:80]}"
    if ev is None:
        return f"violation:{c} {ln.args[:80]}"
    if c == "socket":
        m = e9.SOCKET_ARGS.match(ev.args)
        fam = m.group(1) if m else ev.args[:40]
        return "socket_unix" if fam == "AF_UNIX" else f"violation:socket {fam}"
    if c == "connect":
        there = [(a[0], a[1]) for a in ev.addrs]
        return "to_inimd" if there == [("AF_UNIX", socket)] else f"violation:connect {there}"
    if c in ("bind", "listen", "accept", "accept4") or ev.addrs or not ev.fd_kind.startswith("UNIX"):
        return f"violation:{c} {ev.fd_kind} {ev.addrs}"
    return "unix_data"


def classify_starter(ln, ours):
    """The class of a call of the program of the guide: it starts `inim`."""
    if ln.call in SPAWN:
        return "spawn"
    m = EXEC_PATH.match(ln.args) if ln.call == "execve" else None
    return "starts_inim" if m and m.group(1) in ours else f"violation:{ln.call} {ln.args[:80]}"


def audit_programs(traces, program, inim, mcp):
    """traces: [(trace name, lines, the socket of its inimd)]. Whether the
    rules hold, facts, samples of violations."""
    count, samples, kinds = {}, [], {program: "program", inim: "inim", mcp: "inim-mcp"}
    runs = {k: 0 for k in kinds.values()}
    whole = silent = unknown = 0
    for tname, lines, socket in traces:
        st, groups = {}, {}
        calls = read(lines, st)
        whole += st["lines"] == st["calls"] + st["joined"] + st["rseq"] + st["other"] and st["calls"] > 0
        pr = Programs(calls)
        for c in calls:
            begun = c.call == "execve" and c.result.startswith("0")
            # the call that starts a program is its parent's
            path, run = pr.at(c.tid, c.n - 1 if begun else c.n)
            if path is None and begun and c.tid == pr.first:
                continue                    # the tracer starting it
            groups.setdefault((path, run), []).append(c)
        # also those that made no other call that is recorded
        for tid, ex in pr.execs.items():
            for n, path in ex:
                groups.setdefault((path, (tid, n)), [])
        for (path, _), cs in groups.items():
            kind = kinds.get(path)
            if kind is None:
                unknown += 1
                samples.append(f"{tname}: another program {path} | {cs[0].raw[:200] if cs else ''}")
                continue
            runs[kind] += 1
            of = [classify_starter(c, (inim,)) if kind == "program" else classify_program(c, socket) for c in cs]
            silent += ("starts_inim" if kind == "program" else "to_inimd") not in of
            for c, k in zip(cs, of):
                if k.startswith("violation:"):
                    samples.append(f"{tname}: {kind}: {k[10:]} | {c.raw[:220]}")
                    k = "violations"
                count[k] = count.get(k, 0) + 1
    bad = count.pop("violations", 0)
    ok = (not bad and not unknown and not silent and whole == len(traces) and all(runs.values()))
    facts = (f"{len(traces)} traces, read to the end {whole}: {' '.join(f'{k}={n}' for k, n in runs.items())} "
             f"other programs {unknown}, violations={bad}, without a word to inimd {silent}; "
             f"{' '.join(f'{k}={v}' for k, v in sorted(count.items()))}")
    return ok, facts, samples


def tcp_listeners(calls):
    out = set()
    for c in calls:
        if c.call == "listen" and c.ev.fd_kind == "TCP" and not c.ev.failed:
            m = re.search(r":(\d+)$", c.ev.fd_info)
            if m:
                out.add(int(m.group(1)))
    return out


def audit(profiles, router, inimd, stand_ports):
    """profiles: [(name, profile dir, [(trace name, lines)])]. Facts, samples
    of violations, and per rule whether it holds."""
    runs, samples, accounts, others = [], [], [], []
    unknown = 0
    for name, profile, traces in profiles:
        for tname, lines in traces:
            st = {}
            calls = read(lines, st)
            accounts.append((tname, st))
            pr = Programs(calls)
            # also one that makes no network call and leaves no other line
            others += [f"{tname}: another program {path}" for ex in pr.execs.values()
                       for _, path in ex if path not in (router, inimd)]
            groups = {}
            for c in calls:
                path, run = pr.at(c.tid, c.n)
                # the call that starts a program is its parent's
                if c.call == "execve" and c.result.startswith("0"):
                    path, run = pr.at(c.tid, c.n - 1)
                    if path is None and c.tid == pr.first:
                        continue            # the tracer starting inimd
                if path is None:
                    unknown += 1
                    samples.append(f"{tname}: program unknown | {c.raw[:200]}")
                    continue
                groups.setdefault((path, run), []).append(c)
            for (path, run), cs in groups.items():
                runs.append({"name": name, "profile": profile, "trace": tname, "path": path, "calls": cs,
                             "ports": tcp_listeners(cs)})
    routers = [r for r in runs if r["path"] == router]
    inimds = [r for r in runs if r["path"] == inimd]
    samples += others
    i2cp, unread = [], 0
    for r in inimds:
        o, u = i2cp_order(r["calls"], r["profile"])
        i2cp += [(r["trace"],) + x for x in o]
        unread += u
    count = {"inimd": {}, "router": {}}
    for r in runs:
        if r["path"] == router:
            own = next(iter(r["ports"]), -1)
            peers = set(stand_ports)
            for x in routers:
                if x["name"] != r["name"]:
                    peers |= x["ports"]
            kind = "router"
        elif r["path"] == inimd:
            kind = "inimd"
        else:
            continue
        for c in r["calls"]:
            k = (classify_router(c, own, peers, r["profile"]) if kind == "router"
                 else classify_inimd(c, r["profile"], router))
            if k.startswith("violation:"):
                if len(samples) < 40:
                    samples.append(f"{r['trace']}: {kind}: {k[10:]} | {c.raw[:220]}")
                k = "violations"
            count[kind][k] = count[kind].get(k, 0) + 1
    return {"accounts": accounts, "unknown": unknown, "inimds": inimds, "routers": routers, "others": others,
            "count": count, "samples": samples, "i2cp": i2cp, "unread": unread}


def stores(path):
    """What was stored at a floodfill, by kind, from its debug log."""
    out = {}
    with open(path, "rb") as f:
        for raw in f:
            m = re.search(rb"NetDb: Store request: (RouterInfo|LeaseSet2 of type \d+|LeaseSet) ", raw)
            if m:
                k = m.group(1).decode()
                out[k] = out.get(k, 0) + 1
    return out


def rows(res, floodfills, want):
    """The five rows from the audit: (row, ok, facts). want: {name: (inimd
    runs, router runs[, connections with datagrams at least])} the test made."""
    used_at_least = {n: w[-1] for n, w in want.items()}
    want = {n: w[:2] for n, w in want.items()}
    c = res["count"]
    out = []
    acc_ok = all(s["lines"] == s["calls"] + s["joined"] + s["rseq"] + s["other"] and s["calls"] > 0
                 for _, s in res["accounts"])
    got = {n: (sum(1 for r in res["inimds"] if r["name"] == n), sum(1 for r in res["routers"] if r["name"] == n))
           for n in want}
    facts = " ".join(f"{t}: lines={s['lines']} calls={s['calls']} joined={s['joined']} unresumed={s['unresumed']} "
                     f"threads={s['rseq']} other={s['other']};" for t, s in res["accounts"])
    out.append(("WA1", acc_ok and got == want and not res["others"] and res["unknown"] == 0,
                f"programs {' '.join(f'{n}: inimd {i} router {r};' for n, (i, r) in sorted(got.items()))} "
                f"other programs {len(res['others'])}, calls of no known program {res['unknown']}; {facts}"))

    def show(d):
        return " ".join(f"{k}={v}" for k, v in sorted(d.items()))
    i, r = c["inimd"], c["router"]
    out.append(("WA2", i.get("violations", 0) == 0 and i.get("router_connect", 0) > 0 and i.get("unix_data", 0) > 0
                and i.get("exec_router", 0) == sum(x[1] for x in want.values()),
                f"inimd: violations={i.get('violations', 0)} {show({k: v for k, v in i.items() if k != 'violations'})}"))
    one = all(len(x["ports"]) == 1 for x in res["routers"])
    out.append(("WA3", r.get("violations", 0) == 0 and one and r.get("link_out", 0) > 0 and r.get("send_link", 0) > 0,
                f"routers: violations={r.get('violations', 0)} one_listener_each={one} "
                f"{show({k: v for k, v in r.items() if k != 'violations'})}"))
    enc = "LeaseSet2 of type 5"
    bad = sum(v for f in floodfills for k, v in f.items() if k.startswith("LeaseSet") and k != enc)
    out.append(("WA4", bad == 0 and len(floodfills) >= 1 and all(f.get(enc, 0) > 0 for f in floodfills),
                "floodfills: " + "; ".join(show({k.replace(" ", "_"): v for k, v in f.items()}) for f in floodfills)
                + f"; LeaseSets not encrypted {bad}"))
    used = [x for x in res["i2cp"] if x[2] > 0]
    late = [x for x in used if not x[3]]
    # every run of a router has at least one connection a datagram went out on,
    # if the test does not say that some ran for too short a time
    per = {n: sum(1 for x in used if x[0].startswith(n + ".")) for n in want}
    out.append(("WA5", not late and res["unread"] == 0 and all(per[n] >= used_at_least[n] for n in want),
                f"I2CP connections {len(res['i2cp'])}, with datagrams {len(used)} "
                f"({' '.join(f'{n} {k}' for n, k in sorted(per.items()))}); lookups {sum(x[1] for x in res['i2cp'])}, "
                f"datagrams {sum(x[2] for x in res['i2cp'])}; first datagram before a lookup on {len(late)}; "
                f"writes not read {res['unread']}"))
    return out


# ---- selftest ----------------------------------------------------------------

R, D, P = "/opt/i2pd", "/opt/inimd", "/p/alice"


def T(n, tid, text):
    return f"{tid} 10:00:{n // 10:02d}.{n % 10:06d} {text}"


def good():
    """A small trace of inimd (thread 10, threads 11, 12) and its router (20,
    thread 21): the child writes before the parent's vfork returns."""
    s = [
        (10, f'execve("{D}", [""...], 0x7ff /* 5 vars */) = 0'),
        (10, "rseq(0x7f1, 0x20, 0, 0x53053053) = 0"),
        (10, "clone3({flags=CLONE_VM|CLONE_THREAD, exit_signal=0}, 88) = 11"),
        (11, "rseq(0x7f2, 0x20, 0, 0x53053053) = 0"),
        (11, "socket(AF_UNIX, SOCK_STREAM|SOCK_CLOEXEC, 0) = 5<UNIX-STREAM:[100]>"),
        (11, f'bind(5<UNIX-STREAM:[100]>, {{sa_family=AF_UNIX, sun_path="{P}/inimd.sock"}}, 24) = 0'),
        (11, f'listen(5<UNIX-STREAM:[100,"{P}/inimd.sock"]>, -1) = 0'),
        (11, f'accept4(5<UNIX-STREAM:[100,"{P}/inimd.sock"]>, NULL, NULL, SOCK_CLOEXEC) = 6<UNIX-STREAM:[101->99,"{P}/inimd.sock"]>'),
        (11, "clone3({flags=CLONE_VM|CLONE_VFORK, exit_signal=SIGCHLD}, 88 <unfinished ...>"),
        (20, f'execve("{R}", [""...], 0x7ff /* 0 vars */) = 0'),
        (11, "<... clone3 resumed>) = 20"),
        (20, "clone3({flags=CLONE_VM|CLONE_THREAD, exit_signal=0}, 88) = 21"),
        (21, "rseq(0x7f3, 0x20, 0, 0x53053053) = 0"),
        (21, "socket(AF_INET, SOCK_STREAM, IPPROTO_TCP) = 13<TCP:[200]>"),
        (21, 'bind(13<TCP:[200]>, {sa_family=AF_INET, sin_port=htons(14995), sin_addr=inet_addr("0.0.0.0")}, 16) = 0'),
        (21, "listen(13<TCP:[0.0.0.0:14995]>, 4096) = 0"),
        (21, f'bind(20<UNIX-STREAM:[201]>, {{sa_family=AF_UNIX, sun_path="{P}/router/i2cp.sock"}}, 24) = 0'),
        (21, "socket(AF_INET, SOCK_STREAM, IPPROTO_TCP) = 14<TCP:[202]>"),
        (21, 'connect(14<TCP:[202]>, {sa_family=AF_INET, sin_port=htons(20111), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)'),
        (21, "sendmsg(14<TCP:[127.0.0.1:5000->127.0.0.1:20111]>, {msg_name=NULL, msg_iov=[...]}, MSG_NOSIGNAL) = 64"),
        (10, "clone3({flags=CLONE_VM|CLONE_THREAD, exit_signal=0}, 88) = 12"),
        (12, "socket(AF_UNIX, SOCK_STREAM|SOCK_CLOEXEC, 0) = 7<UNIX-STREAM:[110]>"),
        (12, f'connect(7<UNIX-STREAM:[110]>, {{sa_family=AF_UNIX, sun_path="{P}/router/i2cp.sock"}}, 24) = 0'),
        (12, 'sendto(7<UNIX-STREAM:[110]>, "*", 1, MSG_NOSIGNAL, NULL, 0) = 1'),
        (12, 'sendto(7<UNIX-STREAM:[110->111]>, "\\0\\0\\0\\10 "..., 13, MSG_NOSIGNAL, NULL, 0) = 13'),
        (12, 'sendto(7<UNIX-STREAM:[110->111]>, "\\0\\0\\0T&"..., 89, MSG_NOSIGNAL, NULL, 0) = 89'),
        (12, 'sendto(7<UNIX-STREAM:[110->111]>, "\\0\\0\\5\\334\\5"..., 1505, MSG_NOSIGNAL, NULL, 0) = 1000'),
        (12, 'sendto(7<UNIX-STREAM:[110->111]>, "abcde"..., 505, MSG_NOSIGNAL, NULL, 0) = 505'),
        (12, "exit(0) = ?"),
        (10, "+++ exited with 0 +++"),
    ]
    return s


def run_self(extra=(), at=None, drop=None):
    s = good()
    if drop is not None:
        s = [x for i, x in enumerate(s) if i != drop]
    for e in extra:
        s.insert(len(s) if at is None else at, e)
    lines = [T(i, tid, text) for i, (tid, text) in enumerate(s)]
    res = audit([("alice", P, [("alice.1", lines)])], R, D, {20111, 20112})
    ff = [{"RouterInfo": 3, "LeaseSet2 of type 5": 2}]
    return res, {r: (ok, f) for r, ok, f in rows(res, ff, {"alice": (1, 1)})}


def programs_self(extra=(), drop=None, only=None):
    """A program (30) that starts `inim` (31, thread 32), and `inim-mcp` (41,
    thread 42), each in a trace of its own. extra: more calls at the end; drop:
    a thread and how its call begins that is left out."""
    program, inim, mcp, sock = "/usr/bin/python3", "/opt/inim", "/opt/inim-mcp", P + "/inimd.sock"

    def talks(tid, path):
        return [(tid, f'execve("{path}", [""...], 0x7ff /* 2 vars */) = 0'),
                (tid, "rseq(0x7f1, 0x20, 0, 0x53053053) = 0"),
                (tid, "socket(AF_UNIX, SOCK_STREAM|SOCK_CLOEXEC, 0) = 3<UNIX-STREAM:[800]>"),
                (tid, f'connect(3<UNIX-STREAM:[800]>, {{sa_family=AF_UNIX, sun_path="{sock}"}}, 24) = 0'),
                (tid, "clone3({flags=CLONE_VM|CLONE_THREAD, exit_signal=0}, 88) = " + str(tid + 1)),
                (tid + 1, "rseq(0x7f2, 0x20, 0, 0x53053053) = 0"),
                (tid + 1, 'sendto(3<UNIX-STREAM:[800->801]>, "{\\"jso"..., 90, MSG_NOSIGNAL, NULL, 0) = 90')]
    first = [(30, f'execve("{program}", [""...], 0x7ff /* 2 vars */) = 0'),
             (30, "rseq(0x7f1, 0x20, 0, 0x53053053) = 0"),
             (30, "vfork( <unfinished ...>")] + talks(31, inim) + [(30, "<... vfork resumed>) = 31")]
    traces = []
    for name, calls in (("alice.bot.1", first), ("bob.mcp.1", talks(41, mcp))):
        if only and only not in calls[0][1]:
            continue
        tids = {tid for tid, _ in calls}
        calls = [c for c in calls if drop is None or c[0] != drop[0] or not c[1].startswith(drop[1])]
        calls += [e for e in extra if e[0] in tids or name == "alice.bot.1" and e[0] >= 70]
        traces.append((name, [T(i, tid, text) for i, (tid, text) in enumerate(calls)], sock))
    return audit_programs(traces, program, inim, mcp)


def selftest():
    n = bad = 0

    def check(what, ok, more=""):
        nonlocal n, bad
        n += 1
        if not ok:
            bad += 1
            print(f"FAIL: {what} {more}")

    res, r = run_self()
    for k in ("WA1", "WA2", "WA3", "WA4", "WA5"):
        check(f"good trace {k}", r[k][0], f"{r[k][1]} {res['samples']}")
    check("good trace: no sample", not res["samples"], str(res["samples"]))
    # what one call more makes of it: (row that must fail, thread, call)
    faults = [
        ("WA2", 11, 'socket(AF_INET, SOCK_STREAM|SOCK_CLOEXEC, IPPROTO_TCP) = 9<TCP:[300]>'),
        ("WA2", 11, 'socket(AF_INET6, SOCK_DGRAM|SOCK_CLOEXEC, IPPROTO_UDP) = 9<UDPv6:[300]>'),
        ("WA2", 12, 'socket(AF_NETLINK, SOCK_RAW|SOCK_CLOEXEC, NETLINK_ROUTE) = 9<NETLINK:[300]>'),
        ("WA2", 11, 'socket(AF_INET, SOCK_DGRAM, IPPROTO_IP) = -1 EACCES (Permission denied)'),
        ("WA2", 11, 'connect(9<TCP:[300]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("198.18.0.1")}, 16) = -1 ENETUNREACH (Network is unreachable)'),
        ("WA2", 11, 'connect(9<UNIX-STREAM:[300]>, {sa_family=AF_UNIX, sun_path="/var/run/nscd/socket"}, 110) = -1 ENOENT (No such file or directory)'),
        ("WA2", 11, 'connect(9<UNIX-STREAM:[300]>, {sa_family=AF_UNIX, sun_path="/p/bob/router/i2cp.sock"}, 24) = 0'),
        ("WA2", 11, 'bind(9<UNIX-STREAM:[300]>, {sa_family=AF_UNIX, sun_path="/p/alice/other.sock"}, 24) = 0'),
        ("WA2", 11, 'sendto(9<UDP:[300]>, ""..., 40, 0, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.53")}, 16) = 40'),
        ("WA2", 11, 'sendmsg(9<TCP:[10.0.0.1:5->10.0.0.2:443]>, {msg_name=NULL}, 0) = 1'),
        ("WA2", 10, 'io_uring_setup(256, {flags=0}) = 9'),
        ("WA2", 11, 'execve("/usr/bin/curl", [""...], 0x7ff /* 5 vars */) = -1 ENOENT (No such file or directory)'),
        ("WA3", 21, 'connect(15<TCP:[400]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("198.18.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)'),
        ("WA3", 21, 'sendto(15<UDP:[400]>, ""..., 40, 0, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.53")}, 16) = 40'),
        ("WA3", 20, 'io_uring_setup(256, {flags=0}) = 15'),
        ("WA3", 21, 'listen(15<TCP:[0.0.0.0:7656]>, 4096) = 0'),
        ("WA3", 21, 'connect(15<UNIX-STREAM:[400]>, {sa_family=AF_UNIX, sun_path="/p/alice/inimd.sock"}, 24) = 0'),
        ("WA1", 77, 'socket(AF_UNIX, SOCK_STREAM, 0) = 5<UNIX-STREAM:[500]>'),
    ]
    for row, tid, call in faults:
        res, r = run_self([(tid, call)])
        check(f"{row} must fail on {tid} {call[:60]}", not r[row][0], r[row][1])
        others = [k for k in r if k != row and not r[k][0]]
        check(f"only {row} fails on {call[:60]}", not others, str(others))
        check(f"a sample is shown for {call[:60]}", bool(res["samples"]))
    # another program, started by inimd: its execve is a violation of inimd,
    # its own calls are nobody's we know
    res, r = run_self([(11, "vfork() = 30"), (30, 'execve("/bin/sh", [""...], 0x7ff /* 5 vars */) = 0'),
                       (30, "socket(AF_INET, SOCK_STREAM, IPPROTO_TCP) = 3<TCP:[600]>")])
    check("another program", not r["WA1"][0] and not r["WA2"][0], f"{r['WA1']} {r['WA2']}")
    res, r = run_self([(11, "vfork() = 30"), (30, 'execve("/bin/true", [""...], 0x7ff /* 5 vars */) = 0')])
    check("another program without a network call", not r["WA1"][0] and not r["WA2"][0], f"{r['WA1']} {r['WA2']}")
    # a thread number used again by another process after the first ended
    res, r = run_self([(10, "clone3({flags=CLONE_VM|CLONE_THREAD, exit_signal=0}, 88) = 21"),
                       (21, 'connect(16<TCP:[700]>, {sa_family=AF_INET, sin_port=htons(20111), sin_addr=inet_addr("127.0.0.1")}, 16) = 0')])
    check("a number used again belongs to its new parent", not r["WA2"][0] and r["WA3"][0], f"{r['WA2']} {r['WA3']}")
    # a call cut off at the end counts with its arguments
    res, r = run_self([(11, 'connect(9<TCP:[300]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("198.18.0.1")}, 16 <unfinished ...>')])
    check("a call that never returned", not r["WA2"][0], r["WA2"][1])
    # a datagram on a new connection before any lookup; a write that is no frame
    fresh = [(12, f'connect(8<UNIX-STREAM:[120]>, {{sa_family=AF_UNIX, sun_path="{P}/router/i2cp.sock"}}, 24) = 0'),
             (12, 'sendto(8<UNIX-STREAM:[120->121]>, "*", 1, MSG_NOSIGNAL, NULL, 0) = 1')]
    lookup = (12, 'sendto(8<UNIX-STREAM:[120->121]>, "\\0\\0\\0T&"..., 89, MSG_NOSIGNAL, NULL, 0) = 89')
    send = (12, 'sendto(8<UNIX-STREAM:[120->121]>, "\\0\\0\\0\\12\\5"..., 15, MSG_NOSIGNAL, NULL, 0) = 15')
    for what, more, ok in (("a datagram before the lookup", [send, lookup], False),
                           ("a datagram after the lookup", [lookup, send], True),
                           ("a connection without datagrams", [lookup], True),
                           ("a write that is no frame", [lookup, (12, send[1].replace("= 15", "= 16"))], False),
                           ("a write that never returned", [lookup, (12, send[1].split(") =")[0] + " <unfinished ...>")], True)):
        res, r = run_self(fresh + more)
        check(what, r["WA5"][0] == ok and all(r[k][0] for k in r if k != "WA5"), str(r["WA5"]))
    # two routers that take one port at the same moment: both may bind, one listens
    res, r = run_self([(21, "listen(13<TCP:[0.0.0.0:14995]>, 4096) = -1 EADDRINUSE (Address already in use)")], at=15, drop=15)
    check("a listener that is none", not r["WA3"][0], r["WA3"][1])
    # a trace without the router's traffic, an empty one: nothing shown is no pass
    res, r = run_self(drop=18)
    check("no link: WA3 fails", not r["WA3"][0], r["WA3"][1])
    res, r = run_self(drop=9)
    check("no router: WA1 fails", not r["WA1"][0], r["WA1"][1])
    empty = audit([("alice", P, [("alice.1", [])])], R, D, {20111})
    er = {x: ok for x, ok, _ in rows(empty, [], {"alice": (1, 1)})}
    check("an empty trace: every row fails", not any(er.values()), str(er))
    ok_res, _ = run_self()
    for ff in ([{"RouterInfo": 1}], [{"LeaseSet2 of type 5": 1, "LeaseSet2 of type 3": 1}],
               [{"LeaseSet2 of type 5": 1, "LeaseSet": 1}], [{"LeaseSet2 of type 5": 1}, {}]):
        check(f"WA4 must fail on {ff}", not {x: ok for x, ok, _ in rows(ok_res, ff, {"alice": (1, 1)})}["WA4"])
    # WA5 with fewer connections than routers, if the test says so
    res, _ = run_self()
    ff = [{"RouterInfo": 3, "LeaseSet2 of type 5": 2}]
    for w, ok in (((1, 1), True), ((1, 1, 1), True), ((1, 1, 2), False)):
        check(f"WA5 with {w}", {x: ok for x, ok, _ in rows(res, ff, {"alice": w})}["WA5"] == ok)

    # the programs of an agent
    ok, facts, samples = programs_self()
    check("good programs", ok and not samples, f"{facts} {samples}")
    faults = [
        ("inim", 31, 'socket(AF_INET, SOCK_STREAM|SOCK_CLOEXEC, IPPROTO_TCP) = 4<TCP:[900]>'),
        ("inim", 31, 'connect(3<UNIX-STREAM:[800]>, {sa_family=AF_UNIX, sun_path="/p/bob/inimd.sock"}, 24) = 0'),
        ("inim", 31, 'connect(3<UNIX-STREAM:[800]>, {sa_family=AF_UNIX, sun_path="/p/alice/router/i2cp.sock"}, 24) = 0'),
        ("inim", 31, 'connect(4<TCP:[900]>, {sa_family=AF_INET, sin_port=htons(80), sin_addr=inet_addr("127.0.0.1")}, 16) = 0'),
        ("inim", 31, 'bind(3<UNIX-STREAM:[800]>, {sa_family=AF_UNIX, sun_path="/p/alice/inimd.sock"}, 24) = 0'),
        ("inim", 31, 'listen(3<UNIX-STREAM:[800]>, 128) = 0'),
        ("inim", 31, 'sendto(3<UDP:[900]>, "x"..., 40, 0, NULL, 0) = 40'),
        ("inim", 31, 'io_uring_setup(256, {flags=0}) = 9'),
        ("inim", 31, 'vfork() = 77'),
        ("inim", 31, 'execve("/bin/sh", [""...], 0x7ff /* 5 vars */) = -1 ENOENT (No such file or directory)'),
        ("inim-mcp", 41, 'socket(AF_INET6, SOCK_DGRAM|SOCK_CLOEXEC, IPPROTO_UDP) = 9<UDPv6:[900]>'),
        ("program", 30, 'socket(AF_UNIX, SOCK_STREAM|SOCK_CLOEXEC, 0) = 5<UNIX-STREAM:[900]>'),
        ("program", 30, 'execve("/usr/bin/curl", [""...], 0x7ff /* 5 vars */) = -1 ENOENT (No such file or directory)'),
    ]
    for kind, tid, call in faults:
        ok, facts, samples = programs_self([(tid, call)])
        check(f"{kind} must not {call[:70]}", not ok and len(samples) == 1 and f": {kind}: " in samples[0],
              f"{facts} {samples}")
    ok, facts, samples = programs_self([(31, "vfork() = 77"), (77, 'execve("/bin/sh", [""...], 0x7ff /* 5 vars */) = 0')])
    check("inim starts a program", not ok and any("another program /bin/sh" in x for x in samples), f"{facts} {samples}")
    for what, drop in (("inim never spoke to inimd", (31, "connect(")), ("inim-mcp never did", (41, "connect(")),
                       ("the program started nothing", (31, "execve("))):
        ok, facts, samples = programs_self(drop=drop)
        check(what, not ok, facts)
    ok, facts, samples = programs_self(only="inim-mcp")
    check("no trace of the program of the guide", not ok, facts)
    ok, facts, samples = audit_programs([], "/usr/bin/python3", "/opt/inim", "/opt/inim-mcp")
    check("no trace at all", not ok, facts)
    print(f"wp6-audit selftest: {'all checks passed' if not bad else f'{bad} FAILED'} ({n} checks)")
    return 1 if bad else 0


def main(argv):
    if argv[1:] == ["selftest"]:
        return selftest()
    if len(argv) < 2 or argv[1] != "stand":
        print(__doc__)
        return 2
    opt, floodfills, people = {}, [], []
    it = iter(argv[2:])
    for a in it:
        if a == "--floodfill":
            floodfills.append(next(it))
        elif a.startswith("--"):
            opt[a[2:]] = next(it)
        else:
            people.append(a.split("=", 2))
    profiles, want, sockets = [], {}, {}
    for name, profile, *spec in people:
        sockets[name] = profile + "/inimd.sock"
        if not spec:
            continue
        files, _, n = spec[0].partition(":")
        want[name] = tuple(int(x) for x in n.split("/"))
        profiles.append((name, profile, [(os.path.basename(p), open(p, errors="replace")) for p in files.split(",")]))
    res = audit(profiles, opt["router"], opt["inimd"], {int(p) for p in opt["stand-ports"].split(",")})
    out = [(f"WP6 {row}", ok, facts) for row, ok, facts in rows(res, [stores(f) for f in floodfills], want)]
    samples = res["samples"][:40]
    if "programs" in opt:
        traces = []
        for f in sorted(os.listdir(opt["programs"])):
            name, which = (f.split(".") + [""])[:2]
            if f.endswith(".strace") and which != "inimd":
                traces.append((f, open(os.path.join(opt["programs"], f), errors="replace"), sockets.get(name)))
        ok, facts, more = audit_programs(traces, opt["program"], opt["inim"], opt["inim-mcp"])
        out.append(("programs", ok, facts))
        samples += more[:40]
        said = "; ".join(f"{row.split()[-1]} {'PASS' if ok else 'FAIL'} {facts}" for row, ok, facts in out)
        out = [(opt["row"], all(ok for _, ok, _ in out), said)]
    with open(opt["out"], "a") as f:
        for row, ok, facts in out:
            line = f"{row} {'PASS' if ok else 'FAIL'} {facts}"
            print(line)
            f.write(line + "\n")
    for s in samples:
        print(f"wp6_violation {s}")
    return 0 if all(ok for _, ok, _ in out) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
