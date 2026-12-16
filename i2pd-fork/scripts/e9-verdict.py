#!/usr/bin/env python3
"""Rows of the E-9 stand mode e9, part A (docs/plans/e9-test-matrix.md).

Reads the probe's facts (e9_* lines of e9.txt), the audit's classes
(e9_router / e9_net lines, e9-audit.py), the routers' logs and the fork
routers' configs; prints one line per row: '  OK(e9): <row>: ...' or
'  FAIL(e9): <row>: ...'. A missing fact is a FAIL, never a pass. Exit
status 1 if any row failed.

usage: e9-verdict.py <e9.txt> <srv i2pd.conf> <cli i2pd.conf> <srv log> <cli log> <ff1 log> <ff2 log>
"""
import re
import sys

E9_DATAGRAMS = 20
E9_MIN_DELIVERED = 18


def read(path):
    try:
        with open(path, "rb") as f:
            return f.read().decode("utf-8", "replace")
    except OSError:
        return None


def facts(text, prefix):
    """{first word after the prefix: {key: value}} for lines 'prefix <name> k=v ...',
    or {"": {...}} when the line has no name"""
    out = {}
    for line in text.splitlines():
        if not line.startswith(prefix + " "):
            continue
        words = line[len(prefix) + 1:].split()
        name = words[0] if words and "=" not in words[0] else ""
        out[name] = dict(w.split("=", 1) for w in words if "=" in w)
    return out


def num(d, k, default=None):
    try:
        return float(d.get(k))
    except (TypeError, ValueError):
        return default


