#!/usr/bin/env python3
"""Stand mode hr1 (F-14, docs/plans/f14-hidden-router.md section 8): a hidden
router among floodfills and relays on loopback; row 7 is fork patch 0033
(docs/plans/leaseset-renewal.md), rows 8 and 9 are 0034 and 0035
(docs/plans/network-changed.md).

  hr1-stand.py run OUT        the mode: rows 0-9 into OUT/hr1.txt, exit 0 if all hold
  hr1-stand.py net DIR FILE   only the network, until FILE is removed (e2e tests of
                              inimd use it); DIR/ready appears when it stands,
                              DIR/reseed.zip holds its routers, DIR/floodfills.zip
                              only the floodfills

Env: I2PD (the fork's router), E1_STOCK_FF1, E1_STOCK_FF2 (stock i2pd 2.61.0 and
3.0.0.1 for two floodfills and four relays; without them the fork runs all),
HR1_MINUTES (12), HR1_PORT (20300), WDIR (default OUT/wdir, removed at the end).
"""
import base64, hashlib, os, re, shutil, signal, subprocess, sys, time, zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from inimctl import CtlClient

I2PD = os.environ.get("I2PD", "/home/i2pd-src/i2pd")
STOCK = [os.environ.get(k) for k in ("E1_STOCK_FF1", "E1_STOCK_FF2")]
MINUTES = float(os.environ.get("HR1_MINUTES", "12"))
PORT = int(os.environ.get("HR1_PORT", "20300"))
NETID = 79
SERVERS = ("pub", "r3")  # the fork's router and a stock one
FOUND_S = 15  # row 8: a destination of the hidden router is found that long after a start
MOVED_S = (5, 80)  # ... after a change, when nobody has talked with it: 5 to 60 s, and what a tunnel takes
RENEWED_S = (425, 500)  # ... and one with inim.quietMove when its next LeaseSet was due: 450 s after its
                        # newest tunnel, which is up to 20 s older than the LeaseSet; tried every 15 s
NEIGHBOURS = 7  # row 9: six at a time, one of them may be replaced
KEPT_S = 549  # floodfills drop a LeaseSet 51 s before it ends, 600 s after its newest tunnel began
FFS = ["ff0", "ff1", "ff2"]
RELAYS = [f"r{i}" for i in range(8)]
PLAIN = FFS + RELAYS
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def b64(b):
    return base64.b64encode(b, b"-~").decode()


class Net:
    def __init__(self, d):
        self.d, self.procs, self.ident = d, {}, {}

    def binary(self, n):
        if n in ("ff0", "r0", "r1"):
            return STOCK[0] or I2PD
        if n in ("ff1", "r2", "r3"):
            return STOCK[1] or I2PD
        return I2PD

    def conf(self, n, port, seed, *more):
        os.makedirs(f"{self.d}/{n}/data", exist_ok=True)
        with open(f"{self.d}/{n}/tunnels.conf", "w") as f:
            # rows 7, 8: destinations whose LeaseSets the floodfills hold
            for d in {"hid": "sl"}.get(n, "s" if n in SERVERS else ""):
                f.write(f"[{d}]\ntype = server\nhost = 127.0.0.1\nport = 9\nkeys = {d}.dat\n"
                        "inbound.length = 2\noutbound.length = 2\ninbound.quantity = 2\noutbound.quantity = 2\n"
                        + ("inim.quietMove = true\n" if d == "l" else ""))
        with open(f"{self.d}/{n}/i2pd.conf", "w") as f:
            f.write(f"""log = stdout
loglevel = debug
port = {port}
host = 127.0.0.1
netid = {NETID}
reservedrange = false
bandwidth = X
share = 100
nat = false
exploratory.inbound.length = 2
exploratory.outbound.length = 2
reseed.verify = false
reseed.urls =
reseed.zipfile = {self.d}/{seed}
{"" if n == "hid" else "persist.profiles = false"}
ntcp2.published = true
ssu2.enabled = true
ssu2.published = true
httpproxy.enabled = false
socksproxy.enabled = false
sam.enabled = false
i2cp.enabled = false
floodfill = {"true" if n in FFS else "false"}
""" + "".join(x + "\n" for x in more))

    def start(self, n):
        with open(f"{self.d}/{n}.log", "ab") as f:
            self.procs[n] = subprocess.Popen(
                [self.binary(n), f"--conf={self.d}/{n}/i2pd.conf", f"--tunconf={self.d}/{n}/tunnels.conf",
                 f"--datadir={self.d}/{n}/data"], stdout=f, stderr=f, stdin=subprocess.DEVNULL)

    def stop(self, *names):
        ps = [self.procs.pop(n) for n in names if n in self.procs]
        for p in ps:
            p.send_signal(signal.SIGTERM)
        for p in ps:
            try:
                p.wait(15)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()

    def dead(self):
        return [n for n, p in self.procs.items() if p.poll() is not None]

    def log(self, n):
        with open(f"{self.d}/{n}.log", errors="replace") as f:
            return ANSI.sub("", f.read())

    def own_ri(self, n):
        """its RouterInfo, read until it is whole: i2pd rewrites the file in place"""
        for _ in range(50):
            try:
                with open(f"{self.d}/{n}/data/router.info", "rb") as f:
                    b = f.read()
                if len(b) > 440:
                    return b
            except FileNotFoundError:
                pass
            time.sleep(0.2)
        raise SystemExit(f"[hr1] {n}: no router.info")

    def up(self):
        """identities first, then the network, floodfills before relays"""
        shutil.rmtree(self.d, ignore_errors=True)
        os.makedirs(self.d)
        for i, n in enumerate(PLAIN):
            self.conf(n, PORT + i, "reseed.zip")
            self.start(n)
        time.sleep(5)
        for n in PLAIN:
            self.ident[n] = hash_of(self.own_ri(n))
        self.stop(*PLAIN)
        for n in PLAIN:
            os.remove(f"{self.d}/{n}.log")
        self.zip("reseed.zip", PLAIN)
        self.zip("floodfills.zip", FFS)
        for n in FFS:
            self.start(n)
            time.sleep(1.5)
        for n in RELAYS:
            self.start(n)
            time.sleep(0.4)
        time.sleep(40)

    def zip(self, name, routers):
        with zipfile.ZipFile(f"{self.d}/{name}", "w") as z:
            for n in routers:
                z.writestr(f"{n}.router.info", self.own_ri(n))


