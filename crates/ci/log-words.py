#!/usr/bin/env python3
"""Reduces a router's log to what kind of message came how often.

A router's log on the real I2P network names other people's routers and their
addresses. Nothing of that may leave the machine it was written on. So a line
is not cleaned of what looks like an address; it is written anew from the
words the program itself can print: every word that is not in a string of the
router's own source becomes '*'. What is left are its messages, with counts.

usage: log-words.py --source DIR [--top N] LOG      (to stdout)
       log-words.py --check DIR                     (exit 1 if a file under DIR
                                                     holds an address)
       log-words.py selftest
stdlib only.
"""
import ipaddress
import os
import re
import sys

STRING = re.compile(r'"((?:[^"\\]|\\.)*)"')
WORD = re.compile(r"[A-Za-z][A-Za-z0-9']*")
COLOUR = re.compile(r"\x1b\[[0-9;]*m")
# '12:00:01@123/warn - ' as i2pd writes it
HEAD = re.compile(r"^\S+@\d+/(\w+)\s+-\s+")
V4 = re.compile(r"(?<![\d.])\d{1,3}(?:\.\d{1,3}){3}(?![\d.])")
# not the '::' of a Rust path (inim_core::core)
V6 = re.compile(r"(?<![0-9A-Za-z_:])[0-9A-Fa-f:]*:[0-9A-Fa-f:]*:[0-9A-Fa-f:.]*(?![0-9A-Za-z_])")
# a router's or a Destination's hash: base64 or base32
NAME = re.compile(r"(?<![A-Za-z0-9~-])(?:[A-Za-z0-9~-]{43}=|[a-z2-7]{52})(?![A-Za-z0-9~-])")


def words_of(source):
    out = set()
    for root, _, files in os.walk(source):
        for f in files:
            if f.endswith((".cpp", ".h")):
                with open(os.path.join(root, f), errors="replace") as h:
                    for s in STRING.findall(h.read()):
                        out.update(WORD.findall(s))
    return out


def reduce(line, words):
    line = COLOUR.sub("", line)
    m = HEAD.match(line)
    level, rest = (m.group(1), line[m.end():]) if m else ("-", line)
    if level not in words and level not in ("none", "critical", "error", "warn", "info", "debug", "-"):
        level = "*"
    out = []
    for run in rest.split():
        # a word between other letters or digits is part of a name
        w = run.strip(".,:;()[]'\"!=")
        keep = w if WORD.fullmatch(w) and w in words else "*"
        if keep == "*" and out and out[-1] == "*":
            continue
        out.append(keep)
    return f"{level}: {' '.join(out)}"


def addresses(text):
    """Addresses of the public internet, and hashes that name a router or a
    Destination."""
    out = NAME.findall(text)
    for m in list(V4.finditer(text)) + list(V6.finditer(text)):
        try:
            a = ipaddress.ip_address(m.group(0).rstrip("."))
        except ValueError:
            continue            # a time of day, a number of a version
        if a.is_global:
            out.append(m.group(0))
    return out


def check(directory):
    bad = 0
    for root, _, files in os.walk(directory):
        for f in files:
            p = os.path.join(root, f)
            with open(p, "rb") as h:
                n = len(addresses(h.read().decode("utf-8", "replace")))
            if n:
                print(f"{os.path.relpath(p, directory)}: {n} addresses")
                bad += n
    print(f"log-words check: {bad} addresses")
    return 1 if bad else 0


def selftest():
    words = {"NTCP2", "Connected", "to", "SSU", "Tunnel", "with", "msg", "created", "Session", "from", "failed"}
    cases = [
        ("10:00:00@7/info - NTCP2: Connected to 203.0.113.9:1234", "info: NTCP2 Connected to *"),
        ("10:00:00@7/\x1b[1;33mwarn\x1b[0m - Session from [AbCd] failed", "warn: Session from * failed"),
        ("10:00:00@7/warn - Session from kQ3x~abcdefghijk= failed", "warn: Session from * failed"),
        ("10:00:00@7/debug - Tunnel 12345 with msg 7 created", "debug: Tunnel * with msg * created"),
        ("peer example.org at 2001:db8::1", "-: *"),
        ("10:00:00@7/info - Session from to[2001:db8::7]:99", "info: Session from *"),
    ]
    n = bad = 0
    for line, want in cases:
        n += 1
        got = reduce(line, words)
        if got != want:
            bad += 1
            print(f"FAIL: {line!r}: {got!r}, want {want!r}")
    for text, want in [("a 9.9.9.9:1 b", 1), ("127.0.0.1 10.1.2.3 0.0.0.0 192.168.1.1 172.20.0.1", 0),
                       ("at 12:34:56 x", 0), ("[2606:4700::1111]:80", 1), ("2606:4700:0:1:2:3:4:5", 1),
                       ("fe80::1%eth0", 0), ("version 3.0.0", 0), ("::1", 0), ("2026-12-25T01:21:29Z", 0),
                       ("INFO inim_core::core: x inimd::router: y", 0), ("peer=2606:4700::1111,", 1),
                       ("to " + "A" * 43 + "=", 1), ("a" * 52 + ".b32.i2p", 1), ("ab" * 32, 0)]:
        n += 1
        if len(addresses(text)) != want:
            bad += 1
            print(f"FAIL: addresses in {text!r}: {addresses(text)}, want {want}")
    print(f"log-words selftest: {'all checks passed' if not bad else f'{bad} FAILED'} ({n} checks)")
    return 1 if bad else 0


def main(argv):
    if argv[1:] == ["selftest"]:
        return selftest()
    if len(argv) == 3 and argv[1] == "--check":
        return check(argv[2])
    source, top, log = None, 200, None
    it = iter(argv[1:])
    for a in it:
        if a == "--source":
            source = next(it)
        elif a == "--top":
            top = int(next(it))
        else:
            log = a
    if not source or not log:
        print(__doc__)
        return 2
    words, count = words_of(source), {}
    with open(log, errors="replace") as f:
        for line in f:
            r = reduce(line.rstrip("\n"), words)
            count[r] = count.get(r, 0) + 1
    for r, k in sorted(count.items(), key=lambda x: (-x[1], x[0]))[:top]:
        print(f"{k:8d} {r}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
