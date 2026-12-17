#!/usr/bin/env python3
"""E-9 traffic audit: classifies the network system calls of a router, as
strace recorded them (docs/plans/e9-traffic-audit.md, e9-test-matrix.md).

strace runs as e1-stand.sh starts it (E1_STRACE_DIR):
    strace -f -qq -tt -yy -s 0 --seccomp-bpf -e signal=none
           -e trace=socket,connect,bind,listen,accept,accept4,sendto,sendmsg,sendmmsg
so every line is '<pid> <HH:MM:SS.us> <call>(<args>) = <result>', file
descriptors carry their socket ('19<TCP:[127.0.0.1:43210->127.0.0.1:20111]>')
and addresses are decoded ('{sa_family=AF_INET, sin_port=htons(20111),
sin_addr=inet_addr("127.0.0.1")}'). -s 0: no payload bytes in the record.

Every call that names or uses a network address is put in one class. A call
that fails still counts: the audit is about what the router tries to reach.

usage:
  e9-audit.py stand <strace file> <own NTCP2 port> <peer ports, comma> <own Unix socket, comma>
      prints one line 'e9_net calls=N <class>=n ... violations=n', up to 10
      'e9_net_violation <line>' samples and the line accounting
      'e9_lines lines=N calls=N split=N unresumed=N skipped=N'; exit 0
  e9-audit.py selftest
      the rules against built-in lines (positive cases and one mutation per
      rule); 'e9-audit selftest: all checks passed (N checks)', exit 1 on a failure
stdlib only.
"""
import re
import sys

LINE = re.compile(r"^(\d+)\s+(\d\d:\d\d:\d\d\.\d+)\s+(.*)$")
CALL = re.compile(r"^([a-z0-9_]+)\((.*)\)\s+=\s+(.*)$")
UNFINISHED = re.compile(r"^([a-z0-9_]+)\((.*)\s+<unfinished \.\.\.>$")
RESUMED = re.compile(r"^<\.\.\. ([a-z0-9_]+) resumed>(.*)\)\s+=\s+(.*)$")
FD = re.compile(r"^(\d+)<([A-Za-z0-9-]+):\[(.*?)\]>")
INET = re.compile(r'sa_family=AF_INET, sin_port=htons\((\d+)\), sin_addr=inet_addr\("([0-9.]+)"\)')
INET6 = re.compile(r'sa_family=AF_INET6, sin6_port=htons\((\d+)\).*?inet_pton\(AF_INET6, "([^"]*)"')
UNIX = re.compile(r'sa_family=AF_UNIX, sun_path=(@?"[^"]*")')
FAMILY = re.compile(r"sa_family=(AF_[A-Z0-9]+)")
ENDPOINTS = re.compile(r"^([0-9.]+|\[[0-9a-f:.]+\]):(\d+)->([0-9.]+|\[[0-9a-f:.]+\]):(\d+)$")
SOCKET_ARGS = re.compile(r"^(AF_[A-Z0-9]+),\s*([A-Z_|0-9]+)")

NETWORK_CALLS = {"socket", "connect", "bind", "listen", "accept", "accept4", "sendto", "sendmsg", "sendmmsg"}


class Event:
    __slots__ = ("pid", "time", "call", "args", "result", "fd_kind", "fd_info", "addrs", "failed", "raw")

    def __init__(self, pid, time_, call, args, result, raw):
        self.pid, self.time, self.call, self.args, self.result, self.raw = pid, time_, call, args, result, raw
        m = FD.match(args)
        self.fd_kind, self.fd_info = (m.group(2), m.group(3)) if m else ("", "")
        self.failed = result.startswith("-1")
        self.addrs = []   # (family, host or path, port or None) of every address in the arguments
        for m in INET.finditer(args):
            self.addrs.append(("AF_INET", m.group(2), int(m.group(1))))
        for m in INET6.finditer(args):
            self.addrs.append(("AF_INET6", m.group(2), int(m.group(1))))
        for m in UNIX.finditer(args):
            self.addrs.append(("AF_UNIX", m.group(1).strip('"').replace('@"', "@"), None))
        named = {a[0] for a in self.addrs}
        for m in FAMILY.finditer(args):
            if m.group(1) not in named and m.group(1) not in ("AF_INET", "AF_INET6", "AF_UNIX"):
                self.addrs.append((m.group(1), "", None))


