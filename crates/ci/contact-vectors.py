#!/usr/bin/env python3
"""Independent check of the INIM contact vectors (crates/inim-wire/vectors/contact.v1.json).

Written from ADR-005 "Wire formats (frozen)", ADR-003 (CBOR profile), BIP-340
and the INIM Destination layout (ADR-005: compact form), without reading the
Rust code. For every vector it decodes strictly, checks the frozen rules,
recomputes the signing digests, verifies (and with the test keys re-creates)
every BIP-340 signature, recomputes the Destination hash, b32, b33 and
key-ring id from the compact form, the request/response bindings, the SAS,
the invitation URIs and the text rule, and gives every refused vector the
stated category. Exit 0 and "ALL OK" when everything agrees. Standard
library only.
"""

import base64
import hashlib
import json
import sys
import zlib

VERSION = 1
DOMAINS = {
    "card": b"INIM/card/v1",
    "invitation": b"INIM/invite/v1",
    "enroll_req": b"INIM/enroll-req/v1",
    "enroll_resp": b"INIM/enroll-resp/v1",
}
SAS_DOMAIN = b"INIM/sas/v1"
D_TAGS = {
    "rotate": "inim.transport.rotate.v1",
    "offer": "inim.transport.offer.v1",
    "card_update": "inim.card.update.v1",
}
FUTURE_SKEW = 600
EXPIRY_SKEW = 60
ONCE_MAX = 7 * 86400
MAX_INVITATION = 1024
MAX_KP = 4096
MAX_CONTENT = 4096
URI_PREFIX = "inim://i/"
NAME_CHARS, NAME_BYTES = 64, 256
NOTE_CHARS, NOTE_BYTES = 256, 1024


class Refused(Exception):
    def __init__(self, category, why=""):
        super().__init__(f"{category}: {why}")
        self.category = category


# ---------------------------------------------------------------- CBOR ----
class Neg:
    """A negative integer -1 - n."""

    def __init__(self, n):
        self.n = n

    def __eq__(self, other):
        return isinstance(other, Neg) and other.n == self.n


def key_order(k):
    b = k.encode("utf-8")
    return (len(b), b)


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
        sizes = {24: (1, 24), 25: (2, 256), 26: (4, 65536), 27: (8, 2 ** 32)}
        if ai not in sizes:
            raise Refused("cbor", "indefinite or reserved")
        n, low = sizes[ai]
        v = int.from_bytes(self.take(n), "big")
        if v < low:
            raise Refused("cbor", "non-shortest")
        return v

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
            raise Refused("cbor", "float or simple value")
        n = self.arg(ai)
        if mt == 0:
            return n
        if mt == 1:
            return Neg(n)
        if mt == 2:
            return self.take(n)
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
            out, last = {}, None
            for _ in range(n):
                k = self.item(depth + 1)
                if not isinstance(k, str):
                    raise Refused("cbor", "key not text")
                if last is not None and key_order(k) <= key_order(last):
                    raise Refused("cbor", "key order or duplicate")
                out[k] = self.item(depth + 1)
                last = k
            return out
        raise Refused("cbor", "tag")


def cbor_decode(b):
    if not b:
        raise Refused("cbor", "empty")
    d = Dec(b)
    v = d.item(1)
    if d.i != len(b):
        raise Refused("cbor", "trailing")
    return v


def head(mt, n):
    if n < 24:
        return bytes([mt << 5 | n])
    for ai, size in ((24, 1), (25, 2), (26, 4), (27, 8)):
        if n < 1 << (8 * size):
            return bytes([mt << 5 | ai]) + n.to_bytes(size, "big")
    raise ValueError("too large")


