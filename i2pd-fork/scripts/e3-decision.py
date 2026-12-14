#!/usr/bin/env python3
"""ADR-002 decision rule of E-3 (docs/plans/e3-test-matrix.md, Decision)
applied to one e3.txt of the stand mode e3:
  D1  rows 1, 2, 4, 5 OK
  D2  warm round trip p95 of Datagram2 and of Datagram3 <= stream p95 + 50 ms
  D3  windowed Datagram3 throughput >= 50 % of the streamed throughput
Usage: e3-decision.py runs/<sha>/e1/<run>-<attempt>/e3-<time>/e3.txt"""
import re
import sys


def main(path):
    t = open(path, errors="replace").read()

    def v(marker, key):
        m = re.search(r"^" + marker + r" .*?\b" + key + r"=([0-9.]+)", t, re.M)
        if not m:
            sys.exit(f"{marker} {key}: not found in {path}")
        return float(m.group(1))
    st, d2, d3 = v("e3_warm_st", "rtt_p95_ms"), v("e3_warm_d2", "rtt_p95_ms"), v("e3_warm_d3", "rtt_p95_ms")
    td, ts = v("e3_tput_d3", "kib_s"), v("e3_tput_st", "kib_s")
    r1 = all(f"OK(e3): {r}:" in t for r in "1245")
    r2 = d2 <= st + 50 and d3 <= st + 50
    r3 = td >= 0.5 * ts
    print(f"D1 rows 1, 2, 4, 5 OK: {r1}")
    print(f"D2 warm p95: Datagram2 {d2:.0f} ms, Datagram3 {d3:.0f} ms <= stream {st:.0f} + 50 ms: {r2}")
    print(f"D3 throughput: Datagram3 {td:.0f} KiB/s >= 50 % of stream {ts:.0f} KiB/s: {r3} ({100 * td / ts:.0f} %)")
    if r1 and r2 and r3:
        print("decision: A (datagram-first)")
        return 0
    print("decision: none -- the owner decides (see the matrix)")
    return 1


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