def parse(lines, stats=None):
    """Events of strace lines; an '<unfinished ...>' call is joined with its
    '<... resumed>' line of the same pid. A call that is never resumed (the
    process ended in it) is still an event, with its arguments up to the cut
    and result '?': the audit is about what the router tries to reach. Lines
    that are not calls (exit, signal) are skipped. stats, if given, gets the
    accounting: lines = calls + split + skipped (split: joined pairs, each
    two lines for one call; unresumed: calls never resumed, among calls)."""
    st = stats if stats is not None else {}
    for k in ("lines", "calls", "split", "unresumed", "skipped"):
        st[k] = 0
    pending = {}
    for raw in lines:
        raw = raw.rstrip("\n")
        st["lines"] += 1
        m = LINE.match(raw)
        if not m:
            st["skipped"] += 1
            continue
        pid, t, rest = m.group(1), m.group(2), m.group(3)
        u = UNFINISHED.match(rest)
        if u:
            if pid in pending:   # one thread has one call at a time; audit the older one anyway
                call, args, t0, raw0 = pending.pop(pid)
                st["calls"] += 1
                st["unresumed"] += 1
                yield Event(pid, t0, call, args, "?", raw0)
            pending[pid] = (u.group(1), u.group(2), t, raw)
            continue
        r = RESUMED.match(rest)
        if r:
            if pid in pending and pending[pid][0] == r.group(1):
                call, args, t0, _ = pending.pop(pid)
                st["calls"] += 1
                st["split"] += 1
                yield Event(pid, t0, call, args + r.group(2), r.group(3), raw)
            else:
                st["skipped"] += 1
            continue
        c = CALL.match(rest)
        if c and c.group(1) in NETWORK_CALLS:
            st["calls"] += 1
            yield Event(pid, t, c.group(1), c.group(2), c.group(3), raw)
        else:
            st["skipped"] += 1
    for pid, (call, args, t0, raw0) in pending.items():
        st["calls"] += 1
        st["unresumed"] += 1
        yield Event(pid, t0, call, args, "?", raw0)


def endpoints(info):
    """(local host, local port, remote host, remote port) of a connected TCP/UDP fd, or None"""
    m = ENDPOINTS.match(info)
    return (m.group(1), int(m.group(2)), m.group(3), int(m.group(4))) if m else None


def classify_stand(ev, own_port, peer_ports, own_unix):
    """class of one event of a stand router (fork or stock) -- 'violation:<why>'
    for anything that is not a link to a stand router, its own listener, its
    own I2CP / control socket or a kernel query (netlink)"""
    c = ev.call
    loopback = ("127.0.0.1",)
    if c == "socket":
        m = SOCKET_ARGS.match(ev.args)
        fam, typ = (m.group(1), m.group(2)) if m else ("?", "?")
        if fam in ("AF_INET", "AF_INET6"):
            return f"socket_{fam[3:].lower()}_{'stream' if 'SOCK_STREAM' in typ else 'dgram' if 'SOCK_DGRAM' in typ else 'other'}"
        if fam in ("AF_UNIX", "AF_NETLINK"):
            return f"socket_{fam[3:].lower()}"
        return f"violation:socket {fam} {typ}"
    if c in ("connect", "bind", "sendto", "sendmsg", "sendmmsg") and ev.addrs:
        for fam, host, port in ev.addrs:
            if fam == "AF_NETLINK":
                continue
            if fam == "AF_UNSPEC":
                continue
            if fam == "AF_UNIX":
                if host in own_unix:
                    continue
                return f"violation:{c} unix {host}"
            if fam == "AF_INET":
                if c == "bind":
                    if port == own_port and host in ("0.0.0.0", "127.0.0.1"):
                        continue
                    return f"violation:bind {host}:{port}"
                if host in loopback and port in peer_ports:
                    continue
                return f"violation:{c} {host}:{port}"
            return f"violation:{c} {fam} {host}:{port}"
        fams = {a[0] for a in ev.addrs}
        if fams <= {"AF_NETLINK", "AF_UNSPEC"}:
            return "netlink" if "AF_NETLINK" in fams else "unspec"
        if c == "connect":
            return "link_out" if "AF_INET" in fams else "unix_own"
        if c == "bind":
            return "listener" if "AF_INET" in fams else "unix_own"
        return "send_link" if "AF_INET" in fams else "unix_own"
    if c in ("listen", "sendto", "sendmsg", "sendmmsg", "connect", "bind"):
        k, info = ev.fd_kind, ev.fd_info
        if k.startswith("UNIX"):
            # a listener names its path; an accepted or connected Unix stream
            # has inode numbers only -- the router opens none but its own
            if '"' in info:
                path = info.split('"')[1]
                return "unix_own" if path in own_unix else f"violation:{c} unix {path}"
            return "unix_own"
        if k == "NETLINK" or k.startswith("NETLINK"):
            return "netlink"
        if k in ("TCP", "UDP", "TCPv6", "UDPv6", "UDPLITE"):
            ep = endpoints(info)
            if c == "listen":
                m = re.match(r"^([0-9.]+):(\d+)$", info)
                if m and int(m.group(2)) == own_port:
                    return "listener"
                return f"violation:listen {k} {info}"
            if ep is None:
                return f"violation:{c} {k} unconnected {info}"
            lh, lp, rh, rp = ep
            if k == "TCP" and lp == own_port and lh in loopback:
                return "send_link"          # an inbound link on the own NTCP2 port
            if k == "TCP" and rh in loopback and rp in peer_ports:
                return "send_link"
            return f"violation:{c} {k} {info}"
        return f"violation:{c} fd {k} {info}"
    if c in ("accept", "accept4"):
        m = FD.match(ev.result)
        if ev.failed:
            return "accept_none"
        if m and m.group(2).startswith("UNIX"):
            return "unix_own"
        if m and m.group(2) == "TCP":
            ep = endpoints(m.group(3))
            if ep and ep[1] == own_port and ep[0] in loopback:
                return "link_in"
            return f"violation:accept {m.group(3)}"
        return f"violation:accept {ev.result}"
    return f"violation:{c} unclassified"


