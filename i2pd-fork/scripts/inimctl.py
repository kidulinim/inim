#!/usr/bin/env python3
"""inimctl.py -- INIM control channel client (F-8), stdlib only.

Wire format (docs/plans/f8-control-channel.md):
  frame = 4-byte big-endian length L (1..65535) + one CBOR item of L bytes
  CBOR  = RFC 8949 4.2.1 core deterministic encoding, restricted: uint/nint,
          bytes, UTF-8 text, arrays, maps with unique text keys in canonical
          order, false/true/null; no tags, floats, indefinite lengths;
          depth <= 8, <= 1024 entries per container.

Used by e1-probe.py (stand modes ctl1/ctl2). `python3 inimctl.py --selftest`
checks the encoder/decoder against RFC 8949 Appendix A vectors and the
refusal cases of tests/test-cbor.cpp (K1-K9).
"""
import select, socket, struct, sys

MAX_DEPTH = 8
MAX_ITEMS = 1024
MAX_FRAME = 65535


class CborError(ValueError):
    pass


def _head(major, arg):
    if arg < 24:
        return bytes([(major << 5) | arg])
    if arg <= 0xFF:
        return bytes([(major << 5) | 24, arg])
    if arg <= 0xFFFF:
        return bytes([(major << 5) | 25]) + struct.pack(">H", arg)
    if arg <= 0xFFFFFFFF:
        return bytes([(major << 5) | 26]) + struct.pack(">I", arg)
    if arg <= 0xFFFFFFFFFFFFFFFF:
        return bytes([(major << 5) | 27]) + struct.pack(">Q", arg)
    raise CborError("integer out of range")


def _key_order(k):
    b = k.encode("utf-8")
    return (len(b), b)


def encode(v, depth=1):
    if depth > MAX_DEPTH:
        raise CborError("nesting too deep")
    if v is False:
        return b"\xf4"
    if v is True:
        return b"\xf5"
    if v is None:
        return b"\xf6"
    if isinstance(v, int):
        return _head(0, v) if v >= 0 else _head(1, -1 - v)
    if isinstance(v, (bytes, bytearray)):
        return _head(2, len(v)) + bytes(v)
    if isinstance(v, str):
        b = v.encode("utf-8")
        return _head(3, len(b)) + b
    if isinstance(v, (list, tuple)):
        if len(v) > MAX_ITEMS:
            raise CborError("too many entries")
        return _head(4, len(v)) + b"".join(encode(x, depth + 1) for x in v)
    if isinstance(v, dict):
        if len(v) > MAX_ITEMS:
            raise CborError("too many entries")
        out = _head(5, len(v))
        for k in sorted(v, key=_key_order):
            if not isinstance(k, str):
                raise CborError("map key is not a text string")
            out += encode(k, depth + 1) + encode(v[k], depth + 1)
        return out
    raise CborError("type outside the profile: %r" % type(v))


class _Reader:
    def __init__(self, buf):
        self.b, self.p = buf, 0

    def take(self, n):
        if len(self.b) - self.p < n:
            raise CborError("truncated")
        r = self.b[self.p:self.p + n]
        self.p += n
        return r

    def head(self):
        ib = self.take(1)[0]
        major, info = ib >> 5, ib & 0x1F
        if major == 7:
            return major, info, None
        if info < 24:
            return major, info, info
        sizes = {24: 1, 25: 2, 26: 4, 27: 8}
        if info == 31:
            raise CborError("indefinite length")
        if info not in sizes:
            raise CborError("reserved additional information")
        n = sizes[info]
        arg = int.from_bytes(self.take(n), "big")
        if arg < {1: 24, 2: 0x100, 4: 0x10000, 8: 0x100000000}[n]:
            raise CborError("non-shortest argument")
        return major, info, arg

    def item(self, depth):
        if depth > MAX_DEPTH:
            raise CborError("nesting too deep")
        major, info, arg = self.head()
        if major == 7:
            if info == 20:
                return False
            if info == 21:
                return True
            if info == 22:
                return None
            if info == 23:
                raise CborError("undefined")
            if info in (25, 26, 27):
                raise CborError("float")
            if info == 31:
                raise CborError("break / indefinite length")
            raise CborError("simple value")
        if major == 0:
            return arg
        if major == 1:
            return -1 - arg
        if major == 2:
            return bytes(self.take(arg))
        if major == 3:
            raw = bytes(self.take(arg))
            try:
                s = raw.decode("utf-8", errors="strict")
            except UnicodeDecodeError:
                raise CborError("invalid UTF-8")
            if any(0xD800 <= ord(c) <= 0xDFFF for c in s):
                raise CborError("invalid UTF-8")
            return s
        if major == 4:
            if arg > MAX_ITEMS:
                raise CborError("too many entries")
            return [self.item(depth + 1) for _ in range(arg)]
        if major == 5:
            if arg > MAX_ITEMS:
                raise CborError("too many entries")
            out, prev = {}, None
            for _ in range(arg):
                k = self.item(depth + 1)
                if not isinstance(k, str):
                    raise CborError("map key is not a text string")
                if prev is not None and not _key_order(prev) < _key_order(k):
                    raise CborError("duplicate map key" if prev == k else "map keys out of order")
                out[k] = self.item(depth + 1)
                prev = k
            return out
        if major == 6:
            raise CborError("tag")
        raise CborError("unknown major type")


def decode(buf):
    if not buf:
        raise CborError("empty")
    r = _Reader(bytes(buf))
    v = r.item(1)
    if r.p != len(r.b):
        raise CborError("trailing bytes")
    return v


