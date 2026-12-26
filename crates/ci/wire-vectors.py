#!/usr/bin/env python3
"""Independent check of the INIM frame vectors (crates/inim-wire/vectors/wire.v1.json).

Written from spec v0.12 §6.3, ADR-003 (CBOR profile) and docs/plans/p3-binding.md,
without reading the Rust code: decodes every valid vector to the fields the
file states, recomputes the transport ids, reassembles the fragments, and
refuses every malformed vector with the stated category. Exit 0 and "ALL OK"
when everything agrees. Standard library only.
"""

import hashlib
import json
import struct
import sys

FRAME_SIZE = 6571
MAX_FRAGMENTS = 64
TYPES = {1: "HELLO", 2: "EVENT", 3: "ACK", 4: "KP_FETCH", 5: "KP_RESP", 6: "SYNC_REQ",
         7: "SYNC_RESP", 8: "ENROLL_REQ", 9: "ENROLL_RESP", 10: "PING", 11: "OFFER_STATE",
         12: "RECOVERY"}
RESERVED = set(range(32, 37)) | set(range(48, 51))


class Refused(Exception):
    def __init__(self, category, why=""):
        super().__init__(f"{category}: {why}")
        self.category = category


# ---------------------------------------------------------------- CBOR ----
class Dec:
    def __init__(self, b):
        self.b, self.i = b, 0

    def take(self, n):
        if self.i + n > len(self.b):
            raise Refused("cbor", "truncated")
        out = self.b[self.i:self.i + n]
        self.i += n
        return out

    def arg(self, ai):
        if ai < 24:
            return ai
        if ai == 24:
            v = self.take(1)[0]
            if v < 24:
                raise Refused("cbor", "non-shortest")
            return v
        if ai == 25:
            v = struct.unpack(">H", self.take(2))[0]
            if v < 256:
                raise Refused("cbor", "non-shortest")
            return v
        if ai == 26:
            v = struct.unpack(">I", self.take(4))[0]
            if v < 65536:
                raise Refused("cbor", "non-shortest")
            return v
        if ai == 27:
            v = struct.unpack(">Q", self.take(8))[0]
            if v < 2 ** 32:
                raise Refused("cbor", "non-shortest")
            return v
        raise Refused("cbor", "indefinite or reserved")

    def item(self, depth):
        if depth > 8:
            raise Refused("cbor", "too deep")
        ib = self.take(1)[0]
        mt, ai = ib >> 5, ib & 31
        if mt == 7:
            if ai == 20:
                return False
            if ai == 21:
                return True
            if ai == 22:
                return None
            raise Refused("cbor", "simple/float")
        n = self.arg(ai)
        if mt == 0:
            return n
        if mt == 1:
            return -1 - n
        if mt == 2:
            return bytes(self.take(n))
        if mt == 3:
            try:
                return self.take(n).decode("utf-8")
            except UnicodeDecodeError:
                raise Refused("cbor", "utf-8")
        if mt == 4:
            if n > 1024:
                raise Refused("cbor", "too many")
            return [self.item(depth + 1) for _ in range(n)]
        if mt == 5:
            if n > 1024:
                raise Refused("cbor", "too many")
            out, prev = {}, None
            for _ in range(n):
                start = self.i
                k = self.item(depth + 1)
                if not isinstance(k, str):
                    raise Refused("cbor", "key not text")
                kb = self.b[start:self.i]
                if prev is not None:
                    if kb == prev:
                        raise Refused("cbor", "duplicate key")
                    if (len(kb), kb) < (len(prev), prev):
                        raise Refused("cbor", "key order")
                prev = kb
                out[k] = self.item(depth + 1)
            return out
        raise Refused("cbor", "tag")


def cbor(b):
    if not b:
        raise Refused("cbor", "empty")
    d = Dec(b)
    v = d.item(1)
    if d.i != len(b):
        raise Refused("cbor", "trailing")
    return v


def uint(v):
    return isinstance(v, int) and not isinstance(v, bool) and v >= 0


