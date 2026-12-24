#!/usr/bin/env python3
"""Independent check of the records of the INIM request box
(crates/inim-els/tests/vectors/box-record.txt).

Written from ADR-024 "The format (frozen)", the I2P specifications "Encrypted
LeaseSet" and "Red25519", RFC 8032 (Ed25519), RFC 5869 (HKDF) and RFC 8439
(ChaCha20), without reading the Rust code. For every record: the slot's seed
from the npub, the Ed25519 key, the blinded key of the UTC day, the key in the
network database, the outer layer (made again and taken off) and the signature
(verified and made again). Every refused one must fail for a reason named
here. Before that it checks its own primitives against vectors of the RFCs.
Exit 0 and "ALL OK" when everything agrees. Standard library only.
"""

import datetime
import hashlib
import hmac
import struct
import sys

P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
ST_A, ST_B = b"\x00\x07", b"\x00\x0b"


# ----------------------------------------------- Ed25519 (RFC 8032, 5.1) ----
def recover_x(y, sign):
    if y >= P:
        return None
    x2 = (y * y - 1) * pow(D * y * y + 1, P - 2, P) % P
    if x2 == 0:
        return None if sign else 0
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P:
        x = x * pow(2, (P - 1) // 4, P) % P
    if (x * x - x2) % P:
        return None
    return P - x if x & 1 != sign else x


def add(p, q):
    a = (p[1] - p[0]) * (q[1] - q[0]) % P
    b = (p[1] + p[0]) * (q[1] + q[0]) % P
    c = 2 * p[3] * q[3] * D % P
    d = 2 * p[2] * q[2] % P
    e, f, g, h = b - a, d - c, d + c, b + a
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def mul(s, p):
    q = (0, 1, 1, 0)
    while s:
        if s & 1:
            q = add(q, p)
        p = add(p, p)
        s >>= 1
    return q


def equal(p, q):
    return (p[0] * q[2] - q[0] * p[2]) % P == 0 and (p[1] * q[2] - q[1] * p[2]) % P == 0


GY = 4 * pow(5, P - 2, P) % P
GX = recover_x(GY, 0)
G = (GX, GY, 1, GX * GY % P)


def compress(p):
    z = pow(p[2], P - 2, P)
    x, y = p[0] * z % P, p[1] * z % P
    return (y | (x & 1) << 255).to_bytes(32, "little")


def decompress(b):
    y = int.from_bytes(b, "little")
    sign, y = y >> 255, y & (1 << 255) - 1
    x = recover_x(y, sign)
    return None if x is None else (x, y, 1, x * y % P)


def scalar(seed):
    a = int.from_bytes(hashlib.sha512(seed).digest()[:32], "little")
    return (a & (1 << 254) - 8) | 1 << 254


def h512(*parts):
    return int.from_bytes(hashlib.sha512(b"".join(parts)).digest(), "little") % L


def verify(pub, msg, sig):
    a, r, s = decompress(pub), decompress(sig[:32]), int.from_bytes(sig[32:], "little")
    if a is None or r is None or s >= L:
        return False
    return equal(mul(s, G), add(r, mul(h512(sig[:32], pub, msg), a)))


# ------------------------------------------------------ HKDF, ChaCha20 ----
def hkdf(salt, ikm, info, n):
    prk = hmac.new(salt, ikm, hashlib.sha256).digest()
    out, t, i = b"", b"", 1
    while len(out) < n:
        t = hmac.new(prk, t + info + bytes([i]), hashlib.sha256).digest()
        out, i = out + t, i + 1
    return out[:n]


def chacha20(key, nonce, data, counter):
    def quarter(s, a, b, c, d):
        for x, y, z, r in ((a, b, d, 16), (c, d, b, 12), (a, b, d, 8), (c, d, b, 7)):
            s[x] = (s[x] + s[y]) & 0xFFFFFFFF
            v = s[z] ^ s[x]
            s[z] = (v << r | v >> 32 - r) & 0xFFFFFFFF

    out = bytearray()
    for i in range(0, len(data), 64):
        st = list(struct.unpack("<4I", b"expand 32-byte k") + struct.unpack("<8I", key)
                  + (counter + i // 64,) + struct.unpack("<3I", nonce))
        w = st[:]
        for _ in range(10):
            quarter(w, 0, 4, 8, 12), quarter(w, 1, 5, 9, 13)
            quarter(w, 2, 6, 10, 14), quarter(w, 3, 7, 11, 15)
            quarter(w, 0, 5, 10, 15), quarter(w, 1, 6, 11, 12)
            quarter(w, 2, 7, 8, 13), quarter(w, 3, 4, 9, 14)
        block = struct.pack("<16I", *((x + y) & 0xFFFFFFFF for x, y in zip(w, st)))
        out += bytes(x ^ y for x, y in zip(data[i:i + 64], block))
    return bytes(out)


def own_primitives():
    # RFC 8032 7.1, test 2
    sk = bytes.fromhex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb")
    pk = bytes.fromhex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c")
    sig = bytes.fromhex("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
                        "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00")
    assert compress(mul(scalar(sk), G)) == pk
    assert verify(pk, b"\x72", sig) and not verify(pk, b"\x73", sig)
    # RFC 5869 A.1
    assert hkdf(bytes(range(13)), b"\x0b" * 22, bytes(range(0xF0, 0xFA)), 42).hex() == (
        "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865")
    # RFC 8439 2.4.2
    text = (b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip "
            b"for the future, sunscreen would be it.")
    c = chacha20(bytes(range(32)), bytes.fromhex("000000000000004a00000000"), text, 1)
    assert c[:16].hex() == "6e2e359a2568f98041ba0728dd0d6981" and c[-2:].hex() == "874d"


# ---------------------------------------------------- a slot and its day ----
def slot_day(seed, day):
    """The blinded secret and public key and the subcredential."""
    a = scalar(seed)
    pub = compress(mul(a, G))
    date = (datetime.date(1970, 1, 1) + datetime.timedelta(day)).strftime("%Y%m%d").encode()
    s = hkdf(hashlib.sha256(b"I2PGenerateAlpha" + pub + ST_A + ST_B).digest(), date, b"i2pblinding1", 64)
    a1 = (a + int.from_bytes(s, "little")) % L
    pub1 = compress(mul(a1, G))
    cred = hashlib.sha256(b"credential" + pub + ST_A + ST_B).digest()
    return a1, pub1, hashlib.sha256(b"subcredential" + cred + pub1).digest()


def layer(sub, published, salt, data):
    k = hkdf(salt, sub + struct.pack(">I", published), b"ELS2_L1K", 44)
    return chacha20(k[:32], k[32:], data, 1)


def why_not(b, pub1):
    """Why a record is none of this key; None if it is one."""
    if len(b) < 44 + 32 + 64 or b[:2] != ST_B:
        return "shape"
    if struct.unpack(">H", b[40:42])[0]:
        return "offline keys"
    if 44 + struct.unpack(">H", b[42:44])[0] + 64 != len(b):
        return "length"
    if b[2:34] != pub1:
        return "key"
    if not verify(pub1, b"\x05" + b[:-64], b[-64:]):
        return "signature"
    return None


REASONS = {
    "another_day": "key", "another_key": "key", "a_changed_key_type": "shape",
    "a_changed_time": "signature", "a_changed_term": "signature", "offline_keys": "offline keys",
    "a_changed_payload": "signature", "a_changed_signature": "signature", "cut": "length",
    "longer": "length", "a_length_that_does_not_add_up": "length", "nothing": "shape",
}


def main(path):
    own_primitives()
    blocks = []
    with open(path, encoding="ascii") as f:
        for line in f:
            if line.startswith("#"):
                continue
            k, v = line.rstrip("\n").split(" ", 1)
            if k in ("record", "refused"):
                blocks.append({})
            blocks[-1][k] = v

    def ok(cond, what):
        if not cond:
            sys.exit("FAIL " + what)

    def raw(b, k):
        return bytes.fromhex(b[k].removeprefix("0x"))

    for b in blocks:
        name = b.get("record") or b["refused"]
        seed, day, rec = raw(b, "seed"), int(b["day"]), raw(b, "bytes")
        a1, pub1, sub = slot_day(seed, day)
        if "refused" in b:
            ok(why_not(rec, pub1) == REASONS[name], f"{name}: {why_not(rec, pub1)}")
            continue
        ok(seed == hashlib.sha256(b"INIM/box-slot/v1" + raw(b, "npub") + bytes([int(b["slot"])])).digest(),
           f"{name}: seed")
        published, expires = int(b["published"]), int(b["expires"])
        ok(day == published // 86400, f"{name}: day")
        ok(raw(b, "store_hash") == hashlib.sha256(ST_B + pub1).digest(), f"{name}: store hash")
        ok(why_not(rec, pub1) is None, f"{name}: {why_not(rec, pub1)}")
        payload, salt = raw(b, "payload"), raw(b, "salt")
        head = ST_B + pub1 + struct.pack(">IHHH", published, expires, 0, 32 + len(payload))
        ok(rec[:44] == head and rec[44:76] == salt, f"{name}: header")
        ok(layer(sub, published, salt, rec[76:-64]) == payload, f"{name}: payload")
        ok(layer(sub, published, salt, payload) == rec[76:-64], f"{name}: outer layer")
        ok(len(payload) != 3851 or len(rec) == 3991, f"{name}: length")
        # Red25519: r = H(T || A' || M), R = rB, S = r + H(R || A' || M) a'
        m = b"\x05" + rec[:-64]
        r = h512(raw(b, "t"), pub1, m)
        big_r = compress(mul(r, G))
        s = (r + h512(big_r, pub1, m) * a1) % L
        ok(rec[-64:] == big_r + s.to_bytes(32, "little"), f"{name}: signature")
    print(f"ALL OK n={len(blocks)}")


if __name__ == "__main__":
    main(sys.argv[1])
