#!/usr/bin/env python3
"""Looks for tests that fail now and then (docs/plans/ci-seeds.md): every test
of the workspace again and again, each time with another number.

  hunt.py build                      builds seeded.so and all test programs
  hunt.py run MINUTES JOBS [--whole] [--only RE] [--skip RE] [--first N]
  hunt.py again TEST N [TIMES]       one run once more, with the same number
  hunt.py sum [DIRECTORY ...]        what was run and what failed

`run` and `sum` end with 1 if something failed. What is kept is in $HUNT, or in
crates/target/hunt: each run in runs.jsonl, the output of what failed in failed/.

A run is one test, or with --whole a program with all its tests, four at a time
as in CI, which also shows what they do to each other. The next one is always
the one with the least runs * sqrt(seconds of a run). A program that takes more
than 700 MB of memory is a failure too.

What is random in a test comes from its number (seeded.c): with the number of a
run that failed it fails again, a whole program nearly always. Tests that talk to
processes of ours (REAL) are the exception: those processes have no number, and
only the output is left."""

import argparse
import json
import math
import os
import re
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
CRATES = os.path.dirname(HERE)
H = os.path.abspath(os.environ.get("HUNT", os.path.join(CRATES, "target/hunt")))
LOG, FAILED, TESTS = H + "/runs.jsonl", H + "/failed", H + "/tests.json"
TMP = "/dev/shm/hunt"
# as in test-runner.sh
REAL = re.compile(r"^(inimd/(?!inimd$|inimd::)|inim-cli/|inim-mcp/|inim-transport/)")
MOST_MB = 700
LONGEST_S = 1800


def utc():
    return time.strftime("%H:%M:%S", time.gmtime())


def build():
    os.makedirs(H, exist_ok=True)
    so = ["cc", "-O2", "-Wall", "-shared", "-fPIC", "-o", H + "/seeded.so", HERE + "/seeded.c", "-ldl"]
    subprocess.run(so, check=True)
    # as the job `core` builds them
    env = dict(os.environ, CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_OPT_LEVEL="1")
    cmd = ["cargo", "test", "--workspace", "--locked", "--no-run", "--message-format=json"]
    out = subprocess.run(cmd, cwd=CRATES, env=env, stdout=subprocess.PIPE, text=True, check=True).stdout
    programs, tests = {}, {}
    for l in out.splitlines():
        a = json.loads(l) if l.startswith("{") else {}
        if a.get("reason") != "compiler-artifact" or not a.get("executable") or not a["profile"]["test"]:
            continue
        exe, d = a["executable"], os.path.dirname(a["manifest_path"])
        name = os.path.basename(d) + "/" + a["target"]["name"]

        def names(*more):
            cmd = [exe, "--list", "--format", "terse", *more]
            o = subprocess.run(cmd, cwd=d, capture_output=True, text=True).stdout
            return [t[: -len(": test")] for t in o.splitlines() if t.endswith(": test")]

        ignored = set(names("--ignored"))
        mine = [t for t in names() if t not in ignored]
        if mine:
            programs[name] = (exe, "", d)
            tests.update({name + "::" + t: (exe, t, d) for t in mine})
    with open(TESTS, "w") as f:
        json.dump({"programs": programs, "tests": tests}, f)
    print(len(tests), "tests in", len(programs), "programs")


def all_of(whole):
    with open(TESTS) as f:
        return json.load(f)["programs" if whole else "tests"]


def records(d):
    p = os.path.join(d, "runs.jsonl")
    if not os.path.exists(p):
        return []
    with open(p) as f:
        return [json.loads(l) for l in f]


