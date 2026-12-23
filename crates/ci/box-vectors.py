#!/usr/bin/env python3
"""Independent check of the INIM request box vectors (crates/inim-wire/vectors/box.v1.json).

Written from ADR-024 "The format (frozen)", NIP-44 version 2, RFC 8439,
RFC 5869 and BIP-340, without reading the Rust code; the CBOR profile, the
BIP-340 and X25519 rules and the text rule are those of contact-vectors.py
beside it, itself written from the documents. It recomputes the slot seeds,
checks every request strictly, recomputes its digest with the owner's npub,
verifies and re-creates its signature, seals it again with the stated
one-time key and nonce, opens every cell with the owner's key, takes the
record apart, and gives every refused vector the stated category. Before
that it checks its own NIP-44 against vectors of the NIP. Exit 0 and
"ALL OK" when everything agrees. Standard library only.
"""

import base64
import hashlib
import hmac
import importlib.util
import json
import os
import struct
import sys

_spec = importlib.util.spec_from_file_location(
    "contact_vectors", os.path.join(os.path.dirname(os.path.abspath(__file__)), "contact-vectors.py"))
c = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(c)

SLOTS, CELLS, CELL, RECORD, PLAIN = 8, 3, 1283, 3851, 1024
YEAR = 365 * 86400
REQUEST_DOMAIN, SLOT_DOMAIN = b"INIM/box-request/v1", b"INIM/box-slot/v1"

# The NIP-44 test vectors (nip44.vectors.json, v2.valid.encrypt_decrypt).
NIP44 = [
    ("0000000000000000000000000000000000000000000000000000000000000001",
     "0000000000000000000000000000000000000000000000000000000000000002",
     "0000000000000000000000000000000000000000000000000000000000000001",
     "a",
     "AgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABee0G5VSK0/9YypIObAtDKfYEAjD35uVkHyB0F4DwrcNaCXlCWZKaArsGrY6M9wnuTMxWfp1RTN9Xga8no+kF5Vsb"),
    ("0000000000000000000000000000000000000000000000000000000000000002",
     "0000000000000000000000000000000000000000000000000000000000000001",
     "f00000000000000000000000000000f00000000000000000000000000000000f",
     "\U0001F355\U0001FAC3",
     "AvAAAAAAAAAAAAAAAAAAAPAAAAAAAAAAAAAAAAAAAAAPSKSK6is9ngkX2+cSq85Th16oRTISAOfhStnixqZziKMDvB0QQzgFZdjLTPicCJaV8nDITO+QfaQ61+KbWQIOO2Yj"),
]