def _recv_exact(sock, n):
    b = b""
    while len(b) < n:
        chunk = sock.recv(n - len(b))
        if not chunk:
            return None
        b += chunk
    return b


class CtlError(RuntimeError):
    pass


class CtlClient:
    """One control-channel connection (Unix socket). hello() sends the
    handshake; req() sends one request and waits for its response. Event
    frames (F-5, t = "ev") that arrive meanwhile are kept in self.events, as
    are those collected by read(); the part frames of a request (F-13, t =
    "part") in self.parts until the next one. Nothing is skipped."""

    def __init__(self, path, timeout=15):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(timeout)
        self.sock.connect(path)
        self.next_id = 1
        self.hello_reply = None
        self.events = []
        self.parts = []
        self.tag = "ctl"

    def send(self, msg):
        body = encode(msg)
        if not 1 <= len(body) <= MAX_FRAME:
            raise CtlError("frame size")
        self.sock.sendall(struct.pack(">I", len(body)) + body)

    def recv(self):
        h = _recv_exact(self.sock, 4)
        if h is None:
            raise CtlError("connection closed")
        n = struct.unpack(">I", h)[0]
        if not 1 <= n <= MAX_FRAME:
            raise CtlError("bad frame length from the router")
        body = _recv_exact(self.sock, n)
        if body is None:
            raise CtlError("connection closed")
        return decode(body)   # the router's output must be canonical too

    def hello(self):
        self.send({"t": "hello", "v": 1})
        r = self.recv()
        if r.get("t") != "hello":
            raise CtlError("hello refused: %r" % r)
        self.hello_reply = r
        return r

    def req(self, op, **args):
        rid = self.next_id
        self.next_id += 1
        msg = {"t": "req", "id": rid, "op": op}
        msg.update(args)
        self.parts = []
        self.send(msg)
        while True:
            r = self.recv()
            if r.get("t") == "ev":
                self.events.append(r)
                continue
            if r.get("t") == "part" and r.get("id") == rid:
                self.parts.append(r)
                continue
            if r.get("t") == "res" and r.get("id") == rid:
                return r
            if r.get("t") == "error":
                raise CtlError("error frame: %r" % r)

    def read(self, timeout=0.2):
        """collect the frames that arrive within timeout (events into
        self.events); same shape as the probe's session read() so that the
        probe's pump() can service it"""
        end_wait = timeout
        while True:
            r, _, _ = select.select([self.sock], [], [], end_wait)
            if not r:
                return None, None
            m = self.recv()
            if m.get("t") == "ev":
                self.events.append(m)
            elif m.get("t") == "error":
                raise CtlError("error frame: %r" % m)
            end_wait = 0

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def _selftest():
    vec = [
        (0, "00"), (23, "17"), (24, "1818"), (100, "1864"), (1000, "1903e8"),
        (1000000, "1a000f4240"), (2 ** 32, "1b0000000100000000"),
        (2 ** 64 - 1, "1bffffffffffffffff"), (-1, "20"), (-100, "3863"),
        (b"", "40"), (b"\x01\x02\x03\x04", "4401020304"), ("", "60"), ("a", "6161"),
        ("IETF", "6449455446"), ([], "80"), ([1, 2, 3], "83010203"), ({}, "a0"),
        (False, "f4"), (True, "f5"), (None, "f6"),
        ({"b": 1, "a": 2, "aa": 3}, "a3616102616201626161" "03"),
        ({"t": "hello", "v": 1}, "a261746568656c6c6f617601"),
    ]
    for v, h in vec:
        e = encode(v)
        assert e.hex() == h, (v, e.hex(), h)
        assert decode(e) == v and encode(decode(e)) == e, v
    refuse = [
        ("1817", "non-shortest"), ("190017", "non-shortest"), ("1a0000ffff", "non-shortest"),
        ("1b00000000ffffffff", "non-shortest"), ("580161", "non-shortest"), ("980100", "non-shortest"),
        ("5f4101ff", "indefinite"), ("7f6161ff", "indefinite"), ("9f01ff", "indefinite"),
        ("bf616101ff", "indefinite"),
        ("a2616201616101", "out of order"), ("a262616101616201", "out of order"),
        ("a2616101616101", "duplicate"), ("a10101", "not a text"),
        ("c11a514b67b0", "tag"), ("f93c00", "float"), ("fa47c35000", "float"),
        ("fb3ff199999999999a", "float"), ("f7", "undefined"), ("f0", "simple"), ("f818", "simple"),
        ("62c0af", "UTF-8"), ("63eda080", "UTF-8"), ("64f4908080", "UTF-8"), ("61c3", "UTF-8"),
        ("61ff", "UTF-8"),
        ("8181818181818181" "80", "deep"), ("0000", "trailing"), ("1a0000", "truncated"),
        ("6461", "truncated"), ("", "empty"),
    ]
    for h, why in refuse:
        try:
            decode(bytes.fromhex(h))
        except CborError as e:
            assert why in str(e), (h, str(e), why)
            continue
        raise AssertionError("accepted %s" % h)
    assert decode(bytes.fromhex("81818181818181" "80")) == [[[[[[[[]]]]]]]]
    big = bytes([0x99, 0x04, 0x01]) + b"\x00" * 1025
    try:
        decode(big)
        raise AssertionError("accepted 1025 entries")
    except CborError as e:
        assert "too many" in str(e)
    print("inimctl selftest: all checks passed")


if __name__ == "__main__":
    if sys.argv[1:] == ["--selftest"]:
        _selftest()
    else:
        print(__doc__)
        sys.exit(1)