def one(name, t, number):
    """One run: its exit code, how long it took, its output."""
    exe, test, d = t
    os.makedirs(TMP, exist_ok=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CARGO_PROFILE", "LD_PRELOAD", "INIM_"))}
    env.update(CARGO_MANIFEST_DIR=d, RUST_BACKTRACE="1", TMPDIR=TMP, INIM_SEED=str(number))
    env.update(LD_PRELOAD=H + "/seeded.so", INIM_E0_REPORT="/dev/null", INIM_P3_REPORT="/dev/null")
    if REAL.match(name):
        env["INIM_CLOCK"] = "real"
    cmd = [exe, "--exact", test] if test else [exe, "--test-threads=4"]
    out, began = f"{H}/out.{os.getpid()}.{threading.get_ident()}", time.time()
    with open(out, "w") as f:
        try:
            p = subprocess.run(cmd, cwd=d, env=env, stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT, timeout=LONGEST_S)
            rc = p.returncode
        except subprocess.TimeoutExpired:
            rc = "timeout"
    took = time.time() - began
    with open(out, errors="replace") as f:
        text = f.read()
    os.unlink(out)
    return rc, took, text


def why(text):
    m = re.search(r"panicked at ([^\n]*)\n([^\n]*)", text)
    return (m.group(1) + " " + m.group(2))[:300] if m else text[-200:].replace("\n", " ")


def run(a):
    os.makedirs(FAILED, exist_ok=True)
    wanted = lambda k: (not a.only or re.search(a.only, k)) and not (a.skip and re.search(a.skip, k))
    todo = {k: v for k, v in all_of(a.whole).items() if wanted(k)}
    if not todo:
        sys.exit("no such test")
    before = {}
    for r in records(H):
        if "test" in r:
            before.setdefault(r["test"], []).append(r)
    runs = {k: len(before.get(k, [])) for k in todo}
    cost = {k: sum(r["s"] for r in before[k]) / len(before[k]) if k in before else 0.0 for k in todo}
    number = {k: max([a.first] + [r["n"] + 1 for r in before.get(k, [])]) for k in todo}
    lock, end, busy, bad = threading.Lock(), time.time() + a.minutes * 60, [], []
    log = open(LOG, "a", buffering=1)

    def note(**r):
        log.write(json.dumps({"t": utc(), **r}) + "\n")

    def worker():
        while time.time() < end:
            with lock:
                # a program beside itself would only show that it is there twice
                free = [k for k in todo if not a.whole or k not in busy]
                if not free:
                    return
                k = min(free, key=lambda k: (runs[k] * math.sqrt(max(cost[k], 0.05)), k))
                n = number[k]
                number[k] += 1
                runs[k] += 1
                busy.append(k)
            rc, s, text = one(k, todo[k], n)
            with lock:
                busy.remove(k)
                cost[k] = s if cost[k] == 0 else cost[k] * 0.8 + s * 0.2
                note(test=k, n=n, rc=rc, s=round(s, 2), **({"why": why(text)} if rc != 0 else {}))
                if rc != 0:
                    bad.append(k)
                    with open(f"{FAILED}/{re.sub('[/:]+', '_', k)}.{n}.log", "w") as f:
                        f.write(text)
                    print(utc(), "FAILED", k, n, "|", why(text), flush=True)

    def watch():
        told = {}
        while True:
            for p in filter(str.isdigit, os.listdir("/proc")):
                try:
                    with open(f"/proc/{p}/statm") as f:
                        mb = int(f.read().split()[1]) * os.sysconf("SC_PAGE_SIZE") >> 20
                    if mb <= max(MOST_MB, told.get(p, 0) * 1.5):
                        continue
                    with open(f"/proc/{p}/cmdline") as f:
                        c = f.read().split("\0")
                except (OSError, ValueError, IndexError):
                    continue
                if re.search(r"/debug/(deps/|inim)", c[0]):
                    told[p] = mb
                    with lock:
                        what, beside = " ".join(c)[:200], sorted(busy)
                        note(memory=mb, what=what, beside=beside)
                        bad.append(what)
                    print(utc(), "MEMORY", mb, "MB", what, "| there run:", beside, flush=True)
            time.sleep(0.5)

    threading.Thread(target=watch, daemon=True).start()
    workers = [threading.Thread(target=worker) for _ in range(a.jobs)]
    for w in workers:
        w.start()
    for w in workers:
        w.join()
    print("least runs of one:", min(runs.values()), "failures:", len(bad), flush=True)
    return bool(bad)


def summary(dirs):
    h, memory = {}, []
    for d in dirs:
        for r in records(d):
            if "test" in r:
                h.setdefault(r["test"], []).append(r)
            else:
                memory.append(r)
    for what, of in (("tests", [k for k in h if "::" in k]), ("programs", [k for k in h if "::" not in k])):
        if of:
            n = [len(h[k]) for k in of]
            hours = sum(r["s"] for k in of for r in h[k]) / 3600
            failed = sum(r["rc"] != 0 for k in of for r in h[k])
            print(f"{what}: {len(of)}, runs {sum(n)}, of each at least {min(n)}, {hours:.1f} hours; failed {failed}")
    for k in sorted(h):
        f = [r for r in h[k] if r["rc"] != 0]
        if f:
            print(f"FAILED {k}: {len(f)} of {len(h[k])}, numbers {' '.join(str(r['n']) for r in f[:12])} | {f[0].get('why', '')}")
    for r in memory:
        print(f"MEMORY {r['memory']} MB: {r['what']} | there run: {' '.join(r['beside'])}")
    return bool(memory) or not h or any(r["rc"] != 0 for v in h.values() for r in v)


def again(name, number, times):
    t = all_of("::" not in name).get(name)
    if not t:
        sys.exit("no such test")
    for i in range(times):
        rc, s, text = one(name, t, number)
        print(i + 1, "exit code", rc, f"{s:.1f} s", why(text) if rc != 0 else "")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    s = p.add_subparsers(dest="cmd", required=True)
    s.add_parser("build")
    r = s.add_parser("run")
    r.add_argument("minutes", type=float)
    r.add_argument("jobs", type=int)
    r.add_argument("--whole", action="store_true")
    r.add_argument("--only")
    r.add_argument("--skip")
    r.add_argument("--first", type=int, default=1)
    g = s.add_parser("again")
    g.add_argument("test")
    g.add_argument("number", type=int)
    g.add_argument("times", type=int, nargs="?", default=3)
    s.add_parser("sum").add_argument("directories", nargs="*", default=[H])
    a = p.parse_args()
    if a.cmd == "build":
        build()
    elif a.cmd == "run":
        sys.exit(run(a))
    elif a.cmd == "sum":
        sys.exit(summary(a.directories))
    else:
        again(a.test, a.number, a.times)


main()
