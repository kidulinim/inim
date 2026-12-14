#!/usr/bin/env python3
"""E-10 decision rule (docs/plans/e10-test-matrix.md, Decision): the INIM
frame size (the "MTU" of Appendix C) from one e10.txt of the stand mode e10.

Measured (e10.txt): rows 1, 2 and 4 OK; the payload that fits n tunnel
messages as Datagram3 and as Datagram2 (row 2, "e10_aligned_<type>_<n>
size="); the limit (row 4).
Model (fixed here, not measured): a frame of n tunnel messages and its ACK
(one tunnel message) cross h = 6 hops (3-hop tunnels, spec §7: default
length 3, on both sides); every tunnel message is lost at each hop with
probability p. Payload efficiency
    E_p(n) = S(n) / (1028 * (n + 1) / (q^n * q)),   q = (1 - p)^h
with S(n) the Datagram2 payload that fits n tunnel messages (a frame must
fit the same n as Datagram3 and as its Datagram2 retry, ADR-002).
Rule: n* = the largest n in 1..10 with E_p(n) >= 0.95 * max_m E_p(m) for
both p = 0.002 and p = 0.01. The frame size is S_d2(n*).
Usage: e10-decision.py runs/<sha>/e1/<run>-<attempt>/e10-<time>/e10.txt"""
import re
import sys

H, ACK = 6, 1
P_RANGE = (0.002, 0.01)


def main(path):
    t = open(path, errors="replace").read()
    rows = all(f"OK(e10): {r}:" in t for r in ("1", "2", "4"))
    size = {}
    for typ, n, s in re.findall(r"^e10_aligned_(d[23])_([0-9]+) size=([0-9]+) delivered=3/3 .*fits=True", t, re.M):
        size[(typ, int(n))] = int(s)
    ns = [n for n in range(1, 11) if ("d2", n) in size and ("d3", n) in size]
    if not rows or ns != list(range(1, 11)):   # row 2 needs all 20 aligned sizes
        print(f"rows 1, 2, 4 OK: {rows}; aligned sizes (3/3, fit) for n = {ns}")
        print("frame size: none -- the owner decides (see the matrix)")
        return 1
    best = {}
    ok = set(ns)
    for p in P_RANGE:
        q = (1 - p) ** H
        e = {n: size[("d2", n)] / (1028 * (n + ACK) / (q ** n * q ** ACK)) for n in ns}
        top = max(e.values())
        best[p] = max(e, key=e.get)
        good = {n for n in ns if e[n] >= 0.95 * top}
        ok &= good
        print(f"p={p}: efficiency " + " ".join(f"n{n}={e[n]:.3f}" for n in ns)
              + f"; best n={best[p]}; within 5 %: {sorted(good)}")
    if not ok:
        print("no n within 5 % of the best for both loss rates")
        print("frame size: none -- the owner decides (see the matrix)")
        return 1
    n = max(ok)
    print(f"rows 1, 2, 4 OK: {rows}")
    print(f"n* = {n} tunnel messages: Datagram3 payload {size[('d3', n)]} B, Datagram2 payload {size[('d2', n)]} B")
    print(f"frame size: {size[('d2', n)]} bytes of datagram payload ({n} tunnel messages as Datagram2 and Datagram3)")
    return 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
