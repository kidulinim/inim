#!/usr/bin/env python3
"""Rows of the E-7 stand mode e7 (docs/plans/e7-test-matrix.md).

Reads the probe's facts (e7_* lines of e7.txt) and the routers' configs, and
prints one line per row: '  OK(e7): <row>: ...' or '  FAIL(e7): <row>: ...'.
A missing fact is a FAIL, never a pass. Exit status 1 if any row failed.

usage: e7-verdict.py <e7.txt> <srv i2pd.conf> <cli i2pd.conf>
"""
import sys

PHASES = ["core", "term", "kill", "cli", "reset"]
GONE_MS = 5000       # row 2: the router drops a crashed core's session within 5 s
STOP_MS = 30000      # row 2: a SIGTERM stop of a stand router within 30 s
BACK_S = 60          # row 2: the relaunched router's I2CP socket answers within 60 s
DELIVERY_S = 180     # row 8: both directions deliver again within 180 s of the restart


def read(path):
    try:
        with open(path, "rb") as f:
            return f.read().decode("utf-8", "replace")
    except OSError:
        return None


def facts(text, prefix):
    """{first word after the prefix: {key: value}} for lines 'prefix <name> k=v ...',
    or {"": {...}} when the line has no name; several lines of one name are
    merged (the later wins)"""
    out = {}
    for line in text.splitlines():
        if not line.startswith(prefix + " "):
            continue
        words = line[len(prefix) + 1:].split()
        name = words[0] if words and "=" not in words[0] else ""
        out.setdefault(name, {}).update(dict(w.split("=", 1) for w in words if "=" in w))
    return out


def facts2(text, prefix):
    """{(first word, second word): {key: value}} for lines 'prefix <a> <b> k=v ...'"""
    out = {}
    for line in text.splitlines():
        if not line.startswith(prefix + " "):
            continue
        words = line[len(prefix) + 1:].split()
        if len(words) >= 2 and "=" not in words[0] and "=" not in words[1]:
            out[(words[0], words[1])] = dict(w.split("=", 1) for w in words if "=" in w)
    return out


def num(d, k, default=None):
    try:
        return float(d.get(k))
    except (TypeError, ValueError, AttributeError):
        return default


