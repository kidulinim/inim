# Reviewer round-13 evidence (local runs, not CI)

Binary: i2pd 2.61.0, pinned base 635b013a612ff47278ef02acf8580a28e10e26c5 + the 12
patches of commit `reviewer-round13` (patch 0012 with the round-13 fix), built with
`-DINIM_TEST_HOOKS` (sha256 f590312e80c54cdddc32272718ab377a475ca35747663ec70fa502b355259aff,
x86_64, g++ 13.3, boost 1.83). Store this package in the `ci-evidence` branch under
`reviewer/round-13/`, NOT in `main`. No key material inside (find + secret_scan with
the srv/cli .keys of every run: clean).

## reused-dir/ -- R1 mode 2, reused stand directory (deterministic)
`old-script-4-starts.log`: the round-12 `e1-stand.sh` (bda9d6b) started 4 times in
ONE directory (what e1-run.sh did for stand attempts 2/3). Start 1 clean; starts
2-4: ff2 blind (0 RouterInfo publishes to ff1, 26 "Can't find floodfill" lines, no
dial to ff1 at all). `old-ff2-profile-of-ff1.txt`: ff2's persisted profile of ff1
with `lastunreachabletime` set -- the cause. `new-script-3-starts.log`: the round-13
script in the same sequence: 3/3 clean.

## ab-start-order/ -- R1 mode 2, floodfill start order (12 pairs)
Same binary; fresh directory and persist.profiles=false in BOTH arms; only the
floodfill start order differs; each trial stops right after the floodfill pair
gate (measurement copies of the scripts, not committed). `ab.log` = per-trial
RESULT lines. oldstyle = both floodfills together, both know each other;
newstyle = round-13 order. Summary: ff1 dialed ff2 10/12 vs 0/12, crossed ff
sessions 3/12 vs 0/12, blind floodfill 1/12 vs 0/12. (A "No compatible addresses"
line in a few newstyle ff2 logs is from teardown: ff1 is stopped first.)

## local-e2e/ -- cases 1, 1b, 2, 3 through ci-e1-cases.sh on a clean clone of
`4f38335` (= reviewer-round13 minus the docs-only commit). All RC=0,
stand_attempts 1 each, pair visibility after 10 s, no "Can't find floodfill" on
the floodfills; `ci-evidence.sh` (PUSH=0) on these dirs: V1-V8 ok.

## ffview.py
The log analysis used to find the cause: per floodfill, RouterInfo publishes to
the other floodfill, "Can't find floodfill" before the first publish, crossed
sessions, type-5 stores. Usage: `python3 -I ffview.py <dir with ff1.log ff2.log>...`