def cbor_encode(v):
    if v is False:
        return b"\xf4"
    if v is True:
        return b"\xf5"
    if v is None:
        return b"\xf6"
    if isinstance(v, int):
        return head(0, v)
    if isinstance(v, Neg):
        return head(1, v.n)
    if isinstance(v, bytes):
        return head(2, len(v)) + v
    if isinstance(v, str):
        b = v.encode("utf-8")
        return head(3, len(b)) + b
    if isinstance(v, list):
        return head(4, len(v)) + b"".join(cbor_encode(x) for x in v)
    if isinstance(v, dict):
        keys = sorted(v, key=key_order)
        return head(5, len(v)) + b"".join(cbor_encode(k) + cbor_encode(v[k]) for k in keys)
    raise TypeError(type(v))


def render(v):
    """The JSON form the vectors use for decoded fields."""
    if isinstance(v, bool) or v is None:
        return v
    if isinstance(v, int):
        return v
    if isinstance(v, Neg):
        return {"neg": v.n}
    if isinstance(v, bytes):
        return {"b": v.hex()}
    if isinstance(v, str):
        return v
    if isinstance(v, list):
        return [render(x) for x in v]
    return {k: render(x) for k, x in v.items()}


# ------------------------------------------------------------ BIP-340 ----
P = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEFFFFFC2F
N = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141
G = (0x79BE667EF9DCBBAC55A06295CE870B07029BFCDB2DCE28D959F2815B16F81798,
     0x483ADA7726A3C4655DA4FBFC0E1108A8FD17B448A68554199C47D08FFB10D4B8)


def point_add(a, b):
    if a is None:
        return b
    if b is None:
        return a
    if a[0] == b[0] and a[1] != b[1]:
        return None
    if a == b:
        lam = 3 * a[0] * a[0] * pow(2 * a[1], -1, P) % P
    else:
        lam = (b[1] - a[1]) * pow(b[0] - a[0], -1, P) % P
    x = (lam * lam - a[0] - b[0]) % P
    return (x, (lam * (a[0] - x) - a[1]) % P)


def point_mul(pt, k):
    r = None
    for i in range(256):
        if (k >> i) & 1:
            r = point_add(r, pt)
        pt = point_add(pt, pt)
    return r


def tagged(tag, msg):
    t = hashlib.sha256(tag.encode()).digest()
    return hashlib.sha256(t + t + msg).digest()