# --------------------------------------------------------------- frames ---
def frame(b):
    if len(b) > FRAME_SIZE:
        raise Refused("too_long")
    m = cbor(b)
    if not isinstance(m, dict):
        raise Refused("shape", "not a map")
    if set(m) - {"v", "t", "id", "fr", "b"}:
        raise Refused("shape", "unknown key")
    if not uint(m.get("v")):
        raise Refused("shape", "v")
    if m["v"] != 1:
        raise Refused("protocol_mismatch")
    t = m.get("t")
    if not uint(t):
        raise Refused("shape", "t")
    if t not in TYPES:
        raise Refused("reserved_type" if t in RESERVED else "unknown_type")
    fid = m.get("id")
    if not isinstance(fid, bytes) or len(fid) != 16:
        raise Refused("shape", "id")
    fr = m.get("fr")
    if fr is not None:
        if not isinstance(fr, list) or len(fr) != 2 or not all(uint(x) for x in fr):
            raise Refused("shape", "fr")
        i, n = fr
        if not 2 <= n <= MAX_FRAGMENTS or i >= n:
            raise Refused("fragment")
    body = m.get("b")
    if not isinstance(body, bytes):
        raise Refused("shape", "b")
    return {"t": t, "id": fid, "fr": fr, "b": body}


def body_map(b, allowed):
    m = cbor(b)
    if not isinstance(m, dict) or set(m) - set(allowed):
        raise Refused("shape", "body keys")
    return m


def event(b):
    m = body_map(b, ["k", "g", "m"])
    k, g, mls = m.get("k"), m.get("g"), m.get("m")
    if not uint(k) or not isinstance(mls, bytes) or not mls:
        raise Refused("shape", "k/m")
    if k == 0 and isinstance(g, bytes) and g:
        return {"k": 0, "g": g.hex(), "m": mls.hex()}
    if k == 1 and g is None:
        return {"k": 1, "m": mls.hex()}
    raise Refused("shape", "kind")


def ack(b):
    m = body_map(b, ["a", "d"])
    a = m.get("a")
    if not isinstance(a, list) or not 1 <= len(a) <= 64:
        raise Refused("shape", "a")
    out = []
    for e in a:
        if not isinstance(e, dict) or set(e) - {"i", "l", "f"}:
            raise Refused("shape", "entry")
        i, lvl = e.get("i"), e.get("l")
        if not isinstance(i, bytes) or len(i) != 16 or lvl not in (0, 1, 2) or isinstance(lvl, bool):
            raise Refused("shape", "entry fields")
        r = {"i": i.hex(), "l": lvl}
        if "f" in e:
            f = e["f"]
            if not isinstance(f, list) or len(f) > 64 or not all(uint(x) and x < 64 for x in f):
                raise Refused("shape", "f")
            if any(x >= y for x, y in zip(f, f[1:])) or lvl != 0:
                raise Refused("shape", "f order/level")
            r["f"] = f
        out.append(r)
    res = {"a": out}
    if "d" in m:
        d = m["d"]
        if not isinstance(d, list) or len(d) != 2 or not uint(d[0]) or not isinstance(d[1], bytes) or len(d[1]) != 8:
            raise Refused("shape", "d")
        res["d"] = [d[0], d[1].hex()]
    return res


def kp_resp(b):
    m = body_map(b, ["q", "k", "e"])
    q = m.get("q")
    if not isinstance(q, bytes) or len(q) != 16:
        raise Refused("shape", "q")
    k, e = m.get("k"), m.get("e")
    if isinstance(k, bytes) and 1 <= len(k) <= 4096 and e is None:
        return {"q": q.hex(), "k": k.hex()}
    if k is None and isinstance(e, str) and 1 <= len(e) <= 32 and all(c.islower() or c.isdigit() or c == "_" for c in e) and e.isascii():
        return {"q": q.hex(), "e": e}
    raise Refused("shape", "k/e")


def offer_state(b):
    # ADR-021 item 9: {w: 32-byte Welcome transport id, n: sequence, s: 0 current | 1 withdrawn},
    # or {w} alone for the invitee's query.
    m = body_map(b, ["w", "n", "s"])
    w = m.get("w")
    if not isinstance(w, bytes) or len(w) != 32:
        raise Refused("shape", "w")
    n, s = m.get("n"), m.get("s")
    if n is None and s is None:
        return {"w": w.hex()}
    if not uint(n) or s not in (0, 1) or isinstance(s, bool):
        raise Refused("shape", "n/s")
    return {"w": w.hex(), "n": n, "s": s}


def b32(x, what):
    if not isinstance(x, bytes) or len(x) != 32:
        raise Refused("shape", what)
    return x.hex()