def audit_stand(lines, own_port, peer_ports, own_unix, stats=None):
    counts, samples, n = {}, [], 0
    for ev in parse(lines, stats):
        n += 1
        k = classify_stand(ev, own_port, peer_ports, own_unix)
        if k.startswith("violation:"):
            counts["violations"] = counts.get("violations", 0) + 1
            if len(samples) < 10:
                samples.append(f"{k[10:]} | {ev.raw[:240]}")
        else:
            counts[k] = counts.get(k, 0) + 1
    return n, counts, samples


SELFTEST_STAND = [
    # (expected class, line) -- own port 20113, peers 20111 20112 20114, own sockets /s/srv-i2cp.sock /s/srv-ctl.sock
    ("socket_inet_stream", '9 10:00:00.000001 socket(AF_INET, SOCK_STREAM, IPPROTO_TCP) = 19<TCP:[19356]>'),
    ("listener", '9 10:00:00.000002 bind(19<TCP:[19356]>, {sa_family=AF_INET, sin_port=htons(20113), sin_addr=inet_addr("0.0.0.0")}, 16) = 0'),
    ("listener", '9 10:00:00.000003 listen(19<TCP:[0.0.0.0:20113]>, 4096) = 0'),
    ("link_out", '9 10:00:00.000004 connect(20<TCP:[19400]>, {sa_family=AF_INET, sin_port=htons(20111), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 EINPROGRESS (Operation now in progress)'),
    ("send_link", '9 10:00:00.000005 sendmsg(20<TCP:[127.0.0.1:43210->127.0.0.1:20111]>, {msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base=""..., iov_len=64}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, MSG_NOSIGNAL) = 64'),
    ("link_in", '9 10:00:00.000006 accept4(19<TCP:[0.0.0.0:20113]>, NULL, NULL, SOCK_CLOEXEC) = 21<TCP:[127.0.0.1:20113->127.0.0.1:51000]>'),
    ("send_link", '9 10:00:00.000007 sendmsg(21<TCP:[127.0.0.1:20113->127.0.0.1:51000]>, {msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base=""..., iov_len=64}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, MSG_NOSIGNAL) = 64'),
    ("unix_own", '9 10:00:00.000008 bind(27<UNIX-STREAM:[19370]>, {sa_family=AF_UNIX, sun_path="/s/srv-i2cp.sock"}, 20) = 0'),
    ("unix_own", '9 10:00:00.000009 listen(27<UNIX-STREAM:[19370,"/s/srv-i2cp.sock"]>, 4096) = 0'),
    ("unix_own", '9 10:00:00.000010 connect(28<UNIX-STREAM:[19371]>, {sa_family=AF_UNIX, sun_path="/s/srv-ctl.sock"}, 19) = -1 ECONNREFUSED (Connection refused)'),
    ("unix_own", '9 10:00:00.000011 sendmsg(29<UNIX-STREAM:[19380->19381]>, {msg_name=NULL, msg_namelen=0, msg_iov=[{iov_base=""..., iov_len=12}], msg_iovlen=1, msg_controllen=0, msg_flags=0}, MSG_NOSIGNAL) = 12'),
    ("socket_netlink", '9 10:00:00.000012 socket(AF_NETLINK, SOCK_RAW|SOCK_CLOEXEC, NETLINK_ROUTE) = 30<NETLINK:[19390]>'),
    ("netlink", '9 10:00:00.000013 bind(30<NETLINK:[19390]>, {sa_family=AF_NETLINK, nl_pid=0, nl_groups=00000000}, 12) = 0'),
    ("netlink", '9 10:00:00.000014 sendto(30<NETLINK:[ROUTE:9]>, ""..., 20, 0, {sa_family=AF_NETLINK, nl_pid=0, nl_groups=00000000}, 12) = 20'),
    ("accept_none", '9 10:00:00.000015 accept4(19<TCP:[0.0.0.0:20113]>, NULL, NULL, SOCK_CLOEXEC) = -1 EAGAIN (Resource temporarily unavailable)'),
    ("link_out", '9 10:00:00.000016 connect(22<TCP:[19500]>, {sa_family=AF_INET, sin_port=htons(20114), sin_addr=inet_addr("127.0.0.1")}, 16 <unfinished ...>'),
    # mutations: each must be a violation
    ("violation", '9 10:00:01.000001 connect(23<TCP:[19600]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("198.18.0.1")}, 16) = -1 ENETUNREACH (Network is unreachable)'),
    ("violation", '9 10:00:01.000002 connect(23<TCP:[19600]>, {sa_family=AF_INET, sin_port=htons(20999), sin_addr=inet_addr("127.0.0.1")}, 16) = -1 ECONNREFUSED (Connection refused)'),
    ("violation", '9 10:00:01.000003 sendto(24<UDP:[19700]>, ""..., 40, 0, {sa_family=AF_INET, sin_port=htons(53), sin_addr=inet_addr("127.0.0.53")}, 16) = 40'),
    ("violation", '9 10:00:01.000004 sendmmsg(24<UDP:[19700]>, [{msg_hdr={msg_name={sa_family=AF_INET, sin_port=htons(123), sin_addr=inet_addr("162.159.200.1")}, msg_namelen=16}}], 1, 0) = 1'),
    ("violation", '9 10:00:01.000005 connect(25<UNIX-STREAM:[19800]>, {sa_family=AF_UNIX, sun_path="/var/run/nscd/socket"}, 110) = -1 ENOENT (No such file or directory)'),
    ("violation", '9 10:00:01.000006 bind(26<TCP:[19900]>, {sa_family=AF_INET, sin_port=htons(4444), sin_addr=inet_addr("127.0.0.1")}, 16) = 0'),
    ("violation", '9 10:00:01.000007 sendmsg(27<TCP:[127.0.0.1:40000->10.0.0.5:20111]>, {msg_name=NULL, msg_namelen=0, msg_iov=[], msg_iovlen=0, msg_controllen=0, msg_flags=0}, 0) = 0'),
    ("violation", '9 10:00:01.000008 socket(AF_PACKET, SOCK_RAW, 768) = 28<PACKET:[20000]>'),
    ("violation", '9 10:00:01.000009 connect(29<TCPv6:[20100]>, {sa_family=AF_INET6, sin6_port=htons(20111), sin6_flowinfo=htonl(0), inet_pton(AF_INET6, "::1", &sin6_addr), sin6_scope_id=0}, 28) = -1 ECONNREFUSED (Connection refused)'),
    ("violation", '9 10:00:01.000010 listen(30<TCP:[127.0.0.1:7654]>, 4096) = 0'),
    ("violation", '9 10:00:01.000011 accept4(31<TCP:[127.0.0.1:7654]>, NULL, NULL, SOCK_CLOEXEC) = 32<TCP:[127.0.0.1:7654->127.0.0.1:40001]>'),
    ("violation", '9 10:00:01.000012 sendmsg(33<UDP:[20200]>, {msg_name=NULL, msg_namelen=0, msg_iov=[], msg_iovlen=0, msg_controllen=0, msg_flags=0}, 0) = 0'),
]


