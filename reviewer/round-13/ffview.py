#!/usr/bin/env python3
"""For each directory containing ff1.log and ff2.log, report per floodfill:
- whether it ever published its RouterInfo to the other floodfill
- whether 'Can't find floodfill to publish our RouterInfo' appeared before any publish
- 'No compatible addresses' lines right after a session to the other ff ended
- number of type-5 stores received, and time of first one
"""
import re, sys, os
ANSI = re.compile(r'\x1b\[[0-9;]*m')
def lines(p):
    with open(p, errors='replace') as f:
        for l in f: yield ANSI.sub('', l.rstrip('\n'))
def analyse(d):
    out = {}
    for me, other_port in (('ff1', '20112'), ('ff2', '20111')):
        p = os.path.join(d, me + '.log')
        if not os.path.isfile(p): return None
        abbr = None; pub_other = 0; cff_before_pub = 0; seen_pub = False
        t5 = []; nca_after_other = 0; last_other_term = False; replaced = 0; refused_other = 0
        prev_connect_other = False
        for l in lines(p):
            m = re.search(r'Connecting to 127\.0\.0\.1:%s \((\w{4})\)' % other_port, l)
            if m: abbr = m.group(1)
            if "Can't find floodfill to publish our RouterInfo" in l and not seen_pub: cff_before_pub += 1
            m = re.search(r'Publishing our RouterInfo to (\w{4})', l)
            if m:
                seen_pub = True
                if abbr and m.group(1) == abbr: pub_other += 1
            if 'Store request: LeaseSet2 of type 5' in l: t5.append(l[:8])
            if abbr and ('(%s) terminated' % abbr) in l: last_other_term = True; continue
            if 'already exists. Replaced' in l: replaced += 1
            if 'No compatible addresses available' in l and last_other_term: nca_after_other += 1
            if 'Connect error' in l: pass
            if l[:2].isdigit() and 'NTCP2' in l and 'terminated' in l: last_other_term = False
        out[me] = dict(abbr=abbr, pub_to_other=pub_other, cff_before_first_pub=cff_before_pub,
                       t5=len(t5), t5_first=(t5[0] if t5 else '-'), replaced=replaced, nca_after_other_term=nca_after_other)
    return out
for d in sys.argv[1:]:
    r = analyse(d)
    if not r: continue
    f1, f2 = r['ff1'], r['ff2']
    def s(x): return "pubRI->other=%d cffBeforePub=%d replaced=%d NCAafterOtherTerm=%d t5=%d first=%s" % (x['pub_to_other'], x['cff_before_first_pub'], x['replaced'], x['nca_after_other_term'], x['t5'], x['t5_first'])
    print(d.replace('/home/claude/rv/inim/docs/round-12-evidence/','R12/').replace('/tmp/ce/runs/bda9d6b2bd7afd8591a87e8e99aa24363b231add/','CI/'))
    print("   ff1:", s(f1)); print("   ff2:", s(f2))