def recovery(b):
    # ADR-021 item 10: {g, r, x, k} and, by step k, {d} (request), {s} (challenge) or
    # {s, p, sig} (grant); s = {e, a, l, h, d, c}.
    m = body_map(b, ["g", "r", "x", "k", "d", "s", "p", "sig"])
    g, x, k = m.get("g"), m.get("x"), m.get("k")
    if not isinstance(g, bytes) or not 1 <= len(g) <= 1024:
        raise Refused("shape", "g")
    if not uint(x) or x == 0:
        raise Refused("shape", "x")
    keys = {0: {"d"}, 1: {"s"}, 2: {"s", "p", "sig"}}
    if not uint(k) or k not in keys:
        raise Refused("shape", "k")
    if set(m) - {"g", "r", "x", "k"} != keys[k]:
        raise Refused("shape", "keys of step")
    out = {"g": g.hex(), "r": b32(m.get("r"), "r"), "x": x, "k": k}
    if k == 0:
        out["d"] = b32(m["d"], "d")
        return out
    s = m["s"]
    if not isinstance(s, dict) or set(s) != {"e", "a", "l", "h", "d", "c"}:
        raise Refused("shape", "s")
    if not uint(s["e"]) or not uint(s["l"]) or s["l"] > 0xFFFFFFFF:
        raise Refused("shape", "s e/l")
    out["s"] = {"e": s["e"], "a": b32(s["a"], "a"), "l": s["l"], "h": b32(s["h"], "h"),
                "d": b32(s["d"], "d"), "c": b32(s["c"], "c")}
    if k == 2:
        p, sig = m["p"], m["sig"]
        if not isinstance(p, bytes) or not 1 <= len(p) <= 16384:
            raise Refused("shape", "p")
        if not isinstance(sig, bytes) or not 1 <= len(sig) <= 8192:
            raise Refused("shape", "sig")
        out["p"] = p.hex()
        out["sig"] = sig.hex()
    return out


def ids(x, most, what, size=16):
    if not isinstance(x, bytes) or len(x) % size or len(x) > most * size:
        raise Refused("shape", what)
    return [x[i:i + size].hex() for i in range(0, len(x), size)]


def b8(x, what):
    if not isinstance(x, bytes) or len(x) != 8:
        raise Refused("shape", what)
    return x.hex()


def sync_req(b):
    # ADR-021 item 14: {g, k: 0, f, e, d, b, h, a?} compares, {g, k: 1, w} asks for frames.
    m = body_map(b, ["g", "k", "f", "e", "d", "b", "h", "a", "w"])
    g, k = m.get("g"), m.get("k")
    if not isinstance(g, bytes) or not 1 <= len(g) <= 1024 or not uint(k):
        raise Refused("shape", "g/k")
    if k == 1:
        if set(m) != {"g", "k", "w"}:
            raise Refused("shape", "keys")
        w = ids(m["w"], 64, "w")
        if not w:
            raise Refused("shape", "w")
        return {"g": g.hex(), "k": 1, "w": w}
    if k != 0 or set(m) - {"a"} != {"g", "k", "f", "e", "d", "b", "h"}:
        raise Refused("shape", "keys")
    if not uint(m["f"]) or not uint(m["e"]) or not isinstance(m["b"], list) or len(m["b"]) > 512:
        raise Refused("shape", "f/e/b")
    out, last = [], None
    for x in m["b"]:
        if not isinstance(x, list) or len(x) != 3 or not uint(x[0]) or not uint(x[1]) or x[1] > 16:
            raise Refused("shape", "bucket")
        # ascending; an epoch is either whole (16) or in parts
        if last and not (x[0] > last[0] or (x[0] == last[0] and x[1] < 16 and last[1] < x[1])):
            raise Refused("shape", "bucket order")
        last = x
        out.append([x[0], x[1], b8(x[2], "print")])
    r = {"g": g.hex(), "k": 0, "f": m["f"], "e": m["e"], "d": b8(m["d"], "d"), "b": out,
         "h": ids(m["h"], 128, "h")}
    if "a" in m:
        a = m["a"]
        if not isinstance(a, list) or len(a) != 2 or not all(uint(x) for x in a):
            raise Refused("shape", "a")
        r["a"] = a
    return r