def lift_x(x):
    if x >= P:
        return None
    c = (pow(x, 3, P) + 7) % P
    y = pow(c, (P + 1) // 4, P)
    if pow(y, 2, P) != c:
        return None
    return (x, y if y % 2 == 0 else P - y)


def bip340_verify(pk, msg, sig):
    pt = lift_x(int.from_bytes(pk, "big"))
    r, s = int.from_bytes(sig[:32], "big"), int.from_bytes(sig[32:], "big")
    if pt is None or r >= P or s >= N:
        return False
    e = int.from_bytes(tagged("BIP0340/challenge", sig[:32] + pk + msg), "big") % N
    rr = point_add(point_mul(G, s), point_mul(pt, N - e))
    return rr is not None and rr[1] % 2 == 0 and rr[0] == r


def bip340_pub(sk):
    return point_mul(G, int.from_bytes(sk, "big"))[0].to_bytes(32, "big")


def bip340_sign(sk, msg, aux):
    d0 = int.from_bytes(sk, "big")
    pt = point_mul(G, d0)
    d = d0 if pt[1] % 2 == 0 else N - d0
    t = bytes(a ^ b for a, b in zip(d.to_bytes(32, "big"), tagged("BIP0340/aux", aux)))
    k0 = int.from_bytes(tagged("BIP0340/nonce", t + pt[0].to_bytes(32, "big") + msg), "big") % N
    r = point_mul(G, k0)
    k = k0 if r[1] % 2 == 0 else N - k0
    rx = r[0].to_bytes(32, "big")
    e = int.from_bytes(tagged("BIP0340/challenge", rx + pt[0].to_bytes(32, "big") + msg), "big") % N
    return rx + ((k + e * d) % N).to_bytes(32, "big")


# -------------------------------------------------------- Destination ----
def destination(s, c, p):
    """The 391-byte INIM Destination of the compact form."""
    return c + p * 7 + p * 3 + s + bytes([5, 0, 4, 0, 7, 0, 4])


def b32(data):
    return base64.b32encode(data).decode().lower().rstrip("=")


def b33(s):
    addr = bytearray([0x04, 7, 11]) + s
    crc = zlib.crc32(s).to_bytes(4, "little")
    for i in range(3):
        addr[i] ^= crc[i]
    return b32(bytes(addr)) + ".b32.i2p"


def derived(s, c, p):
    d = destination(s, c, p)
    h = hashlib.sha256(d).digest()
    return {
        "destination": d.hex(),
        "hash": h.hex(),
        "b32": b32(h) + ".b32.i2p",
        "b33": b33(s),
        "keyring_id": hashlib.sha256(b"\x00\x07" + s).hexdigest(),
    }


# ------------------------------------------------------------- X25519 ----
# libsodium's blocklist: the X25519 public keys of small order with the top
# bit clear (little-endian). X25519 of any of them gives the all-zero result.
SMALL_ORDER = {bytes.fromhex(h) for h in (
    "00" * 32,
    "01" + "00" * 31,
    "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
    "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
    "ec" + "ff" * 30 + "7f",
    "ed" + "ff" * 30 + "7f",
    "ee" + "ff" * 30 + "7f",
)}


def usable_x25519(k):
    """ADR-005: the top bit clear and not of small order."""
    return len(k) == 32 and k[31] & 0x80 == 0 and k not in SMALL_ORDER


# --------------------------------------------------------------- text ----
def refused_char(cp, kind):
    if cp == 0x0A:
        return kind == "name"
    return (cp <= 0x1F or 0x7F <= cp <= 0x9F or cp in (0x061C, 0x200E, 0x200F, 0x2028, 0x2029)
            or 0x202A <= cp <= 0x202E or 0x2066 <= cp <= 0x2069)


FLAG, CANCEL = "\U0001F3F4", "\U000E007F"
SUBDIVISIONS = ("gbeng", "gbsct", "gbwls")


def is_tag(ch):
    return 0xE0000 <= ord(ch) <= 0xE007F


def is_selector(ch):
    return 0xFE00 <= ord(ch) <= 0xFE0F or 0xE0100 <= ord(ch) <= 0xE01EF


def flag_tags_at(s, i):
    """Length of the tags and cancel tag of a recommended subdivision flag
    starting at s[i] right after U+1F3F4, else 0."""
    if i == 0 or s[i - 1] != FLAG:
        return 0
    for sub in SUBDIVISIONS:
        seq = "".join(chr(0xE0000 + ord(c)) for c in sub) + CANCEL
        if s[i:i + len(seq)] == seq:
            return len(seq)
    return 0


def text_ok(s, kind):
    chars, nbytes = (NAME_CHARS, NAME_BYTES) if kind == "name" else (NOTE_CHARS, NOTE_BYTES)
    if not (0 < len(s) <= chars and len(s.encode("utf-8")) <= nbytes):
        return False
    i, after_selector = 0, False
    while i < len(s):
        ch = s[i]
        if is_tag(ch):
            n = flag_tags_at(s, i)
            if not n:
                return False
            i, after_selector = i + n, False
            continue
        if refused_char(ord(ch), kind) or (is_selector(ch) and after_selector):
            return False
        after_selector = is_selector(ch)
        i += 1
    return True


def text_clean(s, kind):
    out, i = [], 0
    while i < len(s):
        ch = s[i]
        if is_tag(ch):
            n = flag_tags_at(s, i)
            if n and out and out[-1] == FLAG:
                out.extend(s[i:i + n])
                i += n
            else:
                i += 1
            continue
        if not refused_char(ord(ch), kind) and not (is_selector(ch) and out and is_selector(out[-1])):
            out.append(ch)
        i += 1
    return "".join(out) or None


# ------------------------------------------------------------ objects ----
def shape(cond, why):
    if not cond:
        raise Refused("shape", why)


def fixed(m, k, n):
    v = m.get(k)
    shape(isinstance(v, bytes) and len(v) == n, k)
    return v


def key32(m, k):
    v = fixed(m, k, 32)
    shape(v != bytes(32), k + " zero")
    return v


def uint(m, k):
    v = m.get(k)
    shape(isinstance(v, int) and not isinstance(v, bool), k)
    return v


def opt_text(m, k, kind):
    if k not in m:
        return None
    v = m[k]
    shape(isinstance(v, str), k)
    if not text_ok(v, kind):
        raise Refused("text", k)
    return v


def top(m, allowed):
    """Version first, then the keys."""
    shape(isinstance(m, dict), "not a map")
    v = m.get("v")
    shape(isinstance(v, int) and not isinstance(v, bool), "v")
    if v != VERSION:
        raise Refused("protocol_mismatch", str(v))
    for k in m:
        shape(k == "v" or k in allowed, "unknown key " + k)


def dest_ref(v):
    shape(isinstance(v, dict) and set(v) == {"s", "c", "p"}, "d")
    return key32(v, "s"), key32(v, "c"), fixed(v, "p", 32)


def statics(v):
    shape(isinstance(v, list) and 1 <= len(v) <= 4, "x count")
    types = []
    for e in v:
        shape(isinstance(e, list) and len(e) == 2, "x entry")
        t, k = e
        shape(isinstance(t, int) and not isinstance(t, bool) and t <= 0xFFFF, "x type")
        shape(isinstance(k, bytes) and len(k) == 32, "x key")
        shape(k != bytes(32), "x zero")
        shape(t != 4 or usable_x25519(k), "x type 4 key")
        types.append(t)
    shape(all(a < b for a, b in zip(types, types[1:])), "x order")
    shape(4 in types, "x without 4")


def features(v):
    shape(isinstance(v, list) and 1 <= len(v) <= 16, "f count")
    names = []
    for f in v:
        shape(isinstance(f, str) and 1 <= len(f.encode()) <= 32
              and all(ch in "abcdefghijklmnopqrstuvwxyz0123456789._-" for ch in f), "f name")
        names.append(f.encode())
    shape(all(a < b for a, b in zip(names, names[1:])), "f order")


def card(m):
    top(m, {"n", "d", "x", "f", "t", "sig"})
    fixed(m, "n", 32)
    shape("d" in m, "d")
    dest_ref(m["d"])
    statics(m.get("x"))
    if "f" in m:
        features(m["f"])
    uint(m, "t")
    fixed(m, "sig", 64)


def invitation(m):
    top(m, {"m", "n", "i", "d", "x", "k", "e", "h", "nm", "sig"})
    mode = uint(m, "m")
    shape(mode in (0, 1), "m")
    h = uint(m, "h")
    shape(h in (0, 1), "h")
    fixed(m, "n", 32)
    fixed(m, "i", 16)
    shape("d" in m, "d")
    dest_ref(m["d"])
    statics(m.get("x"))
    fixed(m, "k", 32)
    if "e" in m:
        uint(m, "e")
    opt_text(m, "nm", "name")
    fixed(m, "sig", 64)
    shape(m["k"] != bytes(32), "k zero")
    shape(mode == 1 or "e" in m, "once without e")
    shape(mode == 0 or h == 0, "link with h")


def enroll_req(m):
    top(m, {"i", "n", "dh", "c", "kb", "ka", "kp", "r", "t", "nm", "nt", "sig"})
    kp = m.get("kp")
    shape(isinstance(kp, bytes), "kp")
    fixed(m, "i", 16)
    fixed(m, "n", 32)
    fixed(m, "dh", 32)
    shape("c" in m, "c")
    card(m["c"])
    fixed(m, "kb", 32)
    fixed(m, "ka", 32)
    fixed(m, "r", 16)
    uint(m, "t")
    opt_text(m, "nm", "name")
    opt_text(m, "nt", "note")
    fixed(m, "sig", 64)
    shape(usable_x25519(m["kb"]), "kb not a usable X25519 key")
    shape(m["ka"] != bytes(32), "ka zero")
    shape(1 <= len(kp) <= MAX_KP, "kp size")


def enroll_resp(m):
    top(m, {"i", "n", "q", "s", "c", "o", "sig"})
    s = uint(m, "s")
    shape(s in (0, 1, 2), "s")
    shape((s == 0) == ("c" in m), "c does not match s")
    if "o" in m:
        shape(s == 0, "o without accepted")
        shape(usable_x25519(fixed(m, "o", 32)), "o not a usable X25519 key")
    if s == 0:
        card(m["c"])
    fixed(m, "i", 16)
    fixed(m, "n", 32)
    fixed(m, "q", 32)
    fixed(m, "sig", 64)
    if s == 0:
        shape(m["c"]["n"] == m["n"], "card is not the inviter's")


def rotate(m):
    top(m, {"s", "q", "k"})
    shape(uint(m, "q") >= 1, "q")
    s = uint(m, "s")
    shape(s in (0, 1), "s")
    shape((s == 0) == ("k" in m), "k does not match s")
    if s == 0:
        shape(usable_x25519(fixed(m, "k", 32)), "k not a usable X25519 key")


def offer(m):
    top(m, {"to", "k", "c"})
    fixed(m, "to", 32)
    shape(usable_x25519(fixed(m, "k", 32)), "k not a usable X25519 key")
    shape("c" in m, "c")
    card(m["c"])


def card_update(m):
    top(m, {"c"})
    shape("c" in m, "c")
    card(m["c"])


SHAPES = {"card": card, "invitation": invitation, "enroll_req": enroll_req,
          "enroll_resp": enroll_resp, "rotate": rotate, "offer": offer, "card_update": card_update}


def digest(kind, m):
    unsigned = {k: v for k, v in m.items() if k != "sig"}
    return hashlib.sha256(DOMAINS[kind] + cbor_encode(unsigned)).digest()


def verify(kind, m, signer):
    if not bip340_verify(signer, digest(kind, m), m["sig"]):
        raise Refused("signature", kind)


def signatures(kind, m):
    """Every signature of the object, nested cards first."""
    if kind == "card":
        verify("card", m, m["n"])
    elif kind == "invitation":
        verify("invitation", m, m["n"])
    elif kind == "enroll_req":
        verify("card", m["c"], m["c"]["n"])
        verify("enroll_req", m, m["c"]["n"])
    elif kind == "enroll_resp":
        if "c" in m:
            verify("card", m["c"], m["c"]["n"])
        verify("enroll_resp", m, m["n"])
    elif kind in ("offer", "card_update"):
        verify("card", m["c"], m["c"]["n"])


def card_time(c, now):
    if c["t"] > now + FUTURE_SKEW:
        raise Refused("future", "t")


def times(kind, m, now):
    if kind == "card":
        card_time(m, now)
    elif kind == "invitation" and "e" in m:
        if now > m["e"] + EXPIRY_SKEW:
            raise Refused("expired")
        if m["m"] == 0 and m["e"] > now + ONCE_MAX + EXPIRY_SKEW:
            raise Refused("future", "e")
    elif kind == "enroll_req":
        card_time(m["c"], now)
        if m["t"] > now + FUTURE_SKEW:
            raise Refused("future", "t")
    elif kind in ("enroll_resp", "offer", "card_update") and "c" in m:
        card_time(m["c"], now)


def check(kind, raw, now):
    """Decode, rules, signatures, time — in that order. Returns the map."""
    if kind == "invitation" and len(raw) > MAX_INVITATION:
        raise Refused("too_large")
    m = cbor_decode(raw)
    SHAPES[kind](m)
    signatures(kind, m)
    times(kind, m, now)
    return m


def category(kind, raw, now):
    try:
        check(kind, raw, now)
        return None
    except Refused as r:
        return r.category


B64URL = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"


def b64url_decode(s):
    if not s or len(s) % 4 == 1:
        raise Refused("uri", "length")
    bits, acc, out = 0, 0, bytearray()
    for ch in s:
        if ch not in B64URL:
            raise Refused("uri", "character")
        acc = (acc << 6) | B64URL.index(ch)
        bits += 6
        if bits >= 8:
            bits -= 8
            out.append((acc >> bits) & 0xFF)
    if acc & ((1 << bits) - 1):
        raise Refused("uri", "unused bits")
    return bytes(out)


def uri_category(uri, now):
    try:
        if not uri.startswith(URI_PREFIX):
            raise Refused("uri", "prefix")
        rest = uri[len(URI_PREFIX):]
        if len(rest) > (MAX_INVITATION * 8 + 5) // 6:
            raise Refused("too_large")
        check("invitation", b64url_decode(rest), now)
        return None
    except Refused as r:
        return r.category


def sas(e):
    parts = [bytes.fromhex(e[k]) for k in
             ("id", "inviter", "invitee", "inviter_lane", "invitee_lane", "kba_pub")]
    d = hashlib.sha256(SAS_DOMAIN + cbor_encode(parts)).digest()
    return "%06d" % (int.from_bytes(d[:8], "big") % 1000000)


def bip340_published(csv_path):
    """The published BIP-340 vectors (bitcoin/bips, the copy X1 uses):
    signing where a secret key is given, every verification result."""
    import os
    if not os.path.exists(csv_path):
        return ["BIP-340 vectors file missing: " + csv_path], 0
    bad, rows = [], 0
    with open(csv_path, encoding="utf-8") as f:
        next(f)
        for line in f:
            idx, sk, pk, aux, msg, sig, result = line.rstrip("\n").split(",")[:7]
            pk, msg, sig = bytes.fromhex(pk), bytes.fromhex(msg), bytes.fromhex(sig)
            if sk:
                sk_b = bytes.fromhex(sk)
                if bip340_pub(sk_b) != pk or bip340_sign(sk_b, msg, bytes.fromhex(aux)) != sig:
                    bad.append("BIP-340 vector %s: signing" % idx)
            if bip340_verify(pk, msg, sig) != (result == "TRUE"):
                bad.append("BIP-340 vector %s: verification" % idx)
            rows += 1
    return bad, rows


# --------------------------------------------------------------- main ----
def main(path):
    with open(path, encoding="utf-8") as f:
        v = json.load(f)
    errors, n = [], 0

    def fail(msg):
        errors.append(msg)

    import os
    csv_path = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                            "..", "inim-node", "tests", "data", "bip340-test-vectors.csv")
    bad, rows = bip340_published(csv_path)
    errors.extend(bad)
    n += rows

    now = v["now"]
    for k, d in DOMAINS.items():
        if v["domains"][k] != d.decode():
            fail(f"domain {k}")
    secrets = {}
    for a in v["accounts"]:
        sk = bytes.fromhex(a["secret"])
        if bip340_pub(sk).hex() != a["npub"]:
            fail(f"account {a['name']}: npub")
        secrets[a["npub"]] = sk
        n += 1
    dests = {}
    for d in v["destinations"]:
        s, c, p = (bytes.fromhex(d[k]) for k in ("s", "c", "p"))
        for k, val in derived(s, c, p).items():
            if d[k] != val:
                fail(f"destination {d['name']}: {k}")
        dests[d["name"]] = d
        n += 1

    objs = {}
    for e in v["valid"]:
        name, kind, raw = e["name"], e["object"], bytes.fromhex(e["hex"])
        try:
            m = check(kind, raw, now)
        except Refused as r:
            fail(f"valid {name}: refused {r}")
            continue
        objs[name] = (m, raw)
        if cbor_encode(m) != raw:
            fail(f"valid {name}: not canonical")
        if render(m) != e["fields"]:
            fail(f"valid {name}: fields")
        if kind in DOMAINS:
            signer = {"card": lambda: m["n"], "invitation": lambda: m["n"],
                      "enroll_req": lambda: m["c"]["n"], "enroll_resp": lambda: m["n"]}[kind]()
            if signer.hex() != e["signer"]:
                fail(f"valid {name}: signer")
            if digest(kind, m).hex() != e["digest"]:
                fail(f"valid {name}: digest")
            sk = secrets.get(signer.hex())
            if sk is None or bip340_sign(sk, digest(kind, m), bytes(32)) != m["sig"]:
                fail(f"valid {name}: signature not reproduced")
            nested = m.get("c") if kind in ("enroll_req", "enroll_resp") else None
            if nested is not None:
                nsk = secrets.get(nested["n"].hex())
                if nsk is None or bip340_sign(nsk, digest("card", nested), bytes(32)) != nested["sig"]:
                    fail(f"valid {name}: card signature not reproduced")
        if e.get("destination"):
            ref = m["c"]["d"] if kind == "enroll_req" else m["d"]
            want = dests[e["destination"]]
            if [ref[k].hex() for k in ("s", "c", "p")] != [want[k] for k in ("s", "c", "p")]:
                fail(f"valid {name}: destination")
            x = m["c"]["x"] if kind == "enroll_req" else m["x"]
            if x != [[4, bytes.fromhex(want["ls_static"])]]:
                fail(f"valid {name}: LeaseSet key")
        if "content" in e:
            if D_TAGS[kind] != e["d_tag"]:
                fail(f"valid {name}: d tag")
            if len(e["content"]) > MAX_CONTENT or b64url_decode(e["content"]) != raw:
                fail(f"valid {name}: content")
        n += 1

    for p in v["pairs"]:
        if any(p[k] not in objs for k in p):
            fail(f"pair {p}: an object of the pair was refused")
            continue
        rq, _ = objs[p["request"]]
        if "invitation" in p:
            inv, _ = objs[p["invitation"]]
            d = inv["d"]
            dh = derived(d["s"], d["c"], d["p"])["hash"]
            if rq["i"] != inv["i"] or rq["n"] != inv["n"] or rq["dh"].hex() != dh:
                fail(f"pair {p}: request does not name its invitation")
        else:
            rs, _ = objs[p["response"]]
            raw = objs[p["request"]][1]
            if rs["q"] != hashlib.sha256(raw).digest() or rs["i"] != rq["i"] or rs["n"] != rq["n"]:
                fail(f"pair {p}: response does not answer its request")
        n += 1

    for e in v["sas"]:
        if sas(e) != e["code"]:
            fail(f"sas {e['code']}")
        n += 1

    for e in v["uri"]:
        got = uri_category(e["uri"], now)
        if got != e["category"]:
            fail(f"uri {e['name']}: {got} != {e['category']}")
        n += 1

    for e in v["text"]:
        cat = None if text_ok(e["text"], e["kind"]) else "text"
        if cat != e["category"] or text_clean(e["text"], e["kind"]) != e["cleaned"]:
            fail(f"text {e['name']}")
        n += 1

    for listname in ("refused", "validity"):
        for e in v[listname]:
            got = category(e["object"], bytes.fromhex(e["hex"]), e["now"])
            if got != e["category"]:
                fail(f"{listname} {e['name']}: {got} != {e['category']}")
            n += 1

    if errors:
        for x in errors:
            print("FAIL", x)
        print(f"{len(errors)} FAILED of {n}")
        return 1
    print(f"ALL OK n={n}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