def selftest():
    checks = failures = 0
    own_unix = {"/s/srv-i2cp.sock", "/s/srv-ctl.sock"}
    # the unfinished connect is completed by a resumed line in the same pid
    lines = [x[1] for x in SELFTEST_STAND]
    lines.insert(16, '9 10:00:00.000017 <... connect resumed>) = -1 EINPROGRESS (Operation now in progress)')
    events = list(parse(lines))
    checks += 1
    if len(events) != len(SELFTEST_STAND):
        failures += 1
        print(f"FAIL: parse: {len(events)} events of {len(SELFTEST_STAND)} lines (one unfinished/resumed pair)")
    for (want, line), ev in zip(SELFTEST_STAND, events):
        got = classify_stand(ev, 20113, {20111, 20112, 20114}, own_unix)
        ok = got.startswith("violation") if want == "violation" else got == want
        checks += 1
        if not ok:
            failures += 1
            print(f"FAIL: want {want}, got {got}: {line[:120]}")
    st = {}
    n, counts, samples = audit_stand(lines, 20113, {20111, 20112, 20114}, own_unix, st)
    checks += 1
    nviol = sum(1 for w, _ in SELFTEST_STAND if w == "violation")
    if counts.get("violations") != nviol or len(samples) != min(10, nviol):
        failures += 1
        print(f"FAIL: audit_stand counted {counts.get('violations')} violations, want {nviol}")
    # line accounting: every line is a call, half of a joined pair, or skipped
    checks += 1
    if not (st["lines"] == len(lines) == st["calls"] + st["split"] + st["skipped"]
            and st["split"] == 1 and st["unresumed"] == 0 and st["skipped"] == 0 and st["calls"] == n):
        failures += 1
        print(f"FAIL: line accounting {st} for {len(lines)} lines, {n} events")
    # a call never resumed (the process ended in it) is audited by its
    # arguments: an outside connect cut off at the end is a violation, and a
    # resumed line of another call does not hide it
    cut = ['9 10:00:02.000001 connect(40<TCP:[21000]>, {sa_family=AF_INET, sin_port=htons(443), sin_addr=inet_addr("198.18.0.2")}, 16 <unfinished ...>',
           '9 10:00:02.000002 <... sendmsg resumed>) = 64',
           '7 10:00:02.000003 exit_group(0) = ?']
    st = {}
    n, counts, samples = audit_stand(cut, 20113, {20111, 20112, 20114}, own_unix, st)
    checks += 1
    if not (n == 1 and counts.get("violations") == 1 and st["unresumed"] == 1 and st["skipped"] == 2
            and st["lines"] == st["calls"] + st["split"] + st["skipped"]):
        failures += 1
        print(f"FAIL: unresumed call: {n} events, {counts}, {st}")
    if failures:
        print(f"e9-audit selftest: {failures} of {checks} checks FAILED")
        return 1
    print(f"e9-audit selftest: all checks passed ({checks} checks)")
    return 0


def main(argv):
    if len(argv) >= 2 and argv[1] == "selftest":
        return selftest()
    if len(argv) == 6 and argv[1] == "stand":
        path, own, peers, unix = argv[2], int(argv[3]), {int(x) for x in argv[4].split(",") if x}, set(argv[5].split(","))
        stats = {}
        try:
            with open(path, errors="replace") as f:
                n, counts, samples = audit_stand(f, own, peers, unix, stats)
        except OSError:
            print("e9_net calls=0 missing=True violations=0")
            return 0
        counts.setdefault("violations", 0)
        print("e9_net calls=%d %s" % (n, " ".join(f"{k}={v}" for k, v in sorted(counts.items()))))
        for s in samples:
            print(f"e9_net_violation {s}")
        print("e9_lines " + " ".join(f"{k}={stats[k]}" for k in ("lines", "calls", "split", "unresumed", "skipped")))
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