class Copies:
    """RouterInfos of routers the network did not have before, as others hold them:
    identity -> [the bytes]. Collected all the time: a router forgets one that cannot be
    reached soon after the session with it ended."""

    def __init__(self, net, known):
        self.net, self.known, self.got = net, known, {}

    def look(self):
        for n in PLAIN + ["pub"]:
            for r, _, fs in os.walk(f"{self.net.d}/{n}/data/netDb"):
                for f in fs:
                    m = re.fullmatch(r"routerInfo-(\S{43}=)\.dat", f)
                    if not m or m[1] in self.known:
                        continue
                    try:
                        with open(os.path.join(r, f), "rb") as x:
                            b = x.read()
                    except FileNotFoundError:
                        continue
                    if len(b) > 440 and hash_of(b) == m[1] and (n, b) not in self.got.setdefault(m[1], []):
                        self.got[m[1]].append((n, b))


def ident_len(ri):
    return 387 + int.from_bytes(ri[385:387], "big")


def hash_of(ri):
    return b64(hashlib.sha256(ri[:ident_len(ri)]).digest())


def parse(ri):
    """[(style, options)], router options"""
    p = ident_len(ri) + 8

    def mapping(p):
        end = p + 2 + int.from_bytes(ri[p:p + 2], "big")
        p, m = p + 2, {}
        while p < end:
            k = ri[p + 1:p + 1 + ri[p]].decode()
            p += 1 + ri[p] + 1
            m[k] = ri[p + 1:p + 1 + ri[p]].decode()
            p += 1 + ri[p] + 1
        return m, end
    n, p, addrs = ri[p], p + 1, []
    for _ in range(n):
        p += 9
        style = ri[p + 1:p + 1 + ri[p]].decode()
        p += 1 + ri[p]
        m, p = mapping(p)
        addrs.append((style, m))
    return addrs, mapping(p + 1 + 32 * ri[p])[0]


def identities_unknown(net, known):
    """identity -> routers whose log says they learned it"""
    got = {}
    for n in PLAIN + ["pub"]:
        for h in re.findall(r"RouterInfo added: (\S{43}=)", net.log(n)):
            if h not in known:
                got.setdefault(h, set()).add(n)
    return got


def seconds(line):
    h, m, s = line[:8].split(":")
    return int(h) * 3600 + int(m) * 60 + int(s)


