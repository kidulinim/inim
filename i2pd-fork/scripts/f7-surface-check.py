#!/usr/bin/env python3
"""INIM fork F-7 runtime check (docs/plans/f7-test-matrix.md, rows A, B, C)
and the F-8 start refusals of patch 0015 (docs/plans/f8-test-matrix.md, rows D).

Starts the router binary offline -- netid 77, loopback only, no reseed, no
peers -- and checks which surfaces it opens:

  A  default start: listening sockets of the process (from /proc, no ss
     needed), I2CP and the control channel answer, log and data dir show no
     proxy, SAM, BOB, web console, I2PControl or address book, and the
     shutdown stops no local destination (there is no shared one);
  B  every option that asks for a stripped surface stops the router with a
     non-zero exit before NetDB starts, and names the option;
  C  tunnels.conf: refused / ignored in regular builds; in test-hook builds
     only server tunnels are created;
  D  (F-8, patch 0015) I2CP or the control channel that cannot start stops
     the router: before NetDB for the listen policy and the socket paths,
     right after the client context for the rest; nothing of another process
     is deleted; stale sockets are still replaced.

usage: f7-surface-check.py --i2pd PATH --build regular|hooks [--keep]
Prints OK/FAIL lines and finally
  f7-surface-check (BUILD): all checks passed (N checks)
Exit 1 on any failure. stdlib only; nothing leaves 127.0.0.1.
"""
import argparse
import os
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import inimctl  # noqa: E402  (control-channel client, F-8)

STRIPPED_BOOL = ["httpproxy.enabled", "socksproxy.enabled", "sam.enabled", "bob.enabled",
                 "http.enabled", "i2pcontrol.enabled", "upnp.enabled", "addressbook.enabled"]
# stock i2pd ports of the stripped surfaces (HTTP proxy, SOCKS, SAM, BOB, web
# console, I2PControl, I2CP over TCP)
STOCK_PORTS = [4444, 4447, 7656, 2827, 7070, 7650, 7654]
NEVER_IN_LOG = ["Clients: Starting HTTP Proxy", "Clients: Starting SOCKS Proxy",
                "Clients: Starting SAM bridge", "Clients: Starting BOB",
                "Daemon: Starting Webconsole", "Daemon: Starting I2PControl",
                "Addressbook:", "SharedLocalDestination", "Stopping UDP Tunnels"]
B32 = "ukeu3k5oycgaauneqgtnvselmt4yemvoilkln7jpvamvfx7dnkdq.b32.i2p"

checks = 0
failures = 0


def ok(cond, cid, what):
    global checks, failures
    checks += 1
    if cond:
        print(f"OK: {cid} {what}")
    else:
        failures += 1
        print(f"FAIL: {cid} {what}")
    return cond


def free_port():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