def sync_resp(b):
    # ADR-021 item 14: {q, l, m, c?} and where the answerer stands: {e, d, n?} or {r}.
    m = body_map(b, ["q", "l", "m", "c", "e", "d", "n", "r"])
    q, lst, o = m.get("q"), m.get("l"), m.get("m")
    if not isinstance(q, bytes) or len(q) != 16 or not isinstance(lst, list) or len(lst) > 352:
        raise Refused("shape", "q/l")
    out, n, last = [], 0, -1
    for x in lst:
        if not isinstance(x, list) or len(x) != 3 or not uint(x[0]) or x[0] <= last:
            raise Refused("shape", "list")
        last = x[0]
        a, c = ids(x[1], 352, "messages"), ids(x[2], 352, "changes")
        n += len(a) + len(c)
        out.append([x[0], a, c])
    if n > 352 or not uint(o) or o > 2 or (o == 0 and lst) or (o == 2) != ("c" in m) or (o == 2 and not lst):
        raise Refused("shape", "m")
    r = {"q": q.hex(), "l": out, "m": o}
    if o == 2:
        if not uint(m["c"]):
            raise Refused("shape", "c")
        r["c"] = m["c"]
    if set(m) & {"e", "d", "n", "r"} == {"r"}:
        if not uint(m["r"]):
            raise Refused("shape", "r")
        r["r"] = m["r"]
        return r
    if "r" in m or not uint(m.get("e")):
        raise Refused("shape", "e/r")
    r["e"], r["d"] = m["e"], b8(m.get("d"), "d")
    if "n" in m:
        w = m["n"]
        if not isinstance(w, list) or len(w) != 2 or not uint(w[0]):
            raise Refused("shape", "n")
        names = ids(w[1], 64, "n", 8)
        if not names:
            raise Refused("shape", "n")
        r["n"] = [w[0], names]
    return r


def hello(b):
    m = body_map(b, ["vs", "fs", "mf"])
    return {"vs": m["vs"], "fs": m["fs"], "mf": m["mf"]}


def empty(b):
    if body_map(b, []) != {}:
        raise Refused("shape", "not empty")
    return {}


def tid(domain, *parts):
    h = hashlib.sha256(domain)
    for p in parts:
        h.update(struct.pack(">Q", len(p)))
        h.update(p)
    return h.digest()


BODY = {1: hello, 2: event, 3: ack, 4: empty, 5: kp_resp, 6: sync_req, 7: sync_resp, 10: empty,
        11: offer_state, 12: recovery}


def main(path):
    v = json.load(open(path))
    assert v["frame_size"] == FRAME_SIZE and v["wire_version"] == 1
    n = 0
    for e in v["valid"]:
        raw = bytes.fromhex(e["hex"])
        f = frame(raw)
        want = e["frame"]
        assert f["t"] == want["t"] and TYPES[f["t"]] == want["type"], e["name"]
        assert f["id"].hex() == want["id"] and f["b"].hex() == want["b"], e["name"]
        assert (f["fr"] or None) == want["fr"], e["name"]
        if e["body"] is not None:
            got = BODY[f["t"]](f["b"])
            exp = {k: val for k, val in e["body"].items() if k not in ("transport_id", "recipient")}
            assert got == exp, (e["name"], got, exp)
        if f["t"] == 2:
            m = bytes.fromhex(e["body"]["m"])
            if e["body"]["k"] == 0:
                t = tid(b"INIM/i2p/msg/v1", m)
            else:
                t = tid(b"INIM/i2p/welcome/v1", bytes.fromhex(e["body"]["recipient"]), m)
            assert t.hex() == e["body"]["transport_id"], e["name"]
            assert f["id"] == t[:16], e["name"] + ": frame id is the transport id prefix"
        n += 1
    fr = v["fragments"]
    pieces = {}
    count = None
    for hx in fr["frames"]:
        raw = bytes.fromhex(hx)
        assert len(raw) <= FRAME_SIZE
        f = frame(raw)
        i, cnt = f["fr"]
        count = cnt if count is None else count
        assert cnt == count
        pieces[i] = f["b"]
    body = b"".join(pieces[i] for i in range(count))
    assert len(body) == fr["body_len"] and hashlib.sha256(body).hexdigest() == fr["body_sha256"]
    bad = 0
    for e in v["invalid"]:
        raw = bytes.fromhex(e["hex"])
        fn = {"frame": frame, "event": event, "ack": ack, "kp_resp": kp_resp,
              "offer_state": offer_state, "recovery": recovery, "sync_req": sync_req,
              "sync_resp": sync_resp}[e["level"]]
        try:
            fn(raw)
        except Refused as r:
            assert r.category == e["error"], (e["name"], r.category, e["error"])
            bad += 1
            continue
        raise AssertionError(f"{e['name']}: accepted")
    print(f"ALL OK: {n} valid, {len(fr['frames'])} fragments reassembled, {bad} malformed refused")


if __name__ == "__main__":
    main(sys.argv[1])
