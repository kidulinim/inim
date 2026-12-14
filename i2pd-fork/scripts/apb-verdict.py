#!/usr/bin/env python3
"""Rows of the Appendix B stand mode apb (docs/plans/appendix-b-test-matrix.md).

Reads the probe's facts (apb_* lines of apb.txt) and the routers' logs, and
prints one line per row: '  OK(apb): <row>: ...' or '  FAIL(apb): <row>: ...'.
A missing fact is a FAIL, never a pass. Exit status 1 if any row failed.

usage: apb-verdict.py <apb.txt> <srv.log> <cli.log> <srv i2pd.conf> <cli i2pd.conf>
                      <i2pd source dir> <ff log> [<ff log> ...]
"""
import os
import re
import sys

SESSION_REFUSED, SESSION_CREATED, SESSION_UPDATED, SESSION_INVALID = 4, 1, 2, 3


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


def main(argv):
    if len(argv) < 8:
        print(__doc__)
        return 2
    cl, srv, cli, srv_conf, cli_conf, src = (read(a) if i < 5 else a for i, a in enumerate(argv[1:7]))
    ffs = [read(a) for a in argv[7:]]
    rows = []

    def row(n, ok, text):
        rows.append((n, bool(ok), text))

    if cl is None or srv is None or cli is None or any(f is None for f in ffs):
        print("  FAIL(apb): inputs: apb.txt, srv.log, cli.log or a floodfill log missing")
        return 1
    dest = facts(cl, "apb_dest")
    need = ["S0", "C", "S4", "S5", "S7", "N", "R2a", "R2b", "R3a", "R3b", "R4a", "R4b", "R4c"]
    if any(k not in dest or not dest[k].get("ident") or not dest[k].get("store_hash") for k in need):
        print("  FAIL(apb): inputs: apb_dest lines missing for " +
              ",".join(k for k in need if k not in dest))
        return 1

    # 0
    hooks = [c for c in (srv_conf, cli_conf) if c is None or "inim.test." in c]
    row("0", not hooks, "no test hooks configured (no inim.test.* in srv/cli i2pd.conf)" if not hooks
        else "inim.test.* option present in a router config, or a config missing")

    # C0
    c0 = facts(cl, "apb_c0").get("", {})
    ok = all(c0.get(k) == "True" for k in ("s0_accepted", "s0_first_accept", "s0_on_all_floodfills",
                                           "c_accepted", "keyring_s0", "resolved_s0"))
    row("C0", ok, "S0 accepted (first accept line), on both floodfills; C accepted; key ring entry set; "
        "C resolved S0" if ok else f"{c0}")

    # 1
    xs = facts(cl, "apb_x")
    want = {"x1": "inim.requireClientAuthLeaseSet_is_not_true", "x2": "inim.requireClientAuthLeaseSet_is_not_true",
            "x3": "inim.requireClientAuthLeaseSet_is_not_true", "x4": "i2cp.leaseSetType_is_not_5",
            "x5": "i2cp.leaseSetAuthType_is_not_1_(DH)"}
    bad = [t for t, r in want.items()
           if xs.get(t, {}).get("status") != str(SESSION_REFUSED) or xs.get(t, {}).get("refusal_lines") != "1"
           or r not in xs.get(t, {}).get("reason", "")]
    n_lines = srv.count("I2CP: B-01/B-03: session refused:")
    nn = facts(cl, "apb_n").get("", {})
    ok = not bad and n_lines == 5 and nn.get("status") == str(SESSION_CREATED)
    row("1", ok, "sessions that can publish without the require option, with type 3 or with auth 2 refused "
        "(SessionStatus 4, 5 srv.log lines with their reasons); N (dontPublishLeaseSet=true) created" if ok
        else f"wrong: {bad}; srv.log session-refused lines={n_lines} (want 5); N={nn}")

    # 2
    rc = facts(cl, "apb_reconf").get("", {})
    r_lines = srv.count("I2CP: B-01/B-03: reconfigure refused:")
    ok = (rc.get("n_keep_private") == str(SESSION_UPDATED) and rc.get("n_make_public") == str(SESSION_INVALID)
          and rc.get("n_refusal_lines") == "1" and r_lines == 1
          and rc.get("s0_require_false") == str(SESSION_UPDATED) and rc.get("s0_type3_refused_lines") == "1")
    row("2", ok, "reconfigure: N kept private -> 2; N made public -> 3 (one srv.log line); S0 with "
        "require=false -> 2, its type-3 LeaseSet still refused" if ok
        else f"{rc}; srv.log reconfigure-refused lines={r_lines} (want 1)")

    rs = facts(cl, "apb_r")

    def refused(name, text):
        r = rs.get(name, {})
        return r.get("f12_lines") == "1" and "refused" in r.get("line", "") and text in r.get("line", "")

    def show(*names):
        return "; ".join(f"{n}: {rs.get(n, {}).get('line', 'missing')}" for n in names)

    # 3
    ok = refused("R2a", "LeaseSet2_of_type_3_refused,_not_published") and \
        refused("R2b", "LeaseSet_(type_1)_refused,_not_published")
    row("3", ok, "type-3 LeaseSet2 and type-1 LeaseSet refused, not published" if ok else show("R2a", "R2b"))
    # 4
    ok = refused("R3a", "no_ECIES-X25519_LeaseSet_key_in_this_session") and \
        refused("R3b", "the_session's_ECIES-X25519_key_must_be_one_client-auth_entry")
    row("4", ok, "Encrypted LeaseSet2 without the session's X25519 key, or with another one, refused" if ok
        else show("R3a", "R3b"))
    # 5
    ok = refused("R4a", "no_per-client_auth") and \
        refused("R4b", "the_session's_ECIES-X25519_key_must_be_one_client-auth_entry") and \
        refused("R4c", "per-client_auth_is_PSK,_not_DH")
    row("5", ok, "no client auth, PSK with random keys, PSK with the session's own key: all refused" if ok
        else show("R4a", "R4b", "R4c"))

    # 6
    s4 = facts(cl, "apb_s4").get("", {})
    keys_read = "auth keys read" in srv
    ok = (s4.get("accepted") == "True" and s4.get("keyring") == "True" and s4.get("on_all_floodfills") == "True"
          and s4.get("resolve") == "1" and int(s4.get("cookie_not_found_lines", "0") or 0) >= 1 and not keys_read)
    row("6", ok, "S4's LeaseSet accepted; i2cp.leaseSetClient.dh.000 did not add C (HostReply 1, 'Client cookie "
        "DH not found'); no 'auth keys read' in srv.log" if ok else f"{s4}; 'auth keys read' in srv.log={keys_read}")
    # 7
    s5 = facts(cl, "apb_s5").get("", {})
    ok = all(s5.get(k) == "True" for k in ("accepted", "keyring", "on_all_floodfills", "identity_ok")) \
        and s5.get("resolve") == "0"
    row("7", ok, "S5 with i2cp.leaseSetClient.psk.000: DH LeaseSet accepted, C resolved it" if ok else f"{s5}")
    # 8
    pk = facts(cl, "apb_privkey")
    ok = all(pk.get(t, {}).get("status") == str(SESSION_REFUSED) and pk.get(t, {}).get("rejected_lines") == "1"
             for t in ("P6a", "P6b"))
    row("8", ok, "i2cp.leaseSetPrivKey refused on srv (owner side) and on cli (client side), SessionStatus 4 "
        "and the log line on each" if ok else f"{pk}")
    # 9
    s7 = facts(cl, "apb_s7").get("", {})
    hits = []
    for sub in ("libi2pd", "libi2pd_client", "daemon"):
        for root, _, files in os.walk(os.path.join(src, sub)):
            for fn in files:
                if fn.endswith((".cpp", ".h")):
                    t = read(os.path.join(root, fn)) or ""
                    if "leaseSetSecret" in t:
                        hits.append(fn)
    srcs = os.path.isdir(os.path.join(src, "libi2pd"))
    ok = all(s7.get(k) == "True" for k in ("accepted", "keyring", "on_all_floodfills", "identity_ok")) \
        and s7.get("resolve") == "0" and srcs and not hits
    row("9", ok, "S7 with i2cp.leaseSetSecret: accepted under the store hash without a secret, C resolved its b33; "
        "no leaseSetSecret in the pinned sources" if ok else f"{s7}; sources found={srcs}; hits={hits}")

    # 10: recount from the floodfill logs themselves
    def stores(key):
        return sum(1 for f in ffs for ln in f.splitlines() if "Store request:" in ln and ln.rstrip().endswith(" for " + key))

    def on_both(key):
        return all(any("Store request:" in ln and ln.rstrip().endswith(" for " + key) for ln in f.splitlines()) for f in ffs)
    never = {n: dest[n]["ident"] for n in ("N", "R2a", "R2b")}
    never.update({n: dest[n]["store_hash"] for n in ("R3a", "R3b", "R4a", "R4b", "R4c")})
    leaked = {n: stores(k) for n, k in never.items() if stores(k)}
    missing = [n for n in ("S0", "S4", "S5", "S7") if not on_both(dest[n]["store_hash"])]
    lk = facts(cl, "apb_lookup")
    look_ok = lk.get("N", {}).get("resolve") == "1" and lk.get("R2a", {}).get("resolve") == "1"
    ok = not leaked and not missing and look_ok and len(ffs) >= 2
    row("10", ok, "no floodfill stored N, R2a, R2b, R3a, R3b, R4a, R4b or R4c; S0, S4, S5, S7 on both; C's lookups "
        "of N and R2a: HostReply 1" if ok else f"stored: {leaked}; not on both: {missing}; lookups: {lk}")
    # 11
    dg = facts(cl, "apb_datagram").get("", {})
    ok = dg.get("c_to_s0") == "True" and dg.get("s0_to_c") == "True"
    row("11", ok, "a datagram from C reached S0 and S0's reply reached C" if ok else f"{dg}")
    # 12
    allowed = {dest[n]["store_hash"] for n in ("S0", "S4", "S5", "S7")}
    acc = re.findall(r"I2CP: F-12: Encrypted LeaseSet2 accepted: store hash ([a-z2-7]+)", srv)
    foreign = sorted(set(acc) - allowed)
    refusals = [ln for ln in srv.splitlines() if "I2CP: F-12:" in ln and "refused" in ln]
    ok = acc and not foreign and len(refusals) == 8
    row("12", ok, f"srv.log: {len(acc)} accept lines, all for S0, S4, S5 or S7; 8 F-12 refusal lines" if ok
        else f"accept lines for other store hashes: {foreign}; F-12 refusal lines={len(refusals)} (want 8)")

    for n, ok, text in rows:
        print(f"  {'OK' if ok else 'FAIL'}(apb): {n}: {text}")
    return 0 if all(ok for _, ok, _ in rows) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
