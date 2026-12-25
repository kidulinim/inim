#!/usr/bin/env python3
"""The figures of docs/PROJECT-STATUS.md and README.md against the register.

Counts the register's rows and compares every place that repeats a figure. Run
before each close-out commit:

    python3 tools/status-check.py        prints the figures, exit 1 on a mismatch
"""
import os, re, sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
# §15.1 and §15.3 rows belong to a phase (register, "Phase counts include ...")
PHASE = {f"AC-T-{n:02d}": p for p, ns in {
    3: (16, 17, 22, 23), 4: (*range(1, 11), 30, 31, 32), 5: (11, 12, 13, 14, 15, 24, 28),
    6: (25, 26), 7: (21, 27), 8: (18, 19, 20), 11: (29,)}.items() for n in ns}
PHASE |= {f"AC-MVP-{n:02d}": 6 if n == 9 else 5 for n in range(1, 11)}

status = open(os.path.join(ROOT, "docs/PROJECT-STATUS.md"), encoding="utf-8").read()
readme = open(os.path.join(ROOT, "README.md"), encoding="utf-8").read()
bad = []


def same(what, found, want):
    if found != want:
        bad.append(f"{what}: says {found}, the register has {want}")


def one(what, pattern, text):
    m = re.search(pattern, text, re.M)
    if not m:
        bad.append(f"{what}: not found")
    return m


rows = {}
for m in re.finditer(r"^\| (AC-[A-Z0-9]+(?:-[A-Z0-9]+)?) \|[^|]*\|(?:[^|]|\\\|)*\| ([^|]+) \|", status, re.M):
    if m[1] in rows:
        bad.append(f"{m[1]}: twice")
    rows[m[1]] = m[2].strip(" *")
phases = {p: [0, 0] for p in range(13)}
for r, s in rows.items():
    p = PHASE[r] if r in PHASE else int(re.match(r"AC-P(\d+)-", r)[1])
    phases[p][1] += 1
    phases[p][0] += s == "COMPLETE"
done, total = sum(r == "COMPLETE" for r in rows.values()), len(rows)
percent = 100 * done // total

effort = weight = 0
for p, (c, n) in phases.items():
    m = one(f"phase {p} in the table", rf"^\| {p} \| [^|]+ \| (\d+) / (\d+) \| (\d+) \| ~?(\d+)(?: %)? \|", status)
    if m:
        same(f"phase {p} in the table", (int(m[1]), int(m[2])), (c, n))
        effort += int(m[3]) * int(m[4]) / 100
        weight += int(m[3])
estimate = round(100 * effort / weight) if weight else 0

m = one("criteria complete", r"\*\*(\d+) of (\d+) → (\d+) %\*\*", status)
m and same("criteria complete", tuple(map(int, m.groups())), (done, total, percent))
m = one("effort", r"Effort-weighted estimate \| \*\*≈ (\d+) %", status)
m and same("effort", int(m[1]), estimate)
m = one("total row", r"\*\*Total\*\* \| \*\*(\d+) / (\d+)\*\* \| \*\*(\d+)\*\* \| \*\*≈ (\d+) %", status)
m and same("total row", tuple(map(int, m.groups())), (done, total, weight, estimate))
m = one("not started", r"Not started / not verified \| (\d+)", status)
m and same("not started", int(m[1]), sum(r == "NOT STARTED" for r in rows.values()))
m = one("README completion", r"\*\*≈ (\d+) %\*\* of the project.*?\*\*(\d+) of (\d+) \((\d+) %\)\*\*", readme)
m and same("README completion", tuple(map(int, m.groups())), (estimate, done, total, percent))
for p, (c, n) in phases.items():
    m = one(f"README roadmap, phase {p}", rf"^\| {p} \| .* \| (.*) \|$", readme)
    f = m and re.search(r"\b(\d+)/(\d+)\b", m[1])
    if f:
        same(f"README roadmap, phase {p}", (int(f[1]), int(f[2])), (c, n))
    elif m and c:
        bad.append(f"README roadmap, phase {p}: names no count, the register has {c}/{n}")
dates = [one("audit date", r"\*\*Audit date:\*\* (\S+)", status), one("README audit date", r"Latest status audit \| (\S+)", readme)]
last = max(re.findall(r"^\| (\d{4}-\d\d-\d\d) \| ", status, re.M), default="")
for m in dates:
    m and same("audit date", m[1], last)

print(f"{done} of {total} ({percent} %), effort ≈ {estimate} % ({100 * effort / weight:.1f}); "
      + ", ".join(f"P{p} {c}/{n}" for p, (c, n) in phases.items()))
for b in bad:
    print("MISMATCH", b)
sys.exit(1 if bad else 0)
