#!/usr/bin/env python3
"""E-9 part B, cold start (docs/plans/e9-traffic-audit.md, e9-test-matrix.md
rows B1-B6): what a router of the fork tries to reach with its default
configuration, before it knows any router.

The router starts with an empty data dir and the defaults -- only I2CP and the
control channel get their socket paths (INIM needs them; F-8 refuses I2CP
without one) and the log level is 'info' -- in a network namespace of its own
that has nothing but loopback. A resolver on 127.0.0.1:53 inside the
namespace (the namespace's resolv.conf and nsswitch.conf point at it) answers
every A query with an address of its own from 198.18.0.0/15 (RFC 2544, never
routed) and records the name; AAAA queries get no address. The router runs
under strace (network system calls) until its reseed has given up and its
I2CP socket answers, then stops.

Checks (each prints OK/FAIL):
  B1  the namespace has only loopback; an outside address is unreachable
  B2  the router started, tried to reseed (log) and opened I2CP after it
  B3  every name it resolved is the host of one of its reseed URLs; >= 1 name
  B4  every TCP connect went to an address the resolver gave for a reseed
      host, on that URL's port; >= 1 such connect
  B5  no other network address: no UDP but the DNS queries to the
      namespace's resolver, no IPv6 address, no Unix socket but its own two
      and the C library's attempt to ask nscd (absent) before DNS
  B6  the reseed URL list the router used is its built-in default (from
      'i2pd --help' of the same binary)

Must run as root in new network and mount namespaces:
  sudo unshare --net --mount -- python3 -I e9-coldstart.py --i2pd ./i2pd --build regular [--uid U --gid G]
--uid/--gid: owner of the files left behind (the CI runner's user).
Prints 'e9-coldstart (BUILD): all checks passed (N checks)' or the failures;
exit 1 on any failure. stdlib only.
"""
import argparse
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import importlib.util  # noqa: E402

_spec = importlib.util.spec_from_file_location("e9_audit", os.path.join(os.path.dirname(os.path.abspath(__file__)), "e9-audit.py"))
e9_audit = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(e9_audit)

STRACE_CALLS = "socket,connect,bind,listen,accept,accept4,sendto,sendmsg,sendmmsg"
# glibc's resolver asks the name service cache daemon first (absent here:
# ENOENT); a local socket of the C library, not traffic
NSCD = ("/var/run/nscd/socket", "/run/nscd/socket")
BUDGET = 330          # s: reseed gives up after 180 s (RESEED_GIVEUP_TIMEOUT) + one 30 s wait, then I2CP
AFTER_I2CP = 20       # s: watched after I2CP answers

checks = 0
failures = 0


def ok(cond, cid, what):
    global checks, failures
    checks += 1
    print(f"{'OK' if cond else 'FAIL'}: {cid} {what}")
    if not cond:
        failures += 1
    return cond


def lo_up():
    """bring the namespace's loopback up (SIOCGIFFLAGS / SIOCSIFFLAGS, IFF_UP)"""
    import fcntl
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        ifr = struct.pack("16sH14s", b"lo", 0, b"")
        flags = struct.unpack("16sH14s", fcntl.ioctl(s, 0x8913, ifr))[1]
        fcntl.ioctl(s, 0x8914, struct.pack("16sH14s", b"lo", flags | 1, b""))
    finally:
        s.close()


def interfaces():
    with open("/proc/net/dev") as f:
        return [ln.split(":")[0].strip() for ln in f.readlines()[2:] if ":" in ln]


def outside_unreachable():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.settimeout(3)
    try:
        s.connect(("192.0.2.1", 443))   # TEST-NET-1: never answers anyway
        return False
    except OSError as e:
        return e.errno in (101, 113)    # ENETUNREACH, EHOSTUNREACH
    finally:
        s.close()


class Resolver(threading.Thread):
    """DNS on 127.0.0.1:53/udp: A -> a 198.18.x.y address per name, AAAA and
    every other type -> no answer; every question recorded"""

    def __init__(self):
        super().__init__(daemon=True)
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", 53))
        self.sock.settimeout(0.5)
        self.names = {}       # name -> address given
        self.questions = []   # (name, qtype)
        self.stop = False

    def addr(self, name):
        if name not in self.names:
            i = len(self.names) + 1
            self.names[name] = f"198.18.{i // 250}.{i % 250 + 1}"
        return self.names[name]

    def run(self):
        while not self.stop:
            try:
                q, peer = self.sock.recvfrom(2048)
            except socket.timeout:
                continue
            except OSError:
                return
            try:
                qid, flags, qd = struct.unpack(">HHH", q[:6])
                o, labels = 12, []
                while q[o]:
                    labels.append(q[o + 1:o + 1 + q[o]].decode("ascii", "replace"))
                    o += 1 + q[o]
                o += 1
                qtype = struct.unpack(">H", q[o:o + 2])[0]
                question = q[12:o + 4]
            except (struct.error, IndexError):
                continue
            name = ".".join(labels).lower()
            self.questions.append((name, qtype))
            if qtype == 1:
                a = self.addr(name)
                answer = b"\xc0\x0c" + struct.pack(">HHIH", 1, 1, 1, 4) + socket.inet_aton(a)
                resp = struct.pack(">HHHHHH", qid, 0x8180, 1, 1, 0, 0) + question + answer
            else:
                resp = struct.pack(">HHHHHH", qid, 0x8180, 1, 0, 0, 0) + question
            try:
                self.sock.sendto(resp, peer)
            except OSError:
                pass