class Router:
    """One offline router in its own short temp dir (Unix socket paths < 108)."""

    def __init__(self, i2pd, tag, extra_conf="", extra_args=(), keep=False, i2cp=None, ctl=None, prepare=None):
        """i2cp / ctl: socket path, "" to leave the option out, None for the default;
        prepare(self): called after the paths are set, before the router starts"""
        self.dir = tempfile.mkdtemp(prefix=f"f7{tag}.", dir="/tmp")
        self.tag = tag
        self.keep = keep
        self.port = free_port()
        self.i2cp = os.path.join(self.dir, "i2cp.sock") if i2cp is None else i2cp
        self.ctl = os.path.join(self.dir, "ctl.sock") if ctl is None else ctl
        self.log = os.path.join(self.dir, "i2pd.log")
        self.datadir = os.path.join(self.dir, "data")
        os.makedirs(self.datadir)
        conf = os.path.join(self.dir, "i2pd.conf")
        with open(conf, "w") as f:
            f.write(f"""log = file
logfile = {self.log}
loglevel = debug
netid = 77
host = 127.0.0.1
port = {self.port}
ipv4 = true
ipv6 = false
nat = false
reservedrange = false
reseed.urls =
reseed.yggurls =
reseed.threshold = 0
ntcp2.enabled = true
ssu2.enabled = false
i2cp.enabled = true
{f"i2cp.unixsocket = {self.i2cp}" if self.i2cp else ""}
{f"inim.control.unixsocket = {self.ctl}" if self.ctl else ""}
{extra_conf}""")
        if prepare:
            prepare(self)
        self.out = open(os.path.join(self.dir, "stdout"), "w")
        self.proc = subprocess.Popen([i2pd, f"--conf={conf}", f"--datadir={self.datadir}", *extra_args],
                                     stdout=self.out, stderr=subprocess.STDOUT)

    def wait_ready(self, budget=40):
        end = time.time() + budget
        while time.time() < end:
            if self.proc.poll() is not None:
                return False
            if os.path.exists(self.i2cp) and os.path.exists(self.ctl):
                time.sleep(3)  # anything started after the client context would show by now
                return self.proc.poll() is None
            time.sleep(0.3)
        return False

    def wait_exit(self, budget=20):
        try:
            return self.proc.wait(timeout=budget)
        except subprocess.TimeoutExpired:
            return None

    def stop(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            if self.wait_exit(30) is None:
                self.proc.kill()
                self.proc.wait()
        self.out.close()

    def text(self, which="log"):
        path = self.log if which == "log" else os.path.join(self.dir, "stdout")
        try:
            with open(path, errors="replace") as f:
                return f.read()
        except OSError:
            return ""

    def sockets(self):
        """(tcp listening ports, udp bound ports, unix listening paths) of the process"""
        pid = self.proc.pid
        inodes = set()
        for fd in os.listdir(f"/proc/{pid}/fd"):
            try:
                t = os.readlink(f"/proc/{pid}/fd/{fd}")
            except OSError:
                continue
            if t.startswith("socket:["):
                inodes.add(t[8:-1])
        tcp, udp, unix = set(), set(), set()
        for proto in ("tcp", "tcp6", "udp", "udp6"):
            try:
                with open(f"/proc/{pid}/net/{proto}") as f:
                    lines = f.readlines()[1:]
            except OSError:
                continue  # no IPv6 in this kernel
            for line in lines:
                fl = line.split()
                if fl[9] not in inodes:
                    continue
                port = int(fl[1].split(":")[1], 16)
                if proto.startswith("tcp") and fl[3] == "0A":
                    tcp.add(port)
                elif proto.startswith("udp"):
                    udp.add(port)
        with open(f"/proc/{pid}/net/unix") as f:
            for line in f.readlines()[1:]:
                fl = line.split()
                if fl[6] in inodes and len(fl) > 7 and int(fl[3], 16) & 0x10000:
                    unix.add(fl[7])
        return tcp, udp, unix

    def cleanup(self):
        if not self.keep:
            shutil.rmtree(self.dir, ignore_errors=True)


def i2cp_getdate(path):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(10)
    s.connect(path)
    s.sendall(bytes([0x2a]) + struct.pack(">IB", 7, 32) + bytes([6]) + b"0.9.66")
    hdr = b""
    while len(hdr) < 5:
        chunk = s.recv(5 - len(hdr))
        if not chunk:
            break
        hdr += chunk
    s.close()
    return len(hdr) == 5 and hdr[4] == 33


def tunnels_conf(ports):
    return f"""[f7srv]
type = server
host = 127.0.0.1
port = 65535
keys = f7srv.dat

[f7cli]
type = client
address = 127.0.0.1
port = {ports[0]}
destination = {B32}
keys = f7cli.dat

[f7socks]
type = socks
address = 127.0.0.1
port = {ports[1]}

[f7http]
type = httpproxy
address = 127.0.0.1
port = {ports[2]}

[f7udp]
type = udpclient
address = 127.0.0.1
port = {ports[3]}
destination = {B32}

[f7torrents]
type = torrents
torrentsdir = /tmp/f7-no-such-dir
rpcport = {ports[4]}
rpcaddress = 127.0.0.1

[f7shared]
type = server
host = 127.0.0.1
port = 65534
keys = shareddest
"""


def check_default(i2pd, build, keep):
    r = Router(i2pd, "a", keep=keep)
    try:
        ok(r.wait_ready(), "A1", "router started offline, I2CP and control sockets created")
        if r.proc.poll() is None:
            tcp, udp, unix = r.sockets()
            print(f"  sockets: tcp={sorted(tcp)} udp={sorted(udp)} unix={sorted(unix)}")
            ok(tcp == {r.port}, "A2", f"TCP listening only on the NTCP2 port {r.port}")
            ok(not udp, "A2", "no UDP socket (SSU2 off, no SAM UDP, no UPnP)")
            ok(unix == {r.i2cp, r.ctl}, "A2", "Unix listeners are exactly I2CP and the control channel")
            ok(not (tcp & set(STOCK_PORTS)), "A3", f"none of the stock surface ports {STOCK_PORTS} listening")
            ok(i2cp_getdate(r.i2cp), "A4", "I2CP answers GetDate with SetDate on the Unix socket")
            try:
                c = inimctl.CtlClient(r.ctl)
                c.hello()
                c.close()
                hello = True
            except Exception as e:  # noqa: BLE001
                print(f"  control channel: {e}")
                hello = False
            ok(hello, "A5", "control channel answers hello")
        log = r.text()
        ok("Clients: Starting I2CP on unix socket" in log, "A6", "log: I2CP started on the Unix socket")
        for m in NEVER_IN_LOG:
            ok(m not in log, "A6", f"log has no '{m}'")
        ok(not os.path.exists(os.path.join(r.datadir, "addressbook")), "A7", "no addressbook directory")
        ok(not os.path.exists(os.path.join(r.datadir, "hosts.txt")), "A7", "no hosts.txt")
        r.stop()
        log = r.text()
        a, b = log.find("Clients: Stopping Destinations"), log.find("Clients: Stopping Destinations - Clear")
        ok(a >= 0 and b > a, "A8", "clean shutdown reached 'Stopping Destinations'")
        n = log[a:b].count("Destination: Stopping destination") if a >= 0 and b > a else -1
        ok(n == 0, "A8", f"no local destination at shutdown (no shared one), found {n}")
    finally:
        r.stop()
        r.cleanup()


def check_refused(i2pd, cid, label, extra_conf="", extra_args=(), keep=False, names=()):
    r = Router(i2pd, "b", extra_conf=extra_conf, extra_args=extra_args, keep=keep)
    try:
        rc = r.wait_exit(20)
        ok(rc is not None and rc != 0, cid, f"{label}: router stops with a non-zero exit (rc={rc})")
        out, log = r.text("stdout"), r.text()
        ok("INIM fork F-7" in out and all(n in out for n in names), cid, f"{label}: stderr names {', '.join(names)}")
        ok("INIM fork F-7" in log, cid, f"{label}: log has the F-7 line")
        ok("Daemon: Starting NetDB" not in log and "Daemon: Starting Transports" not in log,
           cid, f"{label}: stopped before NetDB and transports")
    finally:
        r.stop()
        r.cleanup()


def check_tunnels(i2pd, build, keep):
    ports = [free_port() for _ in range(5)]
    if build == "regular":
        conf = tempfile.NamedTemporaryFile("w", suffix=".conf", delete=False)
        conf.write(tunnels_conf(ports))
        conf.close()
        check_refused(i2pd, "C1", "--tunconf", extra_args=(f"--tunconf={conf.name}",), keep=keep, names=("tunconf",))
        tdir = tempfile.mkdtemp(prefix="f7td.", dir="/tmp")
        check_refused(i2pd, "C2", "--tunnelsdir", extra_args=(f"--tunnelsdir={tdir}",), keep=keep, names=("tunnelsdir",))
        os.unlink(conf.name)
        shutil.rmtree(tdir, ignore_errors=True)
        # a stock tunnels.conf in the data dir is ignored, nothing opens
        r = Router(i2pd, "c", keep=keep)
        try:
            r.stop()  # restart with the file in place
            with open(os.path.join(r.datadir, "tunnels.conf"), "w") as f:
                f.write(tunnels_conf(ports))
            r2 = Router.__new__(Router)
            r2.__dict__.update(r.__dict__)
            r2.out = open(os.path.join(r.dir, "stdout"), "a")
            r2.proc = subprocess.Popen([i2pd, f"--conf={os.path.join(r.dir, 'i2pd.conf')}", f"--datadir={r.datadir}"],
                                       stdout=r2.out, stderr=subprocess.STDOUT)
            ok(r2.wait_ready(), "C3", "router with a tunnels.conf in its data dir starts")
            if r2.proc.poll() is None:
                tcp, udp, unix = r2.sockets()
                ok(tcp == {r2.port} and not udp, "C3", f"no tunnel port listening (tcp={sorted(tcp)} udp={sorted(udp)})")
            log = r2.text()
            ok("ignored, this build has no tunnels.conf" in log, "C3", "log says tunnels.conf is ignored")
            ok("server tunnels created" not in log, "C3", "no tunnel created")
            r2.stop()
        finally:
            r.stop()
            r.cleanup()
    else:
        conf = tempfile.NamedTemporaryFile("w", suffix=".conf", delete=False)
        conf.write(tunnels_conf(ports))
        conf.close()
        r = Router(i2pd, "c", extra_args=(f"--tunconf={conf.name}",), keep=keep)
        try:
            ok(r.wait_ready(), "C4", "test-hook router reads --tunconf and starts")
            if r.proc.poll() is None:
                tcp, udp, unix = r.sockets()
                ok(not (tcp & set(ports)) and not (udp & set(ports)), "C4",
                   f"no client, SOCKS, HTTP proxy, UDP tunnel or torrents RPC port listening (tcp={sorted(tcp)} udp={sorted(udp)})")
            log = r.text()
            ok("Clients: 1 I2P server tunnels created" in log, "C4", "exactly one server tunnel created")
            for name in ("f7cli", "f7socks", "f7http", "f7udp", "f7torrents"):
                ok(f"INIM fork F-7: tunnel {name} of type" in log, "C4", f"tunnel {name} refused with the F-7 line")
            ok("INIM fork F-7: tunnel f7shared in" in log, "C4", "keys = shareddest refused")
            r.stop()
            log = r.text()
            a, b = log.find("Clients: Stopping Destinations"), log.find("Clients: Stopping Destinations - Clear")
            n = log[a:b].count("Destination: Stopping destination") if a >= 0 and b > a else -1
            ok(n == 1, "C4", f"shutdown stops exactly the server tunnel's destination, found {n}")
        finally:
            r.stop()
            r.cleanup()
            os.unlink(conf.name)


def stale_socket(path):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.bind(path)
    s.close()  # the file stays, nobody listens


def check_start_refusals(i2pd, keep):
    """D rows: F-8 start errors stop the router (patch 0015)."""
    holders = []

    def regular_file(attr):
        def prep(r):
            with open(getattr(r, attr), "w") as f:
                f.write("keep me")
        return prep

    def live_socket(attr):
        def prep(r):
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            s.bind(getattr(r, attr))
            s.listen(64)  # never accepts: a full backlog would block connect()
            holders.append(s)
        return prep

    def refused(cid, label, before_netdb, check_after=None, **kw):
        r = Router(i2pd, "d", keep=keep, **kw)
        try:
            rc = r.wait_exit(40)
            ok(rc is not None and rc != 0, cid, f"{label}: router stops with a non-zero exit (rc={rc})")
            out, log = r.text("stdout"), r.text()
            ok("INIM fork F-8" in out, cid, f"{label}: stderr has the F-8 line")
            ok("INIM fork F-8" in log, cid, f"{label}: log has the F-8 line")
            started = "Daemon: Starting NetDB" in log
            if before_netdb:
                ok(not started, cid, f"{label}: stopped before NetDB")
            else:
                ok(started and "Daemon: Shutting down" in log, cid, f"{label}: stopped after the client context, with a clean shutdown")
            if check_after:
                check_after(r)
        finally:
            r.stop()
            r.cleanup()

    def file_kept(attr):
        def chk(r):
            try:
                with open(getattr(r, attr)) as f:
                    kept = f.read() == "keep me"
            except OSError:
                kept = False
            ok(kept, "D", f"the regular file at the {attr} path is untouched")
        return chk

    def holder_alive(r):
        s = holders[-1]
        path = s.getsockname()
        c = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        c.settimeout(5)
        try:
            c.connect(path)
            alive = True
        except OSError:
            alive = False
        c.close()
        ok(alive and os.path.exists(path), "D", "the other process's socket still exists and answers")
        s.close()

    refused("D1", "i2cp.enabled without i2cp.unixsocket or i2cp.tcp", True, i2cp="")
    refused("D2", "i2cp.unixsocket is a regular file", True, prepare=regular_file("i2cp"), check_after=file_kept("i2cp"))
    refused("D3", "another process listens on i2cp.unixsocket", True, prepare=live_socket("i2cp"), check_after=holder_alive)
    refused("D4", "inim.control.unixsocket is a regular file", True, prepare=regular_file("ctl"), check_after=file_kept("ctl"))
    refused("D5", "another process listens on inim.control.unixsocket", True, prepare=live_socket("ctl"), check_after=holder_alive)
    missing = "/tmp/f8-missing-dir-%d" % os.getpid()
    refused("D6", "i2cp.unixsocket in a missing directory", False, i2cp=f"{missing}/i2cp.sock")
    refused("D7", "inim.control.unixsocket in a missing directory", False, ctl=f"{missing}/ctl.sock")

    # D8: stale sockets at both paths are replaced; the router starts and both answer
    r = Router(i2pd, "d", keep=keep, prepare=lambda rr: (stale_socket(rr.i2cp), stale_socket(rr.ctl)))
    try:
        ok(r.wait_ready(), "D8", "stale sockets at both paths: router starts")
        ok(r.proc.poll() is None and i2cp_getdate(r.i2cp), "D8", "I2CP answers on the replaced socket")
    finally:
        r.stop()
        r.cleanup()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--i2pd", required=True)
    ap.add_argument("--build", required=True, choices=("regular", "hooks"))
    ap.add_argument("--keep", action="store_true", help="keep the temp dirs")
    a = ap.parse_args()
    print(f"=== f7-surface-check ({a.build}): {a.i2pd} ===")
    check_default(a.i2pd, a.build, a.keep)
    for opt in STRIPPED_BOOL:
        check_refused(a.i2pd, "B", opt, extra_conf=f"{opt} = true\n", keep=a.keep, names=(opt,))
    check_tunnels(a.i2pd, a.build, a.keep)
    check_start_refusals(a.i2pd, a.keep)
    if failures:
        print(f"f7-surface-check ({a.build}): {failures} of {checks} checks FAILED")
        sys.exit(1)
    print(f"f7-surface-check ({a.build}): all checks passed ({checks} checks)")


if __name__ == "__main__":
    main()