def dest_of(net, n, d):
    """the address of destination d of router n, from its key file"""
    with open(f"{net.d}/{n}/data/{d}.dat", "rb") as f:
        b = f.read()
    h = hashlib.sha256(b[:387 + int.from_bytes(b[385:387], "big")]).digest()
    return base64.b32encode(h).decode().lower().rstrip("=")


def leasesets_after(net, dest, t0):
    """seconds from t0 (time.time()) to each LeaseSet of dest a floodfill got after it"""
    s0 = seconds(time.strftime("%H:%M:%S", time.gmtime(t0)))
    at = [(seconds(l) - s0) % 86400 for f in FFS for l in net.log(f).split("\n")
          if f"NetDb: LeaseSet2 updated: {dest}" in l]
    return sorted(t for t in at if t < 43200)


def found_after(net, dest, t0):
    return next(iter(leasesets_after(net, dest, t0)), None)


def run(out):
    os.makedirs(out, exist_ok=True)
    txt = open(f"{out}/hr1.txt", "w")
    failed = []

    def say(s):
        print(s, flush=True)
        print(s, file=txt, flush=True)

    def row(n, ok, facts):
        say(f"  {'OK(hr1)' if ok else 'FAIL: hr1'}: {n}: {facts}")
        if not ok:
            failed.append(n)

    wdir = os.environ.get("WDIR") or f"{out}/wdir"
    net = Net(wdir)
    try:
        for i, b in enumerate(STOCK):
            say(f"hr1: stock i2pd {i + 1}: " + (subprocess.run([b, "--version"], capture_output=True, text=True)
                                               .stdout.split("\n")[0] if b else "not given, the fork instead"))
        net.up()
        names = {h: n for n, h in net.ident.items()}
        # half of the relays; the rest it has to find
        net.zip("half.zip", FFS + RELAYS[4:])
        net.conf("pub", PORT + 90, "reseed.zip")
        net.conf("hid", PORT + 91, "half.zip", "trust.hidden = true")
        net.start("pub")
        t0 = time.time()
        net.start("hid")
        say(f"hr1: the network stands; hidden router started {time.strftime('%H:%M:%SZ', time.gmtime(t0))}")
        pub = hash_of(net.own_ri("pub"))
        names[pub] = "pub"
        copies = Copies(net, names)
        while time.time() - t0 < MINUTES * 60:
            time.sleep(5)
            copies.look()
            if net.dead():
                break
        dead = net.dead()
        t_end = int(time.time() - t0)
        # 0: the control
        hold = [n for n in FFS if pub in net.log(n)]
        net.stop("pub", "hid")
        first = net.log("hid")
        net.start("pub")
        time.sleep(3)
        again = hash_of(net.own_ri("pub"))
        row(0, not dead and hold == FFS and again == pub,
            f"a router that is not hidden: known to {hold}, the same after a restart: {again == pub}; routers that ended early: {dead}")

        # the second start: SSU2 only, so that both transports are used
        ctl = f"{wdir}/ctl.sock"
        net.conf("hid", PORT + 91, "half.zip", "trust.hidden = true", "ntcp2.enabled = false", f"inim.control.unixsocket = {ctl}",
                 "address4 = 127.0.0.1")  # else SSU2 is bound to the machine's own address (0035), and answers come from another
                                           # one than it asked: all are on the loopback interface here
        os.rename(f"{wdir}/hid.log", f"{wdir}/hid-1.log")
        t1 = time.time()
        net.start("hid")
        for _ in range(24):
            time.sleep(5)
            copies.look()
        second = net.log("hid")
        got = identities_unknown(net, names)
        order = sorted(got, key=lambda h: min(seconds(l) for n in got[h] for l in net.log(n).split("\n")
                                              if f"RouterInfo added: {h}" in l))
        say(f"hr1: identities nobody of the network had before: {len(got)}")

        # 1: tunnels
        lines = [l for l in first.split("\n") if l[2:3] == ":"]
        s0 = seconds(lines[0])
        tests = [(seconds(l) - s0) % 86400 for l in lines if re.search(r"Tunnels: Test of \d+ successful", l)]
        gaps = [m for m in range(1, int(MINUTES)) if not any(m * 60 <= t < m * 60 + 60 for t in tests)]
        built = [len(re.findall(rf"Tunnel: {w} tunnel \d+ has been created", first)) for w in ("Inbound", "Outbound")]
        row(1, bool(tests) and tests[0] <= 60 and not gaps and min(built) > 3,
            f"tunnels: the first tested after {tests[0] if tests else '-'} s, {len(tests)} tests answered, minutes without one: {gaps}; "
            f"built in {built[0]}, out {built[1]}")

        # 2: floodfills
        seen = {n: sum(net.log(n).count(h) + net.log(n).count(f"({h[:4]})") for h in got) for n in FFS}
        held = sorted({n for h in copies.got for n, _ in copies.got[h] if n in FFS})
        to_ff = [l for l in (first + second).split("\n") if re.search(r"(NTCP2|SSU2): Connect\w* to", l)
                 and any(f"({net.ident[f][:4]})" in l for f in FFS)]
        row(2, len(got) == 2 and not any(seen.values()) and not held and not to_ff,
            f"floodfills: lines naming it {seen}, RouterInfo held by {held}, sessions it asked for {len(to_ff)}")

        # 3: who knows it
        ok, facts = len(order) == 2, []
        for h, log in zip(order, (first, second)):
            port = {str(PORT + i): n for i, n in enumerate(PLAIN)} | {str(PORT + 90): "pub"}
            peers = {port.get(p) for p in re.findall(r"NTCP2: Connected to 127\.0\.0\.1:(\d+)", log)} | \
                    {port.get(p) for p in re.findall(r"SSU2: Session with 127\.0\.0\.1:(\d+) \(\S+\) (?:established|terminated)", log)}
            peers |= {names[x] for x in names if re.search(rf"SSU2\S* .*\({re.escape(x[:4])}\)", log)}
            ok = ok and bool(got[h]) and got[h] <= peers
            facts.append(f"{sorted(got[h])} of its neighbours {sorted(x or '?' for x in peers)}")
        row(3, ok, "it is known to " + "; after the restart to ".join(facts))

        # for 8, 9: the device in other networks, and in the first of them again
        dest, link = dest_of(net, "hid", "s"), dest_of(net, "hid", "l")
        after = {"start": found_after(net, dest, t0), "second start": found_after(net, dest, t1)}
        known, who, errors = dict(names), [], []
        known.update({h: "hid" for h in identities_unknown(net, names)})
        c = CtlClient(ctl)
        c.hello()
        for i, place in enumerate(("home", "office", "home")):
            t = time.time()
            r = c.req("network.changed", network=place)
            if not (r.get("ok") and r.get("new_identity") and time.time() - t < 2):
                errors.append(f"{place}: {r} after {time.time() - t:.1f} s")
            time.sleep(MOVED_S[1])
            after[f"{place} {i + 1}"] = found_after(net, dest, t)
            new = identities_unknown(net, known)
            known.update({h: "hid" for h in new})
            who.append(sorted(set().union(*new.values())) if new else [])
            if len(new) != 1:
                errors.append(f"{place}: {len(new)} new identities")
        c.close()
        # the one that is quiet: nothing of the changes in its LeaseSets
        t = t1 + 120  # the first change is later
        while time.time() < t1 + RENEWED_S[1] + 30 and len(leasesets_after(net, link, t)) < 1:
            time.sleep(5)
        links = leasesets_after(net, link, t1)
        gap = max((b - a for a, b in zip(links, links[1:])), default=None)

        # 4: what they hold
        net.stop(*net.procs)
        ok, facts = set(copies.got) == set(order), []
        for h in order:
            ris = [r for _, r in copies.got.get(h, [])]
            for r in ris:
                addrs, opts = parse(r)
                caps = opts.get("caps", "")
                bad = [k for _, m in addrs for k in m if k in ("host", "port") or re.match(r"i(h|tag|exp|host|port|key)\d", k)]
                fine = not bad and "U" in caps and "G" in caps and not set("RfH") & set(caps)
                ok = ok and fine
            facts.append(f"{len(ris)} copies" + (f", caps {caps}, addresses {[(s, sorted(m)) for s, m in addrs]}" if ris else ""))
        row(4, ok, "what they hold: " + "; ".join(facts))

        # 5: it finds the others
        found = {names.get(h) for h in re.findall(r"RouterInfo added: (\S{43}=)", first)}
        row(5, set(RELAYS) <= found, f"started with {FFS + RELAYS[4:]}, knew at the end also {sorted(x for x in found if x not in FFS + RELAYS[4:] and x)}")

        # 6: nothing left on the disk
        needles = {}
        for i, h in enumerate(order):
            raw = base64.b64decode(h, b"-~")
            needles[f"identity {i + 1} as text"] = h.encode()
            needles[f"identity {i + 1} as bytes"] = raw
            for _, r in copies.got.get(h, [])[:1]:
                needles[f"keys {i + 1}"] = r[352:384]
                for s, m in parse(r)[0]:
                    needles[f"{s} key {i + 1}"] = base64.b64decode(m["s"], b"-~")
        for i, h in enumerate(h for h in known if known[h] == "hid" and h not in order):
            needles[f"identity {i + 3} as text"] = h.encode()
            needles[f"identity {i + 3} as bytes"] = base64.b64decode(h, b"-~")
        left, files = [], 0
        for r, _, fs in os.walk(f"{wdir}/hid/data"):
            for f in fs:
                files += 1
                with open(os.path.join(r, f), "rb") as x:
                    b = x.read()
                left += [f"{f}: {k}" for k, v in needles.items() if v in b or v.decode("latin1") in f]
                if f.endswith(".keys") or f == "router.info" or f.startswith("profile-"):
                    left.append(f)
        row(6, len(set(order)) == 2 and not left and files > 0 and len(needles) >= 6,
            f"two starts, {len(set(order))} identities, and three changes; {len(needles)} needles in {files} files of its data directory: {left or 'none found'}")
        # 7: a destination's next LeaseSet is there before floodfills drop the one before. Its
        # tunnels are as old as the first LeaseSet that brings them; one more within a minute
        # brings nothing younger
        facts = []
        for n in SERVERS:
            m = re.search(r"Destination: Publish LeaseSet of ([a-z2-7]{52})", net.log(n))
            at = [(seconds(l) - s0) % 86400 for f in FFS for l in net.log(f).split("\n")
                  if m and f"NetDb: LeaseSet2 updated: {m[1]}" in l]
            at = sorted((t if t < 43200 else t - 86400) for t in at)  # r3 is older than the hidden router
            began = []
            for t in at:
                if t <= t_end and (not began or t >= began[-1] + 60):
                    began.append(t)
            facts.append((len(began), max((b - a for a, b in zip(began, began[1:] + [t_end])), default=None)))
        (num, longest), stock = facts
        row(7, num >= 2 and longest < KEPT_S,
            f"a destination of the fork: {num} times a new LeaseSet at the floodfills, at most {longest} s apart; they keep one {KEPT_S} s. "
            f"One of a stock router, for comparison: {stock[0]} times, up to {stock[1]} s apart")

        # 8, 9: other networks
        row(8, not errors and all(v is not None and (v <= FOUND_S if "start" in k else MOVED_S[0] <= v <= MOVED_S[1])
                                  for k, v in after.items()) and gap is not None and RENEWED_S[0] <= gap <= RENEWED_S[1],
            f"its destination at the floodfills, seconds after: {after}; {errors or 'a new identity each time'}; "
            f"the one with inim.quietMove, seconds after the second start: {sorted(set(links))}, {gap} s without a new LeaseSet")
        held = sorted({n for n in FFS for h in known if known[h] == "hid" and h in net.log(n)})
        row(9, all(1 <= len(w) <= NEIGHBOURS for w in who) and not set(who[0] + who[1] + who[2]) & set(FFS) and not held
            and len(set(who[0]) & set(who[2])) >= min(len(who[0]), len(who[2])) - 1,
            f"routers that learned each identity: {who}; at home the same ones again; floodfills that name one: {held}")
        say("PASS (scenario expectations hold)" if not failed else f"FAIL (rows {failed})")
    finally:
        net.stop(*list(net.procs))
        for n in ("hid-1", "hid", "ff0"):
            if os.path.exists(f"{wdir}/{n}.log"):
                shutil.copy(f"{wdir}/{n}.log", f"{out}/{n}.log")
        if failed or not os.environ.get("WDIR"):
            for n in PLAIN if failed else []:
                if os.path.exists(f"{wdir}/{n}.log"):
                    shutil.copy(f"{wdir}/{n}.log", f"{out}/{n}.log")
        if not os.environ.get("HR1_KEEP"):
            shutil.rmtree(wdir, ignore_errors=True)
    txt.close()
    return 1 if failed else 0


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        return run(sys.argv[2])
    if len(sys.argv) == 4 and sys.argv[1] == "net":
        net = Net(sys.argv[2])
        try:
            net.up()
            open(f"{sys.argv[2]}/ready", "w").close()
            while os.path.exists(sys.argv[3]):
                time.sleep(0.5)
        finally:
            net.stop(*list(net.procs))
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
