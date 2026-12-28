#!/usr/bin/env python3
"""Independent check of the stream vectors (crates/inim-wire/vectors/stream.v1.json).

Written from spec v0.13 §7.11 ("Streams", "Keys") and ADR-026 without reading
the Rust code; the CBOR profile is that of wire-vectors.py beside it, itself
written from ADR-003. It takes every header apart, compares the fields, writes
every map again and compares the bytes, and gives every refused vector the
stated category. Exit 0 and "ALL OK" when everything agrees. Standard library
only.
"""

import base64
import importlib.util
import json
import os
import struct
import sys
import unicodedata

_spec = importlib.util.spec_from_file_location(
    "wire_vectors", os.path.join(os.path.dirname(os.path.abspath(__file__)), "wire-vectors.py"))
w = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(w)
Refused = w.Refused


def head(major, n):
    if n < 24:
        return bytes([major << 5 | n])
    for ai, size in ((24, 1), (25, 2), (26, 4), (27, 8)):
        if n < 1 << 8 * size:
            return bytes([major << 5 | ai]) + n.to_bytes(size, "big")
    raise ValueError(n)


def write(v):
    """The one way to write a value in the profile."""
    if isinstance(v, bytes):
        return head(2, len(v)) + v
    if isinstance(v, str):
        b = v.encode()
        return head(3, len(b)) + b
    if isinstance(v, list):
        return head(4, len(v)) + b"".join(map(write, v))
    if isinstance(v, dict):
        keys = sorted((write(k) for k in v), key=lambda k: (len(k), k))
        by = {write(k): write(x) for k, x in v.items()}
        return head(5, len(v)) + b"".join(k + by[k] for k in keys)
    return head(0, v)


def shape(ok, why):
    if not ok:
        raise Refused("shape", why)


def take(b):
    """One header: its map's bytes, and the rest."""
    n = struct.unpack(">H", b[:2])[0]
    shape(n > 0, "empty")
    if n > 1024:
        raise Refused("too_long")
    if len(b) < 2 + n:
        raise SystemExit("a vector is cut")
    return b[2:2 + n], b[2 + n:]


def versioned(b):
    m = w.cbor(b)
    shape(isinstance(m, dict), "map")
    shape(w.uint(m.get("v")), "v")
    if m["v"] != 1:
        raise Refused("protocol_mismatch")
    return m


def number(v):
    return w.uint(v) and v < 1 << 53


def id16(v):
    shape(isinstance(v, bytes) and len(v) == 16, "id")


def name(n):
    shape(isinstance(n, str) and 1 <= len(n.encode()) <= 255, "name")
    shape(n not in (".", "..") and "/" not in n and "\\" not in n, "name")
    shape(all(unicodedata.category(c) != "Cc" for c in n), "name")


def request(b):
    m = versioned(b)
    shape(w.uint(m.get("t")), "t")
    fields = {1: {"v", "t", "o", "f"}, 2: {"v", "t", "i"}, 5: {"v", "t", "i", "p", "f"}}
    if m["t"] not in fields:
        raise Refused("unknown_type")
    shape(set(m) == fields[m["t"]], "keys")
    id16(m["o"] if m["t"] == 1 else m["i"])
    if "f" in m:
        shape(number(m["f"]), "f")
    if "p" in m:
        shape(isinstance(m["p"], list) and len(m["p"]) <= 32, "p")
        for n in m["p"]:
            name(n)
    return m


def answer(b, to):
    m = versioned(b)
    shape(w.uint(m.get("s")) and m["s"] <= 6, "s")
    keys = {"v", "s"}
    if m["s"] == 0:
        keys |= {1: {"l"}, 2: set(), 5: {"k", "l"}}[to]
    shape(set(m) == keys, "keys")
    shape(number(m.get("l", 0)), "l")
    shape(w.uint(m.get("k", 0)) and m.get("k", 0) <= 1, "k")
    return m


def listing(b):
    out = []
    while b:
        one, b = take(b)
        m = w.cbor(one)
        shape(isinstance(m, dict) and w.uint(m.get("k")) and m["k"] <= 1, "k")
        shape(set(m) == ({"n", "k", "l"} if m["k"] == 0 else {"n", "k"}), "keys")
        name(m["n"])
        shape(number(m.get("l", 0)), "l")
        shape(not out or out[-1]["n"].encode() < m["n"].encode(), "order")
        out.append(m)
    return out


def key(text):
    b = base64.urlsafe_b64decode(text + "=" * (-len(text) % 4))
    m = versioned(b)
    shape(set(m) - {"to"} == {"v", "k", "s", "h"}, "keys")
    for k in {"k", "to"} & set(m):
        shape(isinstance(m[k], bytes) and len(m[k]) == 32 and any(m[k]), k)
    shape(number(m["s"]) and m["s"] > 0 and number(m["h"]), "numbers")
    return m, b


def plain(m):
    return {k: v.hex() if isinstance(v, bytes) else v for k, v in m.items() if k != "v"}


def main(path):
    v = json.load(open(path, encoding="utf-8"))
    n = 0

    def same(name, got, want):
        nonlocal n
        if got != want:
            sys.exit(f"{name}: {got!r} is not {want!r}")
        n += 1

    for e in v["requests"]:
        b, rest = take(bytes.fromhex(e["hex"]))
        m = request(b)
        same(e["name"], (plain(m), write(m), rest), (e["fields"], b, b""))
    for e in v["answers"]:
        b, rest = take(bytes.fromhex(e["hex"]))
        m = answer(b, e["to"])
        same(e["name"], (plain(m), write(m), rest), (e["fields"], b, b""))
    b = bytes.fromhex(v["listing"]["hex"])
    got = listing(b)
    want = [{k: x for k, x in e.items() if x is not None} for e in v["listing"]["entries"]]
    same("listing", got, want)
    same("listing again", b"".join(struct.pack(">H", len(write(m))) + write(m) for m in got), b)
    for e in v["keys"]:
        m, b = key(e["content"])
        fields = {k: e[k] for k in ("k", "s", "h", "to") if e[k] is not None}
        same(e["name"], (plain(m), write(m)), (fields, b))

    def refused(e, f):
        try:
            f()
        except Refused as r:
            same(e["name"], r.category, e["error"])
        else:
            sys.exit(f"{e['name']} was accepted")

    bad = v["invalid"]
    for e in bad["requests"]:
        refused(e, lambda: request(take(bytes.fromhex(e["hex"]))[0]))
    for e in bad["answers"]:
        refused(e, lambda: answer(take(bytes.fromhex(e["hex"]))[0], e["to"]))
    for e in bad["listings"]:
        refused(e, lambda: listing(bytes.fromhex(e["hex"])))
    for e in bad["keys"]:
        refused(e, lambda: key(e["content"]))
    print(f"ALL OK n={n}")


if __name__ == "__main__":
    main(sys.argv[1])