def default_reseed_urls(i2pd):
    """the reseed.urls default printed by 'i2pd --help' of this binary"""
    out = subprocess.run([i2pd, "--help"], capture_output=True, text=True, timeout=30).stdout
    m = re.search(r"--reseed\.urls arg \(=([^)\s]*)\)", out)
    return [u for u in (m.group(1).split(",") if m else []) if u]


def url_host_port(u):
    m = re.match(r"^https://([^/:]+)(?::(\d+))?/", u)
    return (m.group(1).lower(), int(m.group(2) or 443)) if m else (None, None)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--i2pd", required=True)
    ap.add_argument("--build", required=True, choices=["regular", "hooks"])
    ap.add_argument("--uid", type=int, default=None)
    ap.add_argument("--gid", type=int, default=None)
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    i2pd = os.path.abspath(a.i2pd)
    if os.geteuid() != 0:
        print("FAIL: B1 must run as root inside 'unshare --net --mount' (see the usage)")
        print(f"e9-coldstart ({a.build}): 1 of 1 checks FAILED")
        return 1

    # ---- B1: the namespace ----
    lo_up()
    ifs = interfaces()
    ok(ifs == ["lo"], "B1", f"network namespace with loopback only (interfaces: {','.join(ifs)})")
    ok(outside_unreachable(), "B1", "an outside address is unreachable from the namespace")

    work = tempfile.mkdtemp(prefix="e9cold.", dir="/tmp")
    etc = os.path.join(work, "etc")
    os.makedirs(etc)
    with open(os.path.join(etc, "resolv.conf"), "w") as f:
        f.write("nameserver 127.0.0.1\noptions timeout:1 attempts:1\n")
    with open(os.path.join(etc, "nsswitch.conf"), "w") as f:
        f.write("hosts: files dns\n")
    for fn in ("resolv.conf", "nsswitch.conf"):
        subprocess.run(["mount", "--bind", os.path.join(etc, fn), f"/etc/{fn}"], check=True)
    res = Resolver()
    res.start()

    data = os.path.join(work, "data")
    os.makedirs(data)
    i2cp, ctl = os.path.join(work, "i2cp.sock"), os.path.join(work, "ctl.sock")
    conf = os.path.join(work, "i2pd.conf")
    with open(conf, "w") as f:
        f.write(f"loglevel = info\ni2cp.enabled = true\ni2cp.unixsocket = {i2cp}\n"
                f"inim.control.unixsocket = {ctl}\n")
    trace = os.path.join(work, "router.strace")
    log = open(os.path.join(work, "router.log"), "w")
    t0 = time.time()
    proc = subprocess.Popen(["strace", "-f", "-qq", "-tt", "-yy", "-s", "0", "--seccomp-bpf", "-e", "signal=none",
                             "-e", f"trace={STRACE_CALLS}", "-o", trace, "--",
                             i2pd, f"--conf={conf}", f"--datadir={data}"], stdout=log, stderr=subprocess.STDOUT)
    i2cp_at = None
    while time.time() < t0 + BUDGET and proc.poll() is None:
        if os.path.exists(i2cp):
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                s.connect(i2cp)
                i2cp_at = time.time() - t0
                break
            except OSError:
                pass
            finally:
                s.close()
        time.sleep(1)
    if i2cp_at is not None:
        time.sleep(AFTER_I2CP)
    # the router is strace's child: signal it, strace ends with it
    kids = subprocess.run(["pgrep", "-P", str(proc.pid)], capture_output=True, text=True).stdout.split()
    for k in kids:
        try:
            os.kill(int(k), 15)
        except OSError:
            pass
    try:
        proc.wait(timeout=60)
    except subprocess.TimeoutExpired:
        for k in kids:
            try:
                os.kill(int(k), 9)
            except OSError:
                pass
        proc.kill()
        proc.wait()
    log.close()
    res.stop = True
    res.join(timeout=2)
    with open(os.path.join(work, "router.log"), errors="replace") as f:
        logtext = f.read()

    # ---- B2 ----
    tried = "Reseed: Failed to reseed from servers" in logtext
    ok(tried and i2cp_at is not None, "B2",
       f"router started offline, tried to reseed ({logtext.count('Reseed: Failed to reseed from servers')} "
       f"failure lines), I2CP answered after {i2cp_at:.0f} s" if i2cp_at is not None
       else f"router: reseed tried={tried}, I2CP did not answer within {BUDGET} s")

    # ---- B6, B3 ----
    urls = default_reseed_urls(i2pd)
    hosts = {}
    for u in urls:
        h, port = url_host_port(u)
        if h:
            hosts[h] = port
    ok(len(hosts) >= 5 and len(hosts) == len(urls), "B6",
       f"the binary's default reseed.urls: {len(urls)} https URLs, {len(hosts)} hosts")
    names = sorted({n for n, _ in res.questions})
    other = [n for n in names if n not in hosts]
    ok(names and not other, "B3", f"{len(names)} names resolved ({len(res.questions)} questions), all reseed hosts"
       if names and not other else f"names: {','.join(names) or 'none'}; not reseed hosts: {','.join(other) or '-'}")

    # ---- B4, B5 ----
    with open(trace, errors="replace") as f:
        events = list(e9_audit.parse(f))
    by_addr = {v: k for k, v in res.names.items()}
    reseed_connects, dns, bad, counts = 0, 0, [], {}

    def note(k):
        counts[k] = counts.get(k, 0) + 1

    for ev in events:
        if ev.call == "socket":
            note("socket")
            m = e9_audit.SOCKET_ARGS.match(ev.args)
            fam = m.group(1) if m else "?"
            if fam not in ("AF_INET", "AF_INET6", "AF_UNIX", "AF_NETLINK"):
                bad.append(f"socket {fam} | {ev.raw[:200]}")
            continue
        if ev.call in ("listen", "accept", "accept4"):
            note(ev.call)
            continue
        addrs = [x for x in ev.addrs if x[0] not in ("AF_NETLINK", "AF_UNSPEC")]
        if not addrs:
            k = ev.fd_kind
            if ev.call in ("sendto", "sendmsg", "sendmmsg") and k in ("UDP", "TCP", "UDPv6", "TCPv6"):
                ep = e9_audit.endpoints(ev.fd_info)
                if ep and ep[2] == "127.0.0.1" and ep[3] == 53:
                    dns += 1
                elif ep and k == "TCP" and ep[2] in by_addr:
                    note("send_reseed")
                else:
                    bad.append(f"{ev.call} {k} {ev.fd_info} | {ev.raw[:200]}")
            else:
                note("local")
            continue
        for fam, host, port in addrs:
            if fam == "AF_UNIX":
                if host in (i2cp, ctl):
                    note("unix_own")
                elif host in NSCD and ev.call == "connect":
                    note("resolver_nscd")
                else:
                    bad.append(f"{ev.call} unix {host} | {ev.raw[:200]}")
            elif fam == "AF_INET" and ev.call == "bind":
                note("bind")             # listeners and local ports: not traffic
            elif fam == "AF_INET" and host == "127.0.0.1" and port == 53:
                dns += 1
            elif fam == "AF_INET" and ev.call == "connect" and host in by_addr:
                if hosts.get(by_addr[host]) == port:
                    reseed_connects += 1
                else:
                    bad.append(f"connect inet {by_addr[host]}={host}:{port}, not the URL's port | {ev.raw[:200]}")
            elif fam == "AF_INET" and ev.call in ("sendto", "sendmsg", "sendmmsg") and host in by_addr:
                bad.append(f"{ev.call} {by_addr[host]}={host}:{port} | {ev.raw[:200]}")
            elif ev.call == "connect":
                bad.append(f"connect inet {fam} {host}:{port} | {ev.raw[:200]}")
            else:
                bad.append(f"{ev.call} {fam} {host}:{port} | {ev.raw[:200]}")
    ok(reseed_connects >= 1 and not any(b.startswith("connect inet") for b in bad), "B4",
       f"{reseed_connects} TCP connects, each to a reseed host's address on its URL's port")
    ok(not bad and dns >= 1, "B5", f"no other address: {dns} DNS sends to the namespace's resolver, "
       f"{len(events)} network calls ({', '.join(f'{k}={v}' for k, v in sorted(counts.items()))})"
       if not bad else f"{len(bad)} calls to other addresses")
    for b in bad[:10]:
        print(f"  other: {b}")

    if not a.keep:
        for fn in ("resolv.conf", "nsswitch.conf"):
            subprocess.run(["umount", f"/etc/{fn}"], check=False)
        shutil.rmtree(work, ignore_errors=True)
    elif a.uid is not None:
        subprocess.run(["chown", "-R", f"{a.uid}:{a.gid if a.gid is not None else a.uid}", work], check=False)
        print(f"kept: {work}")
    if failures:
        print(f"e9-coldstart ({a.build}): {failures} of {checks} checks FAILED")
        return 1
    print(f"e9-coldstart ({a.build}): all checks passed ({checks} checks)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