def main(argv):
    if len(argv) != 4:
        print(__doc__)
        return 2
    cl, srv_conf, cli_conf = read(argv[1]), read(argv[2]), read(argv[3])
    if cl is None or srv_conf is None or cli_conf is None:
        print("  FAIL(e7): inputs: e7.txt or an i2pd.conf missing")
        return 1
    rows = []

    def row(n, ok, text):
        rows.append((n, bool(ok), text))

    T = lambda v: v == "True"   # noqa: E731
    c0 = facts(cl, "e7_c0").get("", {})
    base = facts(cl, "e7_baseline")
    rev = facts(cl, "e7_revoke").get("", {})
    before = facts(cl, "e7_before")
    rst = facts(cl, "e7_restart")
    ddir = facts(cl, "e7_datadir")
    back = facts2(cl, "e7_back")
    fc = facts(cl, "e7_failclosed")
    rres = facts(cl, "e7_revoked_resolve")
    dl = facts(cl, "e7_delivery")
    end = facts(cl, "e7_end").get("", {})
    restarted = {"core": ["S"], "term": ["S"], "kill": ["S"], "cli": ["C1", "C2"], "reset": ["S"]}

    # 0
    hooks = [n for n, c in (("srv", srv_conf), ("cli", cli_conf)) if "inim.test." in c]
    row("0", not hooks, "no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" if not hooks
        else f"inim.test.* in {','.join(hooks)}")
    # C0
    names = ["S", "C1", "C2"]
    ok = (bool(c0) and all(T(c0.get(f"{n}_{k}")) for n in names for k in ("created", "accepted", "on_all_floodfills"))
          and c0.get("S_allowlist") == "True/2" and c0.get("C1_allowlist") == "True/1" and c0.get("C2_allowlist") == "True/1"
          and T(c0.get("srv_keyring")) and T(c0.get("cli_keyring")) and T(c0.get("subscribe"))
          and all(c in base and base[c].get("resolve_S") == "0" and T(base[c].get("S_identity"))
                  and base[c].get("S_resolves") == "0" and T(base[c].get(f"{c}_identity"))
                  and T(base[c].get("ping")) and T(base[c].get("pong")) for c in ("C1", "C2")))
    row("C0", ok, "S, C1, C2 created at the first attempt, accepted, on both floodfills; allowlists from the session "
        "options (S 2 keys, C1 and C2 1); key rings both ways; two-way baseline for C1 and C2"
        if ok else f"c0 {c0 or 'e7_c0 missing'} baseline {base}")
    # 1
    ok = T(rev.get("ok")) and rev.get("allowed") == "1" and rev.get("revoked") == "1"
    row("1", ok, "C1 leaves S's allowlist (allowed 1, its session revoked); S's LeaseSet still lists C1"
        if ok else f"revoke {rev or 'e7_revoke missing'}")
    # 2 the restarted side is back, the same Destination accepted at the first attempt
    bad = []
    for ph in PHASES:
        r = rst.get(ph, {})
        if not r:
            bad.append(f"{ph}: no e7_restart")
            continue
        if ph == "core":
            if not (num(r, "gone_ms") is not None and num(r, "gone_ms") <= GONE_MS):
                bad.append(f"core: gone_ms={r.get('gone_ms')}")
        else:
            if not (T(r.get("halted")) and T(r.get("relaunched")) and num(r, "i2cp_back_s") is not None
                    and num(r, "i2cp_back_s") <= BACK_S):
                bad.append(f"{ph}: {r}")
            if r.get("kind") == "term" and not (num(r, "stop_ms") is not None and num(r, "stop_ms") <= STOP_MS):
                bad.append(f"{ph}: stop_ms={r.get('stop_ms')}")
        for n in restarted[ph]:
            b = back.get((ph, n), {})
            if not (b.get("create_attempts") == "1" and T(b.get("created"))):
                bad.append(f"{ph}/{n}: {b or 'no e7_back'}")
    gone = rst.get("core", {}).get("gone_ms")
    stops = ", ".join(f"{ph} {rst.get(ph, {}).get('stop_ms')} ms" for ph in ("term", "kill", "cli", "reset"))
    row("2", not bad, f"core restart: the router dropped S's session {gone} ms after the connection ended; router "
        f"restarts: stopped ({stops}), I2CP answered again; every restarted owner created again at the first attempt"
        if not bad else "; ".join(bad))
    # 3 the same Destination
    bad = []
    for ph in PHASES:
        for n in restarted[ph]:
            b = back.get((ph, n), {})
            if not (T(b.get("accepted")) and T(b.get("on_all_floodfills"))):
                bad.append(f"{ph}/{n}: accepted={b.get('accepted')} on_all_floodfills={b.get('on_all_floodfills')}")
            if n == "S" and not T(b.get("verified")):
                bad.append(f"{ph}/S: verified={b.get('verified')}")
        if not (T(fc.get(ph, {}).get("identity_same")) and T(rres.get(ph, {}).get("S_identity"))):
            bad.append(f"{ph}: identity {fc.get(ph)} {rres.get(ph)}")
    row("3", not bad, "after every restart each owner's LeaseSet was accepted under the same store hash, reached both "
        "floodfills (S's verified); fresh lookups returned the same identities" if not bad else "; ".join(bad))
    # 4 nothing on disk, router keys unchanged
    bad = []
    for ph in ("term", "kill", "cli", "reset"):
        d = ddir.get(ph, {})
        if not (d and num(d, "files", 0) > 0 and d.get("destinations") == "0" and d.get("tags") == "0"
                and d.get("secret_hits") == "0"):
            bad.append(f"{ph}: {d or 'no e7_datadir'}")
        if ph != "reset" and not T(rst.get(ph, {}).get("router_keys_unchanged")):
            bad.append(f"{ph}: router_keys_unchanged={rst.get(ph, {}).get('router_keys_unchanged')}")
    if not T(rst.get("reset", {}).get("router_keys_new")):
        bad.append(f"reset: router_keys_new={rst.get('reset', {}).get('router_keys_new')}")
    row("4", not bad, "after each router stop (srv SIGTERM twice, srv SIGKILL, cli SIGTERM) its data dir held no file "
        "under destinations/ or tags/ and none of the 12 Destination secrets; the routers' own key files were "
        "unchanged by a restart; after the data reset srv had new router keys (and the same Destination, row 3)"
        if not bad else "; ".join(bad))
    # 5 the authorization comes from the core only
    bad = []
    for ph in PHASES:
        for n in restarted[ph]:
            b = back.get((ph, n), {})
            want = "1"
            if not (T(b.get("allowlist_enabled")) and b.get("allowlist_keys") == want):
                bad.append(f"{ph}/{n}: allowlist {b.get('allowlist_enabled')}/{b.get('allowlist_keys')}")
        f = fc.get(ph, {})
        if not (f.get("before_keyring") not in (None, "0", "-1") and T(f.get("no_keyring_line"))
                and f.get("after_keyring") == "0"):
            bad.append(f"{ph}: {f or 'no e7_failclosed'}")
    row("5", not bad, "after every restart the allowlist was in force from the session's creation with the core's "
        "keys only (S: C2; C1, C2: S); the restarted side's lookup failed with 'no key ring entry' until the core gave "
        "the key ring again, and worked after it" if not bad else "; ".join(bad))
    # 6 the revoked contact stays refused
    bad = []
    for ph in PHASES:
        d = dl.get(ph, {})
        if not (rres.get(ph, {}).get("c1_resolve") == "0" and num(d, "c1_sent_this_phase", 0) >= 10
                and d.get("c1_to_s_delivered_since_revoke") == "0" and num(d, "s_not_allowlisted", 0) >= 1):
            bad.append(f"{ph}: {rres.get(ph)} {d}")
    row("6", not bad and end.get("c1_to_s_delivered_since_revoke") == "0",
        "C1, revoked before the restarts but still in S's LeaseSet, found S after every restart; none of its "
        "datagrams reached S, S counted them not_allowlisted" if not bad else "; ".join(bad))
    # 7 the same LeaseSet key: each side's allowlist from before the restarts accepts the other
    bad = []
    for ph in PHASES:
        d = dl.get(ph, {})
        if not (d.get("c2_not_allowlisted") == "0" and d.get("s_to_c2_s") not in (None, "-")
                and d.get("c2_to_s_s") not in (None, "-")):
            bad.append(f"{ph}: {d}")
    row("7", not bad, "after every restart S's datagrams passed C2's allowlist (S's static key from before the "
        "restarts) and C2's passed S's: no LeaseSet key changed (C2 not_allowlisted 0)" if not bad else "; ".join(bad))
    # 8 delivery again within the bound
    bad, gaps = [], []
    for ph in PHASES:
        d = dl.get(ph, {})
        a, b = num(d, "c2_to_s_s"), num(d, "s_to_c2_s")
        gaps.append(f"{ph} {d.get('c2_to_s_s')}/{d.get('s_to_c2_s')} s")
        if a is None or b is None or a > DELIVERY_S or b > DELIVERY_S:
            bad.append(f"{ph}: C2->S {d.get('c2_to_s_s')} s, S->C2 {d.get('s_to_c2_s')} s")
        if not (num(before.get(ph, {}), "c2_to_s_last20s", 0) >= 1 and num(before.get(ph, {}), "s_to_c2_last20s", 0) >= 1):
            bad.append(f"{ph}: not flowing before the restart {before.get(ph)}")
    row("8", not bad, f"both directions delivered again within {DELIVERY_S} s of every restart (C2->S/S->C2: "
        f"{', '.join(gaps)})" if not bad else "; ".join(bad))

    failed = 0
    for n, ok, text in rows:
        print(f"  {'OK' if ok else 'FAIL'}(e7): {n}: {text}")
        failed += not ok
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
