#!/usr/bin/env python3
"""Rows of the E-5 stand mode e5 (docs/plans/e5-test-matrix.md).

Reads the probe's facts (e5_* lines of e5.txt) and the routers' configs, and
prints one line per row: '  OK(e5): <row>: ...' or '  FAIL(e5): <row>: ...'.
A missing fact is a FAIL, never a pass. Exit status 1 if any row failed.

usage: e5-verdict.py <e5.txt> <srv i2pd.conf> <cli i2pd.conf>
"""
import sys

STATUS_SUCCESS, STATUS_FAILURE, STATUS_NO_LEASESET = 4, 5, 21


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
    if len(argv) != 4:
        print(__doc__)
        return 2
    cl, srv_conf, cli_conf = read(argv[1]), read(argv[2]), read(argv[3])
    if cl is None or srv_conf is None or cli_conf is None:
        print("  FAIL(e5): inputs: e5.txt or an i2pd.conf missing")
        return 1
    rows = []

    def row(n, ok, text):
        rows.append((n, bool(ok), text))

    def one(prefix):
        return facts(cl, prefix).get("", {})

    T = lambda v: v == "True"   # noqa: E731
    c0 = one("e5_c0")
    base = facts(cl, "e5_baseline")
    base_st = one("e5_baseline_status")
    s2 = one("e5_step2")
    tm = {}
    for line in cl.splitlines():
        if line.startswith("e5_time "):
            tm.update(dict(w.split("=", 1) for w in line.split()[1:] if "=" in w))
    s3, s3d = one("e5_step3"), one("e5_step3_down")
    cached, expired = one("e5_c1_cached"), one("e5_c1_expired")
    own = one("e5_owner_send")
    s4 = one("e5_step4")
    after4 = facts(cl, "e5_after_step4")
    fresh = facts(cl, "e5_fresh")
    stream = facts(cl, "e5_stream")
    end = one("e5_end")
    ups = None
    for line in cl.splitlines():
        if line.startswith("e5_c1_session_up_after_removal="):
            ups = line.split()[0].split("=", 1)[1]

    # 0
    hooks = [n for n, c in (("srv", srv_conf), ("cli", cli_conf)) if "inim.test." in c]
    row("0", not hooks, "no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" if not hooks
        else f"inim.test.* in {','.join(hooks)}")
    # C0
    owners = ["S", "C1", "C2", "C3"]
    ok = (bool(c0) and all(T(c0.get(f"{n}_accepted")) and T(c0.get(f"{n}_on_all_floodfills")) for n in owners)
          and T(c0.get("subscribe")) and T(c0.get("allowlist_set")) and c0.get("allowed") == "3"
          and T(c0.get("srv_keyring")) and T(c0.get("cli_keyring")))
    row("C0", ok, "S, C1, C2, C3 accepted and on both floodfills; allowlist on with 3 keys; key rings both ways; "
        "subscribed" if ok else f"{c0 or 'e5_c0 missing'}")
    # 1
    C = ["C1", "C2", "C3"]
    ok = all(c in base and base[c].get("resolve_S") == "0" and T(base[c].get("S_identity"))
             and base[c].get("S_resolves") == "0" and T(base[c].get(f"{c}_identity"))
             and T(base[c].get("ping")) and T(base[c].get("pong")) for c in C) \
        and base_st.get("ecies_sessions") == "3"
    row("1", ok, "each Ci and S resolve each other; pings and pongs delivered; S has 3 sessions" if ok
        else f"baseline {base} status {base_st}")
    # 2
    T2 = num(s2, "T2")
    pub, ver = num(s2, "published_ev"), num(s2, "verified_ev")
    to_ver = num(tm, "republish_to_verified_seen_s")
    to_ff = [num(tm, k) for k in sorted(tm) if k.startswith("republish_to_ff") and k.endswith("_updated_s")]
    ok = (T2 is not None and T(s2.get("accept_line")) and pub is not None and pub >= T2
          and ver is not None and ver >= T2 and to_ver is not None and to_ver <= 180
          and len(to_ff) == 2 and all(x is not None and x <= 180 for x in to_ff))
    row("2", ok, f"T2={s2.get('T2')} accepted; leaseset_published {s2.get('published_ev')}, leaseset_verified "
        f"{s2.get('verified_ev')} after {tm.get('republish_to_verified_seen_s')} s; floodfills updated after "
        f"{','.join(str(x) for x in to_ff)} s" if ok else f"step2 {s2} times {tm}")
    # 3
    c1, c3, c2 = stream.get("C1", {}), stream.get("C3", {}), stream.get("C2", {})
    ok = (num(c1, "after_verified_before_removal", 0) >= 3 and num(c3, "after_verified_before_removal", 0) >= 3
          and c1.get("revoked_before_removal") == "0" and c3.get("revoked_before_removal") == "0")
    row("3", ok, f"after verification and before the removal S got {c1.get('after_verified_before_removal')} of C1's "
        f"and {c3.get('after_verified_before_removal')} of C3's datagrams; no revoke before the removal"
        if ok else f"C1 {c1} C3 {c3} down {s3d}")
    # 4
    ok = (T(s3.get("ok")) and s3.get("allowed") == "2" and s3.get("revoked") == "1"
          and s3.get("ecies_sessions") == "3,2" and T(s3d.get("event"))
          and c1.get("sent_after_removal_delivered") == "0" and own.get("reply_reached_S") == "False"
          and num(c1, "sent", 0) > num(c1, "delivered", 0))
    row("4", ok, f"allowlist.remove: allowed=2 revoked=1 sessions 3->2, session_down revoked; none of C1's "
        f"datagrams sent after the removal reached S (the last delivered one was sent "
        f"{c1.get('last_before_removal_ms', '?').lstrip('-')} ms before it)" if ok else f"step3 {s3} down {s3d} C1 {c1} owner_send {own}")
    # 5
    ok = (own.get("status") == str(STATUS_FAILURE) and own.get("c1_received") == "False"
          and T(own.get("refusal_line")) and ups == "0" and num(own, "c1_session_age_s", 0) >= 125)
    row("5", ok, f"S's datagram to the revoked C1 (its session {own.get('c1_session_age_s')} s old): "
        f"MessageStatus 5, not received, refusal line, no new session" if ok
        else f"owner_send {own} session_up_after_removal={ups}")
    # 6
    ok = (T(s4.get("ok")) and T(s4.get("removed")) and T(s4.get("evicted_line"))
          and s4.get("late2_status") == str(STATUS_NO_LEASESET) and s4.get("c1_received") == "False")
    row("6", ok, "keyring.remove: removed, LeaseSet cache evicted; S's next datagram to C1: MessageStatus 21"
        if ok else f"step4 {s4}")
    # 7
    ok = (cached.get("resolve") == "0" and T(cached.get("S_identity"))
          and expired.get("resolve") == "1" and T(expired.get("dh_not_found")))
    row("7", ok, f"C1 read its cached copy after the removal; at the bound it could not "
        f"(first failure {tm.get('c1_cache_first_fail', '?')}, {tm.get('first_fail_minus_earliest_expiry_s', '?')} s "
        f"after the earliest expiry)" if ok else f"cached {cached} expired {expired}")
    # 8
    ok = all(r in fresh and fresh[r].get("resolve") == "1" and T(fresh[r].get("dh_not_found"))
             and T(fresh[r].get("after_verified")) for r in ("R1", "R3"))
    row("8", ok, "R1 (K1) and R3 (K3), fresh: result=1, Client cookie DH not found" if ok
        else f"R1 {fresh.get('R1')} R3 {fresh.get('R3')}")
    # 9
    a3 = after4.get("C3", {})
    ok = (num(c3, "sent_after_removal_delivered", 0) >= 3 and c3.get("revoked_down") == "0"
          and a3.get("status") == str(STATUS_SUCCESS) and T(a3.get("received")))
    row("9", ok, f"C3 (LeaseSet only): {c3.get('sent_after_removal_delivered')} datagrams after the removal "
        f"delivered, no revoke, S->C3 delivered after step 4" if ok else f"C3 {c3} after {a3}")
    # 10
    a2, r2 = after4.get("C2", {}), fresh.get("R2", {})
    ok = (c2.get("revoked_down") == "0" and num(c2, "window_ratio", 0) >= 0.95
          and r2.get("resolve") == "0" and T(r2.get("S_identity")) and T(r2.get("after_verified"))
          and a2.get("status") == str(STATUS_SUCCESS) and T(a2.get("received")))
    row("10", ok, f"C2 (control): {c2.get('window_ratio')} of its datagrams delivered, no revoke; R2 (K2) "
        f"resolves S; S->C2 delivered after step 4" if ok else f"C2 {c2} R2 {r2} after {a2}")
    # 11
    ok = num(end, "not_allowlisted", 0) >= 1 and end.get("allowlist_keys") == "2"
    row("11", ok, f"S: not_allowlisted={end.get('not_allowlisted')}, allowlist keys 2" if ok else f"end {end}")

    failed = 0
    for n, ok, text in rows:
        print(f"  {'OK' if ok else 'FAIL'}(e5): {n}: {text}")
        failed += not ok
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