def main(argv):
    if len(argv) != 8:
        print(__doc__)
        return 2
    cl, srv_conf, cli_conf, srv_log, cli_log, ff1_log, ff2_log = (read(x) for x in argv[1:8])
    if None in (cl, srv_conf, cli_conf, srv_log, cli_log, ff1_log, ff2_log):
        print("  FAIL(e9): inputs: e9.txt, an i2pd.conf or a router log missing")
        return 1
    rows = []

    def row(n, ok, text):
        rows.append((n, bool(ok), text))

    def one(prefix):
        return facts(cl, prefix).get("", {})

    T = lambda v: v == "True"   # noqa: E731
    dest = facts(cl, "e9_dest")
    routers = facts(cl, "e9_router")
    net = facts(cl, "e9_net")
    own, res, dg, ex, forks = one("e9_owners"), one("e9_resolve"), one("e9_datagrams"), one("e9_explicit"), one("e9_fork_routers")

    # 0
    hooks = [n for n, c in (("srv", srv_conf), ("cli", cli_conf)) if "inim.test." in c]
    stock = (routers.get("ff1", {}).get("stock") == "True" and routers.get("ff1", {}).get("version") == "2.61.0"
             and routers.get("ff2", {}).get("stock") == "True" and routers.get("ff2", {}).get("version") == "3.0.0"
             and routers.get("srv", {}).get("stock") == "False" and routers.get("cli", {}).get("stock") == "False")
    row("0", not hooks and stock, "floodfills stock (ff1 i2pd 2.61.0, ff2 3.0.0), srv and cli the fork, no test hooks"
        if not hooks and stock else f"hooks={hooks} routers={routers}")
    # A1 LeaseSets on the stock floodfills
    ok = (bool(own) and all(T(own.get(f"{n}_{k}")) for n in ("S", "C")
                            for k in ("created", "accepted", "on_ff1", "on_ff2"))
          and T(own.get("S_verified")) and own.get("S_allowlist") == "True/1" and own.get("C_allowlist") == "True/1")
    row("A1", ok, "S's and C's Encrypted LeaseSets stored on both stock floodfills; S's publication verified"
        if ok else f"owners {own or 'e9_owners missing'}")
    # A2 tunnels through the stock routers
    transit = [len(re.findall(r"TransitTunnel: (?:gateway |endpoint )?\d+(?:->\d+)? created", t)) for t in (ff1_log, ff2_log)]
    fr = [forks.get("srv"), forks.get("cli")]
    known = [all(f and (f"RouterInfo added: {f}" in t or f"Store request: RouterInfo {f}" in t) for f in fr)
             for t in (ff1_log, ff2_log)]
    ok = (num(ex, "srv_adjusted_lines", 0) >= 2 and num(ex, "cli_adjusted_lines", 0) >= 2
          and all(x >= 1 for x in transit) and all(known))
    row("A2", ok, f"S's and C's tunnels only through the stock routers (explicit peers: "
        f"{ex.get('srv_adjusted_lines')}/{ex.get('cli_adjusted_lines')} adjust lines); transit tunnels at ff1 "
        f"{transit[0]}, ff2 {transit[1]}; both stock routers hold srv's and cli's RouterInfo"
        if ok else f"explicit {ex} transit {transit} routerinfo_known {known} fork_routers {forks}")
    # A3 INIM data both ways
    ok = (res.get("S_resolves_C") == "0" and T(res.get("S_identity")) and res.get("C_resolves_S") == "0"
          and T(res.get("C_identity")) and T(res.get("S_keyring")) and T(res.get("C_keyring"))
          and num(dg, "S_to_C_sent", 0) == E9_DATAGRAMS and num(dg, "C_to_S_sent", 0) == E9_DATAGRAMS
          and num(dg, "S_to_C_delivered", 0) >= E9_MIN_DELIVERED and num(dg, "C_to_S_delivered", 0) >= E9_MIN_DELIVERED)
    row("A3", ok, f"S and C resolve each other; datagrams delivered S->C {dg.get('S_to_C_delivered')}/"
        f"{E9_DATAGRAMS}, C->S {dg.get('C_to_S_delivered')}/{E9_DATAGRAMS}" if ok else f"resolve {res} datagrams {dg}")
    # A4 the fork routers' system calls
    bad = []
    for r in ("srv", "cli"):
        x = net.get(r, {})
        if not (num(x, "calls", 0) > 0 and x.get("violations") == "0" and num(x, "link_out", 0) >= 1
                and num(x, "listener", 0) >= 1 and num(x, "unix_own", 0) >= 1 and num(x, "send_link", 0) >= 1
                and x.get("missing") is None):
            bad.append(r)
    row("A4", not bad, "srv and cli, whole run: every network call is a link to a stand router, the own NTCP2 "
        f"listener, the own I2CP or control socket, or netlink (calls srv {net.get('srv', {}).get('calls')}, "
        f"cli {net.get('cli', {}).get('calls')}; violations 0)" if not bad
        else f"{bad}: srv {net.get('srv')} cli {net.get('cli')}")
    # A5 no other destination, no public LeaseSet
    stores = []
    for t in (ff1_log, ff2_log):
        stores += re.findall(r"Store request: LeaseSet(2 of type (\d+))? for ([a-z2-7]+)", t)
    allowed = {dest.get("S", {}).get("store_hash"), dest.get("C", {}).get("store_hash")}
    other = sorted({f"type{tp or '1'}:{h[:12]}" for _, tp, h in stores if tp != "5" or h not in allowed})
    local = [n for n, t in (("srv", srv_log), ("cli", cli_log))
             if "Clients: Local address" in t or "Clients: Local destination" in t or "Reseed: Downloading" in t]
    ok = bool(stores) and not other and not local and None not in allowed
    row("A5", ok, f"the floodfills got {len(stores)} LeaseSet stores, all type 5 for S or C; srv and cli have no "
        f"other local destination and downloaded no reseed" if ok else f"other stores {other} local/reseed {local}")
    # A6 the stock routers (recorded)
    rec = " ".join(f"{r}: calls={net.get(r, {}).get('calls')} violations={net.get(r, {}).get('violations')}"
                   for r in ("ff1", "ff2"))
    row("A6", all(net.get(r) for r in ("ff1", "ff2")), f"recorded, not a criterion -- stock routers {rec}")

    failed = 0
    for n, ok, text in rows:
        print(f"  {'OK' if ok else 'FAIL'}(e9): {n}: {text}")
        failed += not ok
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