# ------------------------------------------------------------ NIP-44 ----
def chacha20(key, nonce, data):
    def rot(v, n):
        return ((v << n) | (v >> (32 - n))) & 0xFFFFFFFF

    def quarter(s, i, j, k, m):
        s[i] = (s[i] + s[j]) & 0xFFFFFFFF
        s[m] = rot(s[m] ^ s[i], 16)
        s[k] = (s[k] + s[m]) & 0xFFFFFFFF
        s[j] = rot(s[j] ^ s[k], 12)
        s[i] = (s[i] + s[j]) & 0xFFFFFFFF
        s[m] = rot(s[m] ^ s[i], 8)
        s[k] = (s[k] + s[m]) & 0xFFFFFFFF
        s[j] = rot(s[j] ^ s[k], 7)

    out = bytearray()
    for block in range((len(data) + 63) // 64):
        init = list(struct.unpack("<4I", b"expand 32-byte k")) + list(struct.unpack("<8I", key)) \
            + [block] + list(struct.unpack("<3I", nonce))
        s = init[:]
        for _ in range(10):
            quarter(s, 0, 4, 8, 12)
            quarter(s, 1, 5, 9, 13)
            quarter(s, 2, 6, 10, 14)
            quarter(s, 3, 7, 11, 15)
            quarter(s, 0, 5, 10, 15)
            quarter(s, 1, 6, 11, 12)
            quarter(s, 2, 7, 8, 13)
            quarter(s, 3, 4, 9, 14)
        stream = struct.pack("<16I", *((a + b) & 0xFFFFFFFF for a, b in zip(s, init)))
        part = data[64 * block:64 * block + 64]
        out += bytes(a ^ b for a, b in zip(part, stream))
    return bytes(out)


def hm(key, msg):
    return hmac.new(key, msg, hashlib.sha256).digest()


def conversation_key(secret, public):
    pt = c.lift_x(int.from_bytes(public, "big"))
    if pt is None:
        raise c.Refused("shape", "no point")
    x = c.point_mul(pt, int.from_bytes(secret, "big"))[0].to_bytes(32, "big")
    return hm(b"nip44-v2", x)


def message_keys(ck, nonce):
    okm, t = b"", b""
    for i in range(1, 4):
        t = hm(ck, t + nonce + bytes([i]))
        okm += t
    return okm[:32], okm[32:44], okm[44:76]


def padded_len(n):
    if n <= 32:
        return 32
    power = 1 << (n - 1).bit_length()
    chunk = 32 if power <= 256 else power // 8
    return chunk * ((n - 1) // chunk + 1)


def nip44_encrypt(ck, plain, nonce):
    key, iv, mac = message_keys(ck, nonce)
    padded = len(plain).to_bytes(2, "big") + plain + bytes(padded_len(len(plain)) - len(plain))
    ct = chacha20(key, iv, padded)
    return b"\x02" + nonce + ct + hm(mac, nonce + ct)


def nip44_decrypt(ck, payload):
    if payload[0] != 2:
        raise c.Refused("shape", "version")
    nonce, ct, tag = payload[1:33], payload[33:-32], payload[-32:]
    key, iv, mac = message_keys(ck, nonce)
    if hm(mac, nonce + ct) != tag:
        raise c.Refused("signature", "mac")
    padded = chacha20(key, iv, ct)
    n = int.from_bytes(padded[:2], "big")
    if not 0 < n or len(padded) != 2 + padded_len(n) or any(padded[2 + n:]):
        raise c.Refused("signature", "padding")
    return padded[2:2 + n]


# ----------------------------------------------------------- request ----
def check_request(raw, owner):
    """Decode, rules, signature. Returns the map and the digest."""
    if len(raw) > PLAIN - 2:
        raise c.Refused("too_large")
    m = c.cbor_decode(raw)
    c.top(m, {"n", "i", "d", "x", "k", "t", "e", "nm", "nt", "z", "sig"})
    if "z" in m:
        c.shape(isinstance(m["z"], dict) and m["z"], "z")
    c.fixed(m, "n", 32)
    c.fixed(m, "i", 16)
    c.shape("d" in m, "d")
    c.dest_ref(m["d"])
    c.statics(m.get("x"))
    c.fixed(m, "k", 32)
    t, e = c.uint(m, "t"), c.uint(m, "e")
    c.opt_text(m, "nm", "name")
    c.opt_text(m, "nt", "note")
    c.fixed(m, "sig", 64)
    c.shape(m["k"] != bytes(32), "k zero")
    c.shape(e > t, "e not after t")
    if e - t > YEAR:
        raise c.Refused("future", "e")
    signed = {k: v for k, v in m.items() if k != "sig"}
    signed["o"] = owner
    d = hashlib.sha256(REQUEST_DOMAIN + c.cbor_encode(signed)).digest()
    if not c.bip340_verify(m["n"], d, m["sig"]):
        raise c.Refused("signature")
    return m, d


def main(path):
    with open(path, encoding="utf-8") as f:
        v = json.load(f)
    n = 0

    def ok(cond, what):
        nonlocal n
        if not cond:
            sys.exit("FAIL " + what)
        n += 1

    for s1, s2, nonce, plain, payload in NIP44:
        pub2 = c.bip340_pub(bytes.fromhex(s2))
        ck = conversation_key(bytes.fromhex(s1), pub2)
        got = nip44_encrypt(ck, plain.encode(), bytes.fromhex(nonce))
        ok(base64.b64encode(got).decode() == payload, "NIP-44 vector")
        ok(nip44_decrypt(ck, got).decode() == plain, "NIP-44 vector back")

    ok(v["version"] == 1 and v["domains"] == {"request": REQUEST_DOMAIN.decode(), "slot": SLOT_DOMAIN.decode()},
       "domains")
    acc = {a["name"]: a for a in v["accounts"]}
    for a in acc.values():
        ok(c.bip340_pub(bytes.fromhex(a["secret"])).hex() == a["npub"], "account " + a["name"])
    owner, seeker = acc[v["owner"]], acc[v["seeker"]]
    opub, osec = bytes.fromhex(owner["npub"]), bytes.fromhex(owner["secret"])
    ok(len(v["slot_seeds"]) == SLOTS, "slots")
    for i, s in enumerate(v["slot_seeds"]):
        ok(hashlib.sha256(SLOT_DOMAIN + opub + bytes([i])).hexdigest() == s, f"slot {i}")
    names = {}
    for e in v["valid"]:
        raw = bytes.fromhex(e["request"])
        m, d = check_request(raw, opub)
        ok(c.cbor_encode(m) == raw, e["name"] + " canonical")
        ok(d.hex() == e["digest"], e["name"] + " digest")
        ok(m["n"].hex() == seeker["npub"], e["name"] + " seeker")
        ok(c.bip340_sign(bytes.fromhex(seeker["secret"]), d, bytes(32)) == m["sig"], e["name"] + " signature")
        plain = len(raw).to_bytes(2, "big") + raw + bytes(PLAIN - 2 - len(raw))
        one = bytes.fromhex(e["one_time"])
        sealed = c.bip340_pub(one) + nip44_encrypt(conversation_key(one, opub), plain, bytes.fromhex(e["nonce"]))
        cell = bytes([1]) + sealed + bytes(CELL - 1 - len(sealed))
        ok(cell.hex() == e["cell"], e["name"] + " cell")
        back = nip44_decrypt(conversation_key(osec, sealed[:32]), sealed[32:])
        ok(len(back) == PLAIN and back == plain, e["name"] + " opened by the owner")
        try:
            nip44_decrypt(conversation_key(bytes.fromhex(acc["carol"]["secret"]), sealed[:32]), sealed[32:])
            ok(False, e["name"] + " opened by another")
        except c.Refused:
            ok(True, "")
        names[cell] = e["name"]
    rec = bytes.fromhex(v["record"]["hex"])
    ok(len(rec) == RECORD and CELLS * CELL + 2 == RECORD and rec[-2:] == bytes(2), "record")
    kinds = []
    for i in range(CELLS):
        cell = rec[i * CELL:(i + 1) * CELL]
        kinds.append({0: "empty", 1: "request"}.get(cell[0], "unknown"))
        ok(cell[0] != 0 or cell == bytes(CELL), "an empty cell is zero")
        ok(cell[0] != 1 or cell in names, "the record's request is one of the cells")
    ok(kinds == v["record"]["cells"], "record cells")
    for e in v["refused"]:
        try:
            check_request(bytes.fromhex(e["request"]), opub)
            got = "ok"
        except c.Refused as r:
            got = r.category
        ok(got == e["category"], f"refused {e['name']}: {got}")
    print(f"ALL OK n={n}")


if __name__ == "__main__":
    main(sys.argv[1])
